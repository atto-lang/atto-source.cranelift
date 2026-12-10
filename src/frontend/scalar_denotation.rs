//! Closed, typed denotation pilot: validate the complete source before lowering.
use super::{Expr, Parser, Program, Token, is_java_v1_reserved_parameter_name};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ALIASES: usize = 64;
const UNSUPPORTED: &str = "E_SCALAR_ALIAS_UNSUPPORTED: expected closed scalar denotation guest";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scalar {
    Int,
    Bool,
}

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
        cursor = graph
            .get(cursor)
            .ok_or("E_DENOTE_UNKNOWN: missing scalar target")?;
    }
}

fn alias_name(name: &str) -> bool {
    name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(
            name,
            "Int"
                | "Integer"
                | "Bool"
                | "Boolean"
                | "String"
                | "Float"
                | "Double"
                | "Array"
                | "Pair"
                | "Tuple"
                | "Record"
                | "Map"
                | "Option"
                | "Result"
                | "Future"
                | "Task"
                | "ActorRef"
                | "RawPointer"
                | "Storage"
                | "Mutex"
        )
}

pub(super) fn parse(mut p: Parser<'_>) -> Result<Program, String> {
    let mut graph = BTreeMap::new();
    while p.take(Token::Word("denote"))? {
        p.expect(Token::Word("type"))?;
        if graph.len() == MAX_ALIASES {
            return Err("E_DENOTE_LIMIT: alias count exceeds 64".into());
        }
        let name = p.name()?;
        if !alias_name(&name) {
            return Err("E_DENOTE_NAME: unsupported alias identifier".into());
        }
        p.expect(Token::Punct(b'='))?;
        let target = p.name()?;
        p.expect(Token::Punct(b';'))?;
        if graph.insert(name, target).is_some() {
            return Err("E_DENOTE_DUPLICATE: duplicate scalar alias".into());
        }
    }
    // Resolve every declared alias, including unused aliases. Do not default.
    for name in graph.keys() {
        resolve(&graph, name)?;
    }
    p.expect(Token::Word("pub"))?;
    p.expect(Token::Word("fnc"))?;
    p.expect(Token::Word("main"))?;
    p.expect(Token::Punct(b'('))?;
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b':'))?;
    p.expect(Token::Word("int"))?;
    p.expect(Token::Punct(b'{'))?;
    if !p.take(Token::Word("const"))? {
        return Err(UNSUPPORTED.into());
    }
    let annotation = p.name()?;
    if !graph.contains_key(&annotation) {
        return Err("E_DENOTE_UNKNOWN: expected declared scalar alias".into());
    }
    let ty = resolve(&graph, &annotation)?;
    let local = p.name()?;
    if !local.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || is_java_v1_reserved_parameter_name(&local)
        || matches!(
            local.as_str(),
            "int" | "bool" | "main" | "denote" | "sync" | "task" | "seq"
        )
    {
        return Err("E_DENOTE_BINDING: unsupported local identifier".into());
    }
    p.expect(Token::Punct(b'='))?;
    let (is_bool, value) = p.aggregate_literal_field()?;
    if is_bool != (ty == Scalar::Bool) {
        return Err("E_DENOTE_TYPE: initializer type mismatch".into());
    }
    p.expect(Token::Punct(b';'))?;
    let result = match ty {
        Scalar::Int => {
            p.expect(Token::Word("return"))?;
            if p.name()? != local {
                return Err("E_DENOTE_BINDING: return requires the admitted local".into());
            }
            p.expect(Token::Punct(b';'))?;
            Expr::Local(0)
        }
        Scalar::Bool => {
            p.expect(Token::Word("if"))?;
            if p.name()? != local {
                return Err("E_DENOTE_BINDING: condition requires the admitted local".into());
            }
            p.expect(Token::Word("then"))?;
            p.expect(Token::Word("return"))?;
            let (yes_bool, yes) = p.aggregate_literal_field()?;
            p.expect(Token::Punct(b';'))?;
            p.expect(Token::Word("fi"))?;
            p.expect(Token::Word("return"))?;
            let (no_bool, no) = p.aggregate_literal_field()?;
            p.expect(Token::Punct(b';'))?;
            if yes_bool || no_bool {
                return Err("E_DENOTE_TYPE: int result required".into());
            }
            Expr::Choose(
                Box::new(Expr::Local(0)),
                Box::new(Expr::Literal(yes)),
                Box::new(Expr::Literal(no)),
            )
        }
    };
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    // Only now lower checked bools to their physical 0/1 representation.
    Ok(Program {
        parameters: vec![],
        locals: vec![Expr::Literal(value)],
        result,
        trace_steps: vec![],
    })
}

