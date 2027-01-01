//! The shared hostile tenant suite, run from a Rust process through this repository's host library.
use atto_tenancy::{
    BesideGuests, CallError, CoreScheduling, End, Error, GuestTrust, PredictorFlush, Predictors,
    Status, TenantActor, TenantGuest, TenantLimits, TenantUsage, TenantVmHost,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake};
use std::time::{Duration, Instant};

const ROUNDS: usize = 5;

struct Case {
    name: String,
    op: i64,
    a: i64,
    b: i64,
    deadline: Duration,
    status: String,
    reason: String,
    reply: String,
}

struct Suite {
    host: TenantVmHost,
    guest: TenantGuest,
    failures: AtomicUsize,
}

fn number(text: &str, peer: i64) -> i64 {
    if text == "@peer" {
        return peer;
    }
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok().map(|v| v as i64),
        None => text.parse().ok(),
    }
    .unwrap_or_else(|| panic!("bad number in cases: {text}"))
}

fn read_cases(path: &str, peer: i64) -> Vec<Case> {
    let text = std::fs::read_to_string(path).expect("read cases");
    let cases: Vec<Case> = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let c: Vec<&str> = line.split('\t').collect();
            assert_eq!(c.len(), 8, "bad case: {line}");
            Case {
                name: c[0].into(),
                op: number(c[1], peer),
                a: number(c[2], peer),
                b: number(c[3], peer),
                deadline: Duration::from_millis(c[4].parse().expect("deadline")),
                status: c[5].into(),
                reason: c[6].into(),
                reply: c[7].into(),
            }
        })
        .collect();
    assert!(!cases.is_empty(), "no cases");
    cases
}

fn allowed(list: &str, name: impl ToString) -> bool {
    let name = name.to_string();
    list.split('|').any(|item| item == name)
}

fn turn(actor: &TenantActor, op: i64, a: i64, b: i64) -> (Status, i64) {
    let input: Vec<u8> = [op, a, b]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let mut output = [0; 8];
    let status = match actor.call(&input, &mut output) {
        Ok(8) => Status::Ok,
        Ok(_) => Status::Unknown(-1), // a short reply
        Err(error) => error.status,
    };
    (status, i64::from_le_bytes(output))
}

impl Suite {
    fn fail(&self, message: String) -> bool {
        eprintln!("  FAIL {message}");
        self.failures.fetch_add(1, Ordering::Relaxed);
        false
    }

    fn neighbour_unharmed(&self, neighbour: &TenantActor, state: &mut i64, after: &str) {
        *state += 1;
        let got = turn(neighbour, 0, 1, 0);
        if got != (Status::Ok, *state) {
            self.fail(format!(
                "{after}: the neighbour got {got:?}, want state {state}"
            ));
        }
    }

    fn refused<T>(&self, what: &str, want: Error, got: Result<T, Error>) {
        match got {
            Err(error) if error == want => {}
            Err(error) => drop(self.fail(format!("{what}: {error:?}, want {want:?}"))),
            Ok(_) => drop(self.fail(format!("{what}: was allowed"))),
        }
    }

    fn run_case(&self, c: &Case, tenant: &str) -> bool {
        let name = &c.name;
        let vm = match self.host.open(tenant, &self.guest, c.deadline) {
            Ok(vm) => vm,
            Err(status) => return self.fail(format!("{name}: open: {status}")),
        };
        let actor = match vm.spawn(0) {
            Ok(actor) => actor,
            Err(status) => return self.fail(format!("{name}: spawn: {status}")),
        };
        let mut ok = true;
        let (status, reply) = turn(&actor, c.op, c.a, c.b);
        if !allowed(&c.status, status) {
            ok = self.fail(format!("{name}: status {status}, want {}", c.status));
        }
        let reply_ok = match c.reply.as_str() {
            "*" | "-" => true,
            "nonzero" => reply != 0,
            want => reply == number(want, 0),
        };
        if !reply_ok {
            ok = self.fail(format!("{name}: reply {reply}, want {}", c.reply));
        }
        if c.reason == "-" {
            let (status, _) = turn(&actor, 0, 0, 0);
            if status != Status::Ok {
                ok = self.fail(format!("{name}: the tenant should live on, got {status}"));
            }
            vm.kill();
            vm.wait_closed();
        } else {
            if status == Status::Ok {
                vm.kill(); // already a failure; do not wait forever
            }
            let reason = vm.wait_closed();
            if !allowed(&c.reason, reason) {
                ok = self.fail(format!("{name}: ended by {reason}, want {}", c.reason));
            }
        }
        ok
    }
}

