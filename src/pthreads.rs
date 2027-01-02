//! `--pthreads=N`: how many threads the compiler itself may use, 1 to 256.
//! The default is 4. The output is the same for every N, and `--pthreads=1`
//! starts no thread at all. This is about compiling, not about the threads of
//! the compiled program.
use std::ffi::OsString;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const DEFAULT: usize = 4;
pub const MAX: usize = 256;

static LIMIT: AtomicUsize = AtomicUsize::new(DEFAULT);

/// Sets the limit for this process, kept within 1 and `MAX`.
pub fn set(threads: usize) {
    LIMIT.store(threads.clamp(1, MAX), Ordering::Relaxed);
}

pub fn get() -> usize {
    LIMIT.load(Ordering::Relaxed)
}

/// Removes `--pthreads=N` from the arguments before any `--`, wherever it is.
pub fn take(args: &mut Vec<OsString>) -> Result<usize, String> {
    let end = args.iter().position(|arg| arg == "--");
    let mut found = None;
    let mut index = 0;
    args.retain(|arg| {
        let before = end.is_none_or(|end| index < end);
        index += 1;
        let text = arg.to_string_lossy();
        let option = before && (text == "--pthreads" || text.starts_with("--pthreads="));
        if option {
            let value = text.strip_prefix("--pthreads=").map(str::to_owned);
            found.get_or_insert_with(Vec::new).push(value);
        }
        !option
    });
    match found.as_deref() {
        None => Ok(DEFAULT),
        Some([value]) => value
            .as_deref()
            .and_then(count)
            .ok_or_else(|| format!("E_PTHREADS: expected --pthreads=N with N from 1 to {MAX}")),
        Some(_) => Err("E_PTHREADS: --pthreads was given more than once".into()),
    }
}

/// Plain decimal digits only: no sign, space or leading zero.
fn count(text: &str) -> Option<usize> {
    if text.starts_with('0') || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|threads| *threads <= MAX)
}

/// `work(0)` to `work(count - 1)` on at most `get()` threads, in order of index.
/// The calling thread is one of them, so this finishes even if the system
/// refuses to start more.
pub fn map<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = get().min(count);
    if threads <= 1 {
        return (0..count).map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let run = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return done;
            }
            done.push((index, work(index)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        let helpers: Vec<_> = (1..threads)
            .map_while(|_| {
                std::thread::Builder::new()
                    .name("attoc".into())
                    // As much as the main thread usually has.
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, run)
                    .ok()
            })
            .collect();
        let mut done = run();
        for helper in helpers {
            match helper.join() {
                Ok(part) => done.extend(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_unstable_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> (Result<usize, String>, Vec<OsString>) {
        let mut args = args.iter().map(OsString::from).collect();
        (take(&mut args), args)
    }

    #[test]
    fn reads_and_removes_the_option() {
        assert_eq!(parse(&["check", "a.atto"]).0, Ok(DEFAULT));
        for (text, threads) in [("1", 1), ("2", 2), ("5", 5), ("256", 256)] {
            let option = format!("--pthreads={text}");
            for args in [[&option, "check", "a.atto"], ["check", "a.atto", &option]] {
                let (found, rest) = parse(&args);
                assert_eq!(found, Ok(threads));
                assert_eq!(rest, ["check", "a.atto"]);
            }
        }
        // After `--` it belongs to someone else.
        let (found, rest) = parse(&["run", "--", "--pthreads=2"]);
        assert_eq!(found, Ok(DEFAULT));
        assert_eq!(rest, ["run", "--", "--pthreads=2"]);
    }

    #[test]
    fn refuses_bad_counts() {
        for text in [
            "",
            "0",
            "257",
            "-1",
            "+5",
            "05",
            " 5",
            "5.0",
            "four",
            "99999999999999999999",
        ] {
            let error = parse(&[&format!("--pthreads={text}")]).0.unwrap_err();
            assert!(error.starts_with("E_PTHREADS: expected"), "{text}: {error}");
        }
        assert!(parse(&["--pthreads", "5"]).0.is_err());
        let twice = parse(&["--pthreads=2", "--pthreads=2"]).0.unwrap_err();
        assert!(twice.contains("more than once"));
    }

    #[test]
    fn maps_in_order_on_at_most_n_threads() {
        for threads in [1, 2, 4, 5, 64] {
            set(threads);
            let seen = std::sync::Mutex::new(std::collections::HashSet::new());
            let out = map(200, |index| {
                seen.lock().unwrap().insert(std::thread::current().id());
                index * 2
            });
            assert_eq!(out, (0..200).map(|index| index * 2).collect::<Vec<_>>());
            let seen = seen.into_inner().unwrap();
            assert!(seen.len() <= threads);
            if threads == 1 {
                assert!(seen.contains(&std::thread::current().id()));
            }
        }
        set(DEFAULT);
        assert!(map(0, |index| index).is_empty());
    }
}
