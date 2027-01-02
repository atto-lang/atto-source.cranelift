//! The object that nominal code is emitted into. For a fuzzer it also gets
//! calls to the hooks that clang's `-fsanitize-coverage=trace-pc-guard,trace-cmp`
//! uses, and for a search for races those of `trace-loads,trace-stores`, so one
//! runner serves this compiler and atto-llvm. Without that, every call goes
//! straight through to Cranelift and the object is the ordinary one.
use super::Apart;
use super::actor_code::Recorder;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::cursor::{Cursor, FuncCursor};
use cranelift_codegen::ir::{self, AbiParam, InstBuilder, InstructionData, Type, types};
use cranelift_codegen::{Context, isa};
use cranelift_module::{
    DataDescription, DataId, FuncId, Linkage, Module, ModuleDeclarations, ModuleReloc, ModuleResult,
};

/// One `uint32_t` for each basic block, which the runner numbers.
const GUARDS: &str = "atto_fuzz_guards_v1";
/// How many there are, as `uint64_t`.
const GUARD_COUNT: &str = "atto_fuzz_guard_count_v1";

struct Fuzz {
    guards: DataId,
    count: u32,
    reached: FuncId,
    /// By operand size: 1, 2, 4 and 8 bytes.
    compared: [(Type, FuncId); 4],
}

/// Called with the address before generated code touches an array itself.
/// Every other access to an array is a call into the runtime.
#[derive(Clone, Copy)]
struct Watch {
    load: FuncId,
    store: FuncId,
}

pub(super) struct ObjectModule {
    inner: cranelift_object::ObjectModule,
    fuzz: Option<Fuzz>,
    watch: Option<Watch>,
    recorder: Option<Recorder>,
    /// The innermost frame of the running thread, in an object with line breakpoints.
    frames: Option<DataId>,
}

impl ObjectModule {
    pub(super) fn new(builder: cranelift_object::ObjectBuilder) -> Self {
        Self {
            inner: cranelift_object::ObjectModule::new(builder),
            fuzz: None,
            watch: None,
            recorder: None,
            frames: None,
        }
    }

    /// From here on every function that has a frame for a debugger puts it on the
    /// list at `top` while it runs.
    pub(super) fn keep_frames(&mut self, top: DataId) {
        self.frames = Some(top);
    }

    /// From here on every function and constant is kept for `recorded`, as it
    /// was generated: without hooks and not yet optimized.
    pub(super) fn record(&mut self) {
        self.recorder = Some(Recorder::default());
    }

    /// Everything since `record`.
    pub(super) fn recorded(&mut self) -> Recorder {
        self.recorder.take().unwrap_or_default()
    }

    fn hook(&mut self, name: &str, arguments: &[Type]) -> Result<FuncId, String> {
        let mut signature = self.inner.make_signature();
        signature
            .params
            .extend(arguments.iter().map(|ty| AbiParam::new(*ty).uext()));
        self.inner
            .declare_function(name, Linkage::Import, &signature)
            .map_err(|error| error.to_string())
    }

    /// From here on every function tells which elements and lengths of arrays
    /// it loads and stores.
    pub(super) fn watch_arrays(&mut self) -> Result<(), String> {
        self.watch = Some(Watch {
            load: self.hook("__sanitizer_cov_load8", &[types::I64])?,
            store: self.hook("__sanitizer_cov_store8", &[types::I64])?,
        });
        Ok(())
    }

    /// From here on every function calls the hooks of a fuzzer.
    pub(super) fn cover(&mut self) -> Result<(), String> {
        let reached = self.hook("__sanitizer_cov_trace_pc_guard", &[types::I64])?;
        let mut compare = |bytes, ty| {
            let id = self.hook(&format!("__sanitizer_cov_trace_cmp{bytes}"), &[ty, ty])?;
            Ok::<_, String>((ty, id))
        };
        let compared = [
            compare(1, types::I8)?,
            compare(2, types::I16)?,
            compare(4, types::I32)?,
            compare(8, types::I64)?,
        ];
        let guards = self
            .inner
            .declare_data(GUARDS, Linkage::Export, true, false)
            .map_err(|error| error.to_string())?;
        self.fuzz = Some(Fuzz {
            guards,
            count: 0,
            reached,
            compared,
        });
        Ok(())
    }