#[cfg(test)]
mod resolver_census {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Outcome {
        Int,
        Bool,
        Missing,
        Cycle,
    }

    fn actual(graph: &BTreeMap<String, String>, root: &str) -> Outcome {
        match resolve(graph, root) {
            Ok(Scalar::Int) => Outcome::Int,
            Ok(Scalar::Bool) => Outcome::Bool,
            Err(e) if e.starts_with("E_DENOTE_UNKNOWN:") => Outcome::Missing,
            Err(e) if e.starts_with("E_DENOTE_CYCLE:") => Outcome::Cycle,
            Err(e) => panic!("unexpected resolution error: {e}"),
        }
    }

    #[test]
    fn all_functional_graphs_through_five_aliases() {
        let mut graphs = 0usize;
        let mut roots = 0usize;
        let mut counts = [0usize; 4];
        for n in 1usize..=5 {
            let names: Vec<String> = (0..n).map(|i| format!("Alias{i}")).collect();
            let mut targets = names.clone();
            targets.extend(["int".into(), "bool".into(), "Missing".into()]);
            let radix = targets.len();
            for mut code in 0..radix.pow(n as u32) {
                let edges: Vec<usize> = (0..n)
                    .map(|_| {
                        let edge = code % radix;
                        code /= radix;
                        edge
                    })
                    .collect();
                let graph: BTreeMap<String, String> = names
                    .iter()
                    .cloned()
                    .zip(edges.iter().map(|&j| targets[j].clone()))
                    .collect();
                // Independent oracle: propagate known terminal types backwards
                // from leaves, simultaneously. After n rounds any unresolved
                // vertex in a finite functional graph must reach a cycle.
                let mut labels = vec![None; n + 3];
                labels[n] = Some(Outcome::Int);
                labels[n + 1] = Some(Outcome::Bool);
                labels[n + 2] = Some(Outcome::Missing);
                for _ in 0..n {
                    let before = labels.clone();
                    for i in 0..n {
                        labels[i] = before[edges[i]];
                    }
                }
                for i in 0..n {
                    let got = actual(&graph, &names[i]);
                    assert_eq!(
                        got,
                        labels[i].unwrap_or(Outcome::Cycle),
                        "edges={edges:?} root={i}"
                    );
                    counts[match got {
                        Outcome::Int => 0,
                        Outcome::Bool => 1,
                        Outcome::Cycle => 2,
                        Outcome::Missing => 3,
                    }] += 1;
                    roots += 1;
                }
                graphs += 1;
            }
        }
        assert_eq!(
            (graphs, roots, counts),
            (35414, 174146, [37955, 37955, 60281, 37955])
        );
        println!("ALIAS_GRAPH_CENSUS_PASS graphs={graphs} roots={roots} counts={counts:?}");
    }

    #[test]
    fn longest_chain_cycle_and_alias_cap() {
        let mut graph = BTreeMap::new();
        for i in 0..64 {
            graph.insert(
                format!("Alias{i}"),
                if i == 63 {
                    "int".into()
                } else {
                    format!("Alias{}", i + 1)
                },
            );
        }
        assert_eq!(actual(&graph, "Alias0"), Outcome::Int);
        graph.insert("Alias63".into(), "bool".into());
        assert_eq!(actual(&graph, "Alias0"), Outcome::Bool);
        graph.insert("Alias63".into(), "Alias0".into());
        assert_eq!(actual(&graph, "Alias0"), Outcome::Cycle);
        graph.insert("Alias63".into(), "Missing".into());
        assert_eq!(actual(&graph, "Alias0"), Outcome::Missing);
        let declarations: String = (0..64)
            .map(|i| {
                let target = if i == 63 {
                    "int".into()
                } else {
                    format!("Alias{}", i + 1)
                };
                format!("denote type Alias{i} = {target}; ")
            })
            .collect::<Vec<_>>()
            .join("");
        let body = "pub fnc main(): int { const Alias0 item = 42; return item; }";
        assert!(
            super::super::parse(&format!("{declarations}{body}")).is_ok(),
            "64 aliases must be admitted"
        );
        let rejected =
            super::super::parse(&format!("{declarations}denote type Extra = int; {body}"));
        assert!(
            rejected
                .err()
                .expect("65 aliases must reject")
                .starts_with("E_DENOTE_LIMIT:")
        );
    }
}
