use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path};

unsafe extern "C" {
    fn atto_clif_plan(src: *const u8, size: usize, out: *mut u8, limit: usize) -> usize;
}

fn check<'a>(args: &'a [&str]) -> Option<(&'a str, String)> {
    let &[profile, package, symbol, hash, file] = args else {
        return None;
    };
    if profile != "regular"
        || package != "archive_store"
        || symbol != "session_blocking"
        || hash.len() != 64
        || !hash.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
    {
        return None;
    }
    let path = Path::new(file);
    if !path.is_absolute() || !file.ends_with(".atto") {
        return None;
    }
    let stamp = |m: &fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    let mut fd = super::open_source_file(path).ok()?;
    let before = fd.metadata().ok()?;
    if !(1..=262144).contains(&before.len()) {
        return None;
    }
    let mut source = Vec::new();
    (&mut fd).take(262145).read_to_end(&mut source).ok()?;
    if source.len() as u64 != before.len() || stamp(&before) != stamp(&fd.metadata().ok()?) {
        return None;
    }
    let mut out = [0u8; 195];
    // SAFETY: both buffers remain live and disjoint for this synchronous call.
    // The bridge checks capacity, catches exceptions and never retains a pointer.
    let len = unsafe { atto_clif_plan(source.as_ptr(), source.len(), out.as_mut_ptr(), out.len()) };
    let plan = std::str::from_utf8(out.get(..len)?).ok()?;
    if plan.is_empty()
        || !plan
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a' | b'p' | b'v' | b's' | b'c' | b'r'))
    {
        return None;
    }
    Some((hash, plan.to_owned()))
}

pub fn run(args: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let args = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or("invalid session arguments")?;
    let (hash, plan) = check(&args).ok_or("invalid native session request or source")?;
    let bytes = super::native_object::emit("archive_store", "session_blocking", hash, Some(&plan))?;
    let mut out = std::io::stdout().lock();
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}
