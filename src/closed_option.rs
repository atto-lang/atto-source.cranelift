//! Restricted nonescaping sums: exhaustive scalar match or direct Option status query.
//! No nominal Error allocation, general ADT ABI, or host evaluation.
//! The unobservable tag/error envelope is erased only after full typed admission.
use super::{
    Expr, MAX_DEPTH, Parser, Program, Token, integer_digits, is_java_v1_reserved_parameter_name,
    validate_ast_depth,
};

pub(super) fn identifier(p: &mut Parser<'_>) -> Result<String, String> {
    let name = p.name()?;
    if is_java_v1_reserved_parameter_name(&name)
        || matches!(
            name.as_str(),
            "int"
                | "main"
                | "Option"
                | "Result"
                | "Some"
                | "None"
                | "Ok"
                | "Err"
                | "Error"
                | "on"
                | "over"
                | "unwrap"
                | "Integer"
                | "seq"
                | "sync"
                | "task"
                | "infer"
                | "trap!"
        )
    {
        return Err("E_CLOSED_OPTION_NAME".into());
    }
    Ok(name)
}

// Deliberately separate expression grammar: only signed integer literals,
// immutable entry parameters, and checked arithmetic. No implicit coercion,
// locals, calls, effects, casts, ownership operators, or aggregate escape.
fn scalar(p: &mut Parser<'_>, min: u8, depth: usize) -> Result<Expr, String> {
    if depth > MAX_DEPTH {
        return Err("E_CLOSED_OPTION_DEPTH".into());
    }
    let mut lhs = if p.take(Token::Punct(b'-'))? {
        if let Token::Number(n) = p.current {
            if super::is_i64_min_magnitude(&integer_digits(n)?) {
                p.next()?;
                p.node(Expr::Literal(i64::MIN))?
            } else {
                let v = scalar(p, 5, depth + 1)?;
                p.node(Expr::Neg(Box::new(v)))?
            }
        } else {
            let v = scalar(p, 5, depth + 1)?;
            p.node(Expr::Neg(Box::new(v)))?
        }
    } else if p.take(Token::Punct(b'('))? {
        let value = scalar(p, 0, depth + 1)?;
        p.expect(Token::Punct(b')'))?;
        value
    } else {
        match p.current {
            Token::Number(n) => {
                let value = integer_digits(n)?
                    .parse::<i64>()
                    .map_err(|_| "E_CLOSED_OPTION_LITERAL")?;
                p.next()?;
                p.node(Expr::Literal(value))?
            }
            Token::Word(name) => {
                let index = p
                    .parameters
                    .iter()
                    .position(|n| n == name)
                    .ok_or("E_CLOSED_OPTION_SCALAR_NAME")?;
                p.next()?;
                p.node(Expr::Param(index))?
            }
            _ => return Err("E_CLOSED_OPTION_SCALAR".into()),
        }
    };
    loop {
        let (bp, op) = match p.current {
            Token::Punct(op @ (b'+' | b'-')) => (1, op),
            Token::Punct(op @ (b'*' | b'/')) => (3, op),
            _ => break,
        };
        if bp < min {
            break;
        }
        p.next()?;
        let rhs = scalar(p, bp + 1, depth + 1)?;
        let (a, b) = (Box::new(lhs), Box::new(rhs));
        lhs = p.node(match op {
            b'+' => Expr::Add(a, b),
            b'-' => Expr::Sub(a, b),
            b'*' => Expr::Mul(a, b),
            b'/' => Expr::Div(a, b),
            _ => unreachable!(),
        })?;
    }
    Ok(lhs)
}

// A single unused, declared scalar refinement is admitted structurally.
// It has no runtime representation or authority in this closed profile.
pub(super) fn signed_bound(p: &mut Parser<'_>) -> Result<i64, String> {
    let negative = p.take(Token::Punct(b'-'))?;
    let Token::Number(n) = p.current else {
        return Err("E_CLOSED_REFINEMENT_BOUND".into());
    };
    let digits = integer_digits(n)?;
    let bound = if negative && super::is_i64_min_magnitude(&digits) {
        i64::MIN
    } else {
        let value = digits
            .parse::<i64>()
            .map_err(|_| "E_CLOSED_REFINEMENT_BOUND")?;
        if negative { -value } else { value }
    };
    p.next()?;
    Ok(bound)
}

