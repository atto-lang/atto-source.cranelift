//! Metadata-only audit over the existing Cranelift scalar lexer.
use super::{Parser, Token, reject_source_unicode_controls};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    MetadataOnly,
    SignatureMismatch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scalar {
    Int,
    Bool,
    Void,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Param(Scalar, bool);
#[derive(Debug, PartialEq, Eq)]
struct Signature(String, Vec<Param>, Scalar);
type R<T> = Result<T, String>;
fn deny(why: &str) -> String {
    format!("CRANELIFT_ACTOR_SCALAR_HEADER: {why}")
}
struct Cursor<'a> {
    p: Parser<'a>,
    count: usize,
}
impl<'a> Cursor<'a> {
    fn new(source: &'a str) -> R<Self> {
        if source.is_empty() || source.len() > 65536 {
            return Err(deny("source budget"));
        }
        reject_source_unicode_controls(source)?;
        Ok(Self {
            p: Parser::new(source)?,
            count: 1,
        })
    }
    fn next(&mut self) -> R<()> {
        self.count += 1;
        if self.count > 8192 {
            return Err(deny("token budget"));
        }
        self.p.next()
    }
    fn eat(&mut self, t: Token<'a>) -> R<bool> {
        if t == Token::End || self.p.current != t {
            return Ok(false);
        }
        self.next()?;
        Ok(true)
    }
    fn need(&mut self, t: Token<'a>) -> R<()> {
        if self.eat(t)? {
            Ok(())
        } else {
            Err(deny("unexpected header token"))
        }
    }
    fn word(&mut self, w: &'a str) -> R<()> {
        self.need(Token::Word(w))
    }
    fn sym(&mut self, c: u8) -> R<()> {
        self.need(Token::Punct(c))
    }
    fn name(&mut self) -> R<String> {
        let Token::Word(w) = self.p.current else {
            return Err(deny("expected identifier"));
        };
        if w.is_empty()
            || !w.as_bytes().iter().enumerate().all(|(i, c)| {
                c.is_ascii_alphabetic() || *c == b'_' || (i > 0 && c.is_ascii_digit())
            })
            || super::JAVA_V1_RESERVED_PARAMETER_NAMES.contains(&w)
            || matches!(
                w,
                "declare"
                    | "pub"
                    | "mtd"
                    | "namespace"
                    | "implements"
                    | "mut"
                    | "self"
                    | "bool"
                    | "void"
                    | "init"
                    | "send"
                    | "receive"
                    | "end_with_cleanup"
                    | "tear_down"
                    | "handle_state"
                    | "on_panic"
                    | "on_throw"
                    | "on_throws"
                    | "on_raise"
                    | "on_recover"
                    | "on_start"
                    | "on_stop"
                    | "on_restart"
            )
        {
            return Err(deny("invalid or reserved identity"));
        }
        self.next()?;
        Ok(w.into())
    }
    fn namespace(&mut self) -> R<String> {
        self.eat(Token::Word("use"))?;
        self.word("namespace")?;
        let n = self.name()?;
        self.sym(b';')?;
        Ok(n)
    }
    fn finish(&self) -> R<()> {
        if self.p.current == Token::End {
            Ok(())
        } else {
            Err(deny("trailing declarations"))
        }
    }
    fn scalar(&mut self, result: bool) -> R<Scalar> {
        if self.eat(Token::Word("int"))? {
            Ok(Scalar::Int)
        } else if self.eat(Token::Word("bool"))? {
            Ok(Scalar::Bool)
        } else if result && self.eat(Token::Word("void"))? {
            Ok(Scalar::Void)
        } else {
            Err(deny("unsupported scalar or ownership"))
        }
    }
    fn signature(&mut self) -> R<Signature> {
        let name = self.name()?;
        self.sym(b'(')?;
        let mut params = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        if !self.eat(Token::Punct(b')'))? {
            loop {
                if params.len() >= 32 {
                    return Err(deny("parameter budget"));
                }
                let ty = self.scalar(false)?;
                let mutable = self.eat(Token::Word("mut"))?;
                if !names.insert(self.name()?) {
                    return Err(deny("duplicate parameter"));
                }
                params.push(Param(ty, mutable));
                if self.eat(Token::Punct(b')'))? {
                    break;
                }
                self.sym(b',')?;
            }
        }
        self.sym(b':')?;
        Ok(Signature(name, params, self.scalar(true)?))
    }
    fn body(&mut self) -> R<()> {
        self.sym(b'{')?;
        let mut depth = 1;
        while depth > 0 {
            match self.p.current {
                Token::End => return Err(deny("unclosed body")),
                Token::Punct(b'{') => {
                    depth += 1;
                    if depth > 128 {
                        return Err(deny("body depth budget"));
                    }
                }
                Token::Punct(b'}') => depth -= 1,
                _ => {}
            }
            self.next()?;
        }
        Ok(())
    }
}
/// Three source units, no body verification, authenticated package linking or JIT authority.
pub fn verify(actor: &str, contract: &str, method: &str) -> R<Admission> {
    let mut a = Cursor::new(actor)?;
    let ns = a.namespace()?;
    a.word("declare")?;
    a.word("pub")?;
    a.word("actor")?;
    let owner = a.name()?;
    a.word("implements")?;
    let api = a.name()?;
    a.sym(b';')?;
    a.finish()?;
    let mut c = Cursor::new(contract)?;
    if c.namespace()? != ns {
        return Err(deny("contract namespace mismatch"));
    }
    c.word("define")?;
    c.word("pub")?;
    c.word("contract")?;
    if c.name()? != api {
        return Err(deny("contract identity mismatch"));
    }
    c.word("for")?;
    c.word("actor")?;
    c.word("as")?;
    c.word("mtd")?;
    let required = c.signature()?;
    c.sym(b';')?;
    c.word("end")?;
    c.finish()?;
    let mut m = Cursor::new(method)?;
    if m.namespace()? != ns {
        return Err(deny("method namespace mismatch"));
    }
    m.word("pub")?;
    m.word("mtd")?;
    m.sym(b'(')?;
    if m.name()? != owner {
        return Err(deny("actor identity mismatch"));
    }
    m.word("self")?;
    m.sym(b')')?;
    let actual = m.signature()?;
    m.body()?;
    m.finish()?;
    Ok(if required == actual {
        Admission::MetadataOnly
    } else {
        Admission::SignatureMismatch
    })
}
