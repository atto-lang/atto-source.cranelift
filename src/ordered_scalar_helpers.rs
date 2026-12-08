//! Narrow, complete scalar helper inventory admission. The existing typed
//! helper compiler still verifies each body, arity and runtime expression.
//! No reordering for effects, contracts, locals, imports or other profiles.
use super::{Parser, Program, Token, quantity_scalar};
use std::collections::{BTreeMap, BTreeSet};
struct Decl<'a> { source: &'a str, calls: BTreeSet<&'a str>, params: BTreeSet<&'a str> }

fn scan(text:&str) -> Result<Option<BTreeMap<&str,Decl<'_>>>,String> {
    let mut p=Parser::new(text)?;
    let mut declarations=BTreeMap::new();
    let mut tokens=0usize;
    // Only ordinary ASCII identifiers in this isolated scalar pilot.
    let name_ok=|s:&str| !s.is_empty() && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_');
    while p.current!=Token::End {
        let first=match p.current {Token::Word("pub")=>"pub",Token::Word("fnc")=>"fnc",_=>return Ok(None)};
        let start=p.pos.checked_sub(first.len()).ok_or("E_REFINEMENT_CALL: invalid declaration span")?;
        let public=p.take(Token::Word("pub"))?;
        if !p.take(Token::Word("fnc"))? {return Ok(None);}
        let name=match p.current {Token::Word(n) if name_ok(n)=>n,_=>return Ok(None)};
        p.next()?;
        if (name=="main")!=public || !p.take(Token::Punct(b'('))? {return Ok(None);}
        let mut params=BTreeSet::new();
        if !p.take(Token::Punct(b')'))? {
            loop {
                if name=="main"||params.len()>=8||!p.take(Token::Word("int"))? {return Ok(None);}
                let param=match p.current{Token::Word(n) if name_ok(n)=>n,_=>return Ok(None)};
                p.next()?;
                if !params.insert(param){return Err("E_UNIT_BINDING: duplicate parameter".into());}
                if p.take(Token::Punct(b')'))?{break;}
                if !p.take(Token::Punct(b','))?{return Ok(None);}
            }
        }
        if !p.take(Token::Punct(b':'))?||!p.take(Token::Word("int"))?||
            !p.take(Token::Punct(b'{'))?||!p.take(Token::Word("return"))?{return Ok(None);}
        let mut calls=BTreeSet::new();
        let mut depth=0usize;
        while p.current!=Token::Punct(b';') {
            tokens+=1;
            if tokens>4096{return Err("E_REFINEMENT_CALL: scalar inventory budget".into());}
            match p.current {
                Token::Word(n) if name_ok(n) => {
                    p.next()?;
                    if p.current==Token::Punct(b'('){calls.insert(n);}
                    else if !params.contains(n){return Ok(None);}
                    continue;
                }
                Token::Number(n) if n.bytes().all(|c|c.is_ascii_digit()||c==b'_')=>{},
                Token::Punct(b'(')=>{depth+=1;if depth>128{return Err("E_REFINEMENT_CALL: scalar expression depth".into());}},
                Token::Punct(b')')=>{if depth==0{return Ok(None);}depth-=1;},
                Token::Punct(b'+'|b'-'|b'*'|b',')=>{},
                _=>return Ok(None),
            }
            p.next()?;
        }
        if depth!=0{return Ok(None);}
        p.next()?;
        if p.current!=Token::Punct(b'}'){return Ok(None);}
        let end=p.pos;
        let source=text.get(start..end).ok_or("E_REFINEMENT_CALL: invalid declaration span")?;
        p.next()?;
        if declarations.insert(name,Decl{source,calls,params}).is_some(){return Err("E_UNIT_BINDING: duplicate helper".into());}
        if declarations.len()>17{return Err("E_REFINEMENT_CALL: helper limit".into());}
    }
    if declarations.len()<2||!declarations.contains_key("main"){return Ok(None);}
    Ok(Some(declarations))
}
fn order(declarations:&BTreeMap<&str,Decl<'_>>)->Result<Option<String>,String>{
    for d in declarations.values(){
        if d.params.iter().any(|p|declarations.contains_key(p)){return Err("E_UNIT_BINDING: parameter shadows helper".into());}
        if d.calls.iter().any(|n|*n=="main"||!declarations.contains_key(n)){
            return Err("E_REFINEMENT_CALL: unknown or entry helper".into());
        }
    }
    // Preserve existing behavior for unrelated declarations: this new lane
    // admits only a complete reachable scalar DAG.
    let mut reached=BTreeSet::new();let mut pending=vec!["main"];
    while let Some(n)=pending.pop(){if reached.insert(n){pending.extend(declarations[n].calls.iter().copied());}}
    if reached.len()!=declarations.len(){return Ok(None);}
    let mut done=BTreeSet::new();let mut source=String::new();
    while done.len()<declarations.len(){
        let next=declarations.iter().find(|(n,d)| !done.contains(*n)&&d.calls.is_subset(&done));
        let Some((&n,d))=next else{return Err("E_REFINEMENT_CALL: recursive helper dependency".into());};
        source.push_str(d.source);source.push('\n');done.insert(n);
    }
    Ok(Some(source))
}
pub(super) fn admit(text:&str)->Option<Result<Program,String>>{
    let declarations=match scan(text){Ok(Some(d))=>d,Ok(None)=>return None,Err(e)=>return Some(Err(e))};
    let source=match order(&declarations){Ok(Some(s))=>s,Ok(None)=>return None,Err(e)=>return Some(Err(e))};
    Some(Parser::new(&source).and_then(quantity_scalar::parse_plain_helpers))
}