fn refinement(p: &mut Parser<'_>) -> Result<Option<String>, String> {
    if !p.take(Token::Word("declare"))? {
        return Ok(None);
    }
    p.expect(Token::Word("type"))?;
    let name = identifier(p)?;
    if matches!(
        name.as_str(),
        "i32"
            | "i64"
            | "bool"
            | "string"
            | "void"
            | "Integer"
            | "Array"
            | "Map"
            | "Tuple"
            | "Record"
            | "Entry"
            | "Pair"
            | "Future"
            | "Error"
            | "self"
            | "where"
            | "declare"
            | "type"
    ) {
        return Err("E_CLOSED_REFINEMENT_NAME".into());
    }
    p.expect(Token::Punct(b'='))?;
    p.expect(Token::Word("int"))?;
    p.expect(Token::Word("where"))?;
    p.expect(Token::Word("self"))?;
    // The shared lexer records the end of the current token. Require
    // adjacent >= and <= rather than accepting two unrelated operators.
    if p.current != Token::Punct(b'>') || p.input.as_bytes().get(p.pos) != Some(&b'=') {
        return Err("E_CLOSED_REFINEMENT_LOWER".into());
    }
    p.next()?;
    p.expect(Token::Punct(b'='))?;
    let lo = signed_bound(p)?;
    p.expect(Token::Word("and"))?;
    p.expect(Token::Word("self"))?;
    if p.current != Token::Punct(b'<') || p.input.as_bytes().get(p.pos) != Some(&b'=') {
        return Err("E_CLOSED_REFINEMENT_UPPER".into());
    }
    p.next()?;
    p.expect(Token::Punct(b'='))?;
    let hi = signed_bound(p)?;
    if lo > hi {
        return Err("E_CLOSED_REFINEMENT_EMPTY".into());
    }
    p.expect(Token::Punct(b';'))?;
    Ok(Some(name))
}

// Composite operators must be adjacent bytes, not separate tokens.
pub(super) fn adjacent_pair(p: &mut Parser<'_>, first: u8, second: u8) -> Result<(), String> {
    if p.current != Token::Punct(first) || p.input.as_bytes().get(p.pos) != Some(&second) {
        return Err("E_CLOSED_OPTION_OPERATOR_ADJACENCY".into());
    }
    p.next()?;
    p.expect(Token::Punct(second))
}

enum Variant {
    Success(Box<Expr>),
    Failure(Option<Box<Expr>>),
}
impl Variant {
    fn is_success(&self) -> bool {
        matches!(self, Self::Success(_))
    }
}
fn variant(p: &mut Parser<'_>, result: bool) -> Result<Variant, String> {
    if !result && p.take(Token::Word("None"))? {
        return Ok(Variant::Failure(None));
    }
    let success = if result {
        if p.take(Token::Word("Ok"))? {
            true
        } else {
            p.expect(Token::Word("Err"))?;
            false
        }
    } else {
        p.expect(Token::Word("Some"))?;
        true
    };
    p.expect(Token::Punct(b'('))?;
    let value = scalar(p, 0, 0)?;
    validate_ast_depth(&value)?;
    p.expect(Token::Punct(b')'))?;
    Ok(if success {
        Variant::Success(Box::new(value))
    } else {
        Variant::Failure(Some(Box::new(value)))
    })
}

enum OptionValue {
    Closed(Variant),
    Conditional(Box<Expr>, Variant, Variant),
}

// Evaluate an unobserved Err payload before fallback so native faults
// cannot be erased by eliminating the nonescaping tag.
fn lower_variant(p: &mut Parser<'_>, variant: Variant, fallback: Expr) -> Result<Expr, String> {
    match variant {
        Variant::Success(value) => Ok(*value),
        Variant::Failure(None) => Ok(fallback),
        Variant::Failure(Some(error)) => p.node(Expr::Seq(vec![*error, fallback])),
    }
}

