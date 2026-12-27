//! Host-only finite positive ontology candidate. No guest lowering or authority.
//! The decoder borrows immutable bytes; inference and verification bound logical
//! work independently of physical allocation and execution-time guarantees.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Invalid,
    Indeterminate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Closure {
    pub facts: Vec<Vec<String>>,
    pub work: usize,
}

type Outcome<T> = Result<T, Status>;
type Row<'a> = Vec<&'a str>;
type Env<'a> = BTreeMap<&'a str, &'a str>;
type Facts<'a> = BTreeSet<Row<'a>>;
type Domains<'a> = BTreeMap<&'a str, Vec<&'a str>>;

struct Rule<'a> {
    name: &'a str,
    head: Row<'a>,
    body: Vec<Row<'a>>,
    vars: Vec<(&'a str, &'a str)>,
}

#[derive(Default)]
struct Program<'a> {
    constants: Env<'a>,
    relations: BTreeMap<&'a str, Row<'a>>,
    facts: Facts<'a>,
    rules: Vec<Rule<'a>>,
}

fn ident(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(c))
}

fn var(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=64).contains(&b.len())
        && b[0] == b'?'
        && (b[1].is_ascii_alphabetic() || b[1] == b'_')
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

fn bounded_ascii(bytes: &[u8], cap: usize) -> Outcome<&str> {
    if bytes.len() > cap {
        return Err(Status::Indeterminate);
    }
    if !bytes.ends_with(b"\n") || !bytes.iter().all(|c| *c == b'\n' || (33..=126).contains(c)) {
        return Err(Status::Invalid);
    }
    std::str::from_utf8(bytes).map_err(|_| Status::Invalid)
}

fn atom<'a>(
    p: &Program<'a>,
    row: &[&'a str],
    vars: &mut Env<'a>,
    allow_variables: bool,
    introduce: bool,
) -> Outcome<()> {
    let name = row.first().ok_or(Status::Invalid)?;
    let sig = p.relations.get(*name).ok_or(Status::Invalid)?;
    if row.len() != sig.len() + 1 {
        return Err(Status::Invalid);
    }
    for (&term, &ty) in row[1..].iter().zip(sig) {
        if allow_variables && var(term) {
            if let Some(&old) = vars.get(term) {
                if old != ty {
                    return Err(Status::Invalid);
                }
            } else if introduce {
                vars.insert(term, ty);
            } else {
                return Err(Status::Invalid);
            }
        } else if p.constants.get(term).copied() != Some(ty) {
            return Err(Status::Invalid);
        }
    }
    Ok(())
}

fn decode(bytes: &[u8]) -> Outcome<Program<'_>> {
    let text = bounded_ascii(bytes, 65_536)?;
    let mut lines = text.split_terminator('\n');
    if lines.next() != Some("ATTO-ONTOLOGY-FINITE/1") {
        return Err(Status::Invalid);
    }
    if lines.clone().count() > 512 {
        return Err(Status::Indeterminate);
    }
    let mut p = Program::default();
    let mut ids = BTreeSet::new();
    let mut prior = None;
    for line in lines {
        if line.len() > 1024 {
            return Err(Status::Indeterminate);
        }
        let f: Vec<_> = line.split('|').collect();
        if f.iter().any(|s| s.is_empty()) {
            return Err(Status::Invalid);
        }
        let rank = match f[0] {
            "C" => 0,
            "R" => 1,
            "F" => 2,
            "Q" => 3,
            _ => return Err(Status::Invalid),
        };
        if prior.is_some_and(|old| old >= (rank, line)) {
            return Err(Status::Invalid);
        }
        prior = Some((rank, line));
        match rank {
            0 => {
                if f.len() != 3
                    || !ident(f[1])
                    || !ident(f[2])
                    || p.constants.insert(f[1], f[2]).is_some()
                {
                    return Err(Status::Invalid);
                }
            }
            1 => {
                if f.len() > 10 {
                    return Err(Status::Indeterminate);
                }
                if f.len() < 2
                    || !f[1..].iter().all(|s| ident(s))
                    || p.relations.insert(f[1], f[2..].to_vec()).is_some()
                {
                    return Err(Status::Invalid);
                }
            }
            2 => {
                let row = f[1..].to_vec();
                atom(&p, &row, &mut Env::new(), false, false)?;
                if !p.facts.insert(row) {
                    return Err(Status::Invalid);
                }
            }
            _ => {
                if f.len() > 11 {
                    return Err(Status::Indeterminate);
                }
                if f.len() < 3 || !ident(f[1]) || !ids.insert(f[1]) {
                    return Err(Status::Invalid);
                }
                let mut vars = Env::new();
                let mut body = Vec::new();
                for s in &f[3..] {
                    let row: Row<'_> = s.split(',').collect();
                    atom(&p, &row, &mut vars, true, true)?;
                    body.push(row);
                }
                let head = f[2].split(',').collect::<Row<'_>>();
                atom(&p, &head, &mut vars, true, false)?;
                p.rules.push(Rule {
                    name: f[1],
                    head,
                    body,
                    vars: vars.into_iter().collect(),
                });
            }
        }
    }
    Ok(p)
}