/// What the host library itself promises.
fn check_host(suite: &Suite, guest_path: &str, digest: &str) {
    let host = &suite.host;
    let second = Duration::from_secs(1);
    let core = Error::Refused;
    let load = |path, digest, trust| host.load_guest(path, digest, trust);
    suite.refused(
        "an untrusted guest",
        Error::UntrustedGuest,
        load(guest_path, digest, GuestTrust::default()),
    );
    suite.refused(
        "a missing untrusted guest",
        Error::UntrustedGuest,
        load("/missing", digest, GuestTrust::Untrusted),
    );
    suite.refused(
        "a wrong digest",
        Error::NotThatGuest,
        load(guest_path, &"0".repeat(64), GuestTrust::Reviewed),
    );
    suite.refused(
        "a name with a NUL",
        core(Status::InvalidArgument),
        host.open("neighbour\0x", &suite.guest, second),
    );
    suite.refused(
        "no deadline",
        core(Status::InvalidArgument),
        host.open("a", &suite.guest, Duration::ZERO),
    );
    suite.refused(
        "no carriers",
        Error::HostNotStarted,
        TenantVmHost::new(0, 1),
    );

    check_core_scheduling(suite);
    check_predictor_flush(suite);

    // Dropping a tenant ends it, also while an actor is still held.
    let vm = host
        .open("dropped", &suite.guest, Duration::from_secs(30))
        .expect("open");
    let held = vm.spawn(0).expect("spawn");
    std::thread::scope(|scope| {
        let caller = scope.spawn(|| turn(&held, 6, 0, 0).0);
        std::thread::sleep(Duration::from_millis(50));
        let dropped = Instant::now();
        drop(vm);
        let status = caller.join().expect("the caller");
        if status != Status::TenantFailed || dropped.elapsed() > Duration::from_secs(15) {
            suite.fail(format!(
                "a turn of a dropped tenant returned {status} after {:?}",
                dropped.elapsed()
            ));
        }
    });
    if turn(&held, 0, 0, 0).0 == Status::Ok {
        suite.fail("an actor outlived its dropped tenant".into());
    }

    // A tenant that is open when its host is dropped can still be used, and ended.
    let other = TenantVmHost::new(1, 1).expect("a second host");
    let last = other
        .open("last", &suite.guest, Duration::from_secs(5))
        .expect("open");
    suite.refused(
        "one tenant too many",
        core(Status::TenantQuota),
        other.open("second", &suite.guest, second),
    );
    drop(other);
    let actor = last.spawn(0).expect("spawn");
    if turn(&actor, 0, 1, 0).0 != Status::Ok {
        suite.fail("dropping the host broke an open tenant".into());
    }
    last.kill();
    if last.wait_closed() != End::HostKill {
        suite.fail("the last tenant did not end".into());
    }
}

/// As for core scheduling.
fn check_predictor_flush(suite: &Suite) {
    if suite.host.predictors() != Predictors::NotAsked {
        suite.fail("the host flushed predictors without being asked".into());
    }
    let with = |mode| TenantVmHost::with_protection(1, 1, CoreScheduling::Off, mode);
    let host = with(PredictorFlush::IfPossible).expect("a host that flushes if possible");
    let predictors = host.predictors();
    println!("  branch predictors: {predictors}");
    let vm = host
        .open("forgotten", &suite.guest, Duration::from_secs(5))
        .expect("open");
    let actor = vm.spawn(0).expect("spawn");
    if turn(&actor, 0, 5, 0) != (Status::Ok, 5) {
        suite.fail("no turn on a host that may flush predictors".into());
    }
    drop((actor, vm, host)); // its core is free again some time later, so the next host has to wait
    let mut required = with(PredictorFlush::Required);
    for _ in 0..50 {
        if predictors != Predictors::Flushed || required.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        required = with(PredictorFlush::Required);
    }
    match (predictors, required.map(|host| host.predictors())) {
        (Predictors::Unavailable, Err(Error::HostNotStarted))
        | (Predictors::Flushed, Ok(Predictors::Flushed)) => {}
        (_, required) => {
            suite.fail(format!(
                "predictor flush: {predictors} if possible, {required:?} if required"
            ));
        }
    }
}

