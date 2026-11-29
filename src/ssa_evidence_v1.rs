//! Host-only experimental SSA projection of the validated linked scalar graph.
//! No native code generation, source reconstruction or guest dependencies.
use crate::functional_pipelines::{parse_linked_native, Fn as ScalarFn, Raw, ScalarType};
use crate::linked_native;
use std::collections::{BTreeMap, BTreeSet};

fn name(s: &str) -> bool {
    let mut b = s.bytes();
    s.len() <= 128 && b.next().is_some_and(|x| x.is_ascii_alphabetic() || x == b'_')
        && b.all(|x| x.is_ascii_alphanumeric() || x == b'_')
}
fn unit_path(s: &str) -> bool {
    s.len() <= 1024 && s.ends_with(".atto") && !s.contains(':') && !s.contains('\\')
        && !s.chars().any(char::is_control)
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}
fn ty(t: ScalarType) -> &'static str {
    match t { ScalarType::Int => "int", ScalarType::Bool => "bool" }
}
fn q(s: &str) -> String {
    // All callers supply validated identifiers, fixed tokens, decimal values,
    // digests, or a canonical logical unit (no controls/backslash).
    format!("\"{}\"", s.replace('"', "\\\""))
}
#[derive(Default)]
struct Budget { blocks: usize, defs: usize, uses: usize }
impl Budget {
    fn add(&mut self, blocks: usize, defs: usize, uses: usize) -> Result<(), String> {
        self.blocks += blocks; self.defs += defs; self.uses += uses;
        if self.blocks > 128 || self.defs > 4096 || self.uses > 16384 {
            return Err("SSA evidence budget exceeded".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Value { id: String, ty: ScalarType }
#[derive(Default)]
struct Block { phis: Vec<String>, ops: Vec<String>, term: Option<String> }
struct Builder<'a> {
    budget: &'a mut Budget,
    signatures: &'a BTreeMap<String, &'a ScalarFn>,
    scope: BTreeMap<String, Value>,
    blocks: Vec<Block>,
    current: usize,
    next: usize,
}
impl Builder<'_> {
    fn block(&mut self) -> Result<usize, String> {
        self.budget.add(1, 0, 0)?;
        let id = self.blocks.len();
        self.blocks.push(Block::default());
        Ok(id)
    }
    fn terminate(&mut self, b: usize, term: String) -> Result<(), String> {
        if self.blocks[b].term.is_some() { return Err("duplicate SSA terminator".into()); }
        self.blocks[b].term = Some(term);
        Ok(())
    }
    fn fresh(&mut self, t: ScalarType, uses: usize) -> Result<Value, String> {
        self.budget.add(0, 1, uses)?;
        let id = format!("v{}", self.next);
        self.next += 1;
        Ok(Value { id, ty: t })
    }
    fn op(&mut self, t: ScalarType, op: &str, extra: String, uses: usize) -> Result<Value, String> {
        let v = self.fresh(t, uses)?;
        self.blocks[self.current].ops.push(format!(
            r#"{{"id":{},"type":{},"op":{}{extra}}}"#, q(&v.id), q(ty(t)), q(op)));
        Ok(v)
    }
    fn operands(&mut self, t: ScalarType, op: &str, values: &[Value]) -> Result<Value, String> {
        let args = values.iter().map(|v| q(&v.id)).collect::<Vec<_>>().join(",");
        self.op(t, op, format!(",\"args\":[{args}]"), values.len())
    }
    fn lower(&mut self, e: &Raw, depth: usize) -> Result<Value, String> {
        if depth > 128 { return Err("SSA expression depth".into()); }
        use ScalarType::{Bool, Int};
        match e {
            Raw::Literal(n) => self.op(Int, "const", format!(",\"value\":{}", q(&n.to_string())), 0),
            Raw::Bool(b) => self.op(Bool, "const", format!(",\"value\":{b}"), 0),
            Raw::Name(n) => self.scope.get(n).cloned().ok_or_else(|| "unbound SSA name".into()),
            Raw::Not(a) => {
                let a = self.lower(a, depth + 1)?;
                if a.ty != Bool { return Err("SSA not type".into()); }
                self.operands(Bool, "not", &[a])
            }
            Raw::Add(a,b) | Raw::Sub(a,b) | Raw::Mul(a,b) | Raw::Lt(a,b) | Raw::Eq(a,b) => {
                let a = self.lower(a, depth + 1)?;
                let b = self.lower(b, depth + 1)?;
                let (op, result) = match e {
                    Raw::Add(..) => ("add", Int), Raw::Sub(..) => ("sub", Int),
                    Raw::Mul(..) => ("mul", Int), Raw::Lt(..) => ("lt", Bool),
                    Raw::Eq(..) => ("eq", Bool), _ => unreachable!(),
                };
                if a.ty != b.ty || (op != "eq" && a.ty != Int) {
                    return Err("SSA binary type".into());
                }
                self.operands(result, op, &[a,b])
            }
            Raw::Call(target, args) => {
                if self.scope.contains_key(target) { return Err("shadowed SSA call".into()); }
                let callee = *self.signatures.get(target).ok_or("unsupported SSA call")?;
                if args.len() != callee.params.len() { return Err("SSA call arity".into()); }
                let mut actuals = Vec::new();
                for (arg,t) in args.iter().zip(&callee.param_types) {
                    let v = self.lower(arg, depth + 1)?;
                    if v.ty != *t { return Err("SSA call argument type".into()); }
                    actuals.push(q(&v.id));
                }
                let id = format!("{}/{}", callee.name, callee.params.len());
                self.op(callee.return_type, "call",
                    format!(",\"callee\":{},\"args\":[{}]", q(&id), actuals.join(",")), actuals.len())
            }
            Raw::If(cond,yes,no) => {
                let c = self.lower(cond, depth + 1)?;
                if c.ty != Bool { return Err("SSA branch condition type".into()); }
                let from = self.current;
                let y = self.block()?;
                let n = self.block()?;
                self.budget.add(0,0,1)?;
                self.terminate(from,format!(r#"{{"op":"branch","cond":{},"yes":{y},"no":{n}}}"#,q(&c.id)))?;
                self.current = y;
                let a = self.lower(yes, depth + 1)?;
                let y_end = self.current;
                self.current = n;
                let b = self.lower(no, depth + 1)?;
                let n_end = self.current;
                if a.ty != b.ty { return Err("SSA phi type".into()); }
                let join = self.block()?;
                self.terminate(y_end,format!(r#"{{"op":"jump","to":{join}}}"#))?;
                self.terminate(n_end,format!(r#"{{"op":"jump","to":{join}}}"#))?;
                let v = self.fresh(a.ty,2)?;
                self.blocks[join].phis.push(format!(
                    r#"{{"id":{},"type":{},"inputs":[{{"from":{y_end},"id":{}}},{{"from":{n_end},"id":{}}}]}}"#,
                    q(&v.id),q(ty(v.ty)),q(&a.id),q(&b.id)));
                self.current = join;
                Ok(v)
            }
            // Named actuals, reductions, tuples, and short-circuit operators
            // require separate checked lowering; never silently approximate.
            _ => Err("unsupported checked SSA expression".into()),
        }
    }
}
pub(crate) fn emit(source: &str, unit: &str) -> Result<String, String> {
    if !unit_path(unit) || source.len() > 1024*1024 || source.starts_with('\u{feff}') || source.contains('\0') {
        return Err("invalid SSA source identity".into());
    }
    let functions = parse_linked_native(source, &[])?;
    linked_native::validate(&functions)?;
    if functions.is_empty() || functions.len() > 128 { return Err("SSA function budget".into()); }
    let mut signatures = BTreeMap::new();
    for f in &functions {
        if !name(&f.name) || f.params.len() != f.param_types.len() || f.params.len() > 1024
            || f.params.iter().any(|p| !name(p))
            || f.params.iter().collect::<BTreeSet<_>>().len() != f.params.len()
            || signatures.insert(f.name.clone(), f).is_some() {
            return Err("unsupported SSA signature".into());
        }
    }
    let mut budget = Budget::default();
    let mut rows = Vec::new();
    for f in &functions {
        let mut b = Builder { budget: &mut budget, signatures: &signatures, scope: BTreeMap::new(),
            blocks: Vec::new(), current: 0, next: 0 };
        b.block()?;
        let mut params = Vec::new();
        for (i,(p,t)) in f.params.iter().zip(&f.param_types).enumerate() {
            b.budget.add(0,1,0)?;
            let id = format!("p{i}");
            params.push(format!(r#"{{"id":{},"type":{}}}"#,q(&id),q(ty(*t))));
            b.scope.insert(p.clone(),Value{id,ty:*t});
        }
        for (local,init) in &f.locals {
            if !name(local) || b.scope.contains_key(local) { return Err("unsupported SSA local".into()); }
            let v = b.lower(init,0)?;
            b.scope.insert(local.clone(),v);
        }
        let value = b.lower(&f.result,0)?;
        if value.ty != f.return_type { return Err("SSA return type".into()); }
        b.budget.add(0,0,1)?;
        b.terminate(b.current,format!(r#"{{"op":"return","value":{}}}"#,q(&value.id)))?;
        let mut blocks = Vec::new();
        for block in b.blocks {
            let term = block.term.ok_or("missing SSA terminator")?;
            blocks.push(format!(r#"{{"phis":[{}],"ops":[{}],"term":{term}}}"#,
                block.phis.join(","),block.ops.join(",")));
        }
        let id = format!("{}/{}",f.name,f.params.len());
        rows.push(format!(r#"{{"id":{},"params":[{}],"result":{},"blocks":[{}]}}"#,
            q(&id),params.join(","),q(ty(f.return_type)),blocks.join(",")));
    }
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    let out = format!(r#"{{"schema":"atto-ssa-evidence-v1","unit":{},"source_sha256":{},"compiler":"atto-source.cranelift","compiler_version":"cranelift-scalar-ssa-v1","functions":[{}]}}"#,
        q(unit),q(&digest),rows.join(",")) + "\n";
    if out.len() > 1048576 { return Err("SSA text budget".into()); }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHAIN: &str = "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n";
    #[test]
    fn nested_call_occurrences_match_shared_js_fixture() {
        let out = emit(CHAIN,"src/scalar_chain.atto").unwrap();
        assert!(out.contains(r#""source_sha256":"0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6""#));
        assert!(out.contains(r#""id":"main/0","params":[],"result":"int","blocks":[{"phis":[],"ops":[{"id":"v0","type":"int","op":"const","value":"10"},{"id":"v1","type":"int","op":"call","callee":"increment/1","args":["v0"]},{"id":"v2","type":"int","op":"call","callee":"twice/1","args":["v1"]}],"term":{"op":"return","value":"v2"}}"#));
        assert_eq!(out,emit(CHAIN,"src/scalar_chain.atto").unwrap());
    }
    #[test]
    fn conditional_join_uses_actual_predecessor_values() {
        let source = "fnc main(): int { if true then return 42; fi return 21; }";
        let out = emit(source,"main.atto").unwrap();
        assert!(out.contains(r#""term":{"op":"branch","cond":"v0","yes":1,"no":2}"#));
        assert!(out.contains(r#""phis":[{"id":"v3","type":"int","inputs":[{"from":1,"id":"v1"},{"from":2,"id":"v2"}]}]"#));
        assert!(out.contains(r#""term":{"op":"return","value":"v3"}"#));
    }
    #[test]
    fn unsupported_or_invalid_graphs_reject() {
        for bad in ["fnc main(): int { return missing; }",
                    "fnc main(): int { return true; }",
                    "fnc main(): int { return absent(1); }"] {
            assert!(emit(bad,"main.atto").is_err(),"{bad}");
        }
        for bad in ["../main.atto","main.ores","src//main.atto","src/a:b.atto"] {
            assert!(emit(CHAIN,bad).is_err(),"{bad}");
        }
    }
}
