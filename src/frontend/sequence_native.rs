//! Closed sequence grammar using the ordinary frontend lexer, not source rewriting.
use crate::frontend::{Parser, Token};
fn bad() -> String {
    "E_UNSUPPORTED: bounded scalar sequence profile".into()
}
#[derive(Clone, Copy)]
pub(crate) enum Index {
    Local,
    Literal(i64),
}
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Read(Index),
    Write(Index, i64),
    Sort { descending: bool },
}
pub(crate) struct Plan {
    pub(crate) boolean_cells: bool,
    pub(crate) selected: i64,
    pub(crate) cells: Vec<i64>,
    pub(crate) ops: Vec<Op>,
}
struct Reader<'a> {
    p: Parser<'a>,
}
impl Reader<'_> {
    fn eat_word(&mut self, w: &str) -> Result<bool, String> {
        if self.p.current != Token::Word(w) {
            return Ok(false);
        }
        self.p.next()?;
        Ok(true)
    }
    fn word(&mut self, w: &str) -> Result<(), String> {
        if self.eat_word(w)? {
            Ok(())
        } else {
            Err(bad())
        }
    }
    fn eat(&mut self, c: u8) -> Result<bool, String> {
        if self.p.current != Token::Punct(c) {
            return Ok(false);
        }
        self.p.next()?;
        Ok(true)
    }
    fn punct(&mut self, c: u8) -> Result<(), String> {
        if self.eat(c)? { Ok(()) } else { Err(bad()) }
    }
    fn name(&mut self) -> Result<String, String> {
        let n = self.p.aggregate_name()?;
        if !matches!(n.as_str(), "selector" | "index" | "slots" | "pair") {
            return Err(bad());
        }
        Ok(n)
    }
    fn num(&mut self) -> Result<i64, String> {
        let neg = self.eat(b'-')?;
        let Token::Number(n) = self.p.current else {
            return Err(bad());
        };
        if n.is_empty() || n.len() > 19 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let v = if neg {
            format!("-{n}").parse::<i64>()
        } else {
            n.parse::<i64>()
        }
        .map_err(|_| bad())?;
        self.p.next()?;
        Ok(v)
    }
    fn cell(&mut self, boolean_cells: bool) -> Result<i64, String> {
        if !boolean_cells {
            return self.num();
        }
        if self.eat_word("false")? {
            Ok(0)
        } else if self.eat_word("true")? {
            Ok(1)
        } else {
            Err(bad())
        }
    }
    fn index(&mut self, binding: &str) -> Result<Index, String> {
        self.punct(b'[')?;
        let i = if self.eat_word(binding)? {
            Index::Local
        } else {
            Index::Literal(self.num()?)
        };
        self.punct(b']')?;
        Ok(i)
    }
    fn parse(&mut self) -> Result<Plan, String> {
        self.word("fnc")?;
        let selector = self.name()?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b':')?;
        self.word("int")?;
        self.punct(b'{')?;
        self.word("return")?;
        let selected = self.num()?;
        self.punct(b';')?;
        self.punct(b'}')?;
        self.word("pub")?;
        self.word("fnc")?;
        self.word("main")?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b':')?;
        self.word("void")?;
        self.punct(b'{')?;
        let array = self.eat_word("val")?;
        let mut boolean_cells = false;
        if array {
            self.word("Array")?;
            self.punct(b'<')?;
            boolean_cells = self.eat_word("bool")?;
            if !boolean_cells {
                self.word("int")?;
            }
            self.punct(b'>')?;
        } else {
            self.word("const")?;
        }
        let root = self.name()?;
        if root == selector {
            return Err(bad());
        }
        self.punct(b'=')?;
        let close = if array {
            self.punct(b'[')?;
            b']'
        } else {
            self.word("tuple")?;
            self.punct(b'(')?;
            b')'
        };
        let mut cells = Vec::new();
        loop {
            if cells.len() == 16 {
                return Err(bad());
            }
            cells.push(self.cell(boolean_cells)?);
            if self.eat(close)? {
                break;
            }
            self.punct(b',')?;
        }
        self.punct(b';')?;
        self.word("val")?;
        self.word("int")?;
        let binding = self.name()?;
        if binding == root || binding == selector {
            return Err(bad());
        }
        self.punct(b'=')?;
        self.word(&selector)?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b';')?;
        let mut ops = Vec::new();
        while !self.eat_word("return")? {
            if ops.len() == 32 {
                return Err(bad());
            }
            if self.eat_word("stdio")? {
                self.punct(b'.')?;
                self.word("println")?;
                self.punct(b'(')?;
                self.word(&root)?;
                let i = self.index(&binding)?;
                self.punct(b')')?;
                self.punct(b';')?;
                ops.push(Op::Read(i));
            } else if array && self.eat_word(if boolean_cells { "Boolean" } else { "Integer" })? {
                self.punct(b'.')?;
                self.word("sort")?;
                self.punct(b'(')?;
                self.word(&root)?;
                self.punct(b')')?;
                self.punct(b';')?;
                ops.push(Op::Sort { descending: false });
            } else if array && self.eat_word(&root)? {
                if self.eat(b'.')? {
                    let descending = if self.eat_word("sort")? {
                        false
                    } else if self.eat_word("sort_desc")? {
                        true
                    } else {
                        return Err(bad());
                    };
                    self.punct(b'(')?;
                    self.punct(b')')?;
                    self.punct(b';')?;
                    ops.push(Op::Sort { descending });
                } else {
                    let i = self.index(&binding)?;
                    self.punct(b'=')?;
                    let v = self.cell(boolean_cells)?;
                    self.punct(b';')?;
                    ops.push(Op::Write(i, v));
                }
            } else {
                return Err(bad());
            }
        }
        self.punct(b';')?;
        self.punct(b'}')?;
        if self.p.current != Token::End || ops.is_empty() {
            return Err(bad());
        }
        Ok(Plan {
            boolean_cells,
            selected,
            cells,
            ops,
        })
    }
}
pub(crate) fn parse(source: &str) -> Result<Plan, String> {
    if source.len() > 65536
        || source.bytes().any(|b| {
            b >= 127 || (b < 32 && !matches!(b, b'\t' | b'\r' | b'\n' | b'\x0b' | b'\x0c'))
        })
    {
        return Err(bad());
    }
    // This private reader alone may lex Array; its closed grammar must still
    // consume and validate every token before native lowering. The ordinary
    // scalar parser and its safe-collection gate remain unchanged.
    let mut p = Parser::new(source)?;
    p.strict_fixed_arrays = true;
    Reader { p }.parse()
}

