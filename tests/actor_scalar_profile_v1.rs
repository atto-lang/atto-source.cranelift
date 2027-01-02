//! Executable scalar actor profile v1 and in-place hot upgrade on Cranelift.
//! Same Counter cases as Java SourceActorHotUpgradeGuestTest and .NET
//! ActorCodeRouteV1Tests; canonical strings from LLVM AttoActorCodeImageV1.hpp.

use orescranelift::actor_scalar_profile_v1::{
    ActorGenerationV1, ScalarActorV1, UpgradeStatus, fnv1a64,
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

fn spawn_v1() -> ScalarActorV1 {
    ScalarActorV1::spawn(ActorGenerationV1::compile(V1).expect("v1 compiles")).expect("v1 spawns")
}

fn deliver(actor: &mut ScalarActorV1, value: i64) -> i64 {
    actor.send(value).unwrap();
    assert!(actor.dispatch_next().unwrap());
    actor.take_output().expect("one output per message")
}

#[test]
fn counter_runs_natively_on_the_cranelift_jit() {
    let mut actor = spawn_v1();
    assert_eq!(deliver(&mut actor, 1), 6, "on_start 5 + 1");
    assert_eq!(deliver(&mut actor, 2), 8);
}

#[test]
fn code_only_upgrade_keeps_state_and_new_mail_runs_v2() {
    let mut actor = spawn_v1();
    deliver(&mut actor, 1);
    deliver(&mut actor, 2);
    let receipt = actor
        .upgrade(ActorGenerationV1::compile(V2).unwrap())
        .expect("upgrade");
    assert!(!receipt.migrated);
    assert_eq!(
        deliver(&mut actor, 3),
        111,
        "8 + 3 + 100, not v2's on_start 999"
    );
}

#[test]
fn mail_queued_before_the_switch_reaches_v2_in_order() {
    let mut actor = spawn_v1();
    actor.send(1).unwrap();
    actor.send(2).unwrap();
    actor
        .upgrade(ActorGenerationV1::compile(V2).unwrap())
        .unwrap();
    while actor.dispatch_next().unwrap() {}
    assert_eq!(actor.take_output(), Some(106));
    assert_eq!(actor.take_output(), Some(208));
}

#[test]
fn constant_new_field_migrates_and_carries_state() {
    let mut actor = spawn_v1();
    assert_eq!(deliver(&mut actor, 2), 7);
    let candidate = ActorGenerationV1::compile(V2_BONUS).unwrap();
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

#[test]
fn refused_upgrades_leave_v1_serving() {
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
        ("let -> val flip still carries? no: refused only if it changes protocol", "
define actor Counter as
  val int count;
  on_start(): void { self.count = 0; return; }
  receive(ActorMail<int> mail): void { self.send(self.count + mail.value); return; }
end", UpgradeStatus::Ok, ""),
    ];
    for (label, source, expected, needle) in cases {
        let mut actor = spawn_v1();
        assert_eq!(deliver(&mut actor, 1), 6, "{label}: v1 before");
        let candidate =
            ActorGenerationV1::compile(source).unwrap_or_else(|e| panic!("{label}: {e}"));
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

#[test]
fn ids_are_fnv1a64_of_llvm_canonical_strings() {
    assert_eq!(fnv1a64(""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64("a"), 0xaf63_dc4c_8601_ec8c);
    let v1 = ActorGenerationV1::compile(V1).unwrap();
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
    let v2 = ActorGenerationV1::compile(V2).unwrap();
    assert_eq!(
        (v1.state_schema_id(), v1.protocol_id(), v1.control_id()),
        (v2.state_schema_id(), v2.protocol_id(), v2.control_id()),
        "code-only change keeps all ids"
    );
    assert_ne!(v1.image_id(), v2.image_id());
}

#[test]
fn the_profile_stays_closed() {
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
        assert!(
            ActorGenerationV1::compile(source).is_err(),
            "{label} must be refused"
        );
    }
    // An uninitialized field is legal for an upgrade-only candidate (it is
    // carried), but a fresh incarnation must initialize every field.
    let carried_only = ActorGenerationV1::compile(
        "define actor C as let int a; receive(ActorMail<int> mail): void { return; } end",
    )
    .unwrap();
    assert!(
        ScalarActorV1::spawn(carried_only).is_err(),
        "spawn refuses an uninitialized field"
    );
}

#[test]
fn runtime_startup_snapshot_is_typed_and_private() {
    let src = "define actor Work as init { int seed; int delta; } let int count;
    on_start(): void {const data=self.take_init();self.count=data.seed-data.delta;return;}
    receive(ActorMail<int> mail): void {self.send(self.count+mail.value);return;} end";
    let code = ActorGenerationV1::compile(src).unwrap();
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
    for key in ["extra", "seed"] {
        args[0].0 = key;
        assert!(ScalarActorV1::spawn_with_init(code.clone(), &args).is_err());
    }
    for (from, to) in [
        ("const data", "let data"),
        ("data.delta", "data.bad"),
        ("int delta", "int seed"),
        ("mail.value", "data.delta"),
        ("self.count=", "const other=self.take_init();self.count="),
    ] {
        assert!(ActorGenerationV1::compile(&src.replace(from, to)).is_err());
    }
}

#[test]
fn recovery_preserves_successful_turns_and_releases_the_snapshot() {
    use orescranelift::actor_scalar_profile_v1::SupervisedScalarV1;
    let src = "define actor Work as init { int seed; int delta; } let int count;
    on_start(): void {const data=self.take_init();self.count=data.seed-data.delta;return;}
    receive(ActorMail<int> mail): void {self.count=self.count+mail.value;self.send(self.count);return;} end";
    let code = ActorGenerationV1::compile(src).unwrap();
    // Only the committed positive count overflows on MAX. Restarting
    // from the original negative seed would incorrectly accept that turn.
    let mut args = [("delta", 2), ("seed", -2)];
    let mut worker = SupervisedScalarV1::start(code.clone(), &args, 16).unwrap();
    args[1].1 = i64::MIN;
    assert!(SupervisedScalarV1::start(code, &args, 16).is_err());
    assert_eq!(worker.deliver(48).unwrap(), Some(44));
    for restart in 1..=16 {
        assert_eq!(worker.retained_bytes(), 16);
        assert_eq!(worker.deliver(i64::MAX).unwrap_err(), "i64 arithmetic overflow");
        assert_eq!(worker.deliver(2).unwrap(), Some(44 + 2 * restart));
    }
    assert_eq!(worker.retained_bytes(), 0);
    assert!(worker.deliver(i64::MAX).is_err());
    assert_eq!(worker.deliver(2).unwrap_err(), "actor retired");
}

#[test]
fn output_overflow_rolls_back_both_staged_fields() {
    use orescranelift::actor_scalar_profile_v1::SupervisedScalarV1;
    let src = "define actor Work as init { int seed; } let int count; let int turns = 0;
    on_start(): void {const data=self.take_init();self.count=data.seed;return;}
    receive(ActorMail<int> mail): void {
        self.count=self.count+mail.value;
        self.turns=self.turns+1;
        self.send(self.count+self.turns);
        return;
    } end";
    let code = ActorGenerationV1::compile(src).unwrap();
    let mut worker = SupervisedScalarV1::start(code, &[("seed", -4)], 1).unwrap();
    assert_eq!(worker.deliver(44).unwrap(), Some(41));
    // The staged count is MAX-1 and the turn counter is 2. Only send fails.
    assert_eq!(worker.deliver(i64::MAX - 41).unwrap_err(), "i64 arithmetic overflow");
    assert_eq!(worker.retained_bytes(), 0);
    assert_eq!(worker.deliver(0).unwrap(), Some(42));
    assert_eq!(worker.deliver(-3).unwrap(), Some(40));
}
