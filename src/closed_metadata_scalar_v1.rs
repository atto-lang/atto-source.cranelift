//! Opt-in literal-only metadata, lowered to the existing checked linked scalar graph.
//! No runtime capture, rest argument, receiver, JIT, or general parser fallback.
use crate::callable_metadata_plan_v1::{CAP, Item, Slot, Type, build};
use crate::frontend::primitive_spelling::{canonical, is_type_name};
use crate::functional_pipelines::{Fn, Raw, ScalarType};
use std::collections::{HashMap, HashSet};

const PREFIX: &str = "__atto_metadata_wrapper_v1_";
fn deny() -> String {
    "E_METADATA_CLOSED".into()
}

fn lex(source: &str) -> Result<Vec<&str>, String> {
    if source.len() > 4096
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !matches!(b, 9 | 10 | 13)))
    {
        return Err(deny());
    }
    crate::frontend::validate_source_envelope(source).map_err(|_| deny())?;
    let b = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && !matches!(b[i], b'\r' | b'\n') {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i = crate::frontend::skip_block_comment(b, i).map_err(|_| deny())?;
            continue;
        }
        let start = i;
        i += 1;
        if b[start].is_ascii_alphabetic() || b[start] == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
        } else if b[start].is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'_') {
                i += 1;
            }
        } else if [b"::", b"->", b"?="]
            .iter()
            .any(|pair| b[start..].starts_with(*pair))
        {
            i += 1;
        } else if !b"@(){},;=+-*?".contains(&b[start]) {
            return Err(deny());
        }
        if out.len() == 4096 {
            return Err(deny());
        }
        out.push(canonical(&source[start..i]));
    }
    Ok(out)
}