// A status-only projection consumes the tag, but must not erase evaluation
// of the initializer's payload. The selected scalar branch runs afterwards.
fn lower_status_variant(
    p: &mut Parser<'_>,
    variant: Variant,
    wants_ok: bool,
    yes: Expr,
    no: Expr,
) -> Result<Expr, String> {
    let selected = if variant.is_success() == wants_ok {
        yes
    } else {
        no
    };
    match variant {
        Variant::Success(value) => p.node(Expr::Seq(vec![*value, selected])),
        Variant::Failure(None) => Ok(selected),
        Variant::Failure(Some(_)) => Err("E_CLOSED_OPTION_STATUS_KIND".into()),
    }
}

fn parse_status_return(
    p: &mut Parser<'_>,
    binding: &str,
    option: OptionValue,
) -> Result<Expr, String> {
    p.expect(Token::Punct(b'('))?;
    if !p.take(Token::Word("trap"))? {
        p.expect(Token::Word("trap!"))?;
    }
    if p.name()? != binding {
        return Err("E_CLOSED_OPTION_SUBJECT".into());
    }
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b'.'))?;
    let wants_ok = if p.take(Token::Word("is_ok"))? {
        true
    } else {
        p.expect(Token::Word("is_err"))?;
        false
    };
    p.expect(Token::Punct(b'('))?;
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b'?'))?;
    let yes = scalar(p, 0, 0)?;
    p.expect(Token::Punct(b':'))?;
    let no = scalar(p, 0, 0)?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&yes)?;
    validate_ast_depth(&no)?;
    match option {
        OptionValue::Closed(value) => lower_status_variant(p, value, wants_ok, yes, no),
        OptionValue::Conditional(cond, some, other) => {
            let first = lower_status_variant(p, some, wants_ok, yes.clone(), no.clone())?;
            let second = lower_status_variant(p, other, wants_ok, yes, no)?;
            p.node(Expr::Choose(cond, Box::new(first), Box::new(second)))
        }
    }
}

