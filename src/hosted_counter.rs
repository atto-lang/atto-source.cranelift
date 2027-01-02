//! Hosted counter JIT. Generate separate native functions for the guest,
//! worker bodies and pinned library units. No code or symbol comes from a path
//! named in guest source.
use crate::counter::{
    Compare, Op, Program, R,
    runtime::{self, Cells, Execute, Frame},
};
use cranelift_codegen::ir::{AbiParam, InstBuilder, MemFlagsData, condcodes::IntCC, types};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};
use orescranelift::sharded_counter::Counter;
use std::{io::Write, sync::Arc};

impl Cells for Counter<i64> {
    fn add(&self, slot: usize, x: i64) {
        self.add(slot, x)
    }
    fn retained(&self) -> usize {
        self.retained_shards()
    }
    fn load(&self, i: usize) -> Option<i64> {
        self.load_shard(i)
    }
    fn resize(&self, width: i64) -> bool {
        self.set_parallelism(width)
    }
}
impl Cells for Counter<f64> {
    fn add(&self, slot: usize, x: i64) {
        self.add(slot, f64::from_bits(x as u64))
    }
    fn retained(&self) -> usize {
        self.retained_shards()
    }
    fn load(&self, i: usize) -> Option<i64> {
        self.load_shard(i).map(|x| x.to_bits() as i64)
    }
    fn resize(&self, width: i64) -> bool {
        self.set_parallelism(width)
    }
}
fn create(float: bool) -> R<Arc<dyn Cells>> {
    if float {
        Ok(Arc::new(
            Counter::<f64>::new(4096).ok_or("invalid capacity")?,
        ))
    } else {
        Ok(Arc::new(
            Counter::<i64>::new(4096).ok_or("invalid capacity")?,
        ))
    }
}

// The two indices are compiler constants. Guest values cannot choose the
// operation, access the frame pointer or supply native handles.
extern "C" fn host(frame: &mut Frame<'_>, function: i64, pc: i64, a: i64, b: i64) -> i64 {
    let op = &frame.program.functions[function as usize].code[pc as usize];
    let result = match op {
        Op::Host(_, op, _, _) => frame.host(op, a, b),
        _ => Err("unknown counter operation".into()),
    };
    match result {
        Ok(value) => value,
        Err(e) => {
            frame.failed = 1;
            frame.error = Some(e);
            0
        }
    }
}