struct Field<'a> {
    name: &'a str,
    default: Option<i64>,
}
struct Site {
    values: Vec<i64>,
    used: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Body,
    Entry,
    Argument,
}
struct Parser<'a> {
    tokens: Vec<&'a str>,
    pos: usize,
    fields: Vec<Field<'a>>,
    params: Vec<&'a str>,
    sites: Vec<Site>,
    aliases: HashMap<&'a str, usize>,
    target: &'a str,
    nodes: usize,
    calls: usize,
}
impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.pos).copied().unwrap_or("")
    }
    fn take(&mut self, token: &str) -> bool {
        if self.peek() == token && self.pos < self.tokens.len() {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, token: &str) -> Result<(), String> {
        if self.take(token) {
            Ok(())
        } else {
            Err(deny())
        }
    }
    fn name(&mut self) -> Result<&'a str, String> {
        let name = self.peek();
        let mut chars = name.bytes();
        if name.len() > 128
            || is_type_name(name)
            || name.starts_with(PREFIX)
            || !chars
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !chars.all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(
                name,
                "bind"
                    | "main"
                    | "int"
                    | "bool"
                    | "string"
                    | "self"
                    | "this"
                    | "fnc"
                    | "return"
                    | "const"
                    | "let"
                    | "val"
                    | "define"
                    | "pub"
                    | "private"
                    | "class"
                    | "actor"
                    | "module"
                    | "import"
                    | "export"
                    | "new"
                    | "if"
                    | "else"
                    | "while"
                    | "for"
                    | "await"
                    | "spawn"
                    | "task"
                    | "suspends"
                    | "susp"
                    | "panic"
                    | "raise"
                    | "throw"
                    | "trap"
                    | "try"
                    | "catch"
                    | "recover"
                    | "defer"
                    | "rt"
                    | "take"
                    | "borrow"
                    | "copy"
                    | "share"
                    | "unsafe"
                    | "true"
                    | "false"
                    | "None"
                    | "Some"
                    | "Ok"
                    | "Err"
                    | "Option"
                    | "Result"
                    | "And"
                    | "Or"
                    | "Xor"
            )
        {
            return Err(deny());
        }
        self.pos += 1;
        Ok(name)
    }
    fn is_number(&self) -> bool {
        self.peek()
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
    }
    fn number(&mut self, negative: bool) -> Result<i64, String> {
        if !self.is_number() {
            return Err(deny());
        }
        let text = self.peek();
        if text
            .split('_')
            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(deny());
        }
        self.pos += 1;
        let mut digits = text.replace('_', "");
        if negative {
            digits.insert(0, '-');
        }
        digits.parse().map_err(|_| deny())
    }
    fn literal(&mut self) -> Result<i64, String> {
        let negative = self.take("-");
        self.number(negative)
    }
    fn list<T>(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        let mut items = Vec::new();
        if self.take(")") {
            return Ok(items);
        }
        loop {
            if items.len() == CAP {
                return Err(deny());
            }
            items.push(item(self)?);
            if !self.take(",") {
                break;
            }
        }
        self.need(")")?;
        Ok(items)
    }
    fn binding(&mut self) -> Result<Vec<(&'a str, i64)>, String> {
        self.need("::")?;
        self.take("bind");
        self.need("(")?;
        self.list(|p| {
            let n = p.name()?;
            p.need("=")?;
            Ok((n, p.literal()?))
        })
    }
    fn site(&mut self, supplied: &[(&str, i64)]) -> Result<usize, String> {
        if self.sites.len() == 8 {
            return Err(deny());
        }
        let schema: Vec<_> = self
            .fields
            .iter()
            .map(|f| Slot {
                name: f.name,
                ty: Type::I64,
                has_default: f.default.is_some(),
            })
            .collect();
        let items: Vec<_> = supplied
            .iter()
            .map(|(name, _)| Item {
                name,
                ty: Type::I64,
            })
            .collect();
        let plan = build(&schema, &items, &self.params).map_err(|_| deny())?;
        let mut values = vec![None; schema.len()];
        for (i, &slot) in plan.source_to_slot().iter().enumerate() {
            values[slot] = Some(supplied[i].1);
        }
        for (i, field) in self.fields.iter().enumerate() {
            if plan.default_mask() & (1 << i) != 0 {
                values[i] = field.default;
            }
        }
        let values: Vec<i64> = values.into_iter().collect::<Option<_>>().ok_or_else(deny)?;
        self.sites.push(Site {
            values,
            used: false,
        });
        Ok(self.sites.len() - 1)
    }
    fn count(&mut self, expr: Raw, height: usize) -> Result<(Raw, usize), String> {
        self.nodes += 1;
        if self.nodes > 2048 || height > 32 {
            return Err(deny());
        }
        Ok((expr, height))
    }
    fn expr(&mut self, mode: Mode, depth: usize, min: u8) -> Result<(Raw, usize), String> {
        if depth >= 32 {
            return Err(deny());
        }
        let (mut left, mut height) = if self.take("-") {
            if self.is_number() {
                let n = self.number(true)?;
                self.count(Raw::Literal(n), 1)?
            } else {
                let (v, h) = self.expr(mode, depth + 1, 3)?;
                self.count(Raw::Sub(Box::new(Raw::Literal(0)), Box::new(v)), h + 1)?
            }
        } else if self.is_number() {
            let n = self.number(false)?;
            self.count(Raw::Literal(n), 1)?
        } else if self.take("(") {
            let e = self.expr(mode, depth + 1, 0)?;
            self.need(")")?;
            e
        } else if mode == Mode::Body {
            let n = self.name()?;
            if !self.params.contains(&n) && !self.fields.iter().any(|f| f.name == n) {
                return Err(deny());
            }
            self.count(Raw::Name(n.to_owned()), 1)?
        } else if mode == Mode::Entry {
            let n = self.name()?;
            let slot = if n == self.target {
                let items = if self.peek() == "::" {
                    self.binding()?
                } else {
                    Vec::new()
                };
                self.site(&items)?
            } else {
                *self.aliases.get(n).ok_or_else(deny)?
            };
            self.calls += 1;
            if self.calls > 32 {
                return Err(deny());
            }
            self.need("(")?;
            let args = self.list(|p| p.expr(Mode::Argument, depth + 1, 0))?;
            if args.len() != self.params.len() {
                return Err(deny());
            }
            let h = args.iter().map(|(_, h)| *h).max().unwrap_or(0) + 1;
            self.sites[slot].used = true;
            self.count(
                Raw::Call(
                    format!("{PREFIX}{slot}"),
                    args.into_iter().map(|(e, _)| e).collect(),
                ),
                h,
            )?
        } else {
            return Err(deny());
        };
        loop {
            let op = self.peek();
            let precedence = match op {
                "+" | "-" => 1,
                "*" => 2,
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.pos += 1;
            let (right, rh) = self.expr(mode, depth + 1, precedence + 1)?;
            let l = Box::new(left);
            let r = Box::new(right);
            let node = match op {
                "+" => Raw::Add(l, r),
                "-" => Raw::Sub(l, r),
                "*" => Raw::Mul(l, r),
                _ => unreachable!(),
            };
            (left, height) = self.count(node, height.max(rh) + 1)?;
        }
        Ok((left, height))
    }
    fn parse(mut self) -> Result<Vec<Fn>, String> {
        self.need("@")?;
        self.need("bind")?;
        self.need("(")?;
        self.fields = self.list(|p| {
            p.need("int")?;
            let name = p.name()?;
            let default = if p.take("?=") {
                Some(p.literal()?)
            } else if p.take("?") {
                p.need("=")?;
                Some(p.literal()?)
            } else {
                None
            };
            Ok(Field { name, default })
        })?;
        let mut names = HashSet::new();
        if self.fields.is_empty() || self.fields.iter().any(|f| !names.insert(f.name)) {
            return Err(deny());
        }
        self.need("fnc")?;
        self.target = self.name()?;
        self.need("(")?;
        self.params = self.list(|p| {
            p.need("int")?;
            p.name()
        })?;
        if self.params.iter().any(|n| !names.insert(*n)) {
            return Err(deny());
        }
        self.need("->")?;
        self.need("int")?;
        self.need("{")?;
        self.need("return")?;
        let (body, _) = self.expr(Mode::Body, 0, 0)?;
        self.need(";")?;
        self.need("}")?;
        self.need("fnc")?;
        self.need("main")?;
        self.need("(")?;
        self.need(")")?;
        self.need("->")?;
        self.need("int")?;
        self.need("{")?;
        while self.take("const") {
            let n = self.name()?;
            if n == self.target || !names.insert(n) {
                return Err(deny());
            }
            self.need("=")?;
            self.need(self.target)?;
            let items = self.binding()?;
            let slot = self.site(&items)?;
            self.need(";")?;
            self.aliases.insert(n, slot);
        }
        self.need("return")?;
        let (main, _) = self.expr(Mode::Entry, 0, 0)?;
        self.need(";")?;
        self.need("}")?;
        if self.pos != self.tokens.len()
            || self.sites.is_empty()
            || self.sites.iter().any(|s| !s.used)
        {
            return Err(deny());
        }
        let mut result = Vec::new();
        for (slot, site) in self.sites.iter().enumerate() {
            let expr = substitute(&body, &self.params, &self.fields, &site.values)?;
            result.push(Fn {
                public: false,
                name: format!("{PREFIX}{slot}"),
                params: (0..self.params.len()).map(|i| format!("p{i}")).collect(),
                param_types: vec![ScalarType::Int; self.params.len()],
                return_type: ScalarType::Int,
                locals: vec![],
                result: expr,
            });
        }
        result.push(Fn {
            public: true,
            name: "main".into(),
            params: vec![],
            param_types: vec![],
            return_type: ScalarType::Int,
            locals: vec![],
            result: main,
        });
        Ok(result)
    }
}

