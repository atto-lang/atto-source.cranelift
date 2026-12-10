//! Closed native object emission for checked linked scalar graphs.
//! No JIT allocation, cache activation, external linker or source fallback.
use super::*;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

pub(crate) fn emit_closed_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    emit_closed_object_with_arity(program, crate::functional_pipelines::LINKED_MAX_ARITY)
}

// Only called with the closed metadata parser's private, generated function graph.
// The ordinary linked parser and checker keep their original arity limit.
pub(crate) fn emit_metadata_closed_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    if program.iter().any(|f| f.name != "main" && !f.name.starts_with("__atto_metadata_wrapper_v1_")) {
        return Err("E_METADATA_CLOSED".into());
    }
    emit_closed_object_with_arity(program, 16)
}

fn emit_closed_object_with_arity(program: &[ScalarFn], cap: usize) -> Result<Vec<u8>, String> {
    // Complete graph, return type, dependency and expression validation
    // precedes target setup and emission, including unreachable helpers.
    validate_direct_calls_with_arity(program, cap)?;
    if program.iter().any(|f| f.name == NAMED_STAGE) {
        return Err("E_LINK_AOT_NAMED_STAGE_UNSUPPORTED".into());
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_closed_scalar", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let mut ids = HashMap::new();
    let mut signatures = HashMap::new();
    for (index, function) in program.iter().enumerate() {
        let entry = function.name == "main";
        let sig = signature(
            &module,
            if entry {
                None
            } else {
                Some(function.params.len())
            },
        );
        let symbol = if entry {
            "oreslang_scalar_entry".to_owned()
        } else {
            format!("atto_closed_helper_{index}")
        };
        let linkage = if entry {
            Linkage::Export
        } else {
            Linkage::Local
        };
        let id = module
            .declare_function(&symbol, linkage, &sig)
            .map_err(|e| format!("E_LINK_AOT_DECLARE {e}"))?;
        ids.insert(function.name.clone(), id);
        signatures.insert(function.name.clone(), sig);
    }
    for function in program {
        let mut ctx = prepare_function(&mut module, program, function, &ids, &signatures)?;
        module
            .define_function(ids[&function.name], &mut ctx)
            .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
        module.clear_context(&mut ctx);
    }
    let bytes = module.finish().emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err("E_LINK_AOT_OBJECT_BUDGET".into());
    }
    Ok(bytes)
}
