//! Experimental generated machine code test, not an Atto guest compiler.
//! All pointers are test-owned, aligned, live and exclusively atomic during calls.
use cranelift_codegen::ir::{AbiParam, InstBuilder, MemFlagsData, condcodes::IntCC, types};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};
use std::sync::{
    Barrier,
    atomic::{AtomicI64, Ordering},
};
use std::thread;
type Entry = unsafe extern "C" fn(*mut i64, i64, *mut i64) -> i64;
fn compile(module: &mut JITModule, subtract: bool) -> cranelift_module::FuncId {
    let ptr = module.target_config().pointer_type();
    assert_eq!(ptr, types::I64, "bounded 64-bit host profile");
    let mut ctx = module.make_context();
    ctx.func.signature = module.make_signature();
    ctx.func.signature.params.extend([
        AbiParam::new(ptr),
        AbiParam::new(types::I64),
        AbiParam::new(ptr),
    ]);
    ctx.func.signature.returns.push(AbiParam::new(types::I64));
    let id = module
        .declare_function(
            if subtract {
                "checked_sub"
            } else {
                "checked_add"
            },
            Linkage::Local,
            &ctx.func.signature,
        )
        .unwrap();
    let mut fc = FunctionBuilderContext::new();
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fc);
        let entry = b.create_block();
        let retry = b.create_block();
        let cas = b.create_block();
        let ok = b.create_block();
        let overflow = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let p = b.block_params(entry).to_vec();
        let initial = b.ins().atomic_load(types::I64, MemFlagsData::new(), p[0]);
        b.append_block_param(retry, types::I64);
        b.ins().jump(retry, &[initial.into()]);
        b.switch_to_block(retry);
        let old = b.block_params(retry)[0];
        let (next, over) = if subtract {
            b.ins().ssub_overflow(old, p[1])
        } else {
            b.ins().sadd_overflow(old, p[1])
        };
        b.ins().brif(over, overflow, &[], cas, &[]);
        b.switch_to_block(cas);
        let actual = b.ins().atomic_cas(MemFlagsData::new(), p[0], old, next);
        let success = b.ins().icmp(IntCC::Equal, old, actual);
        b.ins().brif(success, ok, &[], retry, &[actual.into()]);
        b.switch_to_block(ok);
        b.ins().store(MemFlagsData::new(), old, p[2], 0);
        let zero = b.ins().iconst(types::I64, 0);
        b.ins().return_(&[zero]);
        b.switch_to_block(overflow);
        let one = b.ins().iconst(types::I64, 1);
        b.ins().return_(&[one]);
        b.seal_all_blocks();
        b.finalize(module.target_config());
    }
    let ir = ctx.func.display().to_string();
    assert!(ir.contains("atomic_load") && ir.contains("atomic_cas"));
    assert!(ir.contains(if subtract {
        "ssub_overflow"
    } else {
        "sadd_overflow"
    }));
    module.define_function(id, &mut ctx).unwrap();
    id
}
fn invoke(entry: Entry, cell: &AtomicI64, delta: i64) -> Result<i64, ()> {
    const CANARY: i64 = 0x42aa;
    let mut receipt = CANARY;
    // SAFETY: the module and atomic cell are alive; generated code performs
    // aligned atomic accesses only to cell, and writes this private receipt on success.
    match unsafe { entry(cell.as_ptr(), delta, &mut receipt) } {
        0 => Ok(receipt),
        1 => {
            assert_eq!(receipt, CANARY, "overflow changed receipt");
            Err(())
        }
        other => panic!("invalid generated status {other}"),
    }
}
fn race(entry: Entry, sub: bool) {
    const N: usize = 4;
    const CAP: i64 = 4096;
    const ATTEMPTS: usize = 2048;
    let start = if sub { i64::MIN + CAP } else { i64::MAX - CAP };
    let limit = if sub { i64::MIN } else { i64::MAX };
    let cell = AtomicI64::new(start);
    let gate = Barrier::new(N);
    let results = thread::scope(|s| {
        let mut tasks = vec![];
        for _ in 0..N {
            let c = &cell;
            let g = &gate;
            tasks.push(s.spawn(move || {
                g.wait();
                let mut ok = vec![];
                let mut failed = 0;
                for _ in 0..ATTEMPTS {
                    match invoke(entry, c, 1) {
                        Ok(old) => ok.push(old),
                        Err(()) => {
                            assert_eq!(c.load(Ordering::SeqCst), limit);
                            failed += 1;
                        }
                    }
                }
                (ok, failed)
            }));
        }
        tasks
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let failures: usize = results.iter().map(|r| r.1).sum();
    let mut values: Vec<_> = results.into_iter().flat_map(|r| r.0).collect();
    values.sort_unstable();
    let expected: Vec<_> = if sub {
        ((limit + 1)..=start).collect()
    } else {
        (start..limit).collect()
    };
    assert_eq!(values, expected);
    assert_eq!(failures, N * ATTEMPTS - CAP as usize);
    assert_eq!(cell.load(Ordering::SeqCst), limit);
    println!(
        "PASS {}: {} unique receipts, {} overflows",
        if sub { "sub" } else { "add" },
        values.len(),
        failures
    );
}
#[test]
fn actual_clif_checked_atomic_machine_code() {
    let mut m = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
    let add = compile(&mut m, false);
    let sub = compile(&mut m, true);
    m.finalize_definitions().unwrap();
    // SAFETY: the emitted signature is exactly Entry; retain m until all
    // scoped worker threads finish. This is trusted test code, not a public ABI.
    let add: Entry = unsafe { std::mem::transmute(m.get_finalized_function(add)) };
    let sub: Entry = unsafe { std::mem::transmute(m.get_finalized_function(sub)) };
    let c = AtomicI64::new(i64::MAX);
    assert_eq!(invoke(add, &c, 1), Err(()));
    assert_eq!(c.load(Ordering::SeqCst), i64::MAX);
    c.store(i64::MIN, Ordering::SeqCst);
    assert_eq!(invoke(sub, &c, 1), Err(()));
    assert_eq!(c.load(Ordering::SeqCst), i64::MIN);
    assert_eq!(invoke(sub, &c, i64::MIN), Ok(i64::MIN));
    assert_eq!(c.load(Ordering::SeqCst), 0);
    assert_eq!(invoke(sub, &c, i64::MIN), Err(()));
    assert_eq!(c.load(Ordering::SeqCst), 0);
    // The emitted entry only supports SC arithmetic, not order-code admission.
    let values = [
        i64::MIN,
        i64::MIN + 1,
        i64::MIN / 2,
        -2,
        -1,
        0,
        1,
        2,
        i64::MAX / 2,
        i64::MAX - 1,
        i64::MAX,
    ];
    let mut cases = 0;
    for a in values {
        for b in values {
            for (entry, subtract) in [(add, false), (sub, true)] {
                c.store(a, Ordering::SeqCst);
                let wide = if subtract {
                    i128::from(a) - i128::from(b)
                } else {
                    i128::from(a) + i128::from(b)
                };
                let expected = i64::try_from(wide);
                match expected {
                    Ok(next) => {
                        assert_eq!(invoke(entry, &c, b), Ok(a));
                        assert_eq!(c.load(Ordering::SeqCst), next);
                    }
                    Err(_) => {
                        assert_eq!(invoke(entry, &c, b), Err(()));
                        assert_eq!(c.load(Ordering::SeqCst), a);
                    }
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 242);
    println!("CLIF_ATOMIC_WIDE_PASS cases={cases}");
    race(add, false);
    race(sub, true);
}