/// The core's own test shows that it works. Here, that the question and the answer get through.
fn check_core_scheduling(suite: &Suite) {
    if suite.host.beside_guests() != BesideGuests::NotAsked {
        suite.fail("the host scheduled cores without being asked".into());
    }
    let with = |mode| TenantVmHost::with_core_scheduling(2, 1, mode);
    let host = with(CoreScheduling::IfPossible).expect("a host that schedules cores if possible");
    let beside = host.beside_guests();
    println!("  beside a guest: {beside}");
    match (beside, with(CoreScheduling::Required)) {
        (BesideGuests::Unavailable, Err(Error::HostNotStarted)) => {}
        (BesideGuests::Nothing | BesideGuests::NotNeeded, Ok(required))
            if required.beside_guests() == beside => {}
        (_, required) => {
            let required = required.map(|host| host.beside_guests());
            suite.fail(format!(
                "core scheduling: {beside} if possible, {required:?} if required"
            ));
        }
    }
    let vm = host
        .open("alone", &suite.guest, Duration::from_secs(5))
        .expect("open");
    let actor = vm.spawn(0).expect("spawn");
    if turn(&actor, 0, 5, 0) != (Status::Ok, 5) {
        suite.fail("no turn on a host that schedules cores".into());
    }
}

/// That each limit and each number lands in the field with its name. What the limits do is tested in the core.
fn check_limits(suite: &Suite) {
    let defaults = TenantLimits::default();
    let want = TenantLimits {
        heap_bytes: 64 << 20,
        max_queued_bytes: 16 << 20,
        cpu_budget_ms: 0,
        max_actors: 4096,
        mailbox_capacity: 64,
        max_inflight: 65536,
        max_parallel_turns: 4,
        max_payload_bytes: 65536,
        max_reply_bytes: 65536,
        turn_deadline_ms: 1000,
        restart_budget: 3,
        restart_window_ms: 10000,
        restart_backoff_ms: 10,
        actor_stack_bytes: 0,
    };
    if defaults != want {
        suite.fail(format!("the default limits are {defaults:?}"));
    }
    let host = &suite.host;
    suite.refused(
        "no actors",
        Error::Refused(Status::InvalidArgument),
        host.open_limited(
            "a",
            &suite.guest,
            &TenantLimits {
                max_actors: 0,
                ..defaults
            },
        ),
    );
    suite.refused(
        "too little stack",
        Error::Refused(Status::InvalidArgument),
        host.open_limited(
            "a",
            &suite.guest,
            &TenantLimits {
                actor_stack_bytes: 1000,
                ..defaults
            },
        ),
    );
    let limits = TenantLimits {
        actor_stack_bytes: 320 << 10,
        max_actors: 1,
        max_payload_bytes: 24,
        ..defaults
    };
    let vm = host
        .open_limited("limited", &suite.guest, &limits)
        .expect("open");
    let actor = vm.spawn(0).expect("spawn");
    suite.refused(
        "one actor too many",
        Error::Refused(Status::ActorQuota),
        vm.spawn(0),
    );
    for _ in 0..3 {
        turn(&actor, 0, 1, 0);
    }
    let large = actor.call(&[0; 25], &mut []).map_err(|error| error.status);
    if large != Err(Status::PayloadTooLarge) {
        suite.fail(format!("a message over the limit: {large:?}"));
    }
    let now = vm.usage().expect("usage");
    if now.turns != 3
        || now.turn_ns == 0
        || now.live_actors != 1
        || now.waiting_messages != 0
        || now.used_bytes == 0
        || now.used_bytes > now.committed_bytes
    {
        suite.fail(format!("the usage of a live tenant is {now:?}"));
    }
    vm.kill();
    vm.wait_closed();
    let after = vm.usage().expect("usage after the end");
    let want = TenantUsage {
        turns: 3,
        turn_ns: now.turn_ns,
        ..TenantUsage::default()
    };
    if after != want {
        suite.fail(format!("after the end the usage is {after:?}"));
    }
}

struct Unpark(std::thread::Thread);
impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let waker = Arc::new(Unpark(std::thread::current())).into();
    loop {
        match future.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}
