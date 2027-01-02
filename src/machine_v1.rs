//! Explicit host export of the bounded scalar state-machine profile.
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::process::{Command, ExitCode, Stdio};

const BAD: &str = "E_MACHINE_PROJECTION";
enum Op {
    Param(usize),
    Zero(usize),
}
struct Plan {
    arity: usize,
    ops: Vec<Op>,
}

fn parse(bytes: &[u8]) -> Option<Plan> {
    let mut words = bytes.strip_suffix(b"\n")?.split(|b| *b == b' ');
    if words.next()? != b"atto.scalar.projection.v1" {
        return None;
    }
    let &[n @ b'1'..=b'4'] = words.next()? else {
        return None;
    };
    let arity = usize::from(n - b'0');
    let mut ops = Vec::new();
    let mut depth = 0;
    for word in words {
        let &[kind, digit @ b'0'..=b'3'] = word else {
            return None;
        };
        let i = usize::from(digit - b'0');
        if i >= arity || ops.len() >= 127 {
            return None;
        }
        ops.push(match kind {
            b'p' => {
                depth += 1;
                Op::Param(i)
            }
            b'z' if depth >= 2 => {
                depth -= 1;
                Op::Zero(i)
            }
            _ => return None,
        });
    }
    (depth == 1).then_some(Plan { arity, ops })
}

// Trusted build executable only. The guest supplies stdin and no command arguments.
fn compile<S: AsRef<OsStr>>(args: &[S]) -> Result<Vec<u8>, String> {
    let [_, tool] = args else {
        return Err("E_MACHINE_USAGE".into());
    };
    let path = std::path::Path::new(tool);
    if !path.is_absolute() {
        return Err("E_MACHINE_CHECKER_PATH".into());
    }
    let child = Command::new(path)
        .arg("projection")
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut child = child;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or(BAD)?
        .take(513)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() > 512 {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if read.is_err() || bytes.len() > 512 {
        return Err(BAD.into());
    }
    // The checker already wrote the precise semantic diagnostic to stderr.
    if !status.success() {
        return Err(if status.code() == Some(1) && bytes.is_empty() {
            String::new()
        } else {
            "E_MACHINE_CHECKER".into()
        });
    }
    emit(parse(&bytes).ok_or(BAD)?)
}

pub fn run<S: AsRef<OsStr>>(args: &[S]) -> ExitCode {
    match compile(args).and_then(|bytes| {
        std::io::stdout()
            .lock()
            .write_all(&bytes)
            .map_err(|e| e.to_string())
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !error.is_empty() {
                eprintln!("{error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn emit(plan: Plan) -> Result<Vec<u8>, String> {
    use cranelift_codegen::ir::{AbiParam, InstBuilder, condcodes::IntCC, types};
    use cranelift_codegen::settings::{self, Configurable};
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
    use cranelift_module::{Linkage, Module, default_libcall_names};
    use cranelift_object::{ObjectBuilder, ObjectModule};
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(
        ObjectBuilder::new(isa, "machine", default_libcall_names()).map_err(|e| e.to_string())?,
    );
    let mut ctx = module.make_context();
    let mut signature = module.make_signature();
    for _ in 0..plan.arity {
        signature.params.push(AbiParam::new(types::I64));
    }
    signature.returns.push(AbiParam::new(types::I64));
    let id = module
        .declare_function("entry", Linkage::Export, &signature)
        .map_err(|e| e.to_string())?;
    ctx.func.signature = signature;
    let mut fb = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
    let block = b.create_block();
    b.append_block_params_for_function_params(block);
    b.switch_to_block(block);
    b.seal_block(block);
    let args = b.block_params(block).to_vec();
    let mut stack = Vec::new();
    for op in plan.ops {
        match op {
            Op::Param(i) => stack.push(args[i]),
            Op::Zero(i) => {
                let other = stack.pop().ok_or(BAD)?;
                let zero = stack.pop().ok_or(BAD)?;
                let test = b.ins().icmp_imm_s(IntCC::Equal, args[i], 0);
                stack.push(b.ins().select(test, zero, other));
            }
        }
    }
    b.ins().return_(&[stack.pop().ok_or(BAD)?]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    module.finish().emit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_stack() {
        let prefix = "atto.scalar.projection.v1 ";
        for bad in [
            "0 p0",
            "5 p0",
            "1 p1",
            "1 p0 z0",
            "1 p0 p0",
            "1 q0",
            "1 p0;",
            "1 p0\np0",
            "2 p0 p1 z2",
        ] {
            assert!(parse(format!("{prefix}{bad}\n").as_bytes()).is_none());
        }
        for n in 1..=4 {
            assert!(parse(format!("{prefix}{n} p{}\n", n - 1).as_bytes()).is_some());
        }
        for n in [63, 64] {
            assert_eq!(
                parse(format!("{prefix}1 p0{}\n", " p0 z0".repeat(n)).as_bytes()).is_some(),
                n == 63
            );
        }
    }
}
