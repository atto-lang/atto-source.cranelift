//! The keyword table of atto-spec chapter 16: none of its words names a value, a field, a case
//! or a callable. `do` and `done` may name a function or a method, and `shared` and `untrusted`
//! are words of an actor header only.
use crate::nominal_frontend as nominal;

const VALUES: [(&str, &str); 5] = [
    ("local", "pub fnc main(): int { val $ = 42; return 0; }"),
    (
        "variable",
        "pub fnc main(): int { let int $ = 42; return 0; }",
    ),
    (
        "parameter",
        "fnc f(int $): int { return 1; } pub fnc main(): int { return f(1); }",
    ),
    (
        "field",
        "define class Box as pub val int $; end pub fnc main(): int { return 0; }",
    ),
    (
        "case",
        "define enum E as $, Other end pub fnc main(): int { return 0; }",
    ),
];
const CALLABLES: [(&str, &str); 2] = [
    (
        "function",
        "fnc $(int n): int { return n; } pub fnc main(): int { return $(1); }",
    ),
    (
        "method",
        "define class Box as pub val int n; pub $(): int { return self.n; } end
         pub fnc main(): int { val b = new Box(1); return b.$(); }",
    ),
];
const RESERVED: &str = "abstract arr as async await block break catch cb class conforms const \
    continue contract cpu def default defer define do done elif else elseif end eq extends false \
    fi finally fnc for from generator gpu if ifnot impl implements import interface is isoactor \
    let loop match matches module mut namespace nb neq new nlex null obj of over panic private \
    pub quantum raise recover return routine rt select spawn static struct super suspends switch \
    then throw trait trap true try type typeof types unless val while writech yield";

fn is_accepted(program: &str, word: &str) -> bool {
    nominal::check(&program.replace('$', word), &[]).is_ok()
}

#[test]
fn a_reserved_word_names_nothing() {
    for word in RESERVED.split_whitespace() {
        for (kind, program) in VALUES {
            assert!(!is_accepted(program, word), "{kind} {word}");
        }
        for (kind, program) in CALLABLES {
            let allowed = matches!(word, "do" | "done");
            assert_eq!(is_accepted(program, word), allowed, "{kind} {word}");
        }
    }
    // The name reader also reads a receiver and the type `void`.
    for word in ["self", "void"] {
        assert!(!is_accepted(VALUES[0].1, word), "local {word}");
    }
}

#[test]
fn other_words_are_free() {
    for word in [
        "shared",
        "untrusted",
        "ended",
        "stop",
        "state",
        "first",
        "record",
    ] {
        for (kind, program) in VALUES.into_iter().chain(CALLABLES) {
            assert!(is_accepted(program, word), "{kind} {word}");
        }
    }
}
