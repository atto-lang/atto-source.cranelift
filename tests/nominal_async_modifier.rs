//! `async` is another spelling of `susp` (atto-spec decision
//! 2026-12-31-function-types-and-async): the same program in either spelling
//! gives the same native code.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile;

const PROGRAMS: [&str; 4] = [
    include_str!("fixtures/actor-tasks-v1/pass/values.atto"),
    include_str!("fixtures/actor-tasks-v1/pass/scopes.atto"),
    include_str!("fixtures/actor-tasks-v1/pass/nested.atto"),
    "define class Box as
       pub int kept;
       pub constructor(int kept) { self.kept = kept; }
       pub susp fnc later(): int { await process.sleep_async(1); return self.kept; }
     end
     pub susp fnc main(): int { val box = new Box(42); return await box.later(); }",
];

#[test]
fn async_and_susp_compile_to_the_same_object() {
    for source in PROGRAMS {
        let other = source.replace("susp ", "async ");
        assert_ne!(source, other);
        let expected = compile(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
        let found = compile(&other).unwrap_or_else(|error| panic!("{other}\n{error}"));
        assert!(expected == found, "{other}");
    }
}

#[test]
fn a_call_means_the_same_in_both_spellings() {
    for call in [
        "val int got = later(); return got;",
        "val int got = await later(); return got;",
        "return later();",
        "return await later();",
    ] {
        let program = |word: &str| {
            format!(
                "{word} fnc later(): int {{ await process.sleep_async(1); return 42; }}
                 pub {word} fnc main(): int {{ {call} }}"
            )
        };
        assert_eq!(
            compile(&program("async")),
            compile(&program("susp")),
            "{call}"
        );
    }
}

#[test]
fn both_spellings_together_are_refused() {
    for modifiers in ["async susp", "susp async", "async async", "susp susp"] {
        let error = compile(&format!("pub {modifiers} fnc main(): int {{ return 42; }}"));
        assert!(
            error.unwrap_err().contains("E_CALLABLE_MODIFIERS"),
            "{modifiers}"
        );
    }
}

#[test]
fn async_is_still_a_name() {
    let source = "define class Mode as
           pub int async;
           pub constructor(int value) { self.async = value; }
         end
         pub fnc main(): int { val mode = new Mode(42); return mode.async; }";
    compile(source).unwrap();
}
