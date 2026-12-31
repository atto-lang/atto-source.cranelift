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
  let int count;
  on_start(): void {
    self.count = 5;
    return;
  }
  receive(ActorMail<int> mail): void {
    self.count = self.count + mail.value;
    self.send(self.count);
    return;
  }
end
pub routine main(): void { return; }
";

const V2: &str = "
define actor Counter as
  let int count;
  on_start(): void {
    self.count = 999;
    return;
  }
  receive(ActorMail<int> mail): void {
    self.count = self.count + mail.value + 100;
    self.send(self.count);
    return;
  }
end
";

const V2_BONUS: &str = "
define actor Counter as
  let int count;
  let int bonus = 1000;
  receive(ActorMail<int> mail): void {
    self.count = self.count + mail.value;
    self.send(self.count + self.bonus);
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
    let cases: [(&str, &str, UpgradeStatus, &str); 5] = [
        ("new field without initializer", "
define actor Counter as
  let int count;
  let int seen;
  on_start(): void { self.seen = 0; return; }
  receive(ActorMail<int> mail): void { self.count = self.count + mail.value; self.send(self.count); return; }
end", UpgradeStatus::Shape, "has no compile-time constant initializer"),
        ("rename reports the removed field", "
define actor Counter as
  let int total;
  on_start(): void { self.total = 0; return; }
  receive(ActorMail<int> mail): void { self.total = self.total + mail.value; self.send(self.total); return; }
end", UpgradeStatus::Shape, "removed field count"),
        ("actor type change", "
define actor Gauge as
  let int count = 0;
  receive(ActorMail<int> mail): void { self.send(mail.value); return; }
end", UpgradeStatus::Identity, "actor type changed"),
        ("same image", V1, UpgradeStatus::Identity, "installed image"),
        ("let -> val flip carries", "
define actor Counter as
  val int count;
  on_start(): void { self.count = 0; return; }
  receive(ActorMail<int> mail): void { self.send(self.count + mail.value); return; }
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
            "define actor C as let int a = 1 + 1; receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "four fields",
            "define actor C as let int a = 0; let int b = 0; let int c = 0; let int d = 0; receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "val reassigned",
            "define actor C as val int a = 0; receive(ActorMail<int> mail): void { self.a = 1; return; } end",
        ),
        (
            "comment",
            "define actor C as let int a = 0; // x\n receive(ActorMail<int> mail): void { return; } end",
        ),
        (
            "unknown field",
            "define actor C as let int a = 0; receive(ActorMail<int> mail): void { self.b = 1; return; } end",
        ),
        (
            "block in expression",
            "define actor C as let int a = 0; receive(ActorMail<int> mail): void { self.a = { 1 }; return; } end",
        ),
        (
            "colliding field name",
            "define actor C as let int value = 0; receive(ActorMail<int> mail): void { return; } end",
        ),
    ] {
        assert!(build(source).is_err(), "{label} must be refused");
    }
    // An uninitialized field is legal for an upgrade-only candidate (it is
    // carried), but a fresh incarnation must initialize every field.
    let carried_only =
        build("define actor C as let int a; receive(ActorMail<int> mail): void { self.send(self.a); return; } end")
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
  let int extra = 7;
  let int bonus;
  let int count;
  receive(ActorMail<int> mail): void {
    self.count = self.count + mail.value;
    self.send(self.count + self.bonus + self.extra);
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
            "define actor {name} as {fields} receive(ActorMail<int> mail): void {{ return; }} end"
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
            .map(|name| format!("self.{name} = 3; "))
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
    let newer =
        "define actor Counter as let int total; receive(ActorMail<int> mail): void { return; } end";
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