fn substitute(
    expr: &Raw,
    params: &[&str],
    fields: &[Field<'_>],
    values: &[i64],
) -> Result<Raw, String> {
    let recurse = |e| substitute(e, params, fields, values);
    Ok(match expr {
        Raw::Literal(n) => Raw::Literal(*n),
        Raw::Name(n) => {
            if let Some(p) = params.iter().position(|x| *x == n) {
                Raw::Name(format!("p{p}"))
            } else {
                Raw::Literal(
                    *values
                        .get(fields.iter().position(|f| f.name == n).ok_or_else(deny)?)
                        .ok_or_else(deny)?,
                )
            }
        }
        Raw::Add(l, r) => Raw::Add(Box::new(recurse(l)?), Box::new(recurse(r)?)),
        Raw::Sub(l, r) => Raw::Sub(Box::new(recurse(l)?), Box::new(recurse(r)?)),
        Raw::Mul(l, r) => Raw::Mul(Box::new(recurse(l)?), Box::new(recurse(r)?)),
        _ => return Err(deny()),
    })
}

pub(crate) fn parse(text: &str) -> Result<Vec<Fn>, String> {
    Parser {
        tokens: lex(text)?,
        pos: 0,
        fields: vec![],
        params: vec![],
        sites: vec![],
        aliases: HashMap::new(),
        target: "",
        nodes: 0,
        calls: 0,
    }
    .parse()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_slots_and_ordinary_order() {
        let f = parse("@bind(int scale ?= 2,int bias ?= 1) fnc f(int x) -> int { return scale*x+bias; } fnc main() -> int { const a=f::(bias=2,scale=4); return a(10)+a(20); }").unwrap();
        assert_eq!(f.len(), 2);
        assert!(f[0].params == ["p0"]);
        let want = Raw::Add(
            Box::new(Raw::Mul(
                Box::new(Raw::Literal(4)),
                Box::new(Raw::Name("p0".into())),
            )),
            Box::new(Raw::Literal(2)),
        );
        assert!(f[0].result == want);
        assert!(matches!(f[1].result, Raw::Add(_, _)));
    }
    #[test]
    fn closed_rejection_and_unconsumed_sites() {
        let schema = "@bind(int bias) fnc f(int x) -> int { return bias; } fnc main() -> int { ";
        for tail in [
            "return f(1); }",
            "return f::(bias=1,bias=2)(1); }",
            "return f::(x=1)(1); }",
            "return f::(bias=true)(1); }",
            "const a=f::(bias=1); return f::(bias=2)(1); }",
            "return f::(bias=1)(f::(bias=2)(1)); }",
        ] {
            assert!(parse(&format!("{schema}{tail}")).is_err(), "{tail}");
        }
    }
}
