//! Executable scalar actor profile v1 and in-place hot upgrade on Cranelift.
//! Same Counter cases as Java SourceActorHotUpgradeGuestTest and .NET
//! ActorCodeRouteV1Tests; canonical strings from LLVM AttoActorCodeImageV1.hpp.

#![cfg(unix)]

use orescranelift::actor_scalar_profile_v1::{
    ActorGenerationV1, ActorImageV1, ScalarActorV1, UpgradeStatus, emit_image, emit_upgrade_image,
    fnv1a64,
};
use std::{
    ffi::{CString, c_void},
    os::unix::ffi::OsStrExt,
    process::Command,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};

const V1: &str = "
define actor Counter as
  state { let int count; }
  on_start(): void {
    self.handle_state(critical-write |s| -> { s.count = 5; });
    return;
  }
  receive(ActorMail<int> mail): void {
    self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; });
    self.send(self.handle_state(critical-read |s| -> s.count));
    return;
  }
end
pub routine main(): void { return; }
";

const V2: &str = "
define actor Counter as
  state { let int count; }
  on_start(): void {
    self.handle_state(critical-write |s| -> { s.count = 999; });
    return;
  }
  receive(ActorMail<int> mail): void {
    self.handle_state(critical-write |s| -> { s.count = s.count + mail.value + 100; });
    self.send(self.handle_state(critical-read |s| -> s.count));
    return;
  }
end
";

const V2_BONUS: &str = "
define actor Counter as
  state { let int count; let int bonus = 1000; }
  receive(ActorMail<int> mail): void {
    self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; });
    self.send(self.handle_state(critical-read |s| -> s.count + s.bonus));
    return;
  }
end
";

fn spawn_v1(build: Build) -> ScalarActorV1 {
    ScalarActorV1::spawn(build(V1).expect("v1 compiles")).expect("v1 spawns")
}

fn deliver(actor: &mut ScalarActorV1, value: i64) -> i64 {
    actor.send(value).unwrap();
    assert!(actor.dispatch_next().unwrap());
    actor.take_output().expect("one output per message")
}

fn counter_runs_natively(build: Build) {
    let mut actor = spawn_v1(build);
    assert_eq!(deliver(&mut actor, 1), 6, "on_start 5 + 1");
    assert_eq!(deliver(&mut actor, 2), 8);
}

fn code_only_upgrade_keeps_state_and_new_mail_runs_v2(build: Build) {
    let mut actor = spawn_v1(build);
    deliver(&mut actor, 1);
    deliver(&mut actor, 2);
    let receipt = actor.upgrade(build(V2).unwrap()).expect("upgrade");
    assert!(!receipt.migrated);
    assert_eq!(
        deliver(&mut actor, 3),
        111,
        "8 + 3 + 100, not v2's on_start 999"
    );
}

fn mail_queued_before_the_switch_reaches_v2_in_order(build: Build) {
    let mut actor = spawn_v1(build);
    actor.send(1).unwrap();
    actor.send(2).unwrap();
    actor.upgrade(build(V2).unwrap()).unwrap();
    while actor.dispatch_next().unwrap() {}
    assert_eq!(actor.take_output(), Some(106));
    assert_eq!(actor.take_output(), Some(208));
}

fn constant_new_field_migrates_and_carries_state(build: Build) {
    let mut actor = spawn_v1(build);
    assert_eq!(deliver(&mut actor, 2), 7);
    let candidate = build(V2_BONUS).unwrap();
    assert_eq!(
        candidate.state_canonical(),
        "atto.actor.state.v1|Counter|0:count:int:mut|1:bonus:int:mut|"
    );
    assert!(actor.upgrade(candidate).unwrap().migrated);
    assert_eq!(
        deliver(&mut actor, 3),
        1010,
        "carried 7 + 3, plus bonus 1000"
    );
}

fn refused_upgrades_leave_v1_serving(build: Build) {
    let cases: [(&str, &str, UpgradeStatus, &str); 6] = [
        ("new field without initializer", "
define actor Counter as
  state { let int count; let int seen; }
  on_start(): void { self.handle_state(critical-write |s| -> { s.seen = 0; }); return; }
  receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; }); self.send(self.handle_state(critical-read |s| -> s.count)); return; }
end", UpgradeStatus::Shape, "has no compile-time constant initializer"),
        ("new field whose literal on_start replaces", "
define actor Counter as
  state { let int count; let int seen = 3; }
  on_start(): void { self.handle_state(critical-write |s| -> { s.seen = 0; }); return; }
  receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; }); self.send(self.handle_state(critical-read |s| -> s.count)); return; }
end", UpgradeStatus::Shape, "is set by on_start"),
        ("rename reports the removed field", "
define actor Counter as
  state { let int total; }
  on_start(): void { self.handle_state(critical-write |s| -> { s.total = 0; }); return; }
  receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.total = s.total + mail.value; }); self.send(self.handle_state(critical-read |s| -> s.total)); return; }
