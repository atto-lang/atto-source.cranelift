//! Compile and run one selected test through the hosted nominal guest harness.
#[path = "../tests/support/nominal_guest.rs"]
#[allow(dead_code)]
mod nominal_guest;

use std::{env, process::Command};
fn main() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    let mut command = Command::new(env!("CARGO_BIN_EXE_orescranelift"));
    let selected = match args.as_slice() {
        [list, file] if list == "--list" => {
            command.args(["--list-tests", file]);
            None
        }
        [case, name, file] if case == "--case" => {
            command.args(["--select-test", name, file]);
            Some(name)
        }
        _ => return Err("expected --list FILE or --case NAME FILE".into()),
    };
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let source = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    if let Some(name) = selected {
        let compiled = nominal_guest::compile(&source)?;
        if nominal_guest::run_object(compiled) != Some(0) {
            return Err(format!("guest test failed: {name}"));
        }
        println!("ATTO_TEST_PASS\t{name}");
    } else {
        print!("{source}");
    }
    Ok(())
}
