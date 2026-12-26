//! Narrow, complete scalar helper inventory admission. The existing typed
//! helper compiler still verifies each body, arity and runtime expression.
//! No reordering for effects, contracts, locals, imports or other profiles.
use super::{Parser, Program, Token, quantity_scalar};
use std::collections::{BTreeMap, BTreeSet};
struct Decl<'a> {
    source: &'a str,
    calls: BTreeSet<&'a str>,
    params: BTreeSet<&'a str>,
}

fn scan(text: &str) -> Result<Option<BTreeMap<&str, Decl<'_>>>, String> {
    let mut p = Parser::new(text)?;
    let mut declarations = BTreeMap::new();
    let mut tokens = 0usize;
    // Only ordinary ASCII identifiers in this isolated scalar pilot.
    let name_ok = |s: &str| {
        !s.is_empty()
            && s.as_bytes()[0].is_ascii_lowercase()
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    while p.current != Token::End {
        let first = match p.current {
            Token::Word("pub") => "pub",
            Token::Word("fnc") => "fnc",
            _ => return Ok(None),
        };
        let start = p
            .pos
            .checked_sub(first.len())
            .ok_or("E_REFINEMENT_CALL: invalid declaration span")?;
        let public = p.take(Token::Word("pub"))?;
        if !p.take(Token::Word("fnc"))? {
            return Ok(None);
        }
        let name = match p.current {
            Token::Word(n) if name_ok(n) => n,
            _ => return Ok(None),
        };
        p.next()?;
        if (name == "main") != public || !p.take(Token::Punct(b'('))? {
            return Ok(None);
        }
        let mut params = BTreeSet::new();
        if !p.take(Token::Punct(b')'))? {
            loop {
                if name == "main" || params.len() >= 8 || !p.take(Token::Word("int"))? {
                    return Ok(None);
                }
                let param = match p.current {
                    Token::Word(n) if name_ok(n) => n,
                    _ => return Ok(None),
                };
                p.next()?;
                if !params.insert(param) {
                    return Err("E_UNIT_BINDING: duplicate parameter".into());
                }
                if p.take(Token::Punct(b')'))? {
                    break;
                }
                if !p.take(Token::Punct(b','))? {
                    return Ok(None);
                }
            }
        }
        if !p.take(Token::Punct(b':'))?
            || !p.take(Token::Word("int"))?
            || !p.take(Token::Punct(b'{'))?
            || !p.take(Token::Word("return"))?
        {
            return Ok(None);
        }
        let mut calls = BTreeSet::new();
        let mut depth = 0usize;
        while p.current != Token::Punct(b';') {
            // The ordinary return parser owns literal-Boolean ternaries.
            // Do not lex '?' as part of a helper name or call.
            if matches!(p.current, Token::Word("true" | "false")) && p.next_significant_is(b'?') {
                return Ok(None);
            }
            tokens += 1;
            if tokens > 4096 {
                return Err("E_REFINEMENT_CALL: scalar inventory budget".into());
            }
            match p.current {
                // These two builtins are not edges in the helper graph.
                // Leave '(' for the ordinary depth accounting below.
                Token::Word("Integer") => {
                    if tokens > 4094 {
                        return Err("E_REFINEMENT_CALL: scalar inventory budget".into());
                    }
                    tokens += 2;
                    p.next()?;
                    if !p.take(Token::Punct(b'.'))?
                        || !matches!(p.current, Token::Word("rem" | "mod"))
                    {
                        return Ok(None);
                    }
                    p.next()?;
                    if p.current != Token::Punct(b'(') {
                        return Ok(None);
                    }
                    continue;
                }
                Token::Word(n) if name_ok(n) => {
                    p.next()?;
                    if p.current == Token::Punct(b'(') {
                        calls.insert(n);
                    } else if !params.contains(n) {
                        return Ok(None);
                    }
                    continue;
                }
                Token::Number(n) if n.bytes().all(|c| c.is_ascii_digit() || c == b'_') => {}
                Token::Punct(b'(') => {
                    depth += 1;
                    if depth > 128 {
                        return Err("E_REFINEMENT_CALL: scalar expression depth".into());
                    }
                }
                Token::Punct(b')') => {
                    if depth == 0 {
                        return Ok(None);
                    }
                    depth -= 1;
                }
                Token::Punct(b'+' | b'-' | b'*' | b'/' | b',') => {}
                _ => return Ok(None),
            }
            p.next()?;
        }
        if depth != 0 {
            return Ok(None);
        }
        p.next()?;
        if p.current != Token::Punct(b'}') {
            return Ok(None);
        }
        let end = p.pos;
        let source = text
            .get(start..end)
            .ok_or("E_REFINEMENT_CALL: invalid declaration span")?;
        p.next()?;
        if declarations
            .insert(
                name,
                Decl {
                    source,
                    calls,
                    params,
                },
            )
            .is_some()
        {
            return Err("E_UNIT_BINDING: duplicate helper".into());
        }
        if declarations.len() > 17 {
            return Err("E_REFINEMENT_CALL: helper limit".into());
        }
    }
    if declarations.len() < 2 || !declarations.contains_key("main") {
        return Ok(None);
    }
    Ok(Some(declarations))
}
fn order(declarations: &BTreeMap<&str, Decl<'_>>) -> Result<Option<String>, String> {
    for d in declarations.values() {
        if d.params.iter().any(|p| declarations.contains_key(p)) {
            return Err("E_UNIT_BINDING: parameter shadows helper".into());
        }
        if d.calls
            .iter()
            .any(|n| *n == "main" || !declarations.contains_key(n))
        {
            return Err("E_REFINEMENT_CALL: unknown or entry helper".into());
        }
    }
    // Preserve existing behavior for unrelated declarations: this new lane
    // admits only a complete reachable scalar DAG.
    let mut reached = BTreeSet::new();
    let mut pending = vec!["main"];
    while let Some(n) = pending.pop() {
        if reached.insert(n) {
            pending.extend(declarations[n].calls.iter().copied());
        }
    }
    if reached.len() != declarations.len() {
        return Ok(None);
    }
    let mut done = BTreeSet::new();
    let mut source = String::new();
    while done.len() < declarations.len() {
        let next = declarations
            .iter()
            .find(|(n, d)| !done.contains(*n) && d.calls.is_subset(&done));
        let Some((&n, d)) = next else {
            return Err("E_REFINEMENT_CALL: recursive helper dependency".into());
        };
        source.push_str(d.source);
        source.push('\n');
        done.insert(n);
    }
    Ok(Some(source))
}
pub(super) fn admit(text: &str) -> Option<Result<Program, String>> {
    let declarations = match scan(text) {
        Ok(Some(d)) => d,
        Ok(None) => return None,
        Err(e) => return Some(Err(e)),
    };
    let source = match order(&declarations) {
        Ok(Some(s)) => s,
        Ok(None) => return None,
        Err(e) => return Some(Err(e)),
    };
    Some(Parser::new(&source).and_then(quantity_scalar::parse_plain_helpers))
}

