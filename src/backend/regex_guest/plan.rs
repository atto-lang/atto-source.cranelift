//! Closed regular-language frontend adapted from atto-source.rs #2399.
//! Produce a checked deterministic plan without emitting any target code.
mod lexer;
use lexer::{Tok, Token};
use std::collections::{BTreeMap, BTreeSet};
type R<T> = Result<T, &'static str>;
const BAD: &str = "E_REGEX_SYNTAX";
const LIMIT: &str = "E_REGEX_BUDGET";

enum Re {
    Set(Vec<(u32, u32)>, bool),
    Seq(Vec<Re>),
    Alt(Vec<Re>),
    Repeat(Box<Re>, usize, Option<usize>),
}
struct Reader {
    cs: Vec<char>,
    i: usize,
}
impl Reader {
    fn eat(&mut self, c: char) -> bool {
        if self.cs.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn next(&mut self) -> R<char> {
        let c = *self.cs.get(self.i).ok_or(BAD)?;
        self.i += 1;
        Ok(c)
    }
    fn number(&mut self) -> R<usize> {
        let start = self.i;
        let mut n = 0;
        while let Some(d) = self.cs.get(self.i).and_then(|c| c.to_digit(10)) {
            n = n * 10 + d as usize;
            if n > 128 {
                return Err(LIMIT);
            }
            self.i += 1;
        }
        if start == self.i { Err(BAD) } else { Ok(n) }
    }
    fn read(&mut self, depth: usize) -> R<Re> {
        if depth > 24 {
            return Err(LIMIT);
        }
        let mut alts = vec![];
        loop {
            let mut parts = vec![];
            while !matches!(self.cs.get(self.i), None | Some(')' | '|')) {
                let c = self.next()?;
                let mut atom = match c {
                    '(' => {
                        if self.eat('?') && !self.eat(':') {
                            return Err("E_REGEX_UNSUPPORTED");
                        }
                        let body = self.read(depth + 1)?;
                        if !self.eat(')') {
                            return Err(BAD);
                        }
                        body
                    }
                    '[' => {
                        let neg = self.eat('^');
                        let mut ranges = vec![];
                        while !self.eat(']') {
                            let a = self.next()?;
                            if a == '\\' {
                                return Err("E_REGEX_UNSUPPORTED");
                            }
                            let b = if self.cs.get(self.i) == Some(&'-')
                                && self.cs.get(self.i + 1) != Some(&']')
                            {
                                self.i += 1;
                                self.next()?
                            } else {
                                a
                            };
                            if a > b || b == '\\' {
                                return Err(BAD);
                            }
                            ranges.push((a as u32, b as u32));
                        }
                        if ranges.is_empty() {
                            return Err(BAD);
                        }
                        Re::Set(ranges, neg)
                    }
                    '.' => Re::Set(vec![(10, 10), (13, 13)], true),
                    '\\' => match self.next()? {
                        'd' => Re::Set(vec![(48, 57)], false),
                        v if v.is_ascii_punctuation() => Re::Set(vec![(v as u32, v as u32)], false),
                        _ => return Err("E_REGEX_UNSUPPORTED"),
                    },
                    '^' | '$' | '*' | '+' | '?' | '{' | '}' => return Err(BAD),
                    v => Re::Set(vec![(v as u32, v as u32)], false),
                };
                let rep = if self.eat('*') {
                    Some((0, None))
                } else if self.eat('+') {
                    Some((1, None))
                } else if self.eat('?') {
                    Some((0, Some(1)))
                } else if self.eat('{') {
                    let n = self.number()?;
                    let end = if self.eat(',') {
                        if self.cs.get(self.i) == Some(&'}') {
                            None
                        } else {
                            Some(self.number()?)
                        }
                    } else {
                        Some(n)
                    };
                    if !self.eat('}') || end.is_some_and(|e| e < n) {
                        return Err(BAD);
                    }
                    Some((n, end))
                } else {
                    None
                };
                if let Some((lo, hi)) = rep {
                    self.eat('?');
                    atom = Re::Repeat(Box::new(atom), lo, hi);
                }
                parts.push(atom);
            }
            alts.push(Re::Seq(parts));
            if !self.eat('|') {
                break;
            }
        }
        Ok(Re::Alt(alts))
    }
}
/// Scalar ranges, whether they are negated, and the destination node.
type Edge = (Vec<(u32, u32)>, bool, usize);
#[derive(Default)]
struct State {
    eps: Vec<usize>,
    edge: Option<Edge>,
    accept: Option<usize>,
}
#[derive(Default)]
struct Graph {
    nodes: Vec<State>,
    cuts: BTreeSet<u32>,
}
impl Graph {
    fn node(&mut self) -> R<usize> {
        if self.nodes.len() >= 512 {
            return Err(LIMIT);
        }
        self.nodes.push(State::default());
        Ok(self.nodes.len() - 1)
    }
    fn link(&mut self, r: &Re, a: usize, b: usize) -> R<()> {
        match r {
            Re::Set(ranges, neg) => {
                for &(l, h) in ranges {
                    self.cuts.insert(l);
                    if h < 0x10ffff {
                        self.cuts.insert(h + 1);
                    }
                }
                let start = self.node()?;
                self.nodes[a].eps.push(start);
                self.nodes[start].edge = Some((ranges.clone(), *neg, b));
            }
            Re::Seq(parts) => {
                let mut at = a;
                for p in parts {
                    let dest = self.node()?;
                    self.link(p, at, dest)?;
                    at = dest;
                }
                self.nodes[at].eps.push(b);
            }
            Re::Alt(parts) => {
                for p in parts {
                    self.link(p, a, b)?;
                }
            }
            Re::Repeat(p, min, max) => {
                // A loop must never return to a shared arm/alternation entry.
                // Otherwise 1* followed by a sibling 2 would also accept 12.
                let mut at = self.node()?;
                self.nodes[a].eps.push(at);
                for _ in 0..*min {
                    let d = self.node()?;
                    self.link(p, at, d)?;
                    at = d;
                }
                self.nodes[at].eps.push(b);
                if let Some(max) = max {
                    for _ in *min..*max {
                        let d = self.node()?;
                        self.link(p, at, d)?;
                        at = d;
                        self.nodes[at].eps.push(b);
                    }
                } else {
                    let d = self.node()?;
                    self.link(p, at, d)?;
                    self.nodes[d].eps.push(at);
                }
            }
        }
        Ok(())
    }
    fn close(&self, mut todo: Vec<usize>, work: &mut usize) -> R<Vec<usize>> {
        let mut seen = BTreeSet::new();
        while let Some(q) = todo.pop() {
            *work = work.checked_sub(1).ok_or(LIMIT)?;
            if seen.insert(q) {
                todo.extend(&self.nodes[q].eps);
            }
        }
        Ok(seen.into_iter().collect())
    }
    fn dfa(&self, values: &[u64], fallback: Option<u64>, first: bool) -> R<Dfa> {
        let mut work = 1_000_000usize;
        let mut cuts: Vec<_> = self
            .cuts
            .iter()
            .copied()
            .filter(|c| !(0xd800..0xe000).contains(c))
            .collect();
        cuts.extend([0, 0xe000]);
        cuts.sort_unstable();
        cuts.dedup();
        let mut states = vec![self.close(vec![0], &mut work)?];
        let mut ids = BTreeMap::from([(states[0].clone(), 0u16)]);
        let mut rows = vec![];
        let mut results = vec![];
        let mut used = BTreeSet::new();
        while results.len() < states.len() {
            let state = states[results.len()].clone();
            let mut hits = state.iter().filter_map(|&i| self.nodes[i].accept);
            let arm = hits.next().unwrap_or(values.len());
            if !first && hits.next().is_some() {
                return Err("E_REGEX_OVERLAP");
            }
            used.insert(arm);
            results.push(
                values
                    .get(arm)
                    .copied()
                    .or(fallback)
                    .ok_or("E_REGEX_COVERAGE")?,
            );
            for &cp in &cuts {
                let mut next = vec![];
                for &q in &state {
                    work = work.checked_sub(1).ok_or(LIMIT)?;
                    if let Some((ranges, neg, dest)) = &self.nodes[q].edge {
                        work = work.checked_sub(ranges.len()).ok_or(LIMIT)?;
                        if ranges.iter().any(|&(lo, hi)| lo <= cp && cp <= hi) != *neg {
                            next.push(*dest);
                        }
                    }
                }
                let target = self.close(next, &mut work)?;
                if !ids.contains_key(&target) {
                    if states.len() >= 512 || (states.len() + 1) * cuts.len() > 16384 {
                        return Err("E_REGEX_PROOF_BUDGET");
                    }
                    ids.insert(target.clone(), states.len() as u16);
                    states.push(target.clone());
                }
                rows.push(ids[&target]);
            }
        }
        if used.len() != values.len() + usize::from(fallback.is_some()) {
            return Err("E_REGEX_UNREACHABLE");
        }
        Ok(Dfa {
            cuts,
            rows,
            results,
        })
    }
}
struct Dfa {
    cuts: Vec<u32>,
    rows: Vec<u16>,
    results: Vec<u64>,
}

#[derive(Clone)]
enum Pattern {
    Regex(usize),
    Number(u64),
    Int,
}
struct Parser {
    tokens: Vec<Token>,
    at: usize,
    names: BTreeSet<String>,
    regex: BTreeMap<String, usize>,
    trees: Vec<Re>,
    patterns: BTreeMap<String, Vec<Pattern>>,
    arrays: BTreeSet<String>,
    // Private total projections are specialized at each descriptor use.
    projections: BTreeMap<String, (usize, usize)>,
}
impl Parser {
    fn peek(&self) -> &Tok {
        &self.tokens[self.at].tok
    }
    fn eat(&mut self, t: Tok) -> bool {
        if self.peek() == &t {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn take(&mut self, t: Tok) -> R<()> {
        if self.eat(t) { Ok(()) } else { Err(BAD) }
    }
    fn word(&mut self, s: &str) -> R<()> {
        self.take(Tok::Ident(s.into()))
    }
    fn id(&mut self) -> R<String> {
        if let Tok::Ident(s) = self.peek().clone() {
            self.at += 1;
            Ok(s)
        } else {
            Err(BAD)
        }
    }
    fn name(&mut self) -> R<String> {
        let name = self.id()?;
        if name.len() > 64
            || crate::frontend::primitive_spelling::is_type_name(&name)
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || matches!(
                name.as_str(),
                "_" | "regex"
                    | "Regex"
                    | "Pattern"
                    | "int"
                    | "string"
                    | "const"
                    | "define"
                    | "fnc"
                    | "pub"
                    | "return"
                    | "match"
                    | "over"
                    | "end"
                    | "first"
                    | "on"
                    | "is"
                    | "true"
                    | "false"
                    | "let"
                    | "if"
                    | "else"
                    | "class"
                    | "actor"
                    | "as"
                    | "mut"
                    | "val"
                    | "void"
                    | "bool"
                    | "for"
                    | "while"
                    | "switch"
                    | "case"
                    | "default"
            )
            || !self.names.insert(name.clone())
        {
            return Err("E_REGEX_NAME");
        }
        Ok(name)
    }
    fn int(&mut self) -> R<u64> {
        if let Tok::Int(Some(n)) = self.peek() {
            let v = *n;
            self.at += 1;
            Ok(v)
        } else {
            Err(BAD)
        }
    }
    fn string(&mut self) -> R<String> {
        if let Tok::Str(s) = self.peek().clone() {
            if s.len() > 256 {
                return Err(LIMIT);
            }
            self.at += 1;
            Ok(s)
        } else {
            Err(BAD)
        }
    }
    fn projection(&mut self) -> R<()> {
        if self.projections.len() >= 32 {
            return Err(LIMIT);
        }
        self.word("define")?;
        self.word("fnc")?;
        let function = self.name()?;
        self.take(Tok::LParen)?;
        let mut params = vec![];
        loop {
            if params.len() >= 16 {
                return Err(LIMIT);
            }
            self.word("Pattern")?;
            params.push(self.name()?);
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        self.take(Tok::RParen)?;
        self.take(Tok::Colon)?;
        self.word("Pattern")?;
        self.take(Tok::LBrace)?;
        self.word("return")?;
        let result = self.id()?;
        let slot = params
            .iter()
            .position(|p| *p == result)
            .ok_or("E_PATTERN_RETURN")?;
        self.take(Tok::Semi)?;
        self.take(Tok::RBrace)?;
        for param in &params {
            self.names.remove(param);
        }
        self.projections.insert(function, (params.len(), slot));
        Ok(())
    }
    fn descriptor(&mut self) -> R<Pattern> {
        self.descriptor_at(0)
    }
    fn descriptor_at(&mut self, depth: usize) -> R<Pattern> {
        if depth > 32 {
            return Err(LIMIT);
        }
        let name = self.id()?;
        if let Some(&(arity, slot)) = self.projections.get(&name) {
            self.take(Tok::LParen)?;
            let mut selected = None;
            for i in 0..arity {
                if i != 0 {
                    self.take(Tok::Comma)?;
                }
                // Type-check every operand, including unselected arguments.
                let arg = self.descriptor_at(depth + 1)?;
                if i == slot {
                    selected = Some(arg);
                }
            }
            self.take(Tok::RParen)?;
            return selected.ok_or(BAD);
        }
        match name.as_str() {
            "regex!" => {
                let id = self.id()?;
                Ok(Pattern::Regex(
                    *self.regex.get(&id).ok_or("E_REGEX_OPERAND")?,
                ))
            }
            "on" => Ok(Pattern::Number(self.int()?)),
            "is" => {
                self.word("int")?;
                Ok(Pattern::Int)
            }
            _ => {
                let index = if self.arrays.contains(&name) {
                    self.take(Tok::LBracket)?;
                    let n = usize::try_from(self.int()?).map_err(|_| BAD)?;
                    self.take(Tok::RBracket)?;
                    n
                } else {
                    0
                };
                self.patterns
                    .get(&name)
                    .and_then(|v| v.get(index))
                    .cloned()
                    .ok_or("E_PATTERN_INDEX")
            }
        }
    }
    fn parse(&mut self) -> R<Plan> {
        while self.eat(Tok::Ident("const".into())) {
            if self.names.len() >= 64 {
                return Err(LIMIT);
            }
            if self.eat(Tok::Ident("Regex".into())) {
                let name = self.name()?;
                self.take(Tok::Assign)?;
                self.word("Regex")?;
                self.take(Tok::LParen)?;
                let mut reader = Reader {
                    cs: self.string()?.chars().collect(),
                    i: 0,
                };
                let tree = reader.read(0)?;
                if reader.i != reader.cs.len() {
                    return Err(BAD);
                }
                self.take(Tok::RParen)?;
                self.regex.insert(name, self.trees.len());
                self.trees.push(tree);
            } else {
                self.word("Pattern")?;
                let array = self.eat(Tok::LBracket);
                if array {
                    self.take(Tok::RBracket)?;
                }
                let name = self.name()?;
                self.take(Tok::Assign)?;
                let mut parts = vec![];
                if array {
                    self.take(Tok::LBracket)?;
                    loop {
                        if parts.len() >= 64 {
                            return Err(LIMIT);
                        }
                        let p = self.descriptor()?;
                        if parts.iter().any(|q| match (&p, q) {
                            (Pattern::Number(a), Pattern::Number(b)) => a == b,
                            (Pattern::Int, Pattern::Int) => true,
                            _ => false,
                        }) {
                            return Err("E_PATTERN_DUPLICATE");
                        }
                        parts.push(p);
                        if !self.eat(Tok::Comma) {
                            break;
                        }
                    }
                    self.take(Tok::RBracket)?;
                    self.arrays.insert(name.clone());
                } else {
                    parts.push(self.descriptor()?);
                }
                self.patterns.insert(name, parts);
            }
            self.take(Tok::Semi)?;
        }
        while matches!(self.peek(), Tok::Ident(s) if s == "define")
            && matches!(self.tokens.get(self.at + 1).map(|t| &t.tok), Some(Tok::Ident(s)) if s == "fnc")
        {
            self.projection()?;
        }
        self.word("define")?;
        self.word("pub")?;
        self.word("fnc")?;
        let export = self.name()?;
        self.take(Tok::LParen)?;
        let param = if self.eat(Tok::Ident("int".into())) {
            Some(self.name()?)
        } else {
            None
        };
        self.take(Tok::RParen)?;
        if !self.eat(Tok::Colon) {
            self.take(Tok::Arrow)?;
        }
        self.word("int")?;
        self.take(Tok::LBrace)?;
        let local = if let Some(n) = param {
            self.word("const")?;
            self.word("string")?;
            let s = self.name()?;
            self.take(Tok::Assign)?;
            self.word(&format!("@decimal:{n}"))?;
            self.take(Tok::Semi)?;
            Some(s)
        } else {
            None
        };
        self.word("return")?;
        self.word("match")?;
        self.take(Tok::Lt)?;
        self.word("int")?;
        self.take(Tok::Gt)?;
        let first = self.eat(Tok::Ident("first".into()));
        let literal = if let Some(s) = local {
            self.word(&s)?;
            None
        } else {
            Some(self.string()?)
        };
        self.word("over")?;
        let mut graph = Graph::default();
        graph.node()?;
        let mut values = vec![];
        let mut fallback = None;
        loop {
            if fallback.is_some() {
                return Err("E_REGEX_UNREACHABLE");
            }
            if self.eat(Tok::Ident("_".into())) {
                self.take(Tok::Arrow)?;
                fallback = Some(self.int()?);
            } else {
                if values.len() >= 16 {
                    return Err(LIMIT);
                }
                let Pattern::Regex(id) = self.descriptor()? else {
                    return Err("E_REGEX_DOMAIN");
                };
                self.take(Tok::Arrow)?;
                let end = graph.node()?;
                graph.nodes[end].accept = Some(values.len());
                graph.link(&self.trees[id], 0, end)?;
                values.push(self.int()?);
            }
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        self.word("end")?;
        self.take(Tok::Semi)?;
        self.take(Tok::RBrace)?;
        self.take(Tok::Eof)?;
        if values.is_empty() || self.at != self.tokens.len() {
            return Err(BAD);
        }
        let dfa = graph.dfa(&values, fallback, first)?;
        if export == "main" && literal.is_none() {
            return Err("E_ENTRY");
        }
        // The emitter specializes each input position and every interval.
        // Bound that product separately from the DFA construction budget.
        let steps = literal.as_ref().map_or(20, |s| s.chars().count());
        if steps.saturating_mul(dfa.cuts.len()) > 16384 {
            return Err(LIMIT);
        }
        Ok(Plan { dfa, literal })
    }
}
/// A compiler-owned table. Only the checked parser constructs a Plan.
pub struct Plan {
    dfa: Dfa,
    literal: Option<String>,
}
impl Plan {
    pub fn literal(&self) -> Option<&str> {
        self.literal.as_deref()
    }
    pub fn cuts(&self) -> &[u32] {
        &self.dfa.cuts
    }
    pub fn rows(&self) -> &[u16] {
        &self.dfa.rows
    }
    pub fn results(&self) -> &[u64] {
        &self.dfa.results
    }
}

/// Probe only closed constant declarations. Spelling in comments and quoted
/// strings cannot select the profile. Never retry a recognized, invalid guest.
pub fn try_plan(source: &str) -> Result<Option<Plan>, String> {
    if !source.contains("Regex") || !source.contains("regex!") {
        return Ok(None);
    }
    if source.len() > 65536 {
        return Err(LIMIT.into());
    }
    let Some(tokens) = lexer::scan(source)? else {
        return Ok(None);
    };
    let mut it = tokens.iter().map(|t| &t.tok);
    if !matches!((it.next(), it.next()), (Some(Tok::Ident(a)), Some(Tok::Ident(b)))
        if a == "const" && (b == "Regex" || b == "Pattern"))
        || !it.any(|t| matches!(t, Tok::Ident(s) if s == "regex!"))
    {
        return Ok(None);
    }
    let mut p = Parser {
        tokens,
        at: 0,
        names: BTreeSet::new(),
        regex: BTreeMap::new(),
        trees: vec![],
        patterns: BTreeMap::new(),
        arrays: BTreeSet::new(),
        projections: BTreeMap::new(),
    };
    p.parse().map(Some).map_err(|code| {
        format!(
            "{code}: closed regex guest at scalar {}",
            p.tokens[p.at.min(p.tokens.len() - 1)].pos
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_programs_do_not_enter_the_regex_profile() {
        for source in [
            "// const Regex r = regex! a\ndefine pub fnc main(): int { return 1; }",
            "define pub fnc main(): int { /* Regex regex!q */ return 1; }",
            r#"define pub fnc main(): int { const string s = "Regex regex!"; return 1; }"#,
        ] {
            assert!(try_plan(source).unwrap().is_none());
        }
    }

    #[test]
    fn checked_plan_is_total_and_has_no_surrogate_cuts() {
        let source = include_str!("../../../fixtures/regex/mixed-array.atto");
        let plan = try_plan(source).unwrap().unwrap();
        assert_eq!(plan.cuts()[0], 0);
        assert!(plan.cuts().windows(2).all(|w| w[0] < w[1]));
        assert!(plan.cuts().iter().all(|&cp| char::from_u32(cp).is_some()));
        assert_eq!(plan.rows().len(), plan.cuts().len() * plan.results().len());
        assert!(
            plan.rows()
                .iter()
                .all(|&q| usize::from(q) < plan.results().len())
        );
        assert!(plan.rows().len() <= 16384);
    }
}
