//! Closed actor lifecycle profile. No fallback for unrecognized tokens.
use std::collections::VecDeque;

type Result<T> = std::result::Result<T, &'static str>;
struct Tokens<'a>(VecDeque<&'a str>);
impl<'a> Tokens<'a> {
    fn lex(src: &'a str) -> Result<Self> {
        if src.len() > 65536 || !src.is_ascii() {
            return Err("E_SOURCE");
        }
        let mut tokens = VecDeque::new();
        for line in src.split(['\r', '\n']) {
            let mut s = line.split_once("//").map_or(line, |p| p.0);
            while !s.is_empty() {
                s = s.trim_start();
                if s.is_empty() {
                    break;
                }
                let n = if s.starts_with("critical-write")
                    && !s
                        .as_bytes()
                        .get(14)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    14
                } else if s.starts_with("->") {
                    2
                } else if s
                    .strip_prefix("stop!")
                    .is_some_and(|rest| rest.starts_with([' ', '\t']))
                {
                    // Only `stop!` is reserved (atto-spec #1223); `stop` is a name.
                    5
                } else {
                    s.bytes()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                        .count()
                        .max(1)
                };
                tokens.push_back(&s[..n]);
                s = &s[n..];
            }
        }
        Ok(Self(tokens))
    }
    fn next(&mut self) -> Result<&'a str> {
        self.0.pop_front().ok_or("E_END")
    }
    fn accept(&mut self, t: &str) -> bool {
        if self.0.front() == Some(&t) {
            self.0.pop_front();
            true
        } else {
            false
        }
    }
    fn require(&mut self, s: &str) -> Result<()> {
        for t in s.split_ascii_whitespace() {
            if !self.accept(t) {
                return Err("E_UNSUPPORTED_ACTOR_PROFILE");
            }
        }
        Ok(())
    }
    fn name(&mut self) -> Result<&'a str> {
        let s = self.next()?;
        let reserved = "define serial actor receive main end return spawn val with under self \
                        await pub async routine supervisor int void workers stdio cpu gpu quantum \
                        state let handle_state if else mut const task throw raise panic ActorMail true false";
        if !s.as_bytes()[0].is_ascii_alphabetic()
            || reserved.split_ascii_whitespace().any(|w| w == s)
        {
            return Err("E_NAME");
        }
        Ok(s)
    }
    fn number(&mut self) -> Result<i64> {
        let t = self.next()?;
        if t.len() > 1 && t.starts_with('0') {
            return Err("E_LITERAL");
        }
        t.parse().map_err(|_| "E_LITERAL")
    }
}
#[derive(Debug)]
pub struct Plan {
    stages: Vec<(bool, i64)>,
    input: i64,
    turns: Vec<i64>,
    independent: Option<i64>,
}
pub fn parse(src: &str) -> Result<Plan> {
    let mut p = Tokens::lex(src)?;
    let mut types = std::collections::BTreeMap::new();
    let mut counter = false;
    while p.accept("define") {
        if types.len() == 8 {
            return Err("E_TYPE_LIMIT");
        }
        if counter {
            return Err("E_COUNTER_CHILD");
        }
        let serial = p.accept("serial");
        p.require("actor")?;
        let ty = p.name()?;
        p.require("as")?;
        counter = p.accept("state");
        if counter && !types.is_empty() {
            return Err("E_COUNTER_CHILD");
        }
        let delta;
        if counter {
            if !serial {
                return Err("E_SERIAL_REQUIRED");
            }
            p.require("{ let int")?;
            let field = p.name()?;
            p.require(":")?;
            delta = p.number()?;
            p.require("; } receive ( ActorMail < int >")?;
            let mail = p.name()?;
            p.require(") : void { val")?;
            let total = p.name()?;
            p.require("= handle_state ( critical-write |")?;
            let view = p.name()?;
            if view == mail || mail == total || view == total {
                return Err("E_DUPLICATE");
            }
            p.require("| -> {")?;
            let projection = format!("{view} . {field}");
            p.require(&format!(
                "{projection} = {projection} + {mail} . value ; {projection} ; }} ) ;"
            ))?;
            p.require(&format!("self . send ( {total} ) ;"))?;
        } else {
            p.require("receive ( ActorMail < int >")?;
            let mail = p.name()?;
            p.require(") : void { self . send (")?;
            if p.name()? != mail {
                return Err("E_MAIL");
            }
            p.require(". value +")?;
            delta = p.number()?;
            p.require(") ; self . end ( ) ;")?;
        }
        p.require("return ; } end")?;
        if types.insert(ty, (serial, delta)).is_some() {
            return Err("E_DUPLICATE_ACTOR");
        }
    }
    p.require("pub async routine main ( ) : void {")?;
    let mut stages = Vec::new();
    let mut workers = Vec::new();
    while p.accept("val") {
        if workers.len() == 8 {
            return Err("E_STAGE_LIMIT");
        }
        let worker = p.name()?;
        if workers.contains(&worker) {
            return Err("E_DUPLICATE");
        }
        p.require("= spawn")?;
        stages.push(*types.get(p.name()?).ok_or("E_ACTOR")?);
        p.require("( )")?;
        if p.accept("under") {
            p.require("workers")?
        } else if p.accept("with") {
            p.require("{ supervisor = workers ; }")?
        } else {
            return Err("E_SUPERVISOR_REQUIRED");
        }
        p.require("; await")?;
        p.require(worker)?;
        p.require(". get_ready ( ) ;")?;
        workers.push(worker);
    }
    if workers.is_empty() {
        return Err("E_NO_ACTOR");
    }
    let mut replies = Vec::new();
    if counter {
        if workers.len() != 1 {
            return Err("E_COUNTER_CHILD");
        }
        let worker = workers[0];
        let mut turns = Vec::new();
        let mut sum = stages[0].1;
        while p.accept(worker) {
            if turns.len() == 64 {
                return Err("E_TURN_LIMIT");
            }
            p.require(". send (")?;
            let value = p.number()?;
            sum = sum.checked_add(value).ok_or("E_OVERFLOW")?;
            turns.push(value);
            p.require(") ; val")?;
            let reply = p.name()?;
            if reply == worker || replies.contains(&reply) {
                return Err("E_DUPLICATE");
            }
            replies.push(reply);
            p.require("= ( await")?;
            p.require(worker)?;
            p.require(". outputs . next ( ) ) . value . unwrap ( ) ;")?;
            p.require("stdio . stdout . write (")?;
            if p.name()? != reply {
                return Err("E_REPLY_BINDING");
            }
            p.require(". value ) ;")?;
        }
        p.require(&format!(
            "stop! {worker} ; await {worker} . get_done ( ) ; return ; }}"
        ))?;
        if !p.0.is_empty() {
            return Err("E_TRAILING");
        }
        let input = *turns.first().ok_or("E_NO_TURNS")?;
        return Ok(Plan {
            stages,
            input,
            turns,
            independent: None,
        });
    }
    let mut input = 0;
    let mut value = 0;
    for (&worker, &(_, delta)) in workers.iter().zip(&stages) {
        p.require(worker)?;
        p.require(". send (")?;
        if let Some(&previous) = replies.last() {
            if p.name()? != previous {
                return Err("E_REPLY_BINDING");
            }
            p.require(". value")?;
        } else {
            input = p.number()?;
            value = input;
        }
        value = value.checked_add(delta).ok_or("E_OVERFLOW")?;
        p.require(") ;")?;
        // Independent literal sends precede both awaits. Never parallelize a reply dependency.
        if replies.is_empty() && workers.len() == 2 && p.accept(workers[1]) {
            p.require(". send (")?;
            let second = p.number()?;
            second.checked_add(stages[1].1).ok_or("E_OVERFLOW")?;
            p.require(") ;")?;
            for &name in &workers {
                p.require("val")?;
                let reply = p.name()?;
                if workers.contains(&reply) || replies.contains(&reply) {
                    return Err("E_DUPLICATE");
                }
                replies.push(reply);
                p.require("= ( await")?;
                p.require(name)?;
                p.require(". outputs . next ( ) ) . value . unwrap ( ) ;")?;
            }
            for reply in replies {
                p.require("stdio . stdout . write (")?;
                p.require(reply)?;
                p.require(". value ) ;")?;
            }
            for name in workers {
                p.require("await")?;
                p.require(name)?;
                p.require(". get_done ( ) ;")?;
            }
            p.require("return ; }")?;
            if !p.0.is_empty() {
                return Err("E_TRAILING");
            }
            return Ok(Plan {
                stages,
                input,
                turns: Vec::new(),
                independent: Some(second),
            });
        }
        p.require("val")?;
        let reply = p.name()?;
        if workers.contains(&reply) || replies.contains(&reply) {
            return Err("E_DUPLICATE");
        }
        replies.push(reply);
        p.require("= ( await")?;
        p.require(worker)?;
        p.require(". outputs . next ( ) ) . value . unwrap ( ) ;")?;
    }
    p.require("stdio . stdout . write (")?;
    p.require(replies.last().ok_or("E_REPLY_BINDING")?)?;
    p.require(". value ) ;")?;
    for &worker in &workers {
        p.require("await")?;
        p.require(worker)?;
        p.require(". get_done ( ) ;")?;
    }
    p.require("return ; }")?;
    if !p.0.is_empty() {
        return Err("E_TRAILING");
    }
    Ok(Plan {
        stages,
        input,
        turns: Vec::new(),
        independent: None,
    })
}

