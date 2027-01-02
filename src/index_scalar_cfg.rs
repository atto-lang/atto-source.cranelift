//! Host-only canonical CFG projection of the validated linked scalar graph.
//! No native code generation, source reconstruction or guest dependencies.
use crate::functional_pipelines::{Fn as ScalarFn, Raw, ScalarType, parse_linked_native};
use crate::linked_native;
use std::collections::{BTreeMap, BTreeSet};

fn name(s: &str) -> bool {
    let mut b = s.bytes();
    s.len() <= 128
        && b.next()
            .is_some_and(|x| x.is_ascii_alphabetic() || x == b'_')
        && b.all(|x| x.is_ascii_alphanumeric() || x == b'_')
}
fn ty(t: ScalarType) -> &'static str {
    match t {
        ScalarType::Int => "int",
        ScalarType::Bool => "bool",
        ScalarType::Text => "String",
    }
}
const RECEIPT_BYTE_LIMIT: usize = 1_048_576;

// Necessary transport bound, not a change to the logical-unit grammar.
// Canonical valid keys contain neither controls nor backslashes; the
// compact JSON serializer adds one byte per double quote and two delimiters.
fn fits_quoted_unit(unit: &str) -> bool {
    if unit.len() > RECEIPT_BYTE_LIMIT - 2 {
        return false;
    }
    let quotes = unit.bytes().filter(|&b| b == b'"').count();
    quotes <= RECEIPT_BYTE_LIMIT - 2 - unit.len()
}
fn q(s: &str) -> String {
    // All callers supply validated identifiers, fixed tokens, decimal values,
    // digests, or a canonical logical unit (no controls/backslash).
    format!("\"{}\"", s.replace('"', "\\\""))
}
#[derive(Default)]
struct Budget {
    blocks: usize,
    defs: usize,
    uses: usize,
}
impl Budget {
    fn add(&mut self, blocks: usize, defs: usize, uses: usize) -> Result<(), String> {
        self.blocks += blocks;
        self.defs += defs;
        self.uses += uses;
        if self.blocks > 128 || self.defs > 4096 || self.uses > 16384 {
            return Err("SSA evidence budget exceeded".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Value {
    id: usize,
    ty: ScalarType,
}
#[derive(Default)]
struct Block {
    phis: Vec<String>,
    ops: Vec<String>,
    term: Option<String>,
}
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
        if self.blocks[b].term.is_some() {
            return Err("duplicate SSA terminator".into());
        }
        self.blocks[b].term = Some(term);
        Ok(())
    }
    fn fresh(&mut self, t: ScalarType, uses: usize) -> Result<Value, String> {
        self.budget.add(0, 1, uses)?;
        let id = self.next;
        self.next += 1;
        Ok(Value { id, ty: t })
    }
    fn op(&mut self, t: ScalarType, op: &str, extra: String, uses: usize) -> Result<Value, String> {
        let v = self.fresh(t, uses)?;
        self.blocks[self.current].ops.push(format!(
            r#"{{"id":{},"type":{},"op":{}{extra}}}"#,
            v.id,
            q(ty(t)),
            q(op)
        ));
        Ok(v)
    }
    fn operands(&mut self, t: ScalarType, op: &str, values: &[Value]) -> Result<Value, String> {
        self.op(
            t,
            op,
            if op == "BoolNot" {
                format!(",\"left\":{}", values[0].id)
            } else {
                format!(",\"left\":{},\"right\":{}", values[0].id, values[1].id)
            },
            values.len(),
        )
    }
    fn lower(&mut self, e: &Raw, depth: usize) -> Result<Value, String> {
        if depth > 128 {
            return Err("SSA expression depth".into());
        }
        use ScalarType::{Bool, Int};
        match e {
            Raw::Literal(n) => self.op(
                Int,
                "ConstantI64",
                format!(",\"integer\":{}", q(&n.to_string())),
                0,
            ),
            Raw::Bool(b) => self.op(Bool, "ConstantBool", format!(",\"boolean\":{b}"), 0),
            Raw::Name(n) => self
                .scope
                .get(n)
                .cloned()
                .ok_or_else(|| "unbound SSA name".into()),
            Raw::Not(a) => {
                let a = self.lower(a, depth + 1)?;
                if a.ty != Bool {
                    return Err("SSA not type".into());
                }
                self.operands(Bool, "BoolNot", &[a])
            }
            Raw::Add(a, b)
            | Raw::Sub(a, b)
            | Raw::Mul(a, b)
            | Raw::Lt(a, b)
            | Raw::Le(a, b)
            | Raw::Gt(a, b)
            | Raw::Ge(a, b)
            | Raw::Eq(a, b)
            | Raw::Ne(a, b)
            | Raw::Xor(a, b) => {
                let a = self.lower(a, depth + 1)?;
                let b = self.lower(b, depth + 1)?;
                let (op, result) = match e {
                    Raw::Add(..) => ("CheckedAdd", Int),
                    Raw::Sub(..) => ("CheckedSubtract", Int),
                    Raw::Mul(..) => ("CheckedMultiply", Int),
                    Raw::Lt(..) => ("LessThanI64", Bool),
                    Raw::Eq(..) => (if a.ty == Int { "EqualI64" } else { "EqualBool" }, Bool),
                    Raw::Ne(..) => (
                        if a.ty == Int {
                            "NotEqualI64"
                        } else {
                            "NotEqualBool"
                        },
                        Bool,
                    ),
                    Raw::Le(..) => ("LessThanOrEqualI64", Bool),
                    Raw::Gt(..) => ("GreaterThanI64", Bool),
                    Raw::Ge(..) => ("GreaterThanOrEqualI64", Bool),
                    Raw::Xor(..) => ("XorBool", Bool),
                    _ => unreachable!(),
                };
                if a.ty != b.ty
                    || (op == "XorBool" && a.ty != Bool)
                    || (!matches!(
                        op,
                        "EqualI64" | "EqualBool" | "NotEqualI64" | "NotEqualBool" | "XorBool"
                    ) && a.ty != Int)
                {
                    return Err("SSA binary type".into());
                }
                self.operands(result, op, &[a, b])
            }
            Raw::Call(target, args) => {
                if self.scope.contains_key(target) {
                    return Err("shadowed SSA call".into());
                }
                let callee = *self.signatures.get(target).ok_or("unsupported SSA call")?;
                if args.len() != callee.params.len() {
                    return Err("SSA call arity".into());
                }
                let mut actuals = Vec::new();
                for (arg, t) in args.iter().zip(&callee.param_types) {
                    let v = self.lower(arg, depth + 1)?;
                    if v.ty != *t {
                        return Err("SSA call argument type".into());
                    }
                    actuals.push(v.id.to_string());
                }
                self.op(
                    callee.return_type,
                    "Call",
                    format!(
                        ",\"target\":{},\"args\":[{}]",
                        q(&callee.name),
                        actuals.join(",")
                    ),
                    actuals.len(),
                )
            }
            Raw::If(cond, yes, no) => {
                let c = self.lower(cond, depth + 1)?;
                if c.ty != Bool {
                    return Err("SSA branch condition type".into());
                }
                let from = self.current;
                let y = self.block()?;
                let n = self.block()?;
                self.budget.add(0, 0, 1)?;
                self.terminate(from,format!(r#"{{"op":"branch","condition":{},"yes":{{"target":"b{y}","args":[]}},"no":{{"target":"b{n}","args":[]}}}}"#,c.id))?;
                self.current = y;
                let a = self.lower(yes, depth + 1)?;
                let y_end = self.current;
                self.current = n;
                let b = self.lower(no, depth + 1)?;
                let n_end = self.current;
                if a.ty != b.ty {
                    return Err("SSA phi type".into());
                }
                let join = self.block()?;
                self.terminate(
                    y_end,
                    format!(
                        r#"{{"op":"jump","edge":{{"target":"b{join}","args":[{}]}}}}"#,
                        a.id
                    ),
                )?;
                self.terminate(
                    n_end,
                    format!(
                        r#"{{"op":"jump","edge":{{"target":"b{join}","args":[{}]}}}}"#,
                        b.id
                    ),
                )?;
                let v = self.fresh(a.ty, 2)?;
                self.blocks[join]
                    .phis
                    .push(format!(r#"{{"id":{},"type":{}}}"#, v.id, q(ty(v.ty))));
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
    if !fits_quoted_unit(unit) {
        return Err("SSA text budget".into());
    }
    if !crate::index_declarations_v1::logical_unit(unit)
        || source.len() > 1024 * 1024
        || source.starts_with('\u{feff}')
        || source.contains('\0')
    {
        return Err("invalid SSA source identity".into());
    }
    let functions = parse_linked_native(source, &[])?;
    linked_native::validate(&functions)?;
    if functions.is_empty() || functions.len() > 65 {
        return Err("SSA function budget".into());
    }
    let mut signatures = BTreeMap::new();
    for f in &functions {
        if !name(&f.name)
            || f.params.len() != f.param_types.len()
            || f.params.len() > 16
            || f.params.iter().any(|p| !name(p))
            || f.params.iter().collect::<BTreeSet<_>>().len() != f.params.len()
            || signatures.insert(f.name.clone(), f).is_some()
        {
            return Err("unsupported SSA signature".into());
        }
    }
    if !functions
        .iter()
        .any(|f| f.name == "main" && f.params.is_empty() && f.return_type == ScalarType::Int)
    {
        return Err("CFG main signature".into());
    }
    let mut budget = Budget::default();
    let mut rows = Vec::new();
    for f in &functions {
        let mut b = Builder {
            budget: &mut budget,
            signatures: &signatures,
            scope: BTreeMap::new(),
            blocks: Vec::new(),
            current: 0,
            next: 0,
        };
        b.block()?;
        let mut params = Vec::new();
        for (i, (p, t)) in f.params.iter().zip(&f.param_types).enumerate() {
            params.push(q(ty(*t)));
            let v = b.op(*t, "Argument", format!(",\"integer\":\"{i}\""), 0)?;
            b.scope.insert(p.clone(), v);
        }
        for (local, init) in &f.locals {
            if !name(local) || b.scope.contains_key(local) {
                return Err("unsupported SSA local".into());
            }
            let v = b.lower(init, 0)?;
            b.scope.insert(local.clone(), v);
        }
        let value = b.lower(&f.result, 0)?;
        if value.ty != f.return_type {
            return Err("SSA return type".into());
        }
        b.budget.add(0, 0, 1)?;
        b.terminate(
            b.current,
            format!(r#"{{"op":"return","value":{}}}"#, value.id),
        )?;
        let mut blocks = Vec::new();
        for (i, block) in b.blocks.into_iter().enumerate() {
            let term = block.term.ok_or("missing SSA terminator")?;
            blocks.push(format!(
                r#"{{"id":"b{i}","params":[{}],"ops":[{}],"term":{term}}}"#,
                block.phis.join(","),
                block.ops.join(",")
            ));
        }
        rows.push(format!(
            r#"{{"name":{},"params":[{}],"ret":{},"entry":"b0","blocks":[{}]}}"#,
            q(&f.name),
            params.join(","),
            q(ty(f.return_type)),
            blocks.join(",")
        ));
    }
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    let out = format!(
        r#"{{"schema":"atto-index-scalar-cfg-v1","unit":{},"source_sha256":{},"producer":"atto-source.cranelift","scope":"normal-flow-scalar-ssa","functions":[{}]}}"#,
        q(unit),
        q(&digest),
        rows.join(",")
    ) + "\n";
    if out.len() > RECEIPT_BYTE_LIMIT {
        return Err("SSA text budget".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHAIN: &str = "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n";
    #[test]
    fn canonical_chain_and_checked_add() {
        let out = emit(CHAIN, "src/scalar_chain.atto").unwrap();
        assert!(out.contains(r#""schema":"atto-index-scalar-cfg-v1""#));
        assert!(out.contains(
            r#""source_sha256":"0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6""#
        ));
        assert!(out.contains(r#"{"id":2,"type":"int","op":"CheckedAdd","left":0,"right":1}"#));
        assert!(
            out.contains(r#"{"id":1,"type":"int","op":"Call","target":"increment","args":[0]}"#)
        );
        assert!(out.contains(r#"{"id":2,"type":"int","op":"Call","target":"twice","args":[1]}"#));
        assert_eq!(out, emit(CHAIN, "src/scalar_chain.atto").unwrap());
    }
    #[test]
    fn conditional_edges_supply_join_parameter() {
        let out = emit(
            "fnc main(): int { if true then return 42; fi return 21; }",
            "main.atto",
        )
        .unwrap();
        assert!(out.contains(r#""op":"branch","condition":0,"yes":{"target":"b1","args":[]},"no":{"target":"b2","args":[]}"#));
        assert!(out.contains(r#""edge":{"target":"b3","args":[1]}"#));
        assert!(out.contains(r#""edge":{"target":"b3","args":[2]}"#));
        assert!(out.contains(r#""id":"b3","params":[{"id":3,"type":"int"}]"#));
    }
    #[test]
    fn canonical_prefix_conditional_has_typed_lazy_join() {
        for flag in ["true", "false"] {
            let src = format!(
                "fnc pick(bool enabled,int a,int b): int {{ return if enabled then a else b fi; }} fnc main(): int {{ return pick({flag},42,7); }}"
            );
            let out = emit(&src, "src/branch.atto").unwrap();
            assert_eq!(out, emit(&src, "src/branch.atto").unwrap());
            assert_eq!(out.matches(r#""op":"branch""#).count(), 1);
            assert!(out.contains(r#""params":["bool","int","int"]"#));
            assert!(out.contains(r#""op":"Call","target":"pick""#));
        }
        for bad in [
            "fnc main():int{return if true then 42 else 7;}",
            "fnc main():int{return if true then 42 fi;}",
            "fnc main():int{return if 1 then 42 else 7 fi;}",
            "fnc main():int{return if true then 42 else false fi;}",
            "fnc main():int{return if true then 42 else missing fi;}",
        ] {
            assert!(emit(bad, "src/invalid.atto").is_err(), "{bad}");
        }
    }
    #[test]
    fn cfg_and_declarations_share_lossless_unit_identity() {
        for unit in [
            "logical".to_string(),
            "main.ores".to_string(),
            "src/日本😀".to_string(),
            "src/é".to_string(),
            "src/e\u{301}".to_string(),
            "x".repeat(4096),
            "é".repeat(600),
        ] {
            let cfg = emit(CHAIN, &unit).unwrap();
            let facts = crate::index_declarations_v1::emit(CHAIN, &unit).unwrap();
            let field = format!(r#""unit":{}"#, q(&unit));
            assert!(cfg.contains(&field), "{unit}");
            assert!(facts.contains(&field), "{unit}");
            assert_eq!(cfg, emit(CHAIN, &unit).unwrap());
        }
        for bad in [
            "", "/a", "a/", "a//b", "a/./b", "a/../b", "a:b", "a\\\\b", "a\u{85}b",
        ] {
            assert!(emit(CHAIN, bad).is_err());
            assert!(crate::index_declarations_v1::emit(CHAIN, bad).is_err());
        }
        assert!(emit(CHAIN, &"x".repeat(1048576)).is_err());
    }
    #[test]
    fn exact_cfg_receipt_budget_keeps_identity_lossless() {
        let fixed = emit(CHAIN, "x").unwrap().len() - 1;
        assert!(fixed > 0 && fixed < RECEIPT_BYTE_LIMIT);
        let payload = RECEIPT_BYTE_LIMIT - fixed;
        let ascii = "x".repeat(payload);
        let escaped = "\"".repeat(payload / 2) + &"x".repeat(payload % 2);
        for key in [ascii, escaped] {
            assert!(crate::index_declarations_v1::logical_unit(&key));
            let receipt = emit(CHAIN, &key).unwrap();
            assert_eq!(receipt.len(), RECEIPT_BYTE_LIMIT);
            assert!(receipt.contains(&format!("\"unit\":{}", q(&key))));
            assert_eq!(receipt, emit(CHAIN, &key).unwrap());
            assert_eq!(emit(CHAIN, &(key + "x")).unwrap_err(), "SSA text budget");
        }
        for key in [
            "x".repeat(RECEIPT_BYTE_LIMIT + 1),
            "é".repeat(RECEIPT_BYTE_LIMIT / 2 + 1),
            "\"".repeat(RECEIPT_BYTE_LIMIT / 2),
        ] {
            assert!(crate::index_declarations_v1::logical_unit(&key));
            assert!(!fits_quoted_unit(&key));
            assert_eq!(emit(CHAIN, &key).unwrap_err(), "SSA text budget");
        }
        println!("CRANELIFT_CFG_RECEIPT_BOUNDARY_PASS exact=2 one_over=2 preflight=3");
    }
    #[test]
    fn invalid_and_unsupported_sources_reject() {
        for bad in [
            "fnc main(): int { return missing; }",
            "fnc main(): int { return true; }",
            "fnc main(): int { return absent(1); }",
        ] {
            assert!(emit(bad, "main.atto").is_err(), "{bad}");
        }
        for bad in ["../main.atto", "src//main.atto", "src/a:b.atto"] {
            assert!(emit(CHAIN, bad).is_err(), "{bad}");
        }
    }
}