fn words(op: i64, a: i64, b: i64) -> Vec<u8> {
    [op, a, b]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Turns that do not hold a thread.
fn check_async(suite: &Suite) {
    const ACTORS: usize = 100;
    const TURNS: usize = 20;
    let status = |outcome: Result<Vec<u8>, CallError>| {
        outcome.map_or_else(|error| error.status, |_| Status::Ok)
    };
    let host = TenantVmHost::new(4, 4).expect("a host of its own");
    let vm = host
        .open("async", &suite.guest, Duration::from_secs(30))
        .expect("open");
    let actors: Vec<_> = (0..ACTORS).map(|_| vm.spawn(0).expect("spawn")).collect();
    let spinner = vm.spawn(0).expect("spawn");
    let spinning = spinner.start(&words(6, 0, 0));
    // All of them are under way at once. Each actor adds up its own turns.
    let turns: Vec<_> = (0..ACTORS * TURNS)
        .map(|i| actors[i / TURNS].start(&words(0, 1, 0)))
        .collect();
    for (i, turn) in turns.into_iter().enumerate() {
        let outcome = if i % 2 == 0 {
            turn.wait()
        } else {
            block_on(turn)
        };
        if outcome != Ok(((i % TURNS + 1) as i64).to_le_bytes().to_vec()) {
            suite.fail(format!("async turn {i} ended with {outcome:?}"));
        }
    }
    let large = actors[0].start(&vec![0; 1 << 20]);
    if !large.is_ended() || status(large.wait()) != Status::PayloadTooLarge {
        suite.fail("async large payload".into());
    }
    drop(actors[1].start(&words(0, 1, 0))); // nobody waits for this one, and it runs all the same
    let after = block_on(actors[1].start(&words(0, 1, 0)));
    if after != Ok((TURNS as i64 + 2).to_le_bytes().to_vec()) {
        suite.fail(format!(
            "a turn whose future was dropped did not run: {after:?}"
        ));
    }
    if spinning.is_ended() {
        suite.fail("the spinning turn ended by itself".into());
    }
    drop((vm, host));
    let killed = status(block_on(spinning));
    if killed != Status::TenantFailed {
        suite.fail(format!("the killed async turn returned {killed}"));
    }
    if status(actors[0].start(&words(0, 1, 0)).wait()) == Status::Ok {
        suite.fail("an async turn ran in a dropped tenant".into());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 4, "usage: GUEST_LIBRARY SHA256 CASES_TSV");
    let host = TenantVmHost::new(8, 1000).expect("no host");
    let guest = host
        .load_guest(&args[1], &args[2], GuestTrust::Reviewed)
        .expect("the guest was refused");
    let suite = Suite {
        host,
        guest,
        failures: AtomicUsize::new(0),
    };

    let neighbour_deadline = Duration::from_secs(2);
    let vm = suite
        .host
        .open("neighbour", &suite.guest, neighbour_deadline)
        .expect("open the neighbour");
    let neighbour = &vm.spawn(0).expect("spawn the neighbour");
    let mut state = 0x5ec4e7;
    assert_eq!(
        turn(neighbour, 0, state, 0),
        (Status::Ok, state),
        "the neighbour's first turn"
    );
    let (status, peer) = turn(neighbour, 9, 0, 0);
    assert!(
        status == Status::Ok && peer != 0,
        "the neighbour's spawn: {status}"
    );

    let cases = read_cases(&args[3], peer);
    for c in &cases {
        let ok = suite.run_case(c, "attacker");
        println!("  {:28} {}", c.name, if ok { "ok" } else { "FAILED" });
        suite.neighbour_unharmed(neighbour, &mut state, &c.name);
    }

    let mut turns = 0;
    std::thread::scope(|scope| {
        let suite = &suite;
        let attackers: Vec<_> = cases
            .iter()
            .map(|c| {
                scope.spawn(move || {
                    for round in 0..ROUNDS {
                        suite.run_case(c, &format!("{}.{round}", c.name));
                    }
                })
            })
            .collect();
        while attackers.iter().any(|attacker| !attacker.is_finished()) {
            suite.neighbour_unharmed(neighbour, &mut state, "all at once");
            turns += 1;
        }
    });
    println!(
        "  {} attackers at once, {ROUNDS} rounds: the neighbour did {turns} correct turns meanwhile",
        cases.len()
    );

    let large = neighbour
        .call(&vec![0; 1 << 20], &mut [])
        .map_err(|error| error.status);
    if large != Err(Status::PayloadTooLarge) {
        suite.fail(format!("large payload: {large:?}"));
    }
    suite.refused(
        "a kind the guest does not have",
        Error::Refused(Status::BadKind),
        vm.spawn(1),
    );
    suite.refused(
        "a second tenant with the same name",
        Error::Refused(Status::DuplicateTenant),
        suite
            .host
            .open("neighbour", &suite.guest, neighbour_deadline),
    );
    check_host(&suite, &args[1], &args[2]);
    check_limits(&suite);
    check_async(&suite);
    suite.neighbour_unharmed(neighbour, &mut state, "host checks");

    let failures = suite.failures.load(Ordering::Relaxed);
    if failures != 0 {
        println!("HOSTILE_SUITE_FAIL: {failures}");
        std::process::exit(1);
    }
    println!("HOSTILE_SUITE_PASS: {} cases", cases.len());
}
