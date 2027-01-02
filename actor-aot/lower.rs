mod profile;
use std::{env, fs, io::Read};
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    if args.len() != 3 {
        return Err("lower source.atto fresh-output-directory".into());
    }
    let mut source = String::new();
    fs::File::open(&args[1])?
        .take(65537)
        .read_to_string(&mut source)?;
    let plan = profile::parse(&source)?;
    let dir = std::path::Path::new(&args[2]);
    fs::create_dir(dir)?;
    fs::write(dir.join("receive.atto"), plan.scalar())?;
    fs::write(
        dir.join("receive.ll"),
        "define i64 @oreslang_scalar_entry(i64 %payload, i64 %prior) {\n  %reply = add i64 %payload, %prior\n  ret i64 %reply\n}\n",
    )?;
    fs::write(dir.join("entry.rs"), plan.entry())?;
    Ok(())
}