#[cfg(test)]
mod production_order_refinement {
    use super::*;
    #[test]
    fn exhaustive_four_vertex_order_matches_independent_closure() {
        let names = ["a", "b", "c", "main"];
        let (mut accepted, mut fallback, mut rejected) = (0u32, 0u32, 0u32);
        for bits in 0u32..(1 << 16) {
            let mut graph = [[false; 4]; 4];
            let mut declarations = BTreeMap::new();
            for i in 0..4 {
                let mut calls = BTreeSet::new();
                for j in 0..4 {
                    graph[i][j] = bits & (1 << (i * 4 + j)) != 0;
                    if graph[i][j] {
                        calls.insert(names[j]);
                    }
                }
                declarations.insert(
                    names[i],
                    Decl {
                        source: names[i],
                        calls,
                        params: BTreeSet::new(),
                    },
                );
            }
            let mut closure = graph;
            for k in 0..4 {
                for i in 0..4 {
                    for j in 0..4 {
                        closure[i][j] = closure[i][j] || (closure[i][k] && closure[k][j]);
                    }
                }
            }
            let result = order(&declarations);
            if (0..4).any(|i| graph[i][3]) {
                assert!(result.is_err(), "entry edge {bits}");
                rejected += 1;
            } else if (0..3).any(|i| !closure[3][i]) {
                assert!(matches!(result, Ok(None)), "fallback {bits}");
                fallback += 1;
            } else if (0..4).any(|i| closure[i][i]) {
                assert!(result.is_err(), "cycle {bits}");
                rejected += 1;
            } else {
                let sequence = result.unwrap().unwrap();
                let ordered: Vec<_> = sequence.lines().collect();
                assert_eq!(ordered.len(), 4);
                assert_eq!(ordered.iter().copied().collect::<BTreeSet<_>>().len(), 4);
                let rank = |i: usize| ordered.iter().position(|n| *n == names[i]).unwrap();
                assert_eq!(rank(3), 3);
                for (i, row) in graph.iter().enumerate() {
                    for (j, &edge) in row.iter().enumerate() {
                        if edge {
                            assert!(rank(j) < rank(i), "dependency order {bits}");
                        }
                    }
                }
                accepted += 1;
            }
        }
        assert_eq!(accepted + fallback + rejected, 65536);
        assert!(accepted > 0 && fallback > 0 && rejected > 0);
        println!(
            "PRODUCTION_ORDER_REFINEMENT cases=65536 accepted={accepted} fallback={fallback} rejected={rejected}"
        );
    }
}