end", UpgradeStatus::Shape, "removed field count"),
        ("actor type change", "
define actor Gauge as
  state { let int count = 0; }
  receive(ActorMail<int> mail): void { self.send(mail.value); return; }
end", UpgradeStatus::Identity, "actor type changed"),
        ("same image", V1, UpgradeStatus::Identity, "installed image"),
        ("let -> val flip carries", "
define actor Counter as
  state { val int count; }
  on_start(): void { self.handle_state(critical-write |s| -> { s.count = 0; }); return; }
  receive(ActorMail<int> mail): void { self.send(self.handle_state(critical-read |s| -> s.count + mail.value)); return; }
end", UpgradeStatus::Ok, ""),
    ];
    for (label, source, expected, needle) in cases {
        let mut actor = spawn_v1(build);
        assert_eq!(deliver(&mut actor, 1), 6, "{label}: v1 before");
        let candidate = build(source).unwrap_or_else(|e| panic!("{label}: {e}"));
        match actor.upgrade(candidate) {
            Ok(receipt) => {
                assert_eq!(
                    expected,
                    UpgradeStatus::Ok,
                    "{label}: unexpectedly committed"
                );
                assert!(receipt.migrated, "{label}: a flip changes the descriptor");
                assert_eq!(deliver(&mut actor, 1), 7, "{label}: carried 6 + 1");
            }
            Err((status, why)) => {
                assert_eq!(status, expected, "{label}: {why}");
                assert!(why.contains(needle), "{label}: {why}");
                assert_eq!(deliver(&mut actor, 1), 7, "{label}: v1 still serving");
            }
        }
    }
}

fn ids_are_fnv1a64_of_llvm_canonical_strings(build: Build) {
    assert_eq!(fnv1a64(""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64("a"), 0xaf63_dc4c_8601_ec8c);
    let v1 = build(V1).unwrap();
    assert_eq!(
        v1.state_canonical(),
        "atto.actor.state.v1|Counter|0:count:int:mut|"
    );
    assert_eq!(
        v1.protocol_canonical(),
        "atto.actor.protocol.v1|Counter|on_message(int)->void"
    );
    assert_eq!(
        v1.state_schema_id(),
        fnv1a64("atto.actor.state.v1|Counter|0:count:int:mut|")
    );
    let v2 = build(V2).unwrap();
    assert_eq!(
        (v1.state_schema_id(), v1.protocol_id(), v1.control_id()),
        (v2.state_schema_id(), v2.protocol_id(), v2.control_id()),
        "code-only change keeps all ids"
    );
    assert_ne!(v1.image_id(), v2.image_id());
}

fn the_profile_stays_closed(build: Build) {
    for (label, source) in [
        (
            "non-constant initializer",
            "define actor C as state { let int a = 1 + 1; } receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "four fields",
            "define actor C as state { let int a = 0; let int b = 0; let int c = 0; let int d = 0; } receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "val reassigned",
            "define actor C as state { val int a = 0; } receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.a = 1; }); return; } end",
        ),
        (
            "comment",
            "define actor C as state { let int a = 0; } // x\n receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "unknown field",
            "define actor C as state { let int a = 0; } receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.b = 1; }); return; } end",
        ),
        (
            "block in expression",
            "define actor C as state { let int a = 0; } receive(ActorMail<int> mail): void { self.handle_state(critical-write |s| -> { s.a = { 1 }; }); return; } end",
        ),
        (
            "colliding field name",
            "define actor C as state { let int value = 0; } receive(ActorMail<int> mail): void { return; } end",
        ),
    ] {
        assert!(build(source).is_err(), "{label} must be refused");
    }
    // An uninitialized field is legal for an upgrade-only candidate (it is
    // carried), but a fresh incarnation must initialize every field.
    let carried_only =
        build("define actor C as state { let int a; } receive(ActorMail<int> mail): void { self.send(self.handle_state(critical-read |s| -> s.a)); return; } end")
            .unwrap();
    assert!(
        ScalarActorV1::spawn(carried_only).is_err(),
        "spawn refuses an uninitialized field"
    );
}

/// Each migration moves the words to a fresh arena, so a chain of upgrades
/// (adopt, adopt back, migrate, migrate again) must keep carrying them.
fn a_chain_of_upgrades_and_a_code_only_downgrade_keep_state(build: Build) {
    let compile = |source: &str| build(source).unwrap();
    let mut actor = spawn_v1(build);
    assert_eq!(deliver(&mut actor, 1), 6);
    assert!(!actor.upgrade(compile(V2)).unwrap().migrated);
    assert_eq!(deliver(&mut actor, 1), 107);
    assert!(!actor.upgrade(compile(V1)).unwrap().migrated, "downgrade");
    assert_eq!(deliver(&mut actor, 1), 108, "v1 code on the state v2 left");
    assert!(actor.upgrade(compile(V2_BONUS)).unwrap().migrated);
    assert_eq!(deliver(&mut actor, 1), 1109);
    // Reordered fields carry by name, not by position.
    let v3 = "
define actor Counter as
  state { let int extra = 7; let int bonus; let int count; }
  receive(ActorMail<int> mail): void {
    self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; });
    self.send(self.handle_state(critical-read |s| -> s.count + s.bonus + s.extra));
    return;
  }
