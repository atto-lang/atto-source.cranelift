//! The shared suite of compiled `.atto` actors (`tests/tenant-vm/atto-suite` in atto-source.llvm), run from Rust.
use atto_tenancy::{ActorTypes, CallError, GuestTrust, Status, TenantGuest, TenantVmHost};
use std::fmt::Display;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const TENANTS: usize = 20;

struct Case {
    name: String,
    guest: TenantGuest,
    /// None if its actors take plain integers.
    types: Option<ActorTypes>,
    kind: u32,
    deadline: Duration,
    messages: Vec<Vec<u8>>,
    answers: Vec<String>,
    end: String,
}

struct Suite {
    host: TenantVmHost,
    failures: AtomicUsize,
}

fn message(types: Option<&ActorTypes>, kind: u32, text: &str) -> Vec<u8> {
    if text == "empty" {
        Vec::new()
    } else if let Some(length) = text.strip_prefix("bytes:") {
        vec![0; length.parse().expect("length")]
    } else if let Some(digits) = text.strip_prefix("hex:") {
        assert!(digits.len().is_multiple_of(2), "half a byte: {text}");
        let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex");
        (0..digits.len()).step_by(2).map(byte).collect()
    } else if let Some(types) = types {
        match text.strip_prefix("init:") {
            Some(arguments) => types.arguments(kind, arguments),
            None => types.message(kind, text),
        }
        .unwrap_or_else(|why| panic!("bad message in cases: {text}: {why}"))
    } else {
        let value: i64 = text.parse().expect("integer");
        value.to_le_bytes().to_vec()
    }
}

impl Case {
    /// `want` says in which form.
    fn describe(&self, outcome: Result<Vec<u8>, CallError>, want: &str) -> String {
        let reply = match outcome {
            Ok(reply) => reply,
            Err(error) => return error.status.to_string(),
        };
        if want.starts_with("hex:") {
            let digits: String = reply.iter().map(|byte| format!("{byte:02x}")).collect();
            return format!("hex:{digits}");
        }
        match &self.types {
            Some(_) if reply.is_empty() => "empty".into(),
            Some(types) => types
                .reply(self.kind, &reply)
                .unwrap_or_else(|why| why.to_string()),
            None => match <[u8; 8]>::try_from(reply.as_slice()) {
                Ok(bytes) => i64::from_le_bytes(bytes).to_string(),
                Err(_) => format!("{} bytes", reply.len()),
            },
        }
    }

    fn only_replies(&self) -> bool {
        let status = |answer: &String| answer.starts_with(|c: char| c.is_ascii_uppercase());
        !self.answers.iter().any(status)
    }
}

impl Suite {
    fn load(&self, folder: &Path, name: &str) -> (TenantGuest, Option<ActorTypes>) {
        let guest = folder.join(format!("atto_{name}"));
        let manifest = std::fs::read_to_string(guest.join("manifest.json")).expect("manifest");
        let field = |name: &str| {
            let start = format!("\"{name}\": \"");
            let after = manifest.split_once(&start).expect("manifest field").1;
            after.split_once('"').expect("manifest value").0
        };
        let library = guest.join(field("library"));
        let library = library.to_str().expect("the path is not UTF-8");
        let sha256 = field("sha256");
        let loaded = self
            .host
            .load_guest(library, sha256, GuestTrust::Reviewed)
            .expect("the guest was refused");
        let actors = guest.join("actors.json");
        let types = actors.exists().then(|| {
            let actors = std::fs::read_to_string(actors).expect("actors.json");
            ActorTypes::read(&actors, sha256).expect("actors.json was refused")
        });
        (loaded, types)
    }