#[derive(Clone, Copy)]
pub(crate) enum GrowOp {
    Add(i64),
    Read(Index),
    Write(Index, i64),
    Size,
}
pub(crate) struct GrowPlan {
    pub(crate) selected: i64,
    pub(crate) ops: Vec<GrowOp>,
}
impl Reader<'_> {
    fn grow_name(&mut self) -> Result<String, String> {
        let n = self.p.aggregate_name()?;
        if !matches!(
            n.as_str(),
            "selector" | "index" | "slots" | "pair" | "v" | "chosen"
        ) {
            return Err(bad());
        }
        Ok(n)
    }
    fn growing(&mut self) -> Result<GrowPlan, String> {
        self.word("fnc")?;
        let selector = self.grow_name()?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b':')?;
        self.word("int")?;
        self.punct(b'{')?;
        self.word("return")?;
        let selected = self.num()?;
        self.punct(b';')?;
        self.punct(b'}')?;
        self.word("pub")?;
        self.word("fnc")?;
        self.word("main")?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b':')?;
        self.word("void")?;
        self.punct(b'{')?;
        self.word("let")?;
        self.word("mut")?;
        self.word("Array")?;
        self.punct(b'<')?;
        self.word("int")?;
        self.punct(b'>')?;
        let root = self.grow_name()?;
        if root == selector {
            return Err(bad());
        }
        self.punct(b'=')?;
        self.word("new")?;
        self.word("Array")?;
        self.punct(b'<')?;
        self.word("int")?;
        self.punct(b'>')?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b';')?;
        self.word("val")?;
        self.word("int")?;
        let binding = self.grow_name()?;
        if binding == root || binding == selector {
            return Err(bad());
        }
        self.punct(b'=')?;
        self.word(&selector)?;
        self.punct(b'(')?;
        self.punct(b')')?;
        self.punct(b';')?;
        let mut ops = Vec::new();
        while !self.eat_word("return")? {
            if ops.len() == 32 {
                return Err(bad());
            }
            let print = self.eat_word("stdio")?;
            if print {
                self.punct(b'.')?;
                self.word("println")?;
                self.punct(b'(')?;
            }
            self.word(&root)?;
            self.punct(b'.')?;
            let op = if print && self.eat_word("size")? {
                GrowOp::Size
            } else if !print && self.eat_word("add")? {
                self.punct(b'(')?;
                let v = self.num()?;
                self.punct(b')')?;
                GrowOp::Add(v)
            } else {
                self.word(if print { "get" } else { "set" })?;
                self.punct(b'(')?;
                let i = if self.eat_word(&binding)? {
                    Index::Local
                } else {
                    Index::Literal(self.num()?)
                };
                let op = if print {
                    GrowOp::Read(i)
                } else {
                    self.punct(b',')?;
                    GrowOp::Write(i, self.num()?)
                };
                self.punct(b')')?;
                op
            };
            if print {
                self.punct(b')')?;
            }
            self.punct(b';')?;
            ops.push(op);
        }
        self.punct(b';')?;
        self.punct(b'}')?;
        if self.p.current != Token::End || ops.is_empty() {
            return Err(bad());
        }
        Ok(GrowPlan { selected, ops })
    }
}
pub(crate) fn parse_growing(source: &str) -> Result<GrowPlan, String> {
    if source.len() > 65536
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !matches!(b, b'\t' | b'\r' | b'\n')))
    {
        return Err(bad());
    }
    let mut p = Parser::new(source)?;
    p.strict_fixed_arrays = true;
    p.closed_growing_array_profile = true;
    Reader { p }.growing()
}
