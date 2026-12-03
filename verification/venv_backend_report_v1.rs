//! Independent Rust 1.78 reference. No execution authority.
use std::{fs,path::Path};
const BACKENDS:[&str;8]=["rs","java","llvm","forge","wasm","net","cranelift","js"];
const KEYS:[&str;14]=["backend","lock_sha256","artifact_sha256","runtime_abi","memory_abi","version","source_commit","host","target","effective_stack_bytes","effective_continuation_bytes","effective_heap32_bytes","guest_aot","guest_zero_gc"];
fn alnum(b:u8)->bool{b.is_ascii_lowercase()||b.is_ascii_digit()}
fn token(s:&str)->bool{let b=s.as_bytes();!b.is_empty()&&b.len()<=128&&alnum(b[0])&&alnum(b[b.len()-1])&&b.iter().all(|&c|alnum(c)||matches!(c,b'-'|b'_'|b'.'|b'+'))}
fn digest(s:&str,n:usize)->bool{s.len()==n&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))&&s.bytes().any(|b|b!=b'0')}
fn number(s:&str)->Option<u64>{if s.is_empty()||s.len()>20||(s.len()>1&&s.starts_with('0'))||!s.bytes().all(|b|b.is_ascii_digit()){None}else{s.parse().ok()}}
fn parse(bytes:&[u8])->Option<Vec<&str>>{
 if bytes.is_empty()||bytes.len()>2048||bytes.last()!=Some(&10)||bytes.iter().any(|&b|b>127||b==13){return None;}
 let wire=std::str::from_utf8(bytes).ok()?;let lines:Vec<_>=wire.split('\n').collect();
 if lines.len()!=16||lines[0]!="atto-backend-report-v1"||lines[15]!=""{return None;}
 let f:Vec<_>=KEYS.iter().zip(&lines[1..15]).map(|(k,l)|l.strip_prefix(k)?.strip_prefix('=')).collect::<Option<_>>()?;
 if !BACKENDS.contains(&f[0])||!digest(f[1],64)||!digest(f[2],64)||!digest(f[6],40)||![3,4,5,7,8].iter().all(|&i|token(f[i])){return None;}
 let a=number(f[9])?;let b=number(f[10])?;let c=number(f[11])?;
 if c>1u64<<32||a as u128+b as u128+c as u128>u64::MAX as u128||!f[12..].iter().all(|s|matches!(*s,"true"|"false")){return None;}
 Some(f)
}
fn compare(e:&[&str],a:&[&str])->&'static str{if e[..12]==a[..12]&&(12..14).all(|i|e[i]!="true"||a[i]=="true"){"MATCH"}else{"MISMATCH"}}
fn unhex(s:&str)->Vec<u8>{assert!(s.len()%2==0&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)));(0..s.len()).step_by(2).map(|i|u8::from_str_radix(&s[i..i+2],16).unwrap()).collect()}
fn main(){
 let dir=std::env::args_os().nth(1).expect("fixture directory required");
 let mut totals=[0usize;3];
 for b in BACKENDS {let rows=fs::read_to_string(Path::new(&dir).join(format!("{b}.tsv"))).unwrap();let mut expected_bytes=Vec::new();let mut n=0;
 for (i,row) in rows.lines().enumerate(){let cols:Vec<_>=row.split('\t').collect();assert_eq!(cols.len(),3);let bytes=unhex(cols[2]);
 if i==0{assert_eq!(cols[0],"exact");assert_eq!(parse(&bytes).unwrap()[0],b);expected_bytes=bytes.clone();}
 let expected=parse(&expected_bytes).unwrap();let got=match parse(&bytes){Some(a)=>compare(&expected,&a),None=>"INVALID"};
 assert_eq!(got,cols[1],"{b}/{}",cols[0]);totals[match got{"MATCH"=>0,"MISMATCH"=>1,"INVALID"=>2,_=>unreachable!()}]+=1;n+=1;
 }assert_eq!(n,34);}
 assert_eq!(totals,[8,112,152]);println!("RUST cases=272 match=8 mismatch=112 invalid=152 execution_authority=none");
}