    fn read_cases(&self, folder: &Path, path: &str) -> Vec<Case> {
        let text = std::fs::read_to_string(path).expect("read cases");
        let cases: Vec<Case> = text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let c: Vec<&str> = line.split('\t').collect();
                assert_eq!(c.len(), 7, "bad case: {line}");
                let (guest, types) = self.load(folder, c[1]);
                let kind = c[2].parse().expect("kind");
                let messages = c[4].split(' ');
                let case = Case {
                    name: c[0].into(),
                    guest,
                    kind,
                    deadline: Duration::from_millis(c[3].parse().expect("deadline")),
                    messages: messages
                        .map(|text| message(types.as_ref(), kind, text))
                        .collect(),
                    types,
                    answers: c[5].split(' ').map(String::from).collect(),
                    end: c[6].into(),
                };
                let (messages, answers) = (case.messages.len(), case.answers.len());
                assert_eq!(messages, answers, "one answer for each message: {line}");
                case
            })
            .collect();
        assert!(!cases.is_empty(), "no cases");
        cases
    }

    fn check(&self, what: impl Display, got: &str, want: &str) -> bool {
        if got != want {
            eprintln!("  FAIL {what} is {got}, want {want}");
            self.failures.fetch_add(1, Ordering::Relaxed);
        }
        got == want
    }

    fn run_case(&self, c: &Case, number: usize, without_waiting: bool) -> bool {
        let tenant = format!("{}.{number}", c.name);
        let vm = self.host.open(&tenant, &c.guest, c.deadline).expect("open");
        let actor = vm.spawn(c.kind).expect("spawn");
        let outcomes: Vec<_> = if without_waiting {
            let started: Vec<_> = c.messages.iter().map(|m| actor.start(m)).collect();
            started.into_iter().map(|t| t.wait()).collect()
        } else {
            let call = |message: &Vec<u8>| {
                let mut reply = [0; 4096];
                let length = actor.call(message, &mut reply)?;
                Ok(reply[..length].to_vec())
            };
            c.messages.iter().map(call).collect()
        };
        let mut ok = true;
        for (i, (outcome, want)) in outcomes.into_iter().zip(&c.answers).enumerate() {
            let got = c.describe(outcome, want);
            ok &= self.check(format_args!("{}: answer {}", c.name, i + 1), &got, want);
        }
        let shutdown = vm.begin_shutdown().to_string();
        ok &= self.check(
            format_args!("{}: shutdown", c.name),
            &shutdown,
            &Status::Ok.to_string(),
        );
        let end = vm.wait_closed().to_string();
        ok &= self.check(format_args!("{}: the end", c.name), &end, &c.end);
        let usage = vm.usage().expect("usage");
        let count = |answer: &str| c.answers.iter().filter(|a| *a == answer).count();
        // An actor that no case asks about can have restarted too.
        let counted = usage.actor_restarts >= count("ActorRestarted") as u64
            && usage.actors_terminated == count("ActorTerminated").min(1) as u64
            && usage.live_actors == 0;
        let got = if counted {
            "right"
        } else {
            &format!("{usage:?}")
        };
        ok & self.check(format_args!("{}: the usage", c.name), got, "right")
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 3, "usage: GUESTS_FOLDER CASES_TSV");
    let suite = Suite {
        host: TenantVmHost::new(8, 1000).expect("no host"),
        failures: AtomicUsize::new(0),
    };
    let cases = suite.read_cases(Path::new(&args[1]), &args[2]);
    for c in &cases {
        let ok = suite.run_case(c, 0, false);
        println!("  {:<28} {}", c.name, if ok { "ok" } else { "FAILED" });
    }
    std::thread::scope(|scope| {
        for c in &cases {
            for number in 0..TENANTS {
                let suite = &suite;
                scope.spawn(move || {
                    suite.run_case(c, number, false);
                    if c.only_replies() {
                        suite.run_case(c, number + TENANTS, true);
                    }
                });
            }
        }
    });
    let (count, failures) = (cases.len(), suite.failures.load(Ordering::Relaxed));
    if failures != 0 {
        println!("ATTO_SUITE_FAIL: {failures}");
        std::process::exit(1);
    }
    let tenants = count * TENANTS;
    println!("ATTO_SUITE_PASS: {count} cases, then {tenants} tenants at once");
}