// Uniform internal ABI. The first word is always the private frame. Library
// functions take at most three scalar words, with floating words passed as bits.
type Entry = extern "C" fn(&mut Frame<'_>, i64, i64, i64) -> i64;
struct Native(Vec<Entry>);
impl Execute for Native {
    fn call(&self, frame: &mut Frame<'_>, id: usize, args: &[i64]) -> R<i64> {
        let value = self.0[id](frame, args.first().copied().unwrap_or(0), 0, 0);
        if let Some(e) = frame.error.take() {
            Err(e)
        } else {
            Ok(value)
        }
    }
}

pub fn command(program: &Program, mode: &str) -> R<()> {
    if mode == "check" {
        return Ok(());
    }
    let mut jit = JITBuilder::new(default_libcall_names()).map_err(|e| e.to_string())?;
    jit.symbol("atto_counter_host", host as *const u8);
    let mut module = JITModule::new(jit);
    let mut sig = module.make_signature();
    sig.params
        .push(AbiParam::new(module.target_config().pointer_type()));
    sig.params.extend([AbiParam::new(types::I64); 3]);
    sig.returns.push(AbiParam::new(types::I64));
    let mut host_sig = sig.clone();
    host_sig.params.push(AbiParam::new(types::I64));
    let runtime = module
        .declare_function("atto_counter_host", Linkage::Import, &host_sig)
        .map_err(|e| e.to_string())?;
    let mut ids = vec![];
    for i in 0..program.functions.len() {
        ids.push(
            module
                .declare_function(&format!("counter_{i}"), Linkage::Local, &sig)
                .map_err(|e| e.to_string())?,
        );
    }

    let mut ir = String::new();
    for (index, f) in program.functions.iter().enumerate() {
        let mut ctx = module.make_context();
        ctx.func.signature = sig.clone();
        let host_ref = module.declare_func_in_func(runtime, &mut ctx.func);
        let mut builder = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut builder);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let params = b.block_params(entry).to_vec();
        let frame = params[0];
        let zero = b.ins().iconst(types::I64, 0);
        let regs: Vec<_> = (0..f.registers)
            .map(|_| b.declare_var(types::I64))
            .collect();
        b.def_var(regs[0], zero);
        for i in 1..=f.params.len() {
            b.def_var(regs[i], params[i]);
        }

        let mut labels = vec![None; f.code.len()];
        for (pc, op) in f.code.iter().enumerate() {
            match *op {
                Op::Jump(to) => {
                    labels[to].get_or_insert_with(|| b.create_block());
                }
                Op::BranchFalse(_, to) => {
                    labels[to].get_or_insert_with(|| b.create_block());
                    labels[pc + 1].get_or_insert_with(|| b.create_block());
                }
                _ => {}
            }
        }
        let mut terminated = false;
        let mut failure = None;
        for (pc, op) in f.code.iter().enumerate() {
            if let Some(block) = labels[pc] {
                if !terminated {
                    b.ins().jump(block, &[]);
                }
                b.switch_to_block(block);
                terminated = false;
            }
            let (dst, value) = match *op {
                Op::Const(dst, x) => (dst, b.ins().iconst(types::I64, x)),
                Op::Copy(dst, src) => (dst, b.use_var(regs[src])),
                Op::WrappingAdd(dst, l, h) => {
                    let lhs = b.use_var(regs[l]);
                    let rhs = b.use_var(regs[h]);
                    (dst, b.ins().iadd(lhs, rhs))
                }
                Op::Compare(dst, op, l, h) => {
                    let cc = match op {
                        Compare::Ult => IntCC::UnsignedLessThan,
                        Compare::Ugt => IntCC::UnsignedGreaterThan,
                        Compare::Ule => IntCC::UnsignedLessThanOrEqual,
                        Compare::Uge => IntCC::UnsignedGreaterThanOrEqual,
                        Compare::Lt => IntCC::SignedLessThan,
                        Compare::Gt => IntCC::SignedGreaterThan,
                        Compare::Eq => IntCC::Equal,
                        Compare::Ne => IntCC::NotEqual,
                        Compare::Le => IntCC::SignedLessThanOrEqual,
                        Compare::Ge => IntCC::SignedGreaterThanOrEqual,
                    };
                    let lhs = b.use_var(regs[l]);
                    let rhs = b.use_var(regs[h]);
                    let result = b.ins().icmp(cc, lhs, rhs);
                    (dst, b.ins().uextend(types::I64, result))
                }
                Op::Call(dst, target, ref args) => {
                    let callee = module.declare_func_in_func(ids[target], b.func);
                    let mut values = [frame, zero, zero, zero];
                    for (i, r) in args.iter().enumerate() {
                        values[i + 1] = b.use_var(regs[*r]);
                    }
                    let call = b.ins().call(callee, &values);
                    (dst, b.inst_results(call)[0])
                }
                Op::Host(dst, _, l, h) => {
                    let x = b.use_var(regs[l]);
                    let y = b.use_var(regs[h]);
                    let id = b.ins().iconst(types::I64, index as i64);
                    let position = b.ins().iconst(types::I64, pc as i64);
                    let call = b.ins().call(host_ref, &[frame, id, position, x, y]);
                    (dst, b.inst_results(call)[0])
                }
                Op::BranchFalse(reg, to) => {
                    let test = b.use_var(regs[reg]);
                    b.ins()
                        .brif(test, labels[pc + 1].unwrap(), &[], labels[to].unwrap(), &[]);
                    terminated = true;
                    continue;
                }
                Op::Jump(to) => {
                    b.ins().jump(labels[to].unwrap(), &[]);
                    terminated = true;
                    continue;
                }
                Op::Return(r) => {
                    let value = b.use_var(regs[r]);
                    b.ins().return_(&[value]);
                    terminated = true;
                    continue;
                }
            };
            if matches!(op, Op::Host(..) | Op::Call(..)) {
                // Propagate errors immediately, including through nested module
                // calls. No subsequent guest operation sees a dummy result.
                let failed = b.ins().load(types::I8, MemFlagsData::new(), frame, 0);
                let next = b.create_block();
                let fail = *failure.get_or_insert_with(|| b.create_block());
                b.ins().brif(failed, fail, &[], next, &[]);
                b.switch_to_block(next);
            }
            b.def_var(regs[dst], value);
        }
        if let Some(fail) = failure {
            b.switch_to_block(fail);
            b.ins().return_(&[zero]);
        }
        b.seal_all_blocks();
        b.finalize(module.target_config());
        if mode == "ir" {
            ir.push_str(&format!(
                "; counter_{index} {}\n{}\n",
                f.name,
                ctx.func.display()
            ));
        } else {
            module
                .define_function(ids[index], &mut ctx)
                .map_err(|e| format!("counter codegen: {e}"))?;
        }
    }
    if mode == "ir" {
        return std::io::stdout()
            .lock()
            .write_all(ir.as_bytes())
            .map_err(|e| e.to_string());
    }
    module.finalize_definitions().map_err(|e| e.to_string())?;
    let entries = ids
        .into_iter()
        .map(|id| {
            // SAFETY: Each finalized entry has the uniform host signature above.
            // execute joins every worker before the module's code can be freed.
            unsafe { std::mem::transmute::<*const u8, Entry>(module.get_finalized_function(id)) }
        })
        .collect();
    let result = runtime::execute(program, &Native(entries), create);
    // SAFETY: No function pointer escapes the synchronous execution scope.
    unsafe { module.free_memory() };
    std::io::stdout()
        .lock()
        .write_all(result?.as_bytes())
        .map_err(|e| e.to_string())
}