impl Plan {
    pub fn scalar(&self) -> String {
        if !self.turns.is_empty() || self.stages.iter().any(|s| s.1 != self.stages[0].1) {
            return "pub fnc main(int payload, int prior): int { return payload + prior; }".into();
        }
        format!(
            "pub fnc main(int payload): int {{ return payload + {}; }}",
            self.stages[0].1
        )
    }
    pub fn entry(&self) -> String {
        format!(
            "const STAGES:usize={}; const SPECS:[(bool,i64);STAGES]={:?}; const INPUT:i64={}; const TURNS:&[i64]=&{:?}; const SECOND:Option<i64>={:?};",
            self.stages.len(),
            self.stages,
            self.input,
            self.turns,
            self.independent
        )
    }
}
#[test]
fn reserved_device_names_cannot_bind() {
    let src = include_str!("ordinary.atto");
    for word in ["cpu", "gpu", "quantum"] {
        for binding in ["A1", "mail", "worker", "reply"] {
            // Keep the supervisor name "workers" unchanged.
            let rename = |name: &str| {
                let source = src.replace(binding, name);
                if binding == "worker" {
                    source.replace(&format!("{name}s;"), "workers;")
                } else {
                    source
                }
            };
            assert_eq!(
                parse(&rename(word)).unwrap_err(),
                "E_NAME",
                "{binding}={word}"
            );
            assert!(parse(&rename(&format!("{word}_value"))).is_ok());
        }
    }
}

