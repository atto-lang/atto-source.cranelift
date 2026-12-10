//! Closed, typed denotation pilot: validate the complete source before lowering.
use super::{Expr, Parser, Program, Token, is_java_v1_reserved_parameter_name};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ALIASES: usize = 64;
const UNSUPPORTED: &str = "E_SCALAR_ALIAS_UNSUPPORTED: expected closed scalar denotation guest";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scalar { Int, Bool }

fn resolve(graph: &BTreeMap<String, String>, root: &str) -> Result<Scalar, String> {
    let mut seen = BTreeSet::new();
    let mut cursor = root;
    loop {
        match cursor {
            "int" => return Ok(Scalar::Int),
            "bool" => return Ok(Scalar::Bool),
            _ => {}
        }
        if !seen.insert(cursor) {
            return Err("E_DENOTE_CYCLE: cyclic scalar denotation".into());
        }
        cursor = graph.get(cursor).ok_or("E_DENOTE_UNKNOWN: missing scalar target")?;
    }
}

fn alias_name(name: &str) -> bool {
    name.len() <= 64 && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(name, "Int" | "Integer" | "Bool" | "Boolean" | "String" | "Float" |
            "Double" | "Array" | "Pair" | "Tuple" | "Record" | "Map" | "Option" | "Result" |
            "Future" | "Task" | "ActorRef" | "RawPointer" | "Storage" | "Mutex")
}

pub(super) fn parse(mut p: Parser<'_>) -> Result<Program, String> {
    let mut graph = BTreeMap::new();
    while p.take(Token::Word("denote"))? {
        p.expect(Token::Word("type"))?;
        if graph.len() == MAX_ALIASES {
            return Err("E_DENOTE_LIMIT: alias count exceeds 64".into());
        }
        let name = p.name()?;
        if !alias_name(&name) { return Err("E_DENOTE_NAME: unsupported alias identifier".into()); }
        p.expect(Token::Punct(b'='))?;
        let target = p.name()?;
        p.expect(Token::Punct(b';'))?;
        if graph.insert(name, target).is_some() {
            return Err("E_DENOTE_DUPLICATE: duplicate scalar alias".into());
        }
    }
    // Resolve every declared alias, including unused aliases. Do not default.
    for name in graph.keys() { resolve(&graph, name)?; }
    p.expect(Token::Word("pub"))?;
    p.expect(Token::Word("fnc"))?;
    p.expect(Token::Word("main"))?;
    p.expect(Token::Punct(b'('))?;
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b':'))?;
    p.expect(Token::Word("int"))?;
    p.expect(Token::Punct(b'{'))?;
    if !p.take(Token::Word("const"))? { return Err(UNSUPPORTED.into()); }
    let annotation = p.name()?;
    if !graph.contains_key(&annotation) { return Err("E_DENOTE_UNKNOWN: expected declared scalar alias".into()); }
    let ty = resolve(&graph, &annotation)?;
    let local = p.name()?;
    if !local.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !local.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || is_java_v1_reserved_parameter_name(&local)
        || matches!(local.as_str(), "int" | "bool" | "main" | "denote" | "sync" | "task" | "seq") {
        return Err("E_DENOTE_BINDING: unsupported local identifier".into());
    }
    p.expect(Token::Punct(b'='))?;
    let (is_bool, value) = p.aggregate_literal_field()?;
    if is_bool != (ty == Scalar::Bool) { return Err("E_DENOTE_TYPE: initializer type mismatch".into()); }
    p.expect(Token::Punct(b';'))?;
    let result = match ty {
        Scalar::Int => {
            p.expect(Token::Word("return"))?;
            if p.name()? != local { return Err("E_DENOTE_BINDING: return requires the admitted local".into()); }
            p.expect(Token::Punct(b';'))?;
            Expr::Local(0)
        }
        Scalar::Bool => {
            p.expect(Token::Word("if"))?;
            if p.name()? != local { return Err("E_DENOTE_BINDING: condition requires the admitted local".into()); }
            p.expect(Token::Word("then"))?;
            p.expect(Token::Word("return"))?;
            let (yes_bool, yes) = p.aggregate_literal_field()?;
            p.expect(Token::Punct(b';'))?;
            p.expect(Token::Word("fi"))?;
            p.expect(Token::Word("return"))?;
            let (no_bool, no) = p.aggregate_literal_field()?;
            p.expect(Token::Punct(b';'))?;
            if yes_bool || no_bool { return Err("E_DENOTE_TYPE: int result required".into()); }
            Expr::Choose(Box::new(Expr::Local(0)), Box::new(Expr::Literal(yes)), Box::new(Expr::Literal(no)))
        }
    };
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    // Only now lower checked bools to their physical 0/1 representation.
    Ok(Program { parameters: vec![], locals: vec![Expr::Literal(value)], result, trace_steps: vec![] })
}