    /// Writes the guards, once every function is defined.
    pub(super) fn close(&mut self) -> Result<(), String> {
        if let Some(fuzz) = &self.fuzz {
            let mut guards = DataDescription::new();
            guards.define_zeroinit(fuzz.count.max(1) as usize * 4);
            guards.set_align(4);
            self.inner
                .define_data(fuzz.guards, &guards)
                .map_err(|error| error.to_string())?;
            let id = self
                .inner
                .declare_data(GUARD_COUNT, Linkage::Export, false, false)
                .map_err(|error| error.to_string())?;
            let mut count = DataDescription::new();
            count.define(Box::new(u64::from(fuzz.count).to_ne_bytes()));
            count.set_align(8);
            self.inner
                .define_data(id, &count)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(super) fn finish(self) -> cranelift_object::ObjectProduct {
        self.inner.finish()
    }

    /// As `instrument`, for the accesses that `Lower::apart` marks.
    fn watch(&mut self, function: &mut ir::Function) {
        let Some(watch) = self.watch else { return };
        let arrays = [Apart::Elements as u32, Apart::Views as u32];
        let load = self.inner.declare_func_in_func(watch.load, function);
        let store = self.inner.declare_func_in_func(watch.store, function);
        let mut cursor = FuncCursor::new(function);
        while let Some(block) = cursor.next_block() {
            let mut next = cursor.layout().first_inst(block);
            while let Some(inst) = next {
                next = cursor.layout().next_inst(inst);
                let (hook, address, flags, offset) = match cursor.func.dfg.insts[inst] {
                    InstructionData::Load {
                        arg, flags, offset, ..
                    } => (load, arg, flags, offset),
                    InstructionData::Store {
                        args,
                        flags,
                        offset,
                        ..
                    } => (store, args[1], flags, offset),
                    _ => continue,
                };
                let region = cursor.func.dfg.mem_flags[flags].alias_region();
                if region.is_some_and(|region| {
                    arrays.contains(&cursor.func.dfg.alias_regions[region].user_id)
                }) {
                    cursor.goto_inst(inst);
                    let address = cursor.ins().iadd_imm_s(address, i64::from(offset));
                    cursor.ins().call(hook, &[address]);
                }
            }
            cursor.goto_bottom(block);
        }
    }

    /// The hooks only look: no value of the function changes.
    fn instrument(&mut self, function: &mut ir::Function) {
        let Some(fuzz) = &mut self.fuzz else { return };
        let guards = self.inner.declare_data_in_func(fuzz.guards, function);
        let reached = self.inner.declare_func_in_func(fuzz.reached, function);
        let compared = fuzz
            .compared
            .map(|(ty, id)| (ty, self.inner.declare_func_in_func(id, function)));
        let mut cursor = FuncCursor::new(function);
        while let Some(block) = cursor.next_block() {
            cursor.goto_first_insertion_point(block);
            let base = cursor.ins().symbol_value(types::I64, guards);
            let guard = cursor.ins().iadd_imm_s(base, i64::from(fuzz.count) * 4);
            fuzz.count += 1;
            cursor.ins().call(reached, &[guard]);
            // The cursor is in front of the block's own first instruction.
            let mut next = cursor.current_inst();
            while let Some(inst) = next {
                next = cursor.layout().next_inst(inst);
                let InstructionData::IntCompare { args, .. } = cursor.func.dfg.insts[inst] else {
                    continue;
                };
                let ty = cursor.func.dfg.value_type(args[0]);
                if let Some((_, hook)) = compared.iter().find(|(size, _)| *size == ty) {
                    cursor.goto_inst(inst);
                    cursor.ins().call(*hook, &args);
                }
            }
            cursor.goto_bottom(block);
        }
    }
}

impl Module for ObjectModule {
    fn isa(&self) -> &dyn isa::TargetIsa {
        self.inner.isa()
    }
    fn declarations(&self) -> &ModuleDeclarations {
        self.inner.declarations()
    }
    fn declare_function(
        &mut self,
        name: &str,
        linkage: Linkage,
        signature: &ir::Signature,
    ) -> ModuleResult<FuncId> {
        self.inner.declare_function(name, linkage, signature)
    }
    fn declare_anonymous_function(&mut self, signature: &ir::Signature) -> ModuleResult<FuncId> {
        self.inner.declare_anonymous_function(signature)
    }
    fn declare_data(
        &mut self,
        name: &str,
        linkage: Linkage,
        writable: bool,
        tls: bool,
    ) -> ModuleResult<DataId> {
        self.inner.declare_data(name, linkage, writable, tls)
    }
    fn declare_anonymous_data(&mut self, writable: bool, tls: bool) -> ModuleResult<DataId> {
        self.inner.declare_anonymous_data(writable, tls)
    }
    fn define_function_with_control_plane(
        &mut self,
        func: FuncId,
        ctx: &mut Context,
        control: &mut ControlPlane,
    ) -> ModuleResult<()> {
        if let Some(recorder) = &mut self.recorder {
            recorder.function(func, &ctx.func, self.inner.declarations());
        }
        if let Some(top) = self.frames {
            let top = self.inner.declare_data_in_func(top, &mut ctx.func);
            super::probes::link_frame(&mut ctx.func, top);
        }
        self.instrument(&mut ctx.func);
        self.watch(&mut ctx.func);
        self.inner
            .define_function_with_control_plane(func, ctx, control)
    }
    fn define_function_bytes(
        &mut self,
        func_id: FuncId,
        alignment: u64,
        bytes: &[u8],
        relocs: &[ModuleReloc],
    ) -> ModuleResult<()> {
        self.inner
            .define_function_bytes(func_id, alignment, bytes, relocs)
    }
    fn define_data(&mut self, data_id: DataId, data: &DataDescription) -> ModuleResult<()> {
        if let Some(recorder) = &mut self.recorder {
            recorder.data(data_id, data);
        }
        self.inner.define_data(data_id, data)
    }
}
