//! `define durable actor` and `self.send` (atto-spec chapter 22): the host
//! stores the state and the outputs, so a program cannot start such an actor.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile;

const STATE: &str = "state { let int count = 0; }";
const RECEIVE: &str = "receive(ActorMail<int> mail): void using state.write {
    self.handle_state(critical-write |s| -> { set s.count <- s.count + mail.value; });
    self.send(mail.value);
  }";

fn program(actor: &str, body: &str, main: &str) -> String {
    format!("define {actor} as {body} end\npub fnc main(): int {{ {main} return 0; }}")
}
fn rejects(source: &str, message: &str) {
    let error = compile(source).expect_err(source);
    assert!(error.contains(message), "{message}\n{source}\n{error}");
}
fn outputs(source: &str) -> bool {
    let object = compile(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
    let name = b"atto_source_mail_output_v1";
    object.windows(name.len()).any(|bytes| bytes == name)
}

#[test]
fn durable_goes_with_each_way_to_take_turns() {
    for actor in [
        "durable actor Counter",
        "durable serial actor Counter",
        "serial durable actor Counter",
        "shared durable actor Counter",
        "durable isolated actor Counter",
    ] {
        assert!(outputs(&program(actor, &format!("{STATE} {RECEIVE}"), "")));
    }
    // A name of another thing stays free.
    assert!(!outputs(
        "pub fnc main(): int { const int durable = 1; const int persistent = durable; return persistent - 1; }"
    ));
}

#[test]
fn a_durable_actor_may_have_an_empty_state() {
    let quiet = "receive(ActorMail<int> mail): void { }";
    assert!(!outputs(&program(
        "durable actor Quiet",
        &format!("state {{ }} {quiet}"),
        ""
    )));
    rejects(
        &program("durable actor Quiet", quiet, ""),
        "a durable actor needs a state block",
    );
}

#[test]
fn durable_and_persistent_are_for_actors_only_and_not_together() {
    let body = format!("{STATE} {RECEIVE}");
    let modifier = "E_ACTOR_PERSISTENCE_MODIFIER";
    for actor in [
        "durable durable actor Counter",
        "durable persistent actor Counter",
        "persistent serial durable actor Counter",
        "durable serial durable actor Counter",
    ] {
        let message = if actor.starts_with("persistent") {
            "not supported yet"
        } else {
            modifier
        };
        rejects(&program(actor, &body, ""), message);
    }
    rejects(
        &program("persistent actor Counter", &body, ""),
        "not supported yet",
    );
    for thing in ["class", "struct", "enum", "interface"] {
        rejects(
            &program(&format!("durable {thing} Thing"), "let x: int;", ""),
            modifier,
        );
    }
}

#[test]
fn only_a_host_starts_an_actor_that_it_must_store() {
    let body = format!("{STATE} {RECEIVE}");
    rejects(
        &program("durable actor Counter", &body, "val c = spawn Counter();"),
        "E_PERSISTENCE_IO: spawn has no storage for the durable actor Counter",
    );
    rejects(
        &program("actor Counter", &body, "val c = spawn Counter();"),
        "nothing would take the output of self.send in Counter",
    );
    for (actor, message) in [
        ("durable actor Counter", "E_PERSISTENCE_IO"),
        ("actor Counter", "only a host"),
    ] {
        rejects(
            &program(actor, &body, "val slot = ActorSlot<Counter>.reserve();"),
            message,
        );
    }
}

#[test]
fn a_durable_actor_has_no_storage_hooks_and_no_actor_in_its_state() {
    for hook in ["load_state", "save_state"] {
        rejects(
            &program(
                "durable actor Counter",
                &format!("{STATE} fnc {hook}(): void {{ }} {RECEIVE}"),
                "",
            ),
            "E_DURABLE_HOOK_OVERRIDE",
        );
    }
    let other = "define actor Other as receive(ActorMail<int> mail): void { } end\n";
    let held = format!(
        "{other}define enum Link {{ None, To {{ other: ActorRef<Other> }} }}\n{}",
        program(
            "durable actor Counter",
            &format!("state {{ let int count = 0; let Link link = Link.None; }} {RECEIVE}"),
            ""
        )
    );
    rejects(&held, "E_NON_PERSISTABLE_STATE");
    // Arrays can be stored, also of text.
    let texts = program(
        "durable actor Counter",
        &format!(
            "state {{ let int count = 0; let Array<String> names = new Array<String>(); }} {RECEIVE}"
        ),
        "",
    );
    assert!(outputs(&texts));
}

#[test]
fn outputs_belong_to_receive_and_are_plain_values() {
    let sends = |statement: &str| {
        program(
            "durable actor Counter",
            &format!(
                "{STATE} receive(ActorMail<int> mail): void using state.read, state.write {{ {statement} }}"
            ),
            "",
        )
    };
    for statement in [
        "self.send(1);",
        "self.send(true);",
        "self.send(\"text\");",
        "self.send(\"n\" + to_string(mail.value));",
    ] {
        assert!(outputs(&sends(statement)), "{statement}");
    }
    rejects(&sends("self.send(1.5);"), "int, bool and String");
    rejects(&sends("self.send();"), "self.send takes one value");
    rejects(
        &sends("self.handle_state(critical-write |s| -> { self.send(s.count); });"),
        "E_STATE",
    );
    for hook in [
        "on_start(): void { self.send(1); }",
        "init(): void { self.send(1); }",
        "tear_down(): void { self.send(1); }",
    ] {
        rejects(
            &program(
                "durable actor Counter",
                &format!("{STATE} {hook} receive(ActorMail<int> mail): void {{ }}"),
                "",
            ),
            "self.send",
        );
    }
}

#[test]
fn an_actor_with_its_own_send_keeps_it() {
    let source = program(
        "actor Counter",
        "fnc send(int value): void { stdio.println(value); }
         receive(ActorMail<int> mail): void { self.send(mail.value); }",
        "val c = spawn Counter();",
    );
    assert!(!outputs(&source));
}

#[test]
fn a_durable_actor_has_no_protocol() {
    // The host calls its receive with one message at a time; no client holds a step.
    let source = "define protocol Counting as initial Idle
  state Idle as on Add -> Done replies int end
  terminal state Done
end
define class Add implements UnaryRequest<int> as pub val int n; end
define durable actor Counter implements Counting as
  state { let int count = 0; }
  receive(ActorMail<Add> mail): void using state.write {
    self.handle_state(critical-write |s| -> { set s.count <- mail.value.n; });
    mail.respond_with(1).unwrap();
  }
end
pub fnc main(): int { return 0; }";
    rejects(source, "an actor with a protocol is");
    compile(&source.replace("durable ", "")).expect("without durable");
}
