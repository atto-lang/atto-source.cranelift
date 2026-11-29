//! Trusted host experimental linked scalar AOT partitions. The existing
//! checker and CLIF verifier remain mandatory. Object bytes are never JIT
//! loaded here. A caller must link the complete returned generation.
use super::*;
use cranelift_codegen::settings::{self,Configurable};
use cranelift_object::{ObjectBuilder,ObjectModule};
use std::collections::BTreeMap;

const MAX_RETAINED:usize=8*1024*1024;
const MAX_OBJECT:usize=1024*1024;
type Abi=(String,Vec<String>,Vec<ScalarType>,ScalarType);

struct Generation {
    abi:Vec<Abi>,
    objects:BTreeMap<String,(ScalarFn,Vec<u8>)>,
}
#[derive(Default)]
pub struct LinkedObjectSession {prior:Option<Generation>}
pub struct ObjectBuild {pub objects:Vec<Vec<u8>>,pub compiled:usize,pub reused:usize,pub retained:bool}

fn symbol(name:&str)->String{
    if name=="main"{return "atto_link_entry".into();}
    use std::fmt::Write;
    let mut out=String::from("atto_link_decl_");
    for b in name.bytes(){let _=write!(out,"{b:02x}");}
    out
}
fn emit(program:&[ScalarFn],function:&ScalarFn)->Result<Vec<u8>,String>{
    let mut flags=settings::builder();
    flags.set("is_pic","true").map_err(|e|e.to_string())?;
    let isa=cranelift_native::builder().map_err(|e|e.to_string())?
        .finish(settings::Flags::new(flags)).map_err(|e|e.to_string())?;
    let builder=ObjectBuilder::new(isa,"atto_link_partition",default_libcall_names())
        .map_err(|e|e.to_string())?;
    let mut module=ObjectModule::new(builder);
    let mut ids=HashMap::new();
    let mut signatures=HashMap::new();
    // Canonical declaration order fixes per-module FuncIds and import refs.
    // Other definitions are imports, not copied or inlined into this object.
    for target in program{
        let sig=signature(&module,if target.name=="main"{None}else{
            Some(target.params.len()+usize::from(target.name==NAMED_STAGE))
        });
        let linkage=if target.name==function.name{Linkage::Export}else{Linkage::Import};
        let id=module.declare_function(&symbol(&target.name),linkage,&sig)
            .map_err(|e|format!("E_LINK_AOT_DECLARE {e}"))?;
        ids.insert(target.name.clone(),id);
        signatures.insert(target.name.clone(),sig);
    }
    let mut ctx=prepare_function(&mut module,program,function,&ids,&signatures)?;
    module.define_function(ids[&function.name],&mut ctx)
        .map_err(|e|format!("E_LINK_AOT_DEFINE {e}"))?;
    let bytes=module.finish().emit().map_err(|e|e.to_string())?;
    if bytes.is_empty()||bytes.len()>MAX_OBJECT{return Err("E_LINK_AOT_OBJECT_BUDGET".into());}
    Ok(bytes)
}
impl LinkedObjectSession{
    // Closed local declarations only. No external import authority or disk
    // cache. Assume immutable host ISA/toolchain for this session's lifetime.
    pub fn build(&mut self,source:&str,cold:bool)->Result<ObjectBuild,String>{
        let mut program=crate::functional_pipelines::parse_linked_native(source,&[])?;
        validate(&program)?;
        if program.iter().any(|f|f.name.len()>128){return Err("E_LINK_AOT_NAME_BUDGET".into());}
        program.sort_by(|a,b|a.name.cmp(&b.name));
        let abi:Vec<Abi>=program.iter().map(|f|(f.name.clone(),f.params.clone(),f.param_types.clone(),f.return_type)).collect();
        let prior=self.prior.as_ref().filter(|p|!cold&&p.abi==abi);
        let mut objects=Vec::new();let mut next=BTreeMap::new();
        let (mut compiled,mut reused,mut total)=(0,0,0usize);
        for f in &program{
            let bytes=if let Some((old,bytes))=prior.and_then(|p|p.objects.get(&f.name)).filter(|(old,_)|old==f){
                let _=old;reused+=1;bytes.clone()
            }else{compiled+=1;emit(&program,f)?};
            total=total.saturating_add(bytes.len());
            next.insert(f.name.clone(),(f.clone(),bytes.clone()));
            objects.push(bytes);
        }
        let retained=total<=MAX_RETAINED;
        // Only after every object emits successfully. This is an object
        // generation, NOT publication of a successfully linked executable.
        self.prior=if retained{Some(Generation{abi,objects:next})}else{None};
        Ok(ObjectBuild{objects,compiled,reused,retained})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::{fs,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    const DECLS:[&str;3]=[
        "fnc f(int x): int { return x + 39; }",
        "fnc g(): int { return f(1) + 1; }",
        "pub fnc main(): int { return g() + 1; }",
    ];
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn run(build:&ObjectBuild,expected:i64,status:i32){
        use std::os::unix::fs::DirBuilderExt;
        let path=std::env::temp_dir().join(format!("atto-clif-linked-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let scratch=Scratch(path);
        let host=scratch.0.join("host.c");let bin=scratch.0.join("guest");
        fs::write(&host,format!("#include <stdint.h>\nextern int32_t atto_link_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) {{ int64_t out=-99; int32_t s=atto_link_entry(0,0,0,0,&out); return s=={status} && out=={expected} ? 0 : 1; }}\n")).unwrap();
        let mut cc=Command::new("cc");cc.arg(&host);
        for (i,bytes) in build.objects.iter().enumerate(){let p=scratch.0.join(format!("{i}.o"));fs::write(&p,bytes).unwrap();cc.arg(p);}
        assert!(cc.arg("-o").arg(&bin).status().unwrap().success());
        assert!(Command::new(bin).status().unwrap().success());
    }
    #[test]
    fn linked_aot_objects_reorder_edit_and_cold(){
        let source=DECLS.join(" ");let mut s=LinkedObjectSession::default();
        let a=s.build(&source,false).unwrap();assert_eq!((a.compiled,a.reused,a.retained),(3,0,true));run(&a,42,0);
        for order in [[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]]{
            let input=order.map(|i|DECLS[i]).join(" ");
            let b=s.build(&input,false).unwrap();assert_eq!((b.compiled,b.reused),(0,3));assert_eq!(a.objects,b.objects);run(&b,42,0);
        }
        let edited=source.replace("x + 39","x + 40");
        let b=s.build(&edited,false).unwrap();assert_eq!((b.compiled,b.reused),(1,2));run(&b,43,0);
        let invalid=edited.replace("f(1)","missing(1)");
        assert!(s.build(&invalid,false).is_err());assert_eq!(s.build(&edited,false).unwrap().reused,3);
        let cold=s.build(&edited,true).unwrap();assert_eq!((cold.compiled,cold.reused),(3,0));assert_eq!(cold.objects,b.objects);
        println!("CLIF_LINKED_AOT|permutations=6|edit=1/2|guest=42/43");
    }
    #[test]
    fn linked_aot_checked_failure_preserves_output(){
        let mut s=LinkedObjectSession::default();
        let src="fnc f(int x): int { return x + 1; } pub fnc main(): int { return f(9223372036854775807); }";
        let a=s.build(src,false).unwrap();run(&a,-99,1);
        let b=s.build(src,false).unwrap();assert_eq!(b.reused,2);run(&b,-99,1);
        println!("CLIF_LINKED_AOT_FAILURE|status=1|output=unchanged");
    }
}
