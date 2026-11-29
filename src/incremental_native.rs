//! One-generation closed scalar native AOT reuse after full current parsing.
//! The trusted host keeps the compiler, CPU and environment immutable during
//! this session. No disk, guest object loading, JIT, or package acquisition.
use crate::{backend,frontend::{self,Program}};
const MAX_SOURCE:usize=65536;
const MAX_OBJECT:usize=2*1024*1024;

#[derive(Default)]
pub struct SemanticObjectSession { prior:Option<(Program,Vec<u8>)> }
#[derive(Debug)]
pub struct Build {pub bytes:Vec<u8>,pub reused:bool,pub retained:bool}
impl SemanticObjectSession {
    pub fn build(&mut self,source:&str,cold:bool)->Result<Build,String>{
        if source.len()>MAX_SOURCE{return Err("E_CACHE_SOURCE: source budget".into());}
        if source.split(|c:char|!c.is_ascii_alphanumeric()&&c!='_').any(|s|
            matches!(s,"import"|"include"|"package"|"namespace"|"extern"|"external"|"jvm"|"dotnet"|"use")){
            return Err("E_CACHE_SOURCE: standalone profile only".into());
        }
        let current=frontend::parse(source)?;
        if !current.trace_steps.is_empty(){return Err("E_CACHE_SOURCE: trace-free scalar profile only".into());}
        // Exact equality includes all program fields, not a debug rendering
        // or hash. A prior hit was admitted by the full AOT emitter.
        if !cold && let Some((prior,bytes))=&self.prior && *prior==current {
            return Ok(Build{bytes:bytes.clone(),reused:true,retained:true});
        }
        let bytes=backend::emit_object(&current)?;
        let retained=bytes.len()<=MAX_OBJECT;
        self.prior=if retained{Some((current,bytes.clone()))}else{None};
        Ok(Build{bytes,reused:false,retained})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::{fs,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    const A:&str="pub fnc main(): int { return 40 + 2; }";
    const B:&str="pub fnc main(): int { return 40 + 3; }";
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn execute(object:&[u8],expect:i64){
        use std::os::unix::fs::DirBuilderExt;
        let p=std::env::temp_dir().join(format!("atto-clif-semantic-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap();
        let scratch=Scratch(p);
        let obj=scratch.0.join("guest.o");let host=scratch.0.join("host.c");let bin=scratch.0.join("guest");
        fs::write(&obj,object).unwrap();
        fs::write(&host,format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) {{ int64_t out=-1; int32_t s=oreslang_scalar_entry(0,0,0,0,&out); return s==0 && out=={expect} ? 0 : 1; }}\n")).unwrap();
        assert!(Command::new("cc").arg(&host).arg(&obj).arg("-o").arg(&bin).status().unwrap().success());
        assert!(Command::new(&bin).status().unwrap().success());
    }
    #[test]
    fn semantic_native_reuse_and_actual_aot_guest(){
        let mut session=SemanticObjectSession::default();
        let a=session.build(A,false).unwrap();assert!(!a.reused&&a.retained);
        execute(&a.bytes,42);
        let edited_format="/* ordinary comment */\npub fnc main() : int { return 40+2; }";
        let warm=session.build(edited_format,false).unwrap();assert!(warm.reused);
        assert_eq!(warm.bytes,a.bytes);
        assert_eq!(warm.bytes,backend::emit_object(&frontend::parse(edited_format).unwrap()).unwrap());
        execute(&warm.bytes,42);
        let edit=session.build(B,false).unwrap();assert!(!edit.reused);
        execute(&edit.bytes,43);
        let cold=session.build(B,true).unwrap();assert!(!cold.reused);
        assert_eq!(edit.bytes,cold.bytes);
        println!("CRANELIFT_SEMANTIC_NATIVE_AOT|guest=42/43|format_hit=true");
    }
    #[test]
    fn failed_current_source_preserves_prior_native_object(){
        let mut session=SemanticObjectSession::default();let a=session.build(A,false).unwrap();
        let invalid="pub fnc main(): int { return unknown; }";
        assert_eq!(session.build(invalid,false).unwrap_err(),frontend::parse(invalid).unwrap_err());
        assert!(session.build("import something; pub fnc main(): int {return 42;}",false).is_err());
        let recovered=session.build(A,false).unwrap();
        assert!(recovered.reused);assert_eq!(recovered.bytes,a.bytes);
    }
}
