//! Diagnostic-only straight-line unary client. Never authorizes codegen.
use super::{
    Parser,
    Token::{End, Number, Punct as P, Word as W},
};
use std::collections::{HashMap, HashSet};
const CFG: &str = "E_PROTOCOL_CFG_UNSUPPORTED";
const STATE: &str = "E_PROTOCOL_STATE";
const HEADER: &str = "E_PROTOCOL_HEADER_MISMATCH";
const AFFINE: &str = "E_PROTOCOL_AFFINE_HANDLE";
const REPLY: &str = "E_PROTOCOL_REPLY_REQUIRED";
const INCOMPLETE: &str = "E_PROTOCOL_TERMINAL_INCOMPLETE";
const LIMIT: &str = "E_PROTOCOL_BUDGET";

fn inventory(p: &mut Parser<'_>) -> Result<HashSet<String>, String> {
    let mut s = HashSet::new();
    loop {
        if !s.insert(p.name()?) {
            return Err(HEADER.into());
        }
        if s.len() > 256 {
            return Err(LIMIT.into());
        }
        if !p.take(P(b','))? {
            return Ok(s);
        }
    }
}
fn fresh(used: &mut HashSet<String>, id: &str) -> Result<(), String> {
    if id == "_" || !used.insert(id.to_owned()) {
        return Err(AFFINE.into());
    }
    if used.len() > 4096 {
        return Err(LIMIT.into());
    }
    Ok(())
}

pub(super) fn denial(p: &mut Parser<'_>) -> String {
    let code = match check(p) {
        Ok(()) => "E_PROTOCOL_RUNTIME_UNSUPPORTED".to_string(),
        Err(e) if e.starts_with("E_PROTOCOL_") => e,
        Err(e) => format!("{CFG}: {e}"),
    };
    format!("DECL_KIND_UNSUPPORTED: {code}: unary protocol client cannot be emitted")
}
fn check(p: &mut Parser<'_>) -> Result<(), String> {
    p.protocol_client = true;
    p.expect(W("protocol"))?;
    let protocol = p.name()?;
    let header = if p.take(W("sends"))? {
        let sends = inventory(p)?;
        p.expect(W("receives"))?;
        Some((sends, inventory(p)?))
    } else {
        None
    };
    p.expect(W("as"))?;
    if !p.take(W("initial"))? {
        return Ok(());
    }
    let initial = p.name()?;
    let mut states = HashSet::new();
    let mut terminal = HashSet::new();
    let mut edges = HashMap::new();
    while !p.take(W("end"))? {
        let legacy = p.take(W("terminal"))?;
        p.expect(W("state"))?;
        let state = p.name()?;
        if !states.insert(state.clone()) {
            return Err(STATE.into());
        }
        if states.len() > 64 {
            return Err(LIMIT.into());
        }
        if legacy {
            terminal.insert(state);
            continue;
        }
        p.expect(W("as"))?;
        if p.take(W("terminal"))? {
            if !p.take(W("end"))? {
                return Err(STATE.into());
            }
            terminal.insert(state);
            continue;
        }
        if p.current != W("on") {
            return Err(STATE.into());
        }
        while p.take(W("on"))? {
            let message = p.name()?;
            p.expect(W("->"))?;
            let dest = p.name()?;
            p.expect(W("replies"))?;
            if edges
                .insert((state.clone(), message), (dest, p.name()?))
                .is_some()
            {
                return Err(STATE.into());
            }
            if edges.len() > 256 {
                return Err(LIMIT.into());
            }
        }
        if !p.take(W("end"))? {
            return Err(STATE.into());
        }
    }
    if terminal.is_empty()
        || !states.contains(&initial)
        || terminal.contains(&initial)
        || edges.values().any(|(to, _)| !states.contains(to))
    {
        return Err(STATE.into());
    }
    if let Some((sends, receives)) = header
        && (sends != edges.keys().map(|(_, m)| m.clone()).collect::<HashSet<_>>()
            || receives
                != edges
                    .values()
                    .map(|(_, r)| r.clone())
                    .collect::<HashSet<_>>())
    {
        return Err(HEADER.into());
    }
    if p.current == End {
        return Ok(());
    }
    p.expect(W("define"))?;
    p.expect(W("actor"))?;
    let actor = p.name()?;
    p.expect(W("implements"))?;
    if p.name()? != protocol {
        return Err(CFG.into());
    }
    for t in [
        W("as"),
        W("end"),
        W("pub"),
        W("fnc"),
        W("main"),
        P(b'('),
        P(b')'),
    ] {
        p.expect(t)?;
    }
    if !p.take(P(b':'))? {
        p.expect(W("->"))?;
    }
    p.expect(W("int"))?;
    p.expect(P(b'{'))?;
    let mut used = HashSet::new();
    let mut live = HashMap::<String, String>::new();
    let mut pending = HashMap::<String, (String, String)>::new();
    while !p.take(W("return"))? {
        if !p.take(W("val"))? {
            let owner = p.name()?;
            if !used.contains(&owner) {
                return Err(CFG.into());
            }
            for t in [P(b'.'), W("complete_protocol"), P(b'('), P(b')'), P(b';')] {
                p.expect(t)?;
            }
            let state = live.remove(&owner).ok_or(AFFINE)?;
            if !terminal.contains(&state) {
                return Err(INCOMPLETE.into());
            }
            continue;
        }
        if p.take(P(b'('))? {
            let reply = p.name()?;
            if reply != "_" {
                fresh(&mut used, &reply)?;
            }
            let annotation = if p.take(P(b':'))? {
                Some(p.name()?)
            } else {
                None
            };
            p.expect(P(b','))?;
            let next = p.name()?;
            fresh(&mut used, &next)?;
            p.expect(P(b')'))?;
            p.expect(P(b'='))?;
            p.expect(W("await"))?;
            let (dest, expected) = pending.remove(&p.name()?).ok_or(REPLY)?;
            if !p.take(P(b'?'))? {
                return Err(REPLY.into());
            }
            p.expect(P(b';'))?;
            if annotation.is_some_and(|a| a != expected) {
                return Err("E_PROTOCOL_REPLY_MISMATCH".into());
            }
            live.insert(next, dest);
            continue;
        }
        let binding = p.name()?;
        fresh(&mut used, &binding)?;
        p.expect(P(b'='))?;
        if p.take(W("await"))? {
            p.expect(W("spawn"))?;
            if p.name()? != actor {
                return Err(CFG.into());
            }
            for t in [P(b'('), P(b')'), P(b';')] {
                p.expect(t)?;
            }
            live.insert(binding, initial.clone());
            continue;
        }
        let owner = p.name()?;
        p.expect(P(b'.'))?;
        p.expect(W("call"))?;
        p.expect(P(b'('))?;
        let message = p.name()?;
        for t in [P(b'('), P(b')'), P(b')'), P(b';')] {
            p.expect(t)?;
        }
        let state = live.remove(&owner).ok_or(AFFINE)?;
        let edge = edges
            .get(&(state, message))
            .ok_or("E_PROTOCOL_ILLEGAL_MESSAGE_STATE")?;
        pending.insert(binding, edge.clone());
    }
    if !pending.is_empty() {
        return Err(REPLY.into());
    }
    if !live.is_empty() {
        return Err(INCOMPLETE.into());
    }
    if !matches!(p.current, Number(_)) {
        return Err(CFG.into());
    }
    p.next()?;
    p.expect(P(b';'))?;
    p.expect(P(b'}'))?;
    if p.current != End {
        return Err(CFG.into());
    }
    Ok(())
}