#[test]
fn strict() {
    let src = include_str!("ordinary.atto");
    for (before, after) in [
        (" under workers", ""),
        ("under workers", "under unknown"),
        ("under workers", "under workers under workers"),
        ("mail.value", "other.value"),
        ("reply.value", "worker.value"),
        ("41", "9223372036854775807"),
        ("A1()", "Ghost()"),
        ("get_ready", "get_done"),
        ("self.end();", ""),
    ] {
        assert!(parse(&src.replace(before, after)).is_err(), "{after}")
    }
    assert!(parse(&format!("{src} garbage")).is_err());
    assert!(!parse(src).unwrap().stages[0].0);
    assert!(parse(include_str!("serial.atto")).unwrap().stages[0].0);
}

#[test]
fn source_limits_and_binding() {
    let s = include_str!("ordinary.atto");
    for invalid in [
        s.replace(
            "under workers",
            "with { supervisor = workers; supervisor = workers; }",
        ),
        s.replace("worker.send", "other.send"),
        s.replace("41", "0041"),
        s.replace("41", "9223372036854775808"),
        s.replace("A1()", "A1() under workers under workers"),
        " ".repeat(65537),
    ] {
        assert!(parse(&invalid).is_err());
    }
    let p = parse(&s.replace("41", "9223372036854775806")).unwrap();
    assert!(p.entry().contains("9223372036854775806"));
    assert!(p.scalar().contains("payload + 1;"));
}

