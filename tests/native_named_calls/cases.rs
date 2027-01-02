//! Linked guests must return 42. Rejected programs must fail checking and emission.
use super::Runner;

const BOX: &str = "define class Box as pub let int value = 21; end\n";
const EFFECT: &str = "
    define class Counter as pub let int value = 0; end
    fnc step(mut Counter counter, int digit): int {
        set counter.value <- counter.value * 10 + digit;
        return counter.value;
    }
    fnc combine(int first, int second): int { return first * 2 + second; }
    pub fnc main(): int { val c = new Counter(); return ";
const DIGITS: &str = "
    fnc four(): int { return 4; }
    fnc f(int a,int b): int { return a*10+b; }
    pub fnc main(): int { val a=4; val b=2; return ";
const DEFAULTS: &str = r#"
    fnc connect(string host? = "api.com", int port, bool secure? = true): int {
        if (secure && host == "api.com") { return port; }
        return 0;
    }
    pub fnc main():int { return connect port=42
    }
"#;

pub(super) fn run(runner: &Runner) {
    let mut guests = 0;
    let mut guest = |name: &str, program: &str| {
        runner.guest(name, program);
        guests += 1;
    };
    for (name, call) in [
        (
            "named-effect-order",
            "combine(second: step(borrow! c, 2), first = step(borrow! c, 0));",
        ),
        (
            "line-effect-order",
            "combine second: step(borrow! c, 2) first=step(borrow! c, 0)",
        ),
        (
            "line-prefix-effect-order",
            "combine step(borrow! c, 3) second=step(borrow! c, 6)",
        ),
    ] {
        guest(name, &format!("{EFFECT}{call}\n}}"));
    }
    for (name, call) in [
        ("line-explicit", r#"connect host: "api.com" port: 443"#),
        ("line-equals", r#"connect host="api.com" port=443"#),
        ("line-mixed", "connect :host port: 443"),
        ("line-puns", "connect :port :host"),
    ] {
        guest(
            name,
            &format!(
                r#"
            fnc connect(string host, int port): int {{ return port - 401; }}
            pub fnc main(): int {{
                val host = "api.com"; val port = 443;
                return {call}
            }}
        "#
            ),
        );
    }
    for (name, call) in [
        ("variable-pun", "f a :b"),
        ("call-prefix", "f four() b:2"),
        ("arithmetic-prefix", "f a+1-1 b=2"),
        ("grouped-nested", "f a: (f a=0 b=4) b=(f a=0 :b)"),
    ] {
        guest(name, &format!("{DIGITS}{call}\n}}"));
    }
    guest(
        "named-independent-owner",
        &format!(
            "{BOX}
        fnc inspect(rebind Box first, Box second): int {{
            return first.value + second.value;
        }}
        pub fnc main(): int {{
            val first = new Box();
            val second = new Box();
            return inspect(second: second, first: take! first);
        }}"
        ),
    );
    guest(
        "line-borrowed-object",
        &format!(
            "{BOX}
        fnc inspect(Box first, Box second): int {{return first.value + second.value;}}
        fnc forward(Box first, Box second): int {{return inspect :second :first
        }}
        pub fnc main(): int {{
            val first=new Box();
            val second=new Box();
            return forward :second :first
        }}"
        ),
    );
    guest(
        "line-constructor-reordered",
        "
        define class Counter as
            final int offset;
            constructor(int a, int b) { self.offset=a*10+b; }
            pub read(): int { return self.offset; }
        end
        pub fnc main(): int {
            val b=2;
            val c=Counter::new :b a=4
            return c.read();
        }",
    );
    guest(
        "line-default",
        "
        fnc combine(int a? = 4, int b): int {return a*10+b;}
        pub fnc main(): int {val b=2; return combine :b
        }",
    );
    guest("line-text-bool-defaults", DEFAULTS);
    guest(
        "line-name-first-defaults",
        &DEFAULTS
            .replace("string host?", "host?: string")
            .replace("bool secure?", "secure?: bool"),
    );
    assert_eq!(guests, 17);

    let mut rejected = 0;
    let mut reject = |name: &str, program: &str, diagnostic: &str| {
        runner.compile(name, program, Some(diagnostic));
        rejected += 1;
    };
    for (name, params, call, diagnostic) in [
        (
            "named-move-then-read",
            "Box first, rebind Box second",
            "inspect(second: take! x, first: x);",
            "E_MOVED",
        ),
        (
            "line-move-then-read",
            "Box first, rebind Box second",
            "inspect second: take! x first=x",
            "E_MOVED",
        ),
        (
            "named-read-then-move",
            "rebind Box first, Box second",
            "inspect(second: x, first: take! x);",
            "E_BORROW",
        ),
        (
            "line-read-then-move",
            "rebind Box first, Box second",
            "inspect second: x first=take! x",
            "E_BORROW",
        ),
        (
            "named-explicit-take-to-read",
            "Box first, Box second",
            "inspect(second: take! x, first: x);",
            "E_BORROW",
        ),
    ] {
        reject(
            name,
            &format!(
                "{BOX}
            fnc inspect({params}): int {{return first.value+second.value;}}
            pub fnc main(): int {{val x=new Box(); return {call}\n}}"
            ),
            diagnostic,
        );
    }
    for (name, call, diagnostic) in [
        (
            "unknown",
            "f a=4 c:2",
            "E_NAMED_UNKNOWN: unknown named argument c at argument 2",
        ),
        (
            "duplicate",
            "f 4 a:2",
            "E_NAMED_DUPLICATE: duplicate or excessive call argument for a at argument 2",
        ),
        (
            "missing",
            "f a:4",
            "E_NAMED_MISSING: missing call argument b",
        ),
        (
            "line-order",
            "f a: 4, 2;",
            "E_NAMED_ORDER: expected named argument or end of line before comma at argument 2",
        ),
        (
            "order",
            "f(a:4,2);",
            "E_NAMED_ORDER: positional argument follows named argument at argument 2",
        ),
    ] {
        reject(name, &format!("{DIGITS}{call}\n}}"), diagnostic);
    }
    for (ty, default) in [("bool", "42"), ("int", "false"), ("string", "1")] {
        reject(
            ty,
            &format!(
                "fnc f({ty} a? = {default}, int b):int{{return b;}}
            pub fnc main():int{{return f b=42\n}}"
            ),
            "E_DEFAULT_LITERAL",
        );
    }
    assert_eq!(rejected, 13);
    println!(
        "{guests} linked guests passed at O0/O2, {rejected} diagnostic rejections before emission"
    );
}
