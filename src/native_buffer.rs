// Host compiler only. The project cannot select a checker or a module path.
use std::{
    ffi::OsString,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn identifier(text: &str) -> bool {
    (1..=63).contains(&text.len())
        && text
            .bytes()
            .enumerate()
            .all(|(i, c)| c.is_ascii_lowercase() || c == b'_' || (i > 0 && c.is_ascii_digit()))
}

fn checked(args: &[OsString]) -> Option<(&str, &str, &str)> {
    let [flag, profile, package, symbol, hash, file, signature] = args else {
        return None;
    };
    let (package, symbol, hash) = (package.to_str()?, symbol.to_str()?, hash.to_str()?);
    if flag != "--native-dep-v1"
        || profile != "regular"
        || signature != "bytes->bytes"
        || !identifier(package)
        || !identifier(symbol)
        || hash.len() != 64
        || !hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        || !Path::new(file).is_absolute()
        || !file.to_str()?.ends_with(".atto")
    {
        return None;
    }
    let checker = std::env::var_os("ATTO_BUFFER_CHECKER")?;
    if !Path::new(&checker).is_absolute() {
        return None;
    }
    let expected = format!("bytes->bytes {package} {symbol} {hash}\n");
    let mut child = Command::new(checker)
        .env_clear()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A valid reply fits in a single pipe write. Bound both wait and output.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut reply = Vec::new();
    child
        .stdout
        .take()?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut reply)
        .ok()?;
    (reply == expected.as_bytes()).then_some((package, symbol, hash))
}

pub fn run(args: &[OsString]) -> Result<(), String> {
    let (package, symbol, hash) = checked(args).ok_or("E_NATIVE_DENIED")?;
    let bytes =
        super::native_object::emit(package, symbol, hash, None).map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    out.write_all(&bytes)
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

#[test]
fn canonical_names_only() {
    assert!(identifier("bits_2"));
    assert!(identifier(&"x".repeat(63)));
    for name in [
        "",
        "0bad",
        "Bad",
        "foo.bar",
        "a\n",
        "a\"",
        "é",
        &"x".repeat(64),
    ] {
        assert!(!identifier(name));
    }
}
