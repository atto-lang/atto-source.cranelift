//! Closed native object emission for checked linked scalar graphs.
//! No JIT allocation, cache activation, external linker or source fallback.
use super::*;
use crate::parallel_object::ObjectModule;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{DataDescription, Linkage, default_libcall_names};
use cranelift_object::ObjectBuilder;

pub(crate) fn emit_closed_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    emit_closed_object_with_arity(program, crate::functional_pipelines::LINKED_MAX_ARITY)
}

/// Exported counter block: one zeroed native-endian i64 per site, in map order.
pub(crate) const COVERAGE_COUNTERS: &str = "atto_cov_counters_v1";

/// Defines exported 64-bit counters, all zero.
pub(crate) fn counter_block(
    module: &mut impl Module,
    name: &str,
    sites: usize,
) -> Result<cranelift_module::DataId, String> {
    let data = module
        .declare_data(name, Linkage::Export, true, false)
        .map_err(|e| format!("E_LINK_AOT_DECLARE {e}"))?;
    let mut zeroed = DataDescription::new();
    zeroed.define_zeroinit(sites * 8);
    zeroed.set_align(8);
    module
        .define_data(data, &zeroed)
        .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
    Ok(data)
}

/// The ordinary closed object plus a counter block that every probe updates.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_coverage_object(program: &[ScalarFn], sites: usize) -> Result<Vec<u8>, String> {
    if sites == 0 {
        return Err("E_COVERAGE_UNSUPPORTED: the program has no coverage sites".into());
    }
    emit_object(
        program,
        crate::functional_pipelines::LINKED_MAX_ARITY,
        sites,
    )
}

pub(super) fn emit_closed_object_with_arity(
    program: &[ScalarFn],
    cap: usize,
) -> Result<Vec<u8>, String> {
    emit_object(program, cap, 0)
}

fn emit_object(program: &[ScalarFn], cap: usize, sites: usize) -> Result<Vec<u8>, String> {
    // Complete graph, return type, dependency and expression validation
    // precedes target setup and emission, including unreachable helpers.
    // The fixed native object ABI has four i64 argument slots. The JIT
    // and imported-module validator still requires a zero-argument main.
    if validate_linked_graph(program, true, cap)?.1 {
        return Err("E_LINK_TEXT_HOST_REQUIRED".into());
    }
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
    let counters = if sites == 0 {
        None
    } else {
        Some(counter_block(&mut module, COVERAGE_COUNTERS, sites)?)
    };
    for function in program {
        let mut ctx = prepare_function_with_counters(
            &mut module,
            program,
            function,
            &ids,
            &signatures,
            None,
            counters,
        )?;
        module
            .define_function(ids[&function.name], &mut ctx)
            .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
        module.clear_context(&mut ctx);
    }
    let object = module
        .finish()
        .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
    let bytes = object.emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err("E_LINK_AOT_OBJECT_BUDGET".into());
    }
    Ok(bytes)
}
