//! `define protocol P` and `define actor A implements P`: only the handle that
//! `spawn` returns can talk to the actor, one allowed step at a time
//! (atto-spec language/actor-protocol-typestate-v1). Whole programs that run
//! are in tests/fixtures/protocol-actors-v1.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile_package;

const DOOR: &str = "
    define protocol Opening as
      initial Shut
      state Shut as
        on Open -> Wide replies int
      end
      terminal state Wide
    end
    define class Open implements UnaryRequest<int> as pub val int by; end
    pub define actor Door implements Opening as
      receive(ActorMail<Open> mail): void {
        mail.respond_with(mail.value.by).unwrap();
      }
    end
    pub susp fnc pass(int by): Result<int, RequestError> {
      val shut = await spawn Door();
      val (answer, wide) = (await shut.send(new Open(by)))?;
      wide.complete_protocol();
      return Ok(answer);
    }";

fn refused(main: &str, files: &[(&str, &str)]) -> String {
    compile_package(main, files).expect_err(main)
}

#[test]
fn another_file_uses_the_functions_of_the_protocols_file() {
    let main = "
        import fnc pass from \"./lib/door.atto\";
        pub susp fnc main(): int { val got = await pass(42); return got.unwrap(); }";
    compile_package(main, &[("lib/door.atto", DOOR)]).expect(main);
}

#[test]
fn another_file_cannot_spawn_the_actor() {
    for import in [
        "import actor Door from \"./lib/door.atto\";",
        "import actor Door as Gate from \"./lib/door.atto\";",
    ] {
        let name = if import.contains("Gate") {
            "Gate"
        } else {
            "Door"
        };
        let main = format!(
            "{import}
            pub susp fnc main(): int {{ val door = await spawn {name}(); return 42; }}"
        );
        let error = refused(&main, &[("lib/door.atto", DOOR)]);
        assert!(error.contains("E_PROTOCOL_SPAWN"), "{error}");
    }
}

#[test]
fn generated_names_cannot_be_written() {
    for body in [
        "val door = await Door$start(); return 42;",
        "val shut = await spawn Door(); val raw = shut.$actor; return 42;",
        "val shut = await spawn Door(); Door$Shut$$abort(take! shut); return 42;",
    ] {
        let main = format!("{DOOR} pub susp fnc main(): int {{ {body} }}");
        let error = refused(&main, &[]);
        assert!(!error.contains("E_PROTOCOL_TERMINAL"), "{error}");
    }
}

#[test]
fn a_handle_has_no_reference_to_take() {
    for (body, code) in [
        (
            "val shut = await spawn Door(); val got = await shut.request(new Open(1)); shut.abort_protocol(); return 42;",
            "E_TYPE: a protocol handle has",
        ),
        (
            "val shut = await spawn Door(); val got = await shut.call(new Open(1)); shut.abort_protocol(); return 42;",
            "E_TYPE: a protocol handle has send(message)",
        ),
        (
            "val shut = await spawn Door(); stop! shut; return 42;",
            "stop! requires ActorRef",
        ),
        (
            "val slot = ActorSlot<Door>.reserve(); val raw = slot.actor_ref(); return 42;",
            "ActorSlot requires a general actor",
        ),
        (
            "val ActorRef<Door> shut = await spawn Door(); return 42;",
            "type mismatch",
        ),
    ] {
        let main = format!("{DOOR} pub susp fnc main(): int {{ {body} }}");
        let error = refused(&main, &[]);
        assert!(error.contains(code), "{error}");
    }
}

/// A function value that nobody calls would drop the conversation.
#[test]
fn a_function_value_cannot_keep_a_handle() {
    for body in [
        "val shut = await spawn Door(); val close = |int n| : int -> { shut.abort_protocol(); return n; }; return 42;",
        "val shut = await spawn Door(); val kept = Some(take! shut); val look = |int n| : int -> { return kept.is_some() ? n : 0; }; return look(42);",
        "val shut = await spawn Door(); val close = susp |int n| : int -> { shut.abort_protocol(); return n; }; return 42;",
        "val shut = await spawn Door(); val step = susp |int n| : int -> { val got = await shut.send(new Open(n)); return 1; }; return await step(42);",
        "val shut = await spawn Door(); val sent = shut.send(new Open(1)); val step = susp |int n| : int -> { val got = await sent; return n; }; return await step(42);",
    ] {
        let main = format!("{DOOR} pub susp fnc main(): int {{ {body} }}");
        let error = refused(&main, &[]);
        assert!(error.contains("E_CAPTURE"), "{error}");
    }
}

/// A handle is a class of sendable parts, but only its owner may finish it.
#[test]
fn a_handle_is_not_sendable() {
    for argument in ["take! shut", "Some(take! shut)"] {
        let main = format!(
            "{DOOR} fnc keep<T: Sendable>(rebind T value): T {{ return value; }}
            pub susp fnc main(): int {{ val shut = await spawn Door(); val same = keep({argument}); return 42; }}"
        );
        let error = refused(&main, &[]);
        assert!(error.contains("E_GENERIC_BOUND"), "{error}");
    }
}

#[test]
fn a_program_without_protocols_may_still_use_the_words() {
    let main = "
        define class Phone as pub val int call; end
        fnc call(int n): int { return n; }
        pub fnc main(): int { val protocol = new Phone(2); return call(40) + protocol.call; }";
    compile_package(main, &[]).expect(main);
}

#[test]
fn other_generated_classes_are_not_handles() {
    let main = "
        define inverted class Ball as
          pub let int x;
          pub constructor(int x) { self.x = x; }
        end
        define class World as
          pub val mut InvertedArray<Ball> balls;
          pub constructor() { self.balls = new InvertedArray<Ball>(); }
        end
        pub fnc main(): int { val world = new World(); return 42; }";
    compile_package(main, &[]).expect(main);
}

/// The type of a future names the actor, the protocol, the state in which the
/// message was sent, and the message.
#[test]
fn the_type_of_a_future_is_checked() {
    for (ty, code) in [
        (
            "ProtocolFuture<Door, Opening, Shut>",
            "E_TYPE: write ProtocolFuture<Actor, Protocol, State, Message>",
        ),
        (
            "ProtocolFuture<Door, Closing, Shut, Open>",
            "E_TYPE: actor Door implements Opening",
        ),
        (
            "ProtocolFuture<Door, Opening, Gone, Open>",
            "E_PROTOCOL_STATE",
        ),
        (
            "ProtocolFuture<Door, Opening, Wide, Open>",
            "E_PROTOCOL_ILLEGAL_MESSAGE_STATE",
        ),
        ("ProtocolHandle<Door, Opening, Shut>", "type mismatch"),
    ] {
        let main = format!(
            "{DOOR} pub susp fnc main(): int {{
               val shut = await spawn Door();
               val {ty} sent = shut.send(new Open(1));
               val (answer, wide) = (await sent).unwrap();
               wide.complete_protocol();
               return answer; }}"
        );
        let error = refused(&main, &[]);
        assert!(error.contains(code), "{ty}: {error}");
    }
}