end";
    assert!(actor.upgrade(compile(v3)).unwrap().migrated);
    assert_eq!(deliver(&mut actor, 1), 1117, "110 + 1000 + 7");
    let (status, why) = actor.upgrade(compile(V1)).unwrap_err();
    assert_eq!(status, UpgradeStatus::Shape, "{why}");
    assert_eq!(
        deliver(&mut actor, 1),
        1118,
        "refused downgrade changes nothing"
    );
}

fn a_retired_actor_runs_nothing_and_drops_pending_mail(build: Build) {
    let mut actor = spawn_v1(build);
    assert_eq!(deliver(&mut actor, 1), 6);
    actor.send(2).unwrap();
    assert!(actor.dispatch_next().unwrap());
    actor.send(4).unwrap();
    actor.retire();
    assert_eq!(actor.pending(), 0, "pending mail is erased");
    assert!(actor.dispatch_next().is_err(), "no turn after retirement");
    assert!(actor.send(5).is_err());
    let candidate = build(V2).unwrap();
    assert_eq!(
        actor.upgrade(candidate).unwrap_err().0,
        UpgradeStatus::Retired
    );
    assert_eq!(
        actor.take_output(),
        Some(8),
        "output emitted before retirement stays readable"
    );
    assert_eq!(actor.take_output(), None);
}

type Build = fn(&str) -> Result<Rc<ActorGenerationV1>, String>;

/// A loaded shared module; its code is unmapped when the last user drops it.
struct Library(*mut c_void);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful dlopen and is closed once.
        unsafe { libc::dlclose(self.0) };
    }
}

/// Link precompiled objects with the system linker and load the result. No
/// compiler runs in this process after `emit_image` has returned.
fn link(image: &ActorImageV1) -> Rc<Library> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("atto-actor-image-{}-{id}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let module = dir.join("actor.module");
    let mut linker = Command::new("cc");
    linker.arg("-shared").arg("-o").arg(&module);
    for (i, object) in image.objects.iter().enumerate() {
        let path = dir.join(format!("h{i}.o"));
        std::fs::write(&path, object).unwrap();
        linker.arg(path);
    }
    assert!(linker.status().unwrap().success());
    let path = CString::new(module.as_os_str().as_bytes()).unwrap();
    // SAFETY: the module holds only scalar functions this test just compiled.
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    assert!(!handle.is_null(), "dlopen failed");
    std::fs::remove_dir_all(&dir).unwrap();
    Rc::new(Library(handle))
}

fn load(manifest: &str, library: &Rc<Library>) -> Result<Rc<ActorGenerationV1>, String> {
    let handle = library.0;
    let lookup = move |symbol: &str| {
        let symbol = CString::new(symbol).unwrap();
        // SAFETY: the handle is open for as long as `library` is alive.
        let address = unsafe { libc::dlsym(handle, symbol.as_ptr()) };
        (!address.is_null()).then_some(address as *const ())
    };
    // SAFETY: manifest and code are from one `emit_image` call, and the
    // generation keeps `library` alive.
    unsafe { ActorGenerationV1::from_image(manifest, &lookup, Rc::clone(library) as _) }
}

fn ahead_of_time(source: &str) -> Result<Rc<ActorGenerationV1>, String> {
    let image = emit_image(source)?;
    load(&image.manifest, &link(&image))
}