pub(super) fn parse(text: &str) -> Result<Program, String> {
    // Original shared lexer controls all source envelope and authority checks.
    // Mode switch happens only after the first token; no other parser uses it.
    let mut p = Parser::new(text)?;
    p.closed_option_profile = true;
    let declared = refinement(&mut p)?;
    p.take(Token::Word("pub"))?;
    p.expect(Token::Word("fnc"))?;
    p.expect(Token::Word("main"))?;
    p.expect(Token::Punct(b'('))?;
    if !p.take(Token::Punct(b')'))? {
        let type_first = p.take(Token::Word("int"))?;
        let name = identifier(&mut p)?;
        if declared.as_ref() == Some(&name) {
            return Err("E_CLOSED_REFINEMENT_SHADOW".into());
        }
        if !type_first {
            p.expect(Token::Punct(b':'))?;
            p.expect(Token::Word("int"))?;
        }
        p.parameters.push(name);
        p.expect(Token::Punct(b')'))?;
    }
    if !p.take(Token::Punct(b':'))? {
        adjacent_pair(&mut p, b'-', b'>')?;
    }
    p.expect(Token::Word("int"))?;
    p.expect(Token::Punct(b'{'))?;
    p.expect(Token::Word("val"))?;
    let is_result = p.take(Token::Word("Result"))?;
    if !is_result {
        p.expect(Token::Word("Option"))?;
    }
    p.expect(Token::Punct(b'<'))?;
    p.expect(Token::Word("int"))?;
    if is_result {
        p.expect(Token::Punct(b','))?;
        p.expect(Token::Word("int"))?;
    }
    p.expect(Token::Punct(b'>'))?;
    let binding = identifier(&mut p)?;
    if p.parameters.contains(&binding) || declared.as_ref() == Some(&binding) {
        return Err("E_CLOSED_OPTION_SHADOW".into());
    }
    p.expect(Token::Punct(b'='))?;
    let option = if matches!(p.current, Token::Word("Some" | "None" | "Ok" | "Err")) {
        OptionValue::Closed(variant(&mut p, is_result)?)
    } else {
        let left = scalar(&mut p, 0, 0)?;
        p.expect(Token::Word("eq"))?;
        let right = scalar(&mut p, 0, 0)?;
        let condition = p.node(Expr::Compare(0, Box::new(left), Box::new(right)))?;
        validate_ast_depth(&condition)?;
        p.expect(Token::Punct(b'?'))?;
        let yes = variant(&mut p, is_result)?;
        p.expect(Token::Punct(b':'))?;
        let no = variant(&mut p, is_result)?;
        if yes.is_success() == no.is_success() {
            return Err("E_CLOSED_OPTION_TAGS".into());
        }
        OptionValue::Conditional(Box::new(condition), yes, no)
    };
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Word("return"))?;
    if p.current == Token::Punct(b'(') {
        // Direct local Option only; no existing Result or nominal Error ABI.
        if is_result || declared.is_some() {
            return Err("E_CLOSED_OPTION_STATUS_KIND".into());
        }
        let result = parse_status_return(&mut p, &binding, option)?;
        validate_ast_depth(&result)?;
        return Ok(Program {
            parameters: p.parameters,
            locals: vec![],
            result,
            trace_steps: vec![],
        });
    }
    if !p.take(Token::Word("trap"))? {
        p.expect(Token::Word("trap!"))?;
    }
    if p.name()? != binding {
        return Err("E_CLOSED_OPTION_SUBJECT".into());
    }
    p.expect(Token::Punct(b'.'))?;
    p.expect(Token::Word("unwrap"))?;
    p.expect(Token::Punct(b'('))?;
    p.expect(Token::Punct(b')'))?;
    adjacent_pair(&mut p, b'|', b'>')?;
    p.expect(Token::Word("match"))?;
    p.expect(Token::Punct(b'<'))?;
    p.expect(Token::Word("int"))?;
    p.expect(Token::Punct(b'>'))?;
    p.expect(Token::Word("over"))?;
    p.expect(Token::Word("on"))?;
    p.expect(Token::Word("Ok"))?;
    p.expect(Token::Punct(b'('))?;
    let payload = identifier(&mut p)?;
    if payload == binding || p.parameters.contains(&payload) || declared.as_ref() == Some(&payload)
    {
        return Err("E_CLOSED_OPTION_PATTERN_SHADOW".into());
    }
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b':'))?;
    p.expect(Token::Word("int"))?;
    adjacent_pair(&mut p, b'-', b'>')?;
    if p.name()? != payload {
        return Err("E_CLOSED_OPTION_PAYLOAD".into());
    }
    p.expect(Token::Punct(b','))?;
    p.expect(Token::Word("on"))?;
    p.expect(Token::Word("Err"))?;
    p.expect(Token::Punct(b'('))?;
    p.expect(Token::Punct(b')'))?;
    p.expect(Token::Punct(b':'))?;
    p.expect(Token::Word("int"))?;
    adjacent_pair(&mut p, b'-', b'>')?;
    let fallback = scalar(&mut p, 0, 0)?;
    validate_ast_depth(&fallback)?;
    p.take(Token::Punct(b','))?;
    p.expect(Token::Word("end"))?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    // All source is admitted first, including the discarded arm. Lower only
    // nonescaping, unobservable sums. The existing checked native CFG handles
    // conditional laziness and arithmetic errors; trap! does not catch those.
    let result = match option {
        OptionValue::Closed(value) => lower_variant(&mut p, value, fallback)?,
        OptionValue::Conditional(cond, yes, no) => {
            let yes = lower_variant(&mut p, yes, fallback.clone())?;
            let no = lower_variant(&mut p, no, fallback)?;
            p.node(Expr::Choose(cond, Box::new(yes), Box::new(no)))?
        }
    };
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: p.parameters,
        locals: vec![],
        result,
        trace_steps: vec![],
    })
}

#[cfg(test)]
mod status_projection_tests {
    use super::*;

    fn source(init: &str, spelling: &str, query: &str, yes: &str, no: &str) -> String {
        format!(
            "pub fnc main(int n):int {{ val Option<int> item = {init}; return ({spelling} item).{query}() ? {yes} : {no}; }}"
        )
    }

