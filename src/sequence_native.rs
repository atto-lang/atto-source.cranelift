//! Native object emission only; no JIT. Fixed scalar stack slots, signed checks,
//! and output-only host ABI. Profile-local index status 10.
use crate::frontend::sequence_native::{self,Index,Op};
use cranelift_codegen::ir::{AbiParam,InstBuilder,StackSlotData,StackSlotKind,condcodes::IntCC,types};
use cranelift_codegen::settings::{self,Configurable};
use cranelift_frontend::{FunctionBuilder,FunctionBuilderContext};
use cranelift_module::{Linkage,Module,default_libcall_names};
use cranelift_object::{ObjectBuilder,ObjectModule};

pub(crate) fn emit(source:&str)->Result<Vec<u8>,String>{
 if !cfg!(all(target_os="linux",target_arch="x86_64")){return Err("E_SEQUENCE_TARGET".into())}
 let p=sequence_native::parse(source)?;
 let mut flags=settings::builder();flags.set("is_pic","true").map_err(|e|e.to_string())?;
 let isa=cranelift_native::builder().map_err(|e|e.to_string())?.finish(settings::Flags::new(flags)).map_err(|e|e.to_string())?;
 let mut m=ObjectModule::new(ObjectBuilder::new(isa,"atto_sequence",default_libcall_names()).map_err(|e|e.to_string())?);
 let mut print_sig=m.make_signature();print_sig.params.push(AbiParam::new(types::I64));
 let print=m.declare_function("atto_sequence_print_i64",Linkage::Import,&print_sig).map_err(|e|e.to_string())?;
 let mut run_sig=m.make_signature();run_sig.params.push(AbiParam::new(types::I64));run_sig.returns.push(AbiParam::new(types::I32));
 let run=m.declare_function("atto_sequence_run",Linkage::Export,&run_sig).map_err(|e|e.to_string())?;
 let mut ctx=m.make_context();ctx.func.signature=run_sig;
 let printer=m.declare_func_in_func(print,&mut ctx.func);
 let ptr=m.target_config().pointer_type();
 {
  let mut fb=FunctionBuilderContext::new();let mut b=FunctionBuilder::new(&mut ctx.func,&mut fb);
  let entry=b.create_block();let denied=b.create_block();b.append_block_params_for_function_params(entry);b.switch_to_block(entry);
  let selected=b.block_params(entry)[0];
  let cells:Vec<_>=p.cells.iter().map(|_|b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot,8,3))).collect();
  for (slot,v) in cells.iter().zip(&p.cells){let value=b.ins().iconst(types::I64,*v);b.ins().stack_store(ptr,value,*slot,0);}
  for op in &p.ops{
   let (index,write)=match *op{Op::Read(i)=>(i,None),Op::Write(i,v)=>(i,Some(v))};
   let raw=match index{Index::Local=>selected,Index::Literal(v)=>b.ins().iconst(types::I64,v)};
   let lo=b.ins().icmp_imm_s(IntCC::SignedLessThan,raw,0);
   let hi=b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual,raw,cells.len() as i64);
   let bad=b.ins().bor(lo,hi);let dispatch=b.create_block();
   b.ins().brif(bad,denied,&[],dispatch,&[]);b.switch_to_block(dispatch);
   let done=b.create_block();
   for (i,slot) in cells.iter().enumerate(){
    let eq=b.ins().icmp_imm_s(IntCC::Equal,raw,i as i64);
    let action=b.create_block();let next=b.create_block();
    b.ins().brif(eq,action,&[],next,&[]);b.switch_to_block(action);
    if let Some(v)=write{let value=b.ins().iconst(types::I64,v);b.ins().stack_store(ptr,value,*slot,0);}
    else{let addr=b.ins().stack_addr(ptr,*slot,0);let value=b.ins().load(types::I64,cranelift_codegen::ir::MemFlagsData::new(),addr,0);b.ins().call(printer,&[value]);}
    b.ins().jump(done,&[]);b.switch_to_block(next);
   }
   b.ins().jump(denied,&[]);b.switch_to_block(done);
  }
  let ok=b.ins().iconst(types::I32,0);b.ins().return_(&[ok]);
  b.switch_to_block(denied);let err=b.ins().iconst(types::I32,10);b.ins().return_(&[err]);
  b.seal_all_blocks();b.finalize(m.target_config());
 }
 cranelift_codegen::verify_function(&ctx.func,m.isa()).map_err(|e|e.to_string())?;
 m.define_function(run,&mut ctx).map_err(|e|e.to_string())?;m.clear_context(&mut ctx);
 let mut sig=m.make_signature();sig.returns.push(AbiParam::new(types::I32));
 let entry=m.declare_function("atto_sequence_closed_main",Linkage::Export,&sig).map_err(|e|e.to_string())?;
 ctx.func.signature=sig;
 let callee=m.declare_func_in_func(run,&mut ctx.func);
 {
  let mut fb=FunctionBuilderContext::new();let mut b=FunctionBuilder::new(&mut ctx.func,&mut fb);
  let block=b.create_block();b.switch_to_block(block);
  let selected=b.ins().iconst(types::I64,p.selected);let call=b.ins().call(callee,&[selected]);
  let result=b.inst_results(call)[0];b.ins().return_(&[result]);b.seal_all_blocks();b.finalize(m.target_config());
 }
 cranelift_codegen::verify_function(&ctx.func,m.isa()).map_err(|e|e.to_string())?;
 m.define_function(entry,&mut ctx).map_err(|e|e.to_string())?;
 let object=m.finish().emit().map_err(|e|e.to_string())?;
 if object.is_empty()||object.len()>1024*1024{return Err("E_SEQUENCE_OBJECT_BUDGET".into())}Ok(object)
}
