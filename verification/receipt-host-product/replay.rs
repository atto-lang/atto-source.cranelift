//! Trusted-host differential and disposable accounting mutations; not guest refinement.
use std::{fs, io::Write, path::{Path,PathBuf}, process::{Command,Stdio}, thread, time::{SystemTime,UNIX_EPOCH}};
const CHARGES:[[u64;2];8]=[[1,0],[0,2],[3,0],[0,4],[2,1],[1,2],[4,1],[1,4]];
const OWNER:[usize;8]=[0,0,1,1,0,0,1,1];
type Op=(usize,usize,usize);
fn scenario(choices:[usize;4])->Vec<Op>{
    let mut ops=Vec::with_capacity(36);
    for (i,&l) in OWNER.iter().enumerate().take(4){ops.push((0,l,i));}
    for x in choices{ops.push((1,x/4,x%4));}
    for (i,&l) in OWNER.iter().enumerate().skip(4){ops.push((0,l,i));}
    for (i,&l) in OWNER.iter().enumerate(){ops.push((1,1-l,i));ops.push((1,l,i));}
    for (i,&l) in OWNER.iter().enumerate(){ops.push((1,l,i));}
    ops
}
fn snapshot(live:&[[bool;8];2])->[u64;4]{
    let mut out=[0;4];
    for l in 0..2{
        for (i,charge) in CHARGES.iter().enumerate(){if live[l][i]{
            for p in 0..2{out[2*l+p]+=charge[p];}
        }}
    }
    out
}
fn reference(ops:&[Op],cap:u64)->Vec<String>{
    let mut live=[[false;8];2];
    let mut rows=Vec::with_capacity(ops.len());
    for &(kind,l,h) in ops{
        let before=snapshot(&live);
        let ok=if kind==0{
            assert!(!live[l][h],"scenario must reserve each handle once");
            let admit=live[l].iter().filter(|&&v|v).count()<2
                && (0..2).all(|p|before[2*l+p]+CHARGES[h][p]<=cap);
            if admit{live[l][h]=true;}
            admit
        }else{
            let admitted=live[l][h];live[l][h]=false;admitted
        };
        let after=snapshot(&live);
        let peer=2*(1-l);
        assert_eq!(after[peer..peer+2],before[peer..peer+2],"peer frame");
        assert!(ok||before==after,"denial stutter");
        rows.push(format!("{} {} {} {} {}",u8::from(ok),after[0],after[1],after[2],after[3]));
    }
    assert_eq!(snapshot(&live),[0;4],"final conservation");
    rows
}
fn corpus(cap:u64)->(String,Vec<String>){
    let mut input=String::new();let mut rows=Vec::new();
    for a in 0..8{for b in 0..8{for c in 0..8{for d in 0..8{
        let ops=scenario([a,b,c,d]);
        assert_eq!(ops.len(),36);
        input.push_str(&ops.iter().map(|(k,l,h)|format!("{k} {l} {h}")).collect::<Vec<_>>().join(" "));
        input.push('\n');rows.extend(reference(&ops,cap));
    }}}}
    assert_eq!(input.lines().count(),4096);assert_eq!(rows.len(),147456);
    let admitted=rows.iter().filter(|r|r.starts_with("1 ")).count();
    assert_eq!(admitted,match cap{8=>46328,4=>42938,_=>panic!("unsupported capacity")});
    (input,rows)
}
fn strings(xs:&[&str])->Vec<String>{xs.iter().map(|s|(*s).to_owned()).collect()}
fn run(args:&[String],cwd:&Path,input:Option<&str>)->String{
    assert!(!args.is_empty(),"missing command");
    let mut child=Command::new("timeout").args(["--kill-after=5s","120s"]).args(args)
        .current_dir(cwd).stdin(if input.is_some(){Stdio::piped()}else{Stdio::null()})
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("start command");
    let writer=input.map(|data|{
        let mut pipe=child.stdin.take().expect("child stdin");let data=data.to_owned();
        thread::spawn(move||pipe.write_all(data.as_bytes()))
    });
    let result=child.wait_with_output().expect("collect command");
    if let Some(w)=writer{w.join().expect("writer panicked").expect("write complete corpus");}
    assert!(result.status.success(),"command {:?} failed: {} {}",args,result.status,String::from_utf8_lossy(&result.stderr));
    assert!(input.is_none()||result.stderr.is_empty(),"runtime diagnostics");
    String::from_utf8(result.stdout).expect("UTF-8 output")
}
fn rows(args:&[String],cwd:&Path,input:&str,count:usize)->Vec<String>{
    let out=run(args,cwd,Some(input));
    let rows:Vec<String>=out.lines().map(str::to_owned).collect();
    assert_eq!(rows.len(),count,"row count");
    for row in &rows{
        let fields:Vec<&str>=row.split(' ').collect();
        assert!(fields.len()==5 && matches!(fields[0],"0"|"1")
            && fields.iter().all(|v|!v.is_empty()&&v.bytes().all(|b|b.is_ascii_digit())),"malformed row {row}");
    }
    rows
}
fn compare(actual:&[String],expected:&[String]){
    assert_eq!(actual.len(),expected.len());
    for (i,(a,b)) in actual.iter().zip(expected).enumerate(){assert_eq!(a,b,"trace {} operation {}",i/36,i%36);}
}
struct Profile {source:&'static str,adapter:&'static str,old:&'static str,new:&'static str,mutants:[(&'static str,&'static str);3]}
fn profile(b:&str)->Profile{
    let (source,adapter,old,new)=match b{
        "forge"=>("runtime/MultiPoolReservationLedgerV1.hpp","adapter.cpp","{8,8}","{4,4}"),
        "llvm"=>("src/main/cpp/oreslang/runtime/MultiPoolReservationLedgerV1.hpp","adapter.cpp","{8,8}","{4,4}"),
        "rs"|"cranelift"=>("src/multi_pool_reservation_ledger_v1.rs","adapter.rs","[8,8]","[4,4]"),
        "js"|"wasm"=>("src/multi-pool-reservation-ledger-v1.mjs","adapter.mjs","[8n,8n]","[4n,4n]"),
        "java"=>("src/main/java/dev/atto/runtime/memory/MultiPoolReservationLedgerV1.java","ReceiptProductAdapter.java","{8,8}","{4,4}"),
        "net"=>("runtime/Ores.Net.Runtime/MultiPoolReservationLedgerV1.cs","Program.cs","[8UL,8UL]","[4UL,4UL]"),
        _=>panic!("unknown backend"),
    };
    let mutants=match adapter{
        "adapter.cpp"=>[("used_[i] += e.charges[i];","used_[i] += e.charges[i] - e.charges[i];"),("used_[i] -= e.charges[i];","used_[i] -= e.charges[i] - e.charges[i];"),("cap_[i] - used_[i]","cap_[i]")],
        "adapter.rs"=>[("state.used[p] += amount;","state.used[p] += amount - amount;"),("state.used[p] -= charge;","state.used[p] -= charge - charge;"),("self.caps[p] - state.used[p]","self.caps[p]")],
        "adapter.mjs"=>[("used[p]+=debit[p]","used[p]+=debit[p]-debit[p]"),("used[p]-=charges[i]","used[p]-=charges[i]-charges[i]"),("caps[p]-used[p]","caps[p]")],
        "ReceiptProductAdapter.java"=>[("used[p] += scratch[p];","used[p] += scratch[p] - scratch[p];"),("used[p] -= charges[s][p];","used[p] -= charges[s][p] - charges[s][p];"),("caps[p] - used[p]","caps[p]")],
        "Program.cs"=>[("used[p]+=scratch[p]","used[p]+=scratch[p]-scratch[p]"),("used[p]-=charges[i]","used[p]-=charges[i]-charges[i]"),("caps[p]-used[p]","caps[p]")],
        _=>unreachable!(),
    };
    Profile{source,adapter,old,new,mutants}
}
const DIR:&str="verification/receipt-host-product";
struct Temp(PathBuf);
impl Temp{
    fn new()->Self{
        use std::os::unix::fs::DirBuilderExt;
        let tick=SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_nanos();
        for i in 0..100{
            let p=std::env::temp_dir().join(format!("atto-receipt-{}-{tick}-{i}",std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&p){
                Ok(())=>return Self(p),
                Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                Err(e)=>panic!("temporary directory: {e}"),
            }
        }panic!("temporary directory exhaustion");
    }
}
impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn build(work:&Path,p:&Profile)->Vec<String>{
    let source=format!("{DIR}/{}",p.adapter);
    match p.adapter{
        "adapter.mjs"=>strings(&["node",&source]),
        "adapter.cpp"=>{
            let include=format!("-I{}",Path::new(p.source).parent().unwrap().display());
            run(&strings(&["g++","-std=c++20","-Wall","-Wextra","-Werror","-O2","-pthread",&include,&source,"-o","receipt"]),work,None);
            strings(&["./receipt"])
        }
        "adapter.rs"=>{
            run(&strings(&["rustc","--edition=2021","-D","warnings","-C","opt-level=3","-C","overflow-checks=yes",&source,"-o","receipt"]),work,None);
            strings(&["./receipt"])
        }
        "ReceiptProductAdapter.java"=>{
            fs::create_dir_all(work.join("classes")).unwrap();
            run(&strings(&["javac","-Xlint:all","-Werror","-d","classes",p.source,&source]),work,None);
            strings(&["java","-cp","classes","ReceiptProductAdapter"])
        }
        "Program.cs"=>{
            run(&strings(&["dotnet","build",&format!("{DIR}/ReceiptProduct.csproj"),"--no-incremental","-c","Release","-o","net-out","--nologo"]),work,None);
            strings(&["dotnet","net-out/ReceiptProduct.dll"])
        }
        _=>unreachable!(),
    }
}
const WITNESSES:[(&str,&str,&[&str]);3]=[
    ("missing_debit","0 0 0\n",&["1 1 0 0 0"]),
    ("missing_refund","0 0 0 1 0 0\n",&["1 1 0 0 0","1 0 0 0 0"]),
    ("capacity_ignores_existing_charge","0 1 2 0 1 6\n",&["1 0 0 3 0","0 0 0 3 0"]),
];
fn mutations(root:&Path,backend:&str){
    let p=profile(backend);let work=Temp::new();let d=&work.0;
    let ad=format!("{DIR}/{}",p.adapter);
    let original=fs::read_to_string(root.join(p.source)).unwrap();
    let adapter=fs::read_to_string(root.join(&ad)).unwrap();
    assert_eq!(adapter.matches(p.old).count(),2,"capacity fixture drift");
    let mut files=vec![p.source,ad.as_str()];
    if backend=="net"{files.push("verification/receipt-host-product/ReceiptProduct.csproj");}
    for path in files{
        let target=d.join(path);fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(root.join(path),target).unwrap();
    }
    for cap in [8,4]{
        fs::write(d.join(&ad),if cap==8{adapter.clone()}else{adapter.replace(p.old,p.new)}).unwrap();
        let (input,expected)=corpus(cap);
        compare(&rows(&build(d,&p),d,&input,expected.len()),&expected);
        println!("ACCOUNTING_BASELINE_PASS capacity={cap} traces=4096 transitions=147456");
    }
    let cmd=build(d,&p);
    for (name,input,expected) in WITNESSES{assert_eq!(rows(&cmd,d,input,expected.len()),strings(expected),"baseline witness {name}");}
    for ((old,new),(name,input,expected)) in p.mutants.into_iter().zip(WITNESSES){
        assert!(old!=new&&original.matches(old).count()==1,"mutation site drift {name}");
        fs::write(d.join(p.source),original.replacen(old,new,1)).unwrap();
        let actual=rows(&build(d,&p),d,input,expected.len());
        assert_ne!(actual,strings(expected),"undetected mutation {name}");
        println!("ACCOUNTING_MUTANT_DETECTED {name}");
    }
    assert_eq!(fs::read_to_string(root.join(p.source)).unwrap(),original,"source checkout modified");
    println!("RECEIPT_ACCOUNTING_MUTATIONS_PASS baselines=2 traces=8192 transitions=294912 witnesses=3 mutants=3 HOST_ONLY");
}
fn main(){
    let args:Vec<String>=std::env::args().skip(1).collect();
    let root=std::env::current_dir().unwrap();
    match args.first().map(String::as_str){
        Some("product")=>{
            assert!(args.len()>1,"supply adapter command");
            let (input,expected)=corpus(8);
            compare(&rows(&args[1..],&root,&input,expected.len()),&expected);
            println!("RECEIPT_HOST_PRODUCT_PASS traces=4096 transitions=147456 two_live_ledgers two_slots HOST_ONLY");
        }
        Some("mutations")=>{assert_eq!(args.len(),2);mutations(&root,&args[1]);}
        _=>panic!("product <adapter command> | mutations <backend>"),
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn census(){for cap in [4,8]{let (input,rows)=corpus(cap);assert_eq!(input.lines().count(),4096);assert_eq!(rows.len(),147456);}}
    #[test] fn profiles(){for b in ["forge","llvm","rs","cranelift","js","wasm","java","net"]{let p=profile(b);assert_ne!(p.old,p.new);for (old,new) in p.mutants{assert_ne!(old,new);}}}
}