pub fn validate(bytes: &[u8]) -> Outcome<()> {
    decode(bytes).map(|_| ())
}

struct Budget {
    max_facts: usize,
    limit: usize,
    used: usize,
}

impl Budget {
    fn new(max_facts: usize, limit: usize) -> Outcome<Self> {
        if max_facts > 4096 || limit > 1_000_000 {
            return Err(Status::Invalid);
        }
        Ok(Self {
            max_facts,
            limit,
            used: 0,
        })
    }

    fn charge(&mut self) -> Outcome<()> {
        if self.used >= self.limit {
            return Err(Status::Indeterminate);
        }
        self.used += 1;
        Ok(())
    }

    fn insert<'a>(&self, facts: &mut Facts<'a>, row: Row<'a>) -> Outcome<bool> {
        if facts.contains(&row) {
            return Ok(false);
        }
        if facts.len() >= self.max_facts {
            return Err(Status::Indeterminate);
        }
        Ok(facts.insert(row))
    }

    fn finish(mut self, facts: Facts<'_>) -> Outcome<Closure> {
        let mut out = Vec::with_capacity(facts.len());
        for row in facts {
            self.charge()?;
            out.push(row.into_iter().map(str::to_owned).collect());
        }
        Ok(Closure {
            facts: out,
            work: self.used,
        })
    }
}

fn ground<'a>(row: &[&'a str], env: &Env<'a>) -> Outcome<Row<'a>> {
    row.iter()
        .map(|&s| {
            if var(s) {
                env.get(s).copied().ok_or(Status::Invalid)
            } else {
                Ok(s)
            }
        })
        .collect()
}