#[test]
fn sibling_bindings_and_arithmetic() {
    let src = include_str!("siblings.atto");
    assert_eq!(parse(src).unwrap().stages.len(), 2);
    for (from, to, err) in [
        (
            " with { supervisor = workers; }",
            "",
            "E_SUPERVISOR_REQUIRED",
        ),
        (
            "second.send(intermediate.value)",
            "second.send(result.value)",
            "E_REPLY_BINDING",
        ),
        ("val result =", "val first =", "E_DUPLICATE"),
        ("val second =", "val first =", "E_DUPLICATE"),
        ("28", "9223372036854775800", "E_OVERFLOW"),
    ] {
        assert_eq!(parse(&src.replace(from, to)).unwrap_err(), err);
    }
    for bad in ["second.outputs", "second.get_ready", "second.get_done"] {
        assert!(parse(&src.replace(bad, &bad.replace("second", "first"))).is_err());
    }
    let extra = (0..7)
        .map(|i| format!("val w{i} = spawn Add() under workers; await w{i}.get_ready();"))
        .collect::<String>();
    assert_eq!(
        parse(&src.replace("first.send", &(extra + "first.send"))).unwrap_err(),
        "E_STAGE_LIMIT"
    );
}

#[test]
fn serial_counter() {
    let source = include_str!("counter.atto");
    let plan = parse(source).unwrap();
    assert_eq!(plan.turns, [4, 35]);
    assert_eq!(plan.stages[0].1, 3);
    assert!(plan.scalar().contains("payload + prior"));
    for (before, after) in [
        ("serial actor", "actor"),
        ("critical-write", "critical-read"),
        ("critical-write", "critical - write"),
        ("s.count =", "other.count ="),
        ("second.value", "first.value"),
        ("send(35)", "send(9223372036854775801)"),
        ("stop! worker;", ""),
        ("stop! worker;", "stop worker;"),
        ("stop! worker;", "stop!worker;"),
    ] {
        assert!(parse(&source.replace(before, after)).is_err(), "{after}");
    }
    let named = source
        .replace("worker.", "stop.")
        .replace("val worker ", "val stop ");
    assert_eq!(
        parse(&named.replace("stop! worker;", "stop! stop;"))
            .unwrap()
            .turns,
        [4, 35]
    );
    let extra = |n| {
        (0..n).map(|i| format!(
        "worker.send(1); val r{i} = (await worker.outputs.next()).value.unwrap(); stdio.stdout.write(r{i}.value);"
    )).collect::<String>()
    };
    let expand = |n| source.replace("stop! worker;", &(extra(n) + "stop! worker;"));
    assert_eq!(parse(&expand(62)).unwrap().turns.len(), 64);
    assert_eq!(parse(&expand(63)).unwrap_err(), "E_TURN_LIMIT");
}

#[test]
fn mixed_actor_types_are_bound_by_name() {
    let src = include_str!("mixed.atto");
    let plan = parse(src).unwrap();
    assert_eq!(plan.stages, [(false, 3), (true, 11)]);
    assert!(plan.scalar().contains("payload + prior"));
    for (before, after, code) in [
        ("actor Finish", "actor Start", "E_DUPLICATE_ACTOR"),
        ("spawn Finish", "spawn Unknown", "E_ACTOR"),
        ("28", "9223372036854775800", "E_OVERFLOW"),
    ] {
        assert_eq!(parse(&src.replace(before, after)).unwrap_err(), code);
    }
}

#[test]
fn independent_pair_requires_two_distinct_bound_sends() {
    let src = include_str!("independent.atto");
    assert_eq!(parse(src).unwrap().independent, Some(7));
    assert_eq!(parse(include_str!("mixed.atto")).unwrap().independent, None);
    for (old, new) in [
        ("second.send(7)", "first.send(7)"),
        ("second.send(7)", "second.send(intermediate.value)"),
        ("second.send(7)", "second.send(9223372036854775807)"),
        ("second.outputs", "first.outputs"),
        ("write(result.value)", "write(intermediate.value)"),
    ] {
        assert!(parse(&src.replace(old, new)).is_err());
    }
}