macro_rules! in_both_modes {
    ($($name:ident),* $(,)?) => {
        /// The deployment path: code compiled ahead of time.
        mod aot { $(#[test] fn $name() { super::$name(super::ahead_of_time) })* }
        /// Differential check only: a deployment never needs the JIT.
        mod jit { $(#[test] fn $name() { super::$name(super::ActorGenerationV1::compile_jit) })* }
    };
}

in_both_modes!(
    counter_runs_natively,
    code_only_upgrade_keeps_state_and_new_mail_runs_v2,
    mail_queued_before_the_switch_reaches_v2_in_order,
    constant_new_field_migrates_and_carries_state,
    refused_upgrades_leave_v1_serving,
    ids_are_fnv1a64_of_llvm_canonical_strings,
    the_profile_stays_closed,
    a_chain_of_upgrades_and_a_code_only_downgrade_keep_state,
    a_retired_actor_runs_nothing_and_drops_pending_mail,
    overflow_fails_the_turn_and_stores_nothing,
    migration_blocks_match_a_model_and_go_back,
    a_failed_migration_block_changes_nothing,
    a_block_supplies_what_on_start_would_and_skips_versions,
    migration_blocks_are_refused_with_the_shared_diagnostics,
);

fn overflow_fails_the_turn_and_stores_nothing(build: Build) {
    let mut actor = spawn_v1(build);
    actor.send(i64::MAX).unwrap();
    assert!(actor.dispatch_next().unwrap_err().contains("overflow"));
    assert_eq!(actor.take_output(), None);
    assert_eq!(
        deliver(&mut actor, 1),
        6,
        "state unchanged by the failed turn"
    );
}

#[test]
fn old_code_is_unmapped_only_after_the_last_actor_leaves_it() {
    let load_weak = |source: &str| {
        let image = emit_image(source).unwrap();
        let library = link(&image);
        (
            load(&image.manifest, &library).unwrap(),
            Rc::downgrade(&library),
        )
    };
    let (v1, v1_code) = load_weak(V1);
    let (v2, v2_code) = load_weak(V2);
    let mut first = ScalarActorV1::spawn(Rc::clone(&v1)).unwrap();
    let mut second = ScalarActorV1::spawn(v1).unwrap();
    first.upgrade(Rc::clone(&v2)).unwrap();
    assert!(
        v1_code.upgrade().is_some(),
        "the second actor still runs v1"
    );
    assert_eq!(deliver(&mut second, 1), 6);
    second.upgrade(v2).unwrap();
    assert!(
        v1_code.upgrade().is_none(),
        "v1 is unmapped after its last actor"
    );
    assert_eq!(deliver(&mut first, 1), 106);
    drop(first);
    assert_eq!(deliver(&mut second, 1), 107);
    drop(second);
    assert!(v2_code.upgrade().is_none());
}

#[test]
fn images_are_deterministic_and_bad_manifests_are_refused() {
    let image = emit_image(V2_BONUS).unwrap();
    let again = emit_image(V2_BONUS).unwrap();
    assert_eq!(image.manifest, again.manifest);
    assert_eq!(image.objects, again.objects);
    let library = link(&image);
    assert!(load(&image.manifest, &library).is_ok());
    let m = &image.manifest;
    for (label, bad) in [
        ("truncated", m.trim_end_matches("end\n").to_owned()),
        ("trailing data", format!("{m}x\n")),
        ("other format", m.replacen("image.v1", "image.v2", 1)),
        ("other target", m.replacen("target\t", "target\tx", 1)),
        ("other image id", m.replacen("image\t", "image\t0", 1)),
        ("wrong code", {
            let id = m
                .split("image\t")
                .nth(1)
                .unwrap()
                .split('\n')
                .next()
                .unwrap();
            m.replace(id, &"0".repeat(64))
        }),
        (
            "no fields",
            m.lines()
                .filter(|l| !l.starts_with("field"))
                .map(|l| format!("{l}\n"))
                .collect(),
        ),
        ("repeated field", m.replace("bonus", "count")),
        (
            "unknown field index",
            m.replace("handler\treceive\t0", "handler\treceive\t7"),
        ),
        ("val reassigned", m.replace("count\tmut", "count\tlet")),
        (
            "extra handler",
            m.replace(
                "end\n",
                &format!("handler\tsend\t-\t{}\nend\n", "0".repeat(64)),
            ),
        ),
    ] {
        assert_ne!(&bad, m, "{label}: the case changes nothing");
        assert!(load(&bad, &library).is_err(), "{label} must be refused");
    }
}

/// atto-cbc21 HU02, HU03: a version a live actor cannot become is refused when
/// it is compiled, with the verdict the live upgrade gives, on every pair.
#[test]
fn the_build_time_upgrade_verdict_equals_the_live_one() {
    let actor = |name: &str, fields: &str| {
        format!(
            "define actor {name} as state {{ {fields} }} receive(ActorMail<int> mail): void {{ return; }} end"
        )
    };
    let mut versions = Vec::new();
    for a in ["", "let int a;", "let int a = 1;", "val int a = 2;"] {
        for b in ["", "let int b;", "let int b = -7;"] {
            for order in [format!("{a} {b}"), format!("{b} {a}")] {
                if !order.trim().is_empty() {
                    versions.push(actor("Counter", &order));
                }
            }
        }
    }
    versions.push(actor("Gauge", "let int a = 1;"));
    versions.sort();
    versions.dedup();
    // The rule does not depend on how the code was compiled, so the live side
    // uses the JIT and skips linking and loading a module for each version.
    let jit = |source: &str| ActorGenerationV1::compile_jit(source).unwrap();
    // A running actor has every field set, so start the older one that way.
    let started = |source: &str| {
        let start: String = ["a", "b"]
            .iter()
            .filter(|name| source.contains(&format!("int {name}")))
            .map(|name| format!("self.handle_state(critical-write |s| -> {{ s.{name} = 3; }}); "))
            .collect();
        let on_start = format!("on_start(): void {{ {start}return; }} receive(");
        jit(&source.replace("receive(", &on_start))
    };
    let candidates: Vec<_> = versions.iter().map(|source| jit(source)).collect();
    let (mut accepted, mut refused) = (0, 0);
    for older in &versions {
        let manifest = emit_image(older).unwrap().manifest;
        let running = started(older);
        for (newer, candidate) in versions.iter().zip(&candidates) {
            let live = ScalarActorV1::spawn(Rc::clone(&running))
                .unwrap()
                .upgrade(Rc::clone(candidate));
            match (emit_upgrade_image(newer, &manifest), live) {
                (Ok(image), Ok(_)) => {
                    let plain = emit_image(newer).unwrap();
                    assert_eq!(image.manifest, plain.manifest);
                    assert_eq!(image.objects, plain.objects);
                    accepted += 1;
                }
                (Err(why), Err((status, _))) => {
                    assert!(why.starts_with("E_UPGRADE_"), "{why}");
                    assert_ne!(status, UpgradeStatus::Ok);
                    refused += 1;
                }
                (build, live) => panic!(
                    "{older}\n{newer}\nbuild: {:?}\nlive: {live:?}",
                    build.map(|image| image.manifest)
                ),
            }
        }
    }
    assert!(accepted > versions.len() && refused > versions.len());
    println!(
        "versions={} accepted={accepted} refused={refused}",
        versions.len()
    );
}

#[test]
fn a_refused_version_lists_every_reason() {
    let older = emit_image(V2_BONUS).unwrap().manifest;
    assert_eq!(
        emit_upgrade_image(V2_BONUS, &older).unwrap().manifest,
        older,
        "rebuilding the deployed version"
    );
    let elsewhere = older.replacen("target\t", "target\tother-", 1);
    let why = emit_upgrade_image(V2_BONUS, &elsewhere).err().unwrap();
    assert!(why.contains("the image was built for other-"), "{why}");
    let newer = "define actor Counter as state { let int total; } receive(ActorMail<int> mail): void { return; } end";
    assert_eq!(
        emit_upgrade_image(newer, &older).err().unwrap(),
        "E_UPGRADE_MIGRATE_MISSING: actor Counter: field 'count' was removed or renamed, which needs an explicit migrator\n\
         E_UPGRADE_MIGRATE_MISSING: actor Counter: field 'bonus' was removed or renamed, which needs an explicit migrator\n\
         E_UPGRADE_FIELD_UNSOURCED: actor Counter: new field 'total' has no literal initializer to start from"
    );
    assert_eq!(
        emit_upgrade_image(&V2_BONUS.replace("Counter", "Gauge"), &older)
            .err()
            .unwrap(),
        "E_UPGRADE_ACTOR_REMOVED: actor Counter: not defined by this version"
    );
    for bad in [
        "",
        older.trim_end_matches("end\n"),
        &older.replace("bonus", "count"),
    ] {
        let why = emit_upgrade_image(V2_BONUS, bad).err().unwrap();
        assert!(why.starts_with("E_UPGRADE_MANIFEST_INVALID: "), "{why}");
    }
}

/// Sources shared with the other backends. Comments are outside this profile.
fn shared(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/atto-actor-migration/{name}.atto",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|line| !line.starts_with("//"))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// What a shared Counter replies: its total, count and third field in one word.
fn reply(total: i64, count: i64, third: i64) -> i64 {
    total * 1000 + count * 10 + third
}

/// Every pair of messages sent to a fresh v1 actor before it is migrated.
fn histories() -> Vec<Vec<i64>> {
    let amounts = [0, 1, -1, 6, 7, -8, 1_000_003, -999_999];
    let mut all = vec![vec![]];
    for a in amounts {
        all.push(vec![a]);
        all.extend(amounts.map(|b| vec![a, b]));
    }
    all
}

fn started(v1: &Rc<ActorGenerationV1>, history: &[i64]) -> (ScalarActorV1, i64, i64) {
    let mut actor = ScalarActorV1::spawn(Rc::clone(v1)).unwrap();
    for amount in history {
        deliver(&mut actor, *amount);
    }
    (actor, history.iter().sum(), history.len() as i64)
}

/// atto-cbc21 HU02, HU08: rename, compute, drop and carry, then the way back.
fn migration_blocks_match_a_model_and_go_back(build: Build) {
    let (v1, v2) = (build(&shared("v1")).unwrap(), build(&shared("v2")).unwrap());
    for history in histories() {
        let (mut actor, total, count) = started(&v1, &history);
        actor.send(1).unwrap(); // already queued when the version changes
        let average = if count == 0 { 0 } else { total / count };
        assert!(actor.upgrade(Rc::clone(&v2)).unwrap().migrated);
        assert!(actor.dispatch_next().unwrap());
        assert_eq!(
            actor.take_output(),
            Some(reply(total + 1, count + 1, average))
        );
        assert!(actor.upgrade(Rc::clone(&v1)).unwrap().migrated);
        assert_eq!(deliver(&mut actor, 2), reply(total + 3, count + 2, 5));
    }
}

/// HU07: the block divides by zero when total is 13.
fn a_failed_migration_block_changes_nothing(build: Build) {
    let (v1, v3) = (
        build(&shared("v1")).unwrap(),
        build(&shared("v3-one-way")).unwrap(),
    );
    let mut failed = 0;
    for history in histories() {
        let (mut actor, total, count) = started(&v1, &history);
        match actor.upgrade(Rc::clone(&v3)) {
            Ok(_) => {
                assert_ne!(total, 13);
                assert_eq!(deliver(&mut actor, 1), reply(total + 1, count + 1, 1));
                let (status, why) = actor.upgrade(Rc::clone(&v1)).unwrap_err();
                assert_eq!(status, UpgradeStatus::Shape, "no way back: {why}");
                assert_eq!(deliver(&mut actor, 1), reply(total + 2, count + 2, 1));
            }
            Err((status, why)) => {
                assert_eq!((status, total), (UpgradeStatus::Declined, 13), "{why}");
                assert_eq!(deliver(&mut actor, 1), reply(total + 1, count + 1, 7));
                // The total is no longer 13, so the same upgrade now succeeds.
                actor.upgrade(Rc::clone(&v3)).unwrap();
                assert_eq!(deliver(&mut actor, 1), reply(total + 2, count + 2, 1));
                failed += 1;
            }
        }
    }
    assert_eq!(failed, 2, "6 + 7 and 7 + 6");
}

fn a_block_supplies_what_on_start_would_and_skips_versions(build: Build) {
    let [v1, v2, v5] = ["v1", "v2", "v5-on-start"].map(|name| build(&shared(name)).unwrap());
    for history in histories() {
        let (mut actor, total, count) = started(&v1, &history);
        actor.upgrade(Rc::clone(&v5)).unwrap();
        assert_eq!(deliver(&mut actor, 1), reply(total + 1, count + 1, 7));
        let (mut actor, total, count) = started(&v1, &history);
        actor.upgrade(Rc::clone(&v2)).unwrap();
        actor.upgrade(Rc::clone(&v5)).unwrap();
        let average = if count == 0 { 0 } else { total / count };
        assert_eq!(
            deliver(&mut actor, 1),
            reply(total + 1, count + 1, -average)
        );
    }
}

fn migration_blocks_are_refused_with_the_shared_diagnostics(build: Build) {
    let dir = format!(
        "{}/tests/fixtures/atto-actor-migration/refused",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut files = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let expected = text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("// expect: "))
            .unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap();
        let why = build(&shared(&format!("refused/{name}")))
            .err()
            .unwrap_or_else(|| panic!("{name} compiled"));
        assert!(why.contains(expected), "{name}: {why}");
        files += 1;
    }
    assert_eq!(files, 19);
}

#[test]
fn the_build_time_check_follows_migration_blocks() {
    let manifest = |name: &str| emit_image(&shared(name)).unwrap().manifest;
    for (older, newer) in [
        ("v1", "v2"),
        ("v1", "v3-one-way"),
        ("v1", "v5-on-start"),
        ("v2", "v5-on-start"),
    ] {
        let image = emit_upgrade_image(&shared(newer), &manifest(older))
            .unwrap_or_else(|why| panic!("{older} -> {newer}: {why}"));
        assert_eq!(image.manifest, manifest(newer));
    }
    for (older, newer) in [
        ("v2", "v3-one-way"),
        ("v3-one-way", "v2"),
        ("v5-on-start", "v2"),
    ] {
        let why = emit_upgrade_image(&shared(newer), &manifest(older))
            .err()
            .unwrap();
        assert!(why.starts_with("E_UPGRADE_MIGRATE_MISSING: "), "{why}");
        assert!(
            why.contains("no 'upgrade from' block names exactly the previous fields"),
            "{why}"
        );
    }
    let why = emit_upgrade_image(&shared("v1"), &manifest("v2"))
        .err()
        .unwrap();
    assert!(why.contains("needs an explicit migrator"), "{why}");
}

#[test]
fn damaged_migration_manifests_are_refused() {
    let image = emit_image(&shared("v2")).unwrap();
    let library = link(&image);
    assert!(load(&image.manifest, &library).is_ok());
    let m = &image.manifest;
    let without = |line: &str| m.replacen(line, "", 1);
    for (label, bad) in [
        ("missing step", without("step\tcarry\t1\n")),
        (
            "extra step",
            m.replacen("end\n", "step\tcarry\t0\nend\n", 1),
        ),
        (
            "unknown source field",
            m.replacen("step\tcarry\t1", "step\tcarry\t3", 1),
        ),
        (
            "step before a block",
            m.replacen("migration\tupgrade\tscratch,count,total\n", "", 1),
        ),
        (
            "repeated name",
            m.replacen("scratch,count,total", "scratch,count,count", 1),
        ),
        (
            "empty name",
            m.replacen("scratch,count,total", "scratch,,total", 1),
        ),
        (
            "too many names",
            m.replacen("scratch,count,total", "scratch,count,total,more", 1),
        ),
        (
            "unknown direction",
            m.replacen("migration\tupgrade", "migration\tsideways", 1),
        ),
        ("unknown step", m.replacen("step\tcarry", "step\tguess", 1)),
        (
            "handler after a block",
            m.replacen(
                "end\n",
                &format!("handler\tsend\t-\t{}\nend\n", "0".repeat(64)),
                1,
            ),
        ),
    ] {
        assert_ne!(&bad, m, "{label}: the case changes nothing");
        assert!(load(&bad, &library).is_err(), "{label} must be refused");
    }
}

/// Every actor, serial ones included, reaches its state through a guard.
#[test]
fn state_is_reached_only_through_guards() {
    let actor = |kind: &str, start: &str, receive: &str| {
        format!(
            "define {kind}actor C as state {{ let int a = 0; let int b = 0; }} on_start(): void {{ {start} return; }} \
             receive(ActorMail<int> mail): void {{ {receive} return; }} end"
        )
    };
    const WRITE: &str =
        "self.handle_state(critical-write |s| -> { s.a = s.a + mail.value; s.b = s.a * 2; });";
    const READ: &str = "self.handle_state(critical-read |s| -> s.a * 100 + s.b)";
    for kind in ["", "serial "] {
        for (receive, reply) in [
            (format!("{WRITE} self.send({READ});"), 306),
            (
                format!("{WRITE} self.send(1 - {READ} * (2 + mail.value));"),
                1 - 306 * 5,
            ),
        ] {
            let code = ActorGenerationV1::compile_jit(&actor(kind, "", &receive)).unwrap();
            assert_eq!(deliver(&mut ScalarActorV1::spawn(code).unwrap(), 3), reply);
        }
        for (start, receive, needle) in [
            ("self.a = 1;", "", "E_SEALED: actor state 'a'"),
            ("", "self.b = 1;", "E_SEALED: actor state 'b'"),
            ("", "self.send(self.a);", "E_SEALED: actor state 'a'"),
            (
                "",
                "self.send(1 + self.handle_state(critical-read |s| -> s.a) + self.b);",
                "E_SEALED: actor state 'b'",
            ),
            (
                "",
                "self.handle_state(critical-write |s| -> { s.a = self.b; });",
                "may not use self",
            ),
            (
                "",
                "self.handle_state(critical-write |s| -> { s.a = self.handle_state(critical-read |t| -> t.b); });",
                "may not use self",
            ),
            (
                "",
                "self.handle_state(critical-write |s| -> { s.a = s; });",
                "may only name a field",
            ),
            (
                "",
                "self.handle_state(critical-write |s| -> { s.c = 1; });",
                "unknown field c",
            ),
            (
                "",
                "self.handle_state(critical-write |s| -> { s.a = 1; }); self.send(s.a);",
                "",
            ),
            (
                "",
                "self.handle_state(critical-read |s| -> { s.a = 1; });",
                "expected `critical-write`",
            ),
            (
                "",
                "self.send(self.handle_state(critical-write |s| -> s.a));",
                "expected `critical-read`",
            ),
            (
                "",
                "self.handle_state(critical - write |s| -> { s.a = 1; });",
                "expected `critical-write`",
            ),
            (
                "",
                "self.handle_state(critical |s| -> { s.a = 1; });",
                "expected `critical-write`",
            ),
            (
                "",
                "self.send(self.handle_state(critical-read |s| -> ));",
                "malformed expression",
            ),
        ] {
            let source = actor(kind, start, receive);
            match ActorGenerationV1::compile_jit(&source) {
                Err(why) => assert!(why.contains(needle), "{source}: {why}"),
                Ok(_) => panic!("compiled: {source}"),
            }
        }
    }
}

#[test]
fn a_hook_that_declares_state_effects_declares_every_guard_it_uses() {
    let actor = |start: &str, receive: &str| {
        format!(
            "define serial actor C as state {{ let int a = 0; }} \
             on_start(): void {start} {{ self.handle_state(critical-write |s| -> {{ s.a = 4; }}); return; }} \
             receive(ActorMail<int> mail): void {receive} {{ \
             self.handle_state(critical-write |s| -> {{ s.a = s.a + mail.value; }}); \
             self.send(self.handle_state(critical-read |s| -> s.a)); return; }} end"
        )
    };
    for (start, receive) in [
        ("", ""),
        ("using state.write", ""),
        (
            "using state.read, state.write",
            "using state.write, state.read",
        ),
    ] {
        let code = ActorGenerationV1::compile_jit(&actor(start, receive)).unwrap();
        assert_eq!(deliver(&mut ScalarActorV1::spawn(code).unwrap(), 3), 7);
    }
    for (start, receive, needle) in [
        (
            "using state.read",
            "",
            "E_STATE_EFFECT: on_start uses critical-write and must declare 'using state.write'",
        ),
        (
            "",
            "using state.write",
            "E_STATE_EFFECT: receive uses critical-read and must declare 'using state.read'",
        ),
        (
            "using state.write, state.write",
            "",
            "duplicate function effect 'state.write'",
        ),
        ("using state.own", "", "unknown function effect 'state.own'"),
        ("using", "", "expected `state`"),
    ] {
        let error = ActorGenerationV1::compile_jit(&actor(start, receive))
            .err()
            .unwrap();
        assert!(error.contains(needle), "{start} / {receive}: {error}");
    }
}

#[test]
fn runtime_startup_snapshot_is_typed_and_private() {
    let src = "define actor Work as init { int seed; int delta; } state { let int count; }
    on_start(): void {
        const data=self.take_init();
        self.handle_state(critical-write |s| -> { s.count=data.seed-data.delta; });
        return;
    }
    receive(ActorMail<int> mail): void {
        self.send(self.handle_state(critical-read |s| -> s.count)+mail.value);
        return;
    } end";
    let code = ActorGenerationV1::compile_jit(src).unwrap();
    let mut args = [("delta", 2), ("seed", 44)];
    let mut a = ScalarActorV1::spawn_with_init(code.clone(), &args).unwrap();
    args[1].1 = 51;
    let mut b = ScalarActorV1::spawn_with_init(code.clone(), &args).unwrap();
    for (child, n) in [(&mut a, 42), (&mut b, 49)] {
        child.send(0).unwrap();
        assert!(child.dispatch_next().unwrap());
        assert_eq!(child.take_output(), Some(n));
    }
    assert!(ScalarActorV1::spawn(code.clone()).is_err());
    let image = emit_image(src).unwrap();
    let library = link(&image);
    let linked = load(&image.manifest, &library).unwrap();
    assert!(ScalarActorV1::spawn(linked.clone()).is_err());
    let mut worker = ScalarActorV1::spawn_with_init(linked, &args).unwrap();
    worker.send(1).unwrap();
    assert!(worker.dispatch_next().unwrap());
    assert_eq!(worker.take_output(), Some(50));
    for bad in ["1,1", "2", "0,1,2,3,4", "bad", ""] {
        assert!(
            load(
                &image
                    .manifest
                    .replace("project\t0,1", &format!("project\t{bad}")),
                &library
            )
            .is_err()
        );
    }
    assert!(
        load(
            &image.manifest.replace("input\tdelta", "input\tseed"),
            &library
        )
        .is_err()
    );
    assert!(emit_upgrade_image(&src.replace("delta", "other"), &image.manifest).is_err());
    let renamed = ActorGenerationV1::compile_jit(&src.replace("delta", "other")).unwrap();
    assert_eq!(a.upgrade(renamed).unwrap_err().0, UpgradeStatus::Identity);
    for key in ["extra", "seed"] {
        args[0].0 = key;
        assert!(ScalarActorV1::spawn_with_init(code.clone(), &args).is_err());
    }
    for (from, to) in [
        ("const data", "let data"),
        ("data.delta", "data.bad"),
        ("int delta", "int seed"),
        ("mail.value", "data.delta"),
        ("const data=", "const other=self.take_init();const data="),
        ("s.count=data", "self.count=data"),
        ("critical-write |s|", "critical-write |data|"),
    ] {
        assert!(ActorGenerationV1::compile_jit(&src.replace(from, to)).is_err());
    }
}

#[test]
fn recovery_preserves_successful_turns_and_releases_the_snapshot() {
    use orescranelift::actor_scalar_profile_v1::SupervisedScalarV1;
    let src = "define actor Work as init { int seed; int delta; } state { let int count; }
    on_start(): void {
        const data=self.take_init();
        self.handle_state(critical-write |s| -> { s.count=data.seed-data.delta; });
        return;
    }
    receive(ActorMail<int> mail): void {
        self.handle_state(critical-write |s| -> { s.count=s.count+mail.value; });
        self.send(self.handle_state(critical-read |s| -> s.count));
        return;
    } end";
    let code = ActorGenerationV1::compile_jit(src).unwrap();
    // Only the committed positive count overflows on MAX. Restarting
    // from the original negative seed would incorrectly accept that turn.
    let mut args = [("delta", 2), ("seed", -2)];
    let mut worker = SupervisedScalarV1::start(code.clone(), &args, 16).unwrap();
    args[1].1 = i64::MIN;
    assert!(SupervisedScalarV1::start(code, &args, 16).is_err());
    assert_eq!(worker.deliver(48).unwrap(), Some(44));
    for restart in 1..=16 {
        assert_eq!(worker.retained_bytes(), 16);
        assert_eq!(
            worker.deliver(i64::MAX).unwrap_err(),
            "i64 arithmetic overflow"
        );
        assert_eq!(worker.deliver(2).unwrap(), Some(44 + 2 * restart));
    }
    assert_eq!(worker.retained_bytes(), 0);
    assert!(worker.deliver(i64::MAX).is_err());
    assert_eq!(worker.deliver(2).unwrap_err(), "actor retired");
}

#[test]
fn output_overflow_rolls_back_both_staged_fields() {
    use orescranelift::actor_scalar_profile_v1::SupervisedScalarV1;
    let src = "define actor Work as init { int seed; } state { let int count; let int turns = 0; }
    on_start(): void {
        const data=self.take_init();
        self.handle_state(critical-write |s| -> { s.count=data.seed; });
        return;
    }
    receive(ActorMail<int> mail): void {
        self.handle_state(critical-write |s| -> {
            s.count=s.count+mail.value;
            s.turns=s.turns+1;
        });
        self.send(self.handle_state(critical-read |s| -> s.count+s.turns));
        return;
    } end";
    let code = ActorGenerationV1::compile_jit(src).unwrap();
    let mut worker = SupervisedScalarV1::start(code, &[("seed", -4)], 1).unwrap();
    assert_eq!(worker.deliver(44).unwrap(), Some(41));
    // The staged count is MAX-1 and the turn counter is 2. Only send fails.
    assert_eq!(
        worker.deliver(i64::MAX - 41).unwrap_err(),
        "i64 arithmetic overflow"
    );
    assert_eq!(worker.retained_bytes(), 0);
    assert_eq!(worker.deliver(0).unwrap(), Some(42));
    assert_eq!(worker.deliver(-3).unwrap(), Some(40));
}