fn enabled<'a>(rule: &Rule<'a>, env: &Env<'a>, facts: &Facts<'a>) -> Outcome<bool> {
    for row in &rule.body {
        if !facts.contains(&ground(row, env)?) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn saturate<'a>(
    rule: &Rule<'a>,
    depth: usize,
    domains: &Domains<'a>,
    env: &mut Env<'a>,
    facts: &Facts<'a>,
    b: &mut Budget,
) -> Outcome<bool> {
    b.charge()?;
    if depth == rule.vars.len() {
        return Ok(!enabled(rule, env, facts)? || facts.contains(&ground(&rule.head, env)?));
    }
    let (v, ty) = rule.vars[depth];
    if let Some(values) = domains.get(ty) {
        for &value in values {
            env.insert(v, value);
            if !saturate(rule, depth + 1, domains, env, facts, b)? {
                return Ok(false);
            }
        }
        env.remove(v);
    }
    Ok(true)
}

/// Candidate common verifier charge schedule for valid, complete traces.
/// No facts or successful work count escape on invalidity or exhaustion.
pub fn verify_certificate<'a>(
    input: &'a [u8],
    trace: &'a [u8],
    max_facts: usize,
    max_work: usize,
) -> Outcome<Closure> {
    let mut b = Budget::new(max_facts, max_work)?;
    let p = decode(input)?;
    let text = bounded_ascii(trace, 262_144)?;
    let mut lines = text.split_terminator('\n');
    if lines.next() != Some("ATTO-ONTOLOGY-TRACE/1") {
        return Err(Status::Invalid);
    }
    if lines.clone().count() > 4096 {
        return Err(Status::Indeterminate);
    }
    let mut known = Facts::new();
    for row in p.facts {
        b.charge()?;
        b.insert(&mut known, row)?;
    }
    let mut domains = Domains::new();
    for (&name, &ty) in &p.constants {
        b.charge()?;
        domains.entry(ty).or_default().push(name);
    }
    let mut rules = BTreeMap::new();
    for r in &p.rules {
        b.charge()?;
        rules.insert(r.name, r);
    }
    for line in lines {
        b.charge()?;
        if line.len() > 4226 {
            return Err(Status::Invalid);
        }
        let f: Vec<_> = line.split('|').collect();
        if f.len() < 2 || f[0] != "P" {
            return Err(Status::Invalid);
        }
        let rule = rules.get(f[1]).ok_or(Status::Invalid)?;
        if f.len() != rule.vars.len() + 2 {
            return Err(Status::Invalid);
        }
        let mut env = Env::new();
        for (&value, &(v, ty)) in f[2..].iter().zip(&rule.vars) {
            b.charge()?;
            if p.constants.get(value).copied() != Some(ty) {
                return Err(Status::Invalid);
            }
            env.insert(v, value);
        }
        if !enabled(rule, &env, &known)? {
            return Err(Status::Invalid);
        }
        let fact = ground(&rule.head, &env)?;
        if !b.insert(&mut known, fact)? {
            return Err(Status::Invalid);
        }
    }
    for r in &p.rules {
        b.charge()?;
        if !saturate(r, 0, &domains, &mut Env::new(), &known, &mut b)? {
            return Err(Status::Invalid);
        }
    }
    b.finish(known)
}

// Independently find rule witnesses by matching known rows rather than
// enumerating the type-domain Cartesian product used by the verifier.
fn join<'a>(
    r: &Rule<'a>,
    depth: usize,
    snapshot: &[Row<'a>],
    env: &Env<'a>,
    known: &mut Facts<'a>,
    b: &mut Budget,
) -> Outcome<bool> {
    b.charge()?;
    if depth == r.body.len() {
        b.charge()?;
        return b.insert(known, ground(&r.head, env)?);
    }
    let pattern = &r.body[depth];
    let mut changed = false;
    for row in snapshot {
        b.charge()?;
        if row[0] != pattern[0] {
            continue;
        }
        let mut next = env.clone();
        let mut matches = true;
        for (&term, &value) in pattern[1..].iter().zip(&row[1..]) {
            if var(term) {
                if let Some(&old) = next.get(term) {
                    if old != value {
                        matches = false;
                        break;
                    }
                } else {
                    next.insert(term, value);
                }
            } else if term != value {
                matches = false;
                break;
            }
        }
        if matches {
            changed |= join(r, depth + 1, snapshot, &next, known, b)?;
        }
    }
    Ok(changed)
}