    #[test]
    fn closed_option_status_queries_reach_real_native_scalar_compiler() {
        for spelling in ["trap!", "trap"] {
            for query in ["is_ok", "is_err"] {
                for (init, present) in [("Some(n)", true), ("None", false)] {
                    let text = source(init, spelling, query, "42", "7");
                    let p = crate::frontend::parse(&text).expect("typed status query");
                    assert!(p.locals.is_empty());
                    assert!(p.trace_steps.is_empty());
                    let expected = if present == (query == "is_ok") { 42 } else { 7 };
                    let native = crate::backend::compile(&p).expect("native status query");
                    for arg in [i64::MIN, -1, 0, 1, i64::MAX] {
                        assert_eq!(native.run(&[arg]), Ok(expected));
                    }
                }
            }
        }
    }

    #[test]
    fn initializer_and_selected_arm_faults_remain_terminal() {
        let conditional = source("n eq 0 ? None : Some(42 / n)", "trap!", "is_ok", "42", "7");
        let compiled =
            crate::backend::compile(&crate::frontend::parse(&conditional).unwrap()).unwrap();
        assert_eq!(compiled.run(&[0]), Ok(7));
        assert_eq!(compiled.run(&[1]), Ok(42));
        let payload_fault = source("Some(n + 1)", "trap!", "is_ok", "42", "7");
        let compiled =
            crate::backend::compile(&crate::frontend::parse(&payload_fault).unwrap()).unwrap();
        assert_eq!(
            compiled.run(&[i64::MAX]),
            Err("i64 arithmetic overflow".into())
        );
        let lazy = source("None", "trap", "is_ok", "1 / 0", "42");
        assert_eq!(
            crate::backend::compile(&crate::frontend::parse(&lazy).unwrap())
                .unwrap()
                .run(&[0]),
            Ok(42)
        );
        let selected_fault = source("None", "trap!", "is_err", "1 / 0", "42");
        assert!(
            crate::backend::compile(&crate::frontend::parse(&selected_fault).unwrap())
                .unwrap()
                .run(&[0])
                .is_err()
        );
    }

    #[test]
    fn closed_match_trap_alias_preserves_lowering() {
        for (ty, init) in [
            ("Option<int>", "Some(n)"),
            ("Option<int>", "None"),
            ("Result<int,int>", "Ok(n)"),
            ("Result<int,int>", "Err(n + 1)"),
        ] {
            let source = format!(
                "pub fnc main(int n):int {{ val {ty} item = {init}; \
                 return trap! item.unwrap() |> match<int> over \
                 on Ok(x):int -> x, on Err():int -> 7 end; }}"
            );
            let alias = source.replace("trap!", "trap");
            let expected = crate::frontend::parse(&source).unwrap();
            assert_eq!(crate::frontend::parse(&alias).unwrap(), expected);
            for invalid in ["trap other", "trap ! item", "throw item", "trap!eq item"] {
                assert!(crate::frontend::parse(&alias.replace("trap item", invalid)).is_err());
            }
        }
    }

    #[test]
    fn incomplete_and_out_of_profile_programs_do_not_admit() {
        let valid = source("Some(n)", "trap!", "is_ok", "42", "7");
        for bad in [
            valid.replace("trap! item", "trap! other"),
            valid.replace("is_ok()", "is_ok(1)"),
            valid.replace("is_ok()", "unwrap()"),
            valid.replace("Option<int>", "Option<bool>"),
            valid.replace("val Option", "let Option"),
            valid.replace("Some(n)", "Some(unknown())"),
            valid.replace("42 : 7", "42 : unknown()"),
            valid.replace("Some(n)", "Some(n); defer unknown()"),
            valid.replace("Some(n)", "Some(n); val int extra = 1"),
            valid.replace(
                "val Option<int> item = Some(n)",
                "val Result<int,int> item = Ok(n)",
            ),
            valid.clone() + " fnc extra():int { return 1; }",
        ] {
            assert!(parse(&bad).is_err(), "closed profile admitted {bad}");
            assert!(
                crate::frontend::parse(&bad).is_err(),
                "source entry admitted {bad}"
            );
        }
    }
}