#[cfg(test)]
mod production_order_five_vertices {
    use super::*;
    #[test]
    fn exhaustive_five_vertex_no_entry_edge_correspondence() {
        let names = ["a", "b", "c", "d", "main"];
        let (mut admitted, mut fallback, mut denied) = (0u32, 0u32, 0u32);
        for bits in 0u32..(1 << 20) {
            let mut graph = [[false; 5]; 5];
            let mut decls = BTreeMap::new();
            for i in 0..5 {
                let mut calls = BTreeSet::new();
                for j in 0..4 {
                    graph[i][j] = bits & (1 << (4 * i + j)) != 0;
                    if graph[i][j] {
                        calls.insert(names[j]);
                    }
                }
                decls.insert(
                    names[i],
                    Decl {
                        source: names[i],
                        calls,
                        params: BTreeSet::new(),
                    },
                );
            }
            // Independent bitset closure, with no production ordering logic.
            let mut closure = [0u8; 5];
            for (i, row) in graph.iter().enumerate() {
                for (j, &edge) in row.iter().enumerate() {
                    if edge {
                        closure[i] |= 1 << j;
                    }
                }
            }
            for k in 0..5 {
                for i in 0..5 {
                    if closure[i] & (1 << k) != 0 {
                        closure[i] |= closure[k];
                    }
                }
            }
            let result = order(&decls);
            if closure[4] & 15 != 15 {
                assert!(matches!(result, Ok(None)), "unreachable graph {bits}");
                fallback += 1;
            } else if (0..5).any(|i| closure[i] & (1 << i) != 0) {
                assert!(result.is_err(), "cycle {bits}");
                denied += 1;
            } else {
                let text = result.unwrap().unwrap();
                let sequence: Vec<_> = text.lines().collect();
                assert_eq!(sequence.len(), 5);
                let mut rank = [usize::MAX; 5];
                for (pos, name) in sequence.iter().enumerate() {
                    let i = names.iter().position(|n| n == name).unwrap();
                    assert_eq!(rank[i], usize::MAX);
                    rank[i] = pos;
                }
                assert_eq!(rank[4], 4);
                for (i, row) in graph.iter().enumerate() {
                    for (j, &edge) in row.iter().enumerate() {
                        if edge {
                            assert!(rank[j] < rank[i], "order {bits}");
                        }
                    }
                }
                admitted += 1;
            }
        }
        assert_eq!(admitted + fallback + denied, 1048576);
        assert!(admitted > 0 && fallback > 0 && denied > 0);
        println!(
            "PRODUCTION_ORDER_FIVE cases=1048576 admitted={admitted} fallback={fallback} denied={denied}"
        );
    }
}

#[cfg(test)]
mod numeric_helper_order {
    use super::super::parse;

    #[test]
    fn order_preserves_checked_integer_operations() {
        let entry = "pub fnc main():int{return calc(-7,3);}";
        for expr in [
            "x / y",
            "Integer.rem(x,y)",
            "Integer /* comment */ . mod(x,y)",
            "Integer.rem(x / y, Integer.mod(y,2))",
        ] {
            let helper = format!("fnc calc(int x,int y):int{{return {expr};}}");
            let direct = parse(&format!("{helper} {entry}")).unwrap();
            assert_eq!(parse(&format!("{entry} {helper}")).unwrap(), direct);
        }
    }

    #[test]
    fn numeric_inventory_still_rejects_invalid_helpers() {
        let entry = "pub fnc main():int{return calc(7);}";
        for helper in [
            "pub fnc calc(int x):int{return x / 3;}",
            "fnc calc(int x):int{return Integer.rem(x);}",
            "fnc calc(int x):int{return Integer.unknown(x,2);}",
            "fnc calc(int x):int{return Integer.mod(missing(x),2);}",
            "fnc calc(int x):int{return Integer.rem(calc(x),2);}",
            "fnc calc(int x):int{return x / ;}",
        ] {
            assert!(parse(&format!("{entry} {helper}")).is_err(), "{helper}");
        }
    }
}