/// Bounded round-snapshot inference; producer work units are implementation-local.
pub fn evaluate(input: &[u8], max_facts: usize, max_work: usize) -> Outcome<Closure> {
    let mut b = Budget::new(max_facts, max_work)?;
    let p = decode(input)?;
    let mut known = Facts::new();
    for row in p.facts {
        b.charge()?;
        b.insert(&mut known, row)?;
    }
    loop {
        b.charge()?;
        let mut snapshot = Vec::with_capacity(known.len());
        for row in &known {
            b.charge()?;
            snapshot.push(row.clone());
        }
        let mut changed = false;
        for r in &p.rules {
            b.charge()?;
            changed |= join(r, 0, &snapshot, &Env::new(), &mut known, &mut b)?;
        }
        if !changed {
            return b.finish(known);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "ATTO-ONTOLOGY-FINITE/1\n";
    const T: &str = "ATTO-ONTOLOGY-TRACE/1\n";
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyz0";

    fn replay(p: &str, t: &str, expected: Vec<Vec<String>>, work: usize, counts: &mut [usize; 3]) {
        let check = |trace: &str, f, w| verify_certificate(p.as_bytes(), trace.as_bytes(), f, w);
        let got = check(t, 4096, 1_000_000).unwrap();
        assert_eq!(got.facts, expected);
        assert_eq!(got.work, work);
        let inferred = evaluate(p.as_bytes(), 4096, 1_000_000).unwrap();
        assert_eq!(inferred.facts, expected);
        assert_eq!(
            evaluate(p.as_bytes(), 4096, inferred.work).unwrap(),
            inferred
        );
        if inferred.work > 0 {
            assert_eq!(
                evaluate(p.as_bytes(), 4096, inferred.work - 1),
                Err(Status::Indeterminate)
            );
        }
        counts[0] += 1;
        assert_eq!(check(t, 4096, work).unwrap(), got);
        counts[2] += 1;
        if work > 0 {
            assert_eq!(check(t, 4096, work - 1), Err(Status::Indeterminate));
            counts[2] += 1;
        }
        if !expected.is_empty() {
            assert_eq!(
                check(t, expected.len() - 1, 1_000_000),
                Err(Status::Indeterminate)
            );
            counts[2] += 1;
        }
        assert_eq!(
            check(&format!("{t}P|unknown\n"), 4096, 1_000_000),
            Err(Status::Invalid)
        );
        counts[1] += 1;
        if t != T {
            let end = t[..t.len() - 1].rfind('\n').unwrap() + 1;
            assert_eq!(check(&t[..end], 4096, 1_000_000), Err(Status::Invalid));
            assert_eq!(
                check(&format!("{t}{}", &t[T.len()..]), 4096, 1_000_000),
                Err(Status::Invalid)
            );
            counts[1] += 2;
        }
    }

    #[test]
    fn portable_js_corpus_and_independent_work_oracle() {
        let data = include_str!("../verification/ontology/js-trace-corpus-v1.txt");
        let lines: Vec<_> = data.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "ATTO-ONTOLOGY-JS-TRACE-CORPUS/1");
        let graphs: Vec<_> = lines[1].split(' ').collect();
        let programs: Vec<_> = lines[2].split(' ').collect();
        assert_eq!((graphs.len(), programs.len()), (512, 64));
        let mut counts = [0; 3];
        for (mask, &token) in graphs.iter().enumerate() {
            let mut p = format!("{H}C|a|N\nC|b|N\nC|c|N\nR|p|N|N\n");
            let mut t = T.to_owned();
            for i in 0..9 {
                if mask & (1 << i) != 0 {
                    p += &format!("F|p|{}|{}\n", A[i / 3] as char, A[i % 3] as char);
                }
            }
            p += "Q|r|p,?x,?z|p,?x,?y|p,?y,?z\n";
            let packed = if token == "-" { "" } else { token };
            for c in packed.bytes() {
                let n = A.iter().position(|x| *x == c).unwrap();
                t += &format!(
                    "P|r|{}|{}|{}\n",
                    A[n / 9] as char,
                    A[n / 3 % 3] as char,
                    A[n % 3] as char
                );
            }
            let mut closure = mask;
            for k in 0..3 {
                for i in 0..3 {
                    for j in 0..3 {
                        if closure & (1 << (3 * i + k)) != 0 && closure & (1 << (3 * k + j)) != 0 {
                            closure |= 1 << (3 * i + j);
                        }
                    }
                }
            }
            let mut expected = Vec::new();
            for i in 0..9 {
                if closure & (1 << i) != 0 {
                    expected.push(vec![
                        "p".into(),
                        (A[i / 3] as char).to_string(),
                        (A[i % 3] as char).to_string(),
                    ]);
                }
            }
            replay(
                &p,
                &t,
                expected,
                45 + mask.count_ones() as usize + 4 * packed.len() + closure.count_ones() as usize,
                &mut counts,
            );
        }
        for r in 0usize..256 {
            for s in 0usize..4 {
                let mut p = format!("{H}R|a\nR|b\n");
                let mut t = T.to_owned();
                for (i, &c) in A[..2].iter().enumerate() {
                    if s & (1 << i) != 0 {
                        p += &format!("F|{}\n", c as char);
                    }
                }
                for i in 0..8 {
                    if r & (1 << i) != 0 {
                        p += &format!("Q|r{i}|{}", A[i / 4] as char);
                        for (j, &c) in A[..2].iter().enumerate() {
                            if (i % 4) & (1 << j) != 0 {
                                p += &format!("|{}", c as char);
                            }
                        }
                        p.push('\n');
                    }
                }
                let packed = programs
                    [((r & 1) | ((r & 4) >> 1) | ((r & 16) >> 2) | ((r & 32) >> 2)) * 4 + s];
                if packed != "-" {
                    for c in packed.chars() {
                        t += &format!("P|r{c}\n");
                    }
                }
                let mut least = 3usize;
                for model in 0usize..4 {
                    let closed = (0..8).all(|i| {
                        r & (1 << i) == 0 || model & (i % 4) != i % 4 || model & (1 << (i / 4)) != 0
                    });
                    if (model & s) == s && closed {
                        least &= model;
                    }
                }
                let expected = A[..2]
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| least & (1 << *i) != 0)
                    .map(|(_, &c)| vec![(c as char).to_string()])
                    .collect();
                replay(
                    &p,
                    &t,
                    expected,
                    3 * r.count_ones() as usize + 2 * least.count_ones() as usize,
                    &mut counts,
                );
            }
        }
        assert_eq!(counts, [1536, 3370, 4542]);
    }

    #[test]
    fn typing_and_empty_domains() {
        let p = b"ATTO-ONTOLOGY-FINITE/1\nC|a|X\nC|b|Y\nR|edge|X|Y\nR|goal|X\nF|edge|a|b\nQ|r|goal,?x|edge,?x,?y\n";
        let t = b"ATTO-ONTOLOGY-TRACE/1\nP|r|a|b\n";
        assert_eq!(verify_certificate(p, t, 2, 13).unwrap().work, 13);
        assert_eq!(verify_certificate(p, t, 2, 12), Err(Status::Indeterminate));
        assert_eq!(
            verify_certificate(p, b"ATTO-ONTOLOGY-TRACE/1\nP|r|b|a\n", 2, 100),
            Err(Status::Invalid)
        );
        assert_eq!(
            verify_certificate(p, T.as_bytes(), 2, 100),
            Err(Status::Invalid)
        );
        let empty = b"ATTO-ONTOLOGY-FINITE/1\nR|a|X\nR|b|X\nQ|r|b,?x|a,?x\n";
        assert_eq!(
            verify_certificate(empty, T.as_bytes(), 0, 3)
                .unwrap()
                .facts
                .len(),
            0
        );
        for bad in [
            b"ATTO-ONTOLOGY-FINITE/1\nR|p\nR|p\n".as_slice(),
            b"ATTO-ONTOLOGY-FINITE/1\nR|p|X\nQ|r|p,?x\n".as_slice(),
            b"ATTO-ONTOLOGY-FINITE/1\nR|p\r\n".as_slice(),
        ] {
            assert_eq!(validate(bad), Err(Status::Invalid));
        }
    }
}
