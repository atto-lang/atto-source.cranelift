//! Cranelift's object module, but machine code is made at the end, by up to
//! `--pthreads` threads. Code and data are then added in the order they were
//! defined, so the object is the same for every number of threads.
// `Module` fixes the error type, which is large.
#![allow(clippy::result_large_err)]
use crate::pthreads;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::{Function, Signature};
use cranelift_codegen::{Context, isa};
use cranelift_module::{
    DataDescription, DataId, FuncId, Linkage, Module, ModuleDeclarations, ModuleReloc, ModuleResult,
};
use cranelift_object::{ObjectBuilder, ObjectProduct};
use std::cell::RefCell;
use std::sync::Mutex;

thread_local! {
    /// Used again for every function that this thread compiles, which saves time.
    static CONTEXT: RefCell<Context> = RefCell::new(Context::new());
}

pub struct ObjectModule {
    inner: cranelift_object::ObjectModule,
    pending: Vec<Pending>,
}

/// A definition that waits for `finish`.
enum Pending {
    /// The thread that compiles the function takes it.
    Function(FuncId, Box<Mutex<Option<Function>>>),
    /// Data has no machine code. It waits so that it keeps its place.
    Data(DataId, Box<DataDescription>),
}

/// What `define_function_bytes` needs of one compiled function.
struct Code {
    alignment: u64,
    bytes: Vec<u8>,
    relocations: Vec<ModuleReloc>,
}

impl ObjectModule {
    pub fn new(builder: ObjectBuilder) -> Self {
        Self {
            inner: cranelift_object::ObjectModule::new(builder),
            pending: Vec::new(),
        }
    }

    /// Compiles every function. The error is that of the first function, in
    /// the order of definition, that has one.
    pub fn finish(mut self) -> ModuleResult<ObjectProduct> {
        let pending = std::mem::take(&mut self.pending);
        let isa = self.inner.isa();
        let compiled = pthreads::map(pending.len(), |index| match &pending[index] {
            Pending::Function(id, function) => {
                let function = function.lock().expect("locked once").take();
                compile(isa, *id, function.expect("taken once")).map(Some)
            }
            Pending::Data(..) => Ok(None),
        });
        for (definition, code) in pending.iter().zip(compiled) {
            match (definition, code?) {
                (Pending::Function(id, _), Some(code)) => self.inner.define_function_bytes(
                    *id,
                    code.alignment,
                    &code.bytes,
                    &code.relocations,
                )?,
                (Pending::Data(id, data), None) => self.inner.define_data(*id, data)?,
                _ => unreachable!("only functions have code"),
            }
        }
        Ok(self.inner.finish())
    }
}

fn compile(isa: &dyn isa::TargetIsa, id: FuncId, function: Function) -> ModuleResult<Code> {
    CONTEXT.with_borrow_mut(|context| {
        context.clear();
        context.func = function;
        context.compile(isa, &mut ControlPlane::default())?;
        let buffer = &context.compiled_code().expect("just compiled").buffer;
        Ok(Code {
            alignment: u64::from(buffer.min_alignment),
            bytes: buffer.data().to_vec(),
            relocations: buffer
                .relocs()
                .iter()
                .map(|reloc| ModuleReloc::from_mach_reloc(reloc, &context.func, id))
                .collect(),
        })
    })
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
        signature: &Signature,
    ) -> ModuleResult<FuncId> {
        self.inner.declare_function(name, linkage, signature)
    }
    fn declare_anonymous_function(&mut self, signature: &Signature) -> ModuleResult<FuncId> {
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
    /// Takes the function out of `ctx`, which holds no compiled code afterwards.
    fn define_function_with_control_plane(
        &mut self,
        func: FuncId,
        ctx: &mut Context,
        _control: &mut ControlPlane,
    ) -> ModuleResult<()> {
        let function = std::mem::replace(&mut ctx.func, Function::new());
        let function = Box::new(Mutex::new(Some(function)));
        self.pending.push(Pending::Function(func, function));
        Ok(())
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
        self.pending
            .push(Pending::Data(data_id, Box::new(data.clone())));
        Ok(())
    }
}
