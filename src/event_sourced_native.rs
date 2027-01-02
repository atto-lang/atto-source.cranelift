//! Native code for event-sourced durable actors: one in an object of its own, or all that
//! a program uses in the object of that program.
//!
//! Each actor is one constant, `atto_event_sourced_program_v1`. Its layout is
//! `Program` in `src/main/cpp/oreslang/runtime/EventSourcedActorV1.hpp` of
//! atto-source.llvm, whose runtime runs these actors.
//!
//! A value is a row of cells, `{ i64, ptr }`. Cell 0 holds the enum case, counted
//! from 1, or 1 for anything else. The fields follow in stored order. An int or bool
//! is in the i64. A string is its length and its bytes. Strings point into the inputs
//! or into constants, so the functions do not allocate.

use crate::event_sourced_calls::is_callable;
use crate::event_sourced_reader::event_sourced::{
    self, Actor, Arm, Case, Expr, Op, Scalar, Shape, Stmt, TypeId,
};
use crate::functional_pipelines::LinkedUnit;
use crate::module_link::load_source;
use crate::parallel_object::ObjectModule;
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, InstBuilder, MemFlagsData, Signature, Value as Ssa,
    condcodes::IntCC,
    types::{I8, I32, I64},
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::ObjectBuilder;
use orescranelift::sha256;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Names this compiler in the replay rules. Change it if the same source would ever
/// compute a different state, so that owners replay and do not trust a stored state.
const REPLAY_VERSION: &str = "atto-source.cranelift-replay-v1";

const CELL: usize = 16;
/// Where a cell keeps the pointer to its text.
const BYTES: usize = 8;

// What a function returns.
const DONE: i64 = 0;
const OVERFLOW: i64 = 1;
const UNKNOWN_CASE: i64 = 2;
const REFUSED: i64 = 3;

/// The object of one actor, for a host.
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    let mut module = object_module()?;
    add(
        &mut module,
        &event_sourced::compile(source)?,
        "",
        Linkage::Export,
    )?;
    module.finish().map_err(text)?.emit().map_err(text)
}

/// The files that define the event-sourced actors of a program. Its units have only what
/// callers see of them.
pub fn sources(units: &[LinkedUnit]) -> Result<Vec<String>, String> {
    fn find(units: &[LinkedUnit], files: &mut BTreeSet<PathBuf>) {
        for unit in units {
            if let (true, Some(file)) = (is_callable(&unit.source), &unit.source_identity) {
                files.insert(file.clone());
            }
            find(&unit.imports, files);
        }
    }
    let mut files = BTreeSet::new();
    find(units, &mut files);
    files.iter().map(|file| load_source(file)).collect()
}

/// Adds the actors of a program to its object, with the table that
/// `NativeSourceRootV1.cpp` of atto-source.llvm reads.
pub fn add_to_program(module: &mut dyn Module, sources: &[String]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let mut table = DataDescription::new();
    table.define(vec![0; 8 * sources.len().max(1)].into_boxed_slice());
    table.set_align(8);
    for (number, source) in sources.iter().enumerate() {
        let actor = event_sourced::compile(source)?;
        let name = format!("{}.{}", actor.namespace, actor.stored_type());
        if names.contains(&name) {
            return Err(format!(
                "E_EVENT_SOURCED_CALL: two files define the actor {name}, and both would use the same stored events"
            ));
        }
        names.insert(name);
        let prefix = format!("atto_actor{number}.");
        let program = add(module, &actor, &prefix, Linkage::Local)?;
        let program = module.declare_data_in_data(program, &mut table);
        table.write_data_addr(8 * number as u32, program, 0);
    }
    let mut count = DataDescription::new();
    count.define(Box::new((sources.len() as i64).to_ne_bytes()));
    count.set_align(8);
    for (name, data) in [
        ("atto_event_sourced_programs_v1", table),
        ("atto_event_sourced_program_count_v1", count),
    ] {
        let id = module
            .declare_data(name, Linkage::Export, false, false)
            .map_err(text)?;
        module.define_data(id, &data).map_err(text)?;
    }
    Ok(())
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn object_module() -> Result<ObjectModule, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(text)?;
    flags.set("opt_level", "speed").map_err(text)?;
    let isa = cranelift_native::builder()
        .map_err(text)?
        .finish(settings::Flags::new(flags))
        .map_err(text)?;
    let builder =
        ObjectBuilder::new(isa, "atto_event_sourced_v1", default_libcall_names()).map_err(text)?;
    let module = ObjectModule::new(builder);
    if module.target_config().pointer_type() != I64 {
        return Err("event-sourced actors need a 64-bit target".into());
    }
    Ok(module)
}

/// Adds one actor. All its names start with `prefix`, and only the last one is not local
/// to the object if `linkage` says so.
fn add(
    module: &mut dyn Module,
    actor: &Actor,
    prefix: &str,
    linkage: Linkage,
) -> Result<DataId, String> {
    let memcmp = signature(module, &[I64; 3]);
    let memcmp = module
        .declare_function("memcmp", Linkage::Import, &memcmp)
        .map_err(text)?;
    let mut constants = Constants {
        prefix: prefix.into(),
        known: Vec::new(),
    };

    // Each body reads the state and a second value. A list also returns its length.
    let mut methods = vec![
        ("initial", 1, None, actor.state),
        (
            "decide",
            4,
            Some((&actor.decide, actor.command)),
            actor.event,
        ),
        (
            "apply_event",
            3,
            Some((&actor.apply_event, actor.event)),
            actor.state,
        ),
    ];
    if let Some((effect, body)) = &actor.effects {
        methods.push(("effects", 4, Some((body, actor.event)), *effect));
    }
    let mut functions = Vec::new();
    for (name, parameters, body, result) in methods {
        functions.push(define(
            module,
            memcmp,
            &mut constants,
            actor,
            (name, parameters, body, result),
        )?);
    }

    let mut texts = vec![
        actor.namespace.clone(),
        actor.stored_type(),
        actor.types[actor.state].text(),
        actor.types[actor.command].text(),
        actor.types[actor.event].text(),
    ];
    if let Some((effect, _)) = &actor.effects {
        texts.push(actor.types[*effect].text());
    }
    let rules = sha256::sha256(format!("{REPLAY_VERSION}\n{}", actor.replay_text()).as_bytes());

    let mut program = DataDescription::new();
    let mut bytes = vec![0; 12 * 8];
    bytes[..8].copy_from_slice(&2i64.to_ne_bytes());
    program.define(bytes.into_boxed_slice());
    program.set_align(8);
    // The effect type stays null if the actor publishes nothing.
    for (i, text) in texts.iter().enumerate() {
        let data = constants.get(module, text.as_bytes())?;
        let data = module.declare_data_in_data(data, &mut program);
        program.write_data_addr(8 * (1 + i) as u32, data, 0);
    }
    let rules = constants.get(module, &rules)?;
    let rules = module.declare_data_in_data(rules, &mut program);
    program.write_data_addr(7 * 8, rules, 0);
    for (i, function) in functions.into_iter().enumerate() {
        let function = module.declare_func_in_data(function, &mut program);
        program.write_function_addr(8 * (8 + i) as u32, function);
    }
    let id = module
        .declare_data(
            &format!("{prefix}atto_event_sourced_program_v1"),
            linkage,
            false,
            false,
        )
        .map_err(text)?;
    module.define_data(id, &program).map_err(text)?;
    Ok(id)
}

fn signature(module: &dyn Module, parameters: &[cranelift_codegen::ir::Type]) -> Signature {
    let mut signature = module.make_signature();
    signature
        .params
        .extend(parameters.iter().copied().map(AbiParam::new));
    signature.returns.push(AbiParam::new(I32));
    signature
}

/// Constant bytes, each followed by a zero byte.
struct Constants {
    prefix: String,
    known: Vec<(Vec<u8>, DataId)>,
}

impl Constants {
    fn get(&mut self, module: &mut dyn Module, bytes: &[u8]) -> Result<DataId, String> {
        if let Some((_, id)) = self.known.iter().find(|(known, _)| known == bytes) {
            return Ok(*id);
        }
        let name = format!(
            "{}atto_event_sourced_constant_{}",
            self.prefix,
            self.known.len()
        );
        let id = module
            .declare_data(&name, Linkage::Local, false, false)
            .map_err(text)?;
        let mut data = DataDescription::new();
        data.define([bytes, &[0]].concat().into_boxed_slice());
        module.define_data(id, &data).map_err(text)?;
        self.known.push((bytes.to_vec(), id));
        Ok(id)
    }
}

/// A name, the number of parameters, the body with the type of its second parameter,
/// and the type that it returns.
type Method<'a> = (&'a str, usize, Option<(&'a Vec<Stmt>, TypeId)>, TypeId);

fn define(
    module: &mut dyn Module,
    memcmp: FuncId,
    constants: &mut Constants,
    actor: &Actor,
    (name, parameters, body, result): Method<'_>,
) -> Result<FuncId, String> {
    let signature = signature(module, &vec![I64; parameters]);
    let id = module
        .declare_function(
            &format!("{}atto_event_sourced_{name}", constants.prefix),
            Linkage::Local,
            &signature,
        )
        .map_err(text)?;
    let mut context = module.make_context();
    context.func.signature = signature;
    let mut builder_context = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut context.func, &mut builder_context);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let inputs = b.block_params(entry).to_vec();
    let (overflow, unknown_case) = (b.create_block(), b.create_block());
    let mut lowering = Lowering {
        module,
        memcmp,
        constants,
        actor,
        result,
        b,
        overflow,
        unknown_case,
        out: inputs[if body.is_none() { 0 } else { 2 }],
        count: inputs.get(3).copied(),
        locals: Vec::new(),
    };
    match body {
        None => {
            let value = lowering.value(&actor.initial)?;
            lowering.store(&value, 0);
            lowering.answer(DONE);
        }
        Some((body, second)) => {
            lowering.locals = vec![
                Some(Value::At(actor.state, inputs[0])),
                Some(Value::At(second, inputs[1])),
            ];
            lowering.body(body)?;
        }
    }
    for (block, status) in [(overflow, OVERFLOW), (unknown_case, UNKNOWN_CASE)] {
        lowering.b.switch_to_block(block);
        lowering.answer(status);
    }
    let Lowering { mut b, module, .. } = lowering;
    b.seal_all_blocks();
    b.finalize(module.target_config());
    module.define_function(id, &mut context).map_err(text)?;
    Ok(id)
}

#[derive(Clone)]
enum Value {
    Int(Ssa),
    Bool(Ssa),
    /// Pointer and length.
    Text(Ssa, Ssa),
    /// A record or enum built here: its case and fields.
    Made(usize, Vec<Value>),
    /// A value in cells.
    At(TypeId, Ssa),
}

struct Lowering<'a, 'f> {
    module: &'a mut dyn Module,
    memcmp: FuncId,
    constants: &'a mut Constants,
    actor: &'a Actor,
    /// The type that the function returns, or of each value in its list.
    result: TypeId,
    b: FunctionBuilder<'f>,
    overflow: Block,
    unknown_case: Block,
    out: Ssa,
    count: Option<Ssa>,
    locals: Vec<Option<Value>>,
}

impl Lowering<'_, '_> {
    fn answer(&mut self, status: i64) {
        let status = self.b.ins().iconst(I32, status);
        self.b.ins().return_(&[status]);
    }
    fn number(&mut self, number: i64) -> Ssa {
        self.b.ins().iconst(I64, number)
    }
    fn branch(&mut self, condition: Ssa, yes: Block, no: Block) {
        self.b.ins().brif(condition, yes, &[], no, &[]);
    }
    fn load_word(&mut self, base: Ssa, offset: usize) -> Ssa {
        let flags = MemFlagsData::trusted();
        self.b.ins().load(I64, flags, base, offset as i32)
    }
    fn store_word(&mut self, value: Ssa, cell: usize, part: usize) {
        let (flags, offset) = (MemFlagsData::trusted(), (cell * CELL + part) as i32);
        self.b.ins().store(flags, value, self.out, offset);
    }

    fn load(&mut self, base: Ssa, cell: usize, kind: Scalar) -> Value {
        let number = self.load_word(base, cell * CELL);
        match kind {
            Scalar::Int => Value::Int(number),
            Scalar::Bool => Value::Bool(self.b.ins().icmp_imm_s(IntCC::NotEqual, number, 0)),
            Scalar::Text => Value::Text(self.load_word(base, cell * CELL + BYTES), number),
        }
    }
    /// Writes a value to the row of result cells that starts at `first`.
    fn store(&mut self, value: &Value, first: usize) {
        let (case, fields) = match value {
            Value::Made(case, fields) => (case + 1, fields.as_slice()),
            Value::At(ty, from) => {
                // Cells of another case hold zero, so copying every cell is safe.
                for cell in 0..width(self.actor, *ty) {
                    for part in [0, BYTES] {
                        let word = self.load_word(*from, cell * CELL + part);
                        self.store_word(word, first + cell, part);
                    }
                }
                return;
            }
            scalar => (1, std::slice::from_ref(scalar)),
        };
        let case = self.number(case as i64);
        self.store_word(case, first, 0);
        for (i, field) in fields.iter().enumerate() {
            let cell = first + 1 + i;
            let number = match field {
                Value::Int(number) => *number,
                Value::Bool(flag) => self.b.ins().uextend(I64, *flag),
                Value::Text(bytes, length) => {
                    self.store_word(*bytes, cell, BYTES);
                    *length
                }
                Value::Made(..) | Value::At(..) => unreachable!("a field is a scalar"),
            };
            self.store_word(number, cell, 0);
        }
    }

    fn body(&mut self, body: &[Stmt]) -> Result<(), String> {
        for stmt in body {
            match stmt {
                Stmt::Const(local, value) => {
                    let value = self.value(value)?;
                    self.set(*local, value);
                }
                Stmt::Return(value) => {
                    let value = self.value(value)?;
                    self.store(&value, 0);
                    self.answer(DONE);
                }
                Stmt::Refuse(reason) => {
                    let reason = self.value(reason)?;
                    self.store(&reason, 0);
                    self.answer(REFUSED);
                }
                Stmt::List(items) => {
                    let width = width(self.actor, self.result);
                    for (i, item) in items.iter().enumerate() {
                        let item = self.value(item)?;
                        self.store(&item, i * width);
                    }
                    let (length, count) = (self.number(items.len() as i64), self.count);
                    let count = count.expect("only decide and effects return a list");
                    self.b
                        .ins()
                        .store(MemFlagsData::trusted(), length, count, 0);
                    self.answer(DONE);
                }
                Stmt::If(branches, otherwise) => {
                    let done = self.b.create_block();
                    for (condition, body) in branches {
                        let (yes, no) = (self.b.create_block(), self.b.create_block());
                        let condition = self.bool(condition)?;
                        self.branch(condition, yes, no);
                        self.b.switch_to_block(yes);
                        self.body_then(body, done)?;
                        self.b.switch_to_block(no);
                    }
                    self.body_then(otherwise, done)?;
                    self.finish(stmt, done);
                }
                Stmt::Match(subject, ty, arms) => self.select(subject, *ty, arms, stmt)?,
            }
        }
        Ok(())
    }
    fn body_then(&mut self, body: &[Stmt], done: Block) -> Result<(), String> {
        self.body(body)?;
        if !returns(body) {
            self.b.ins().jump(done, &[]);
        }
        Ok(())
    }
    /// Continues after a branch, unless every path in it returned.
    fn finish(&mut self, stmt: &Stmt, done: Block) {
        if !returns(std::slice::from_ref(stmt)) {
            self.b.switch_to_block(done);
        }
    }
    fn set(&mut self, local: usize, value: Value) {
        if self.locals.len() <= local {
            self.locals.resize(local + 1, None);
        }
        self.locals[local] = Some(value);
    }

    fn select(
        &mut self,
        subject: &Expr,
        ty: TypeId,
        arms: &[Arm],
        stmt: &Stmt,
    ) -> Result<(), String> {
        let subject = self.value(subject)?;
        let case = match &subject {
            Value::At(_, base) => self.load_word(*base, 0),
            Value::Made(case, _) => self.number(*case as i64 + 1),
            _ => unreachable!("match is on an enum"),
        };
        let done = self.b.create_block();
        let (mut switch, mut other) = (Switch::new(), self.unknown_case);
        let mut blocks = Vec::new();
        for arm in arms {
            let block = self.b.create_block();
            match arm.case {
                Some(case) => switch.set_entry(case as u128 + 1, block),
                None => other = block,
            }
            blocks.push(block);
        }
        switch.emit(&mut self.b, case, other);
        for (arm, block) in arms.iter().zip(blocks) {
            self.b.switch_to_block(block);
            for &(field, local) in &arm.binds {
                let case = arm.case.expect("an arm with names has a case");
                let kind = self.actor.types[ty].cases()[case].fields[field].1;
                let value = match &subject {
                    Value::At(_, base) => self.load(*base, 1 + field, kind),
                    Value::Made(made, fields) if *made == case => fields[field].clone(),
                    // This arm never runs, because the value was built with another case.
                    _ => match kind {
                        Scalar::Int => Value::Int(self.number(0)),
                        Scalar::Bool => Value::Bool(self.b.ins().iconst(I8, 0)),
                        Scalar::Text => Value::Text(self.number(0), self.number(0)),
                    },
                };
                self.set(local, value);
            }
            self.body_then(&arm.body, done)?;
        }
        self.finish(stmt, done);
        Ok(())
    }

    fn int(&mut self, expr: &Expr) -> Result<Ssa, String> {
        match self.value(expr)? {
            Value::Int(value) => Ok(value),
            _ => unreachable!("checked as int"),
        }
    }
    fn bool(&mut self, expr: &Expr) -> Result<Ssa, String> {
        match self.value(expr)? {
            Value::Bool(value) => Ok(value),
            _ => unreachable!("checked as bool"),
        }
    }
    fn checked(&mut self, op: Op, left: Ssa, right: Ssa) -> Value {
        let (value, overflow) = match op {
            Op::Add => self.b.ins().sadd_overflow(left, right),
            Op::Sub => self.b.ins().ssub_overflow(left, right),
            Op::Mul => self.b.ins().smul_overflow(left, right),
            _ => unreachable!("only arithmetic can overflow"),
        };
        let next = self.b.create_block();
        self.branch(overflow, self.overflow, next);
        self.b.switch_to_block(next);
        Value::Int(value)
    }

    fn value(&mut self, expr: &Expr) -> Result<Value, String> {
        Ok(match expr {
            Expr::Int(number) => Value::Int(self.number(*number)),
            Expr::Bool(flag) => Value::Bool(self.b.ins().iconst(I8, i64::from(*flag))),
            Expr::Text(text) => {
                let data = self.constants.get(self.module, text.as_bytes())?;
                let data = self.module.declare_data_in_func(data, self.b.func);
                let bytes = self.b.ins().symbol_value(I64, data);
                Value::Text(bytes, self.number(text.len() as i64))
            }
            Expr::Local(local) => match self.locals[*local].clone().expect("a known name") {
                Value::At(ty, base) => match self.actor.types[ty].shape {
                    Shape::Scalar(kind) => self.load(base, 1, kind),
                    _ => Value::At(ty, base),
                },
                value => value,
            },
            Expr::Field(of, field) => match self.value(of)? {
                Value::At(ty, base) => {
                    let kind = self.actor.types[ty].cases()[0].fields[*field].1;
                    self.load(base, 1 + field, kind)
                }
                Value::Made(_, fields) => fields[*field].clone(),
                _ => unreachable!("only a record has fields"),
            },
            Expr::Make(_, case, values) => {
                let fields = values.iter().map(|value| self.value(value));
                Value::Made(*case, fields.collect::<Result<_, _>>()?)
            }
            Expr::Negate(of) => {
                let of = self.int(of)?;
                let zero = self.number(0);
                self.checked(Op::Sub, zero, of)
            }
            Expr::Not(of) => {
                let of = self.bool(of)?;
                Value::Bool(self.b.ins().icmp_imm_s(IntCC::Equal, of, 0))
            }
            Expr::Binary(op @ (Op::And | Op::Or), _, left, right) => {
                let left = self.bool(left)?;
                let (rest, done) = (self.b.create_block(), self.b.create_block());
                let answer = self.b.append_block_param(done, I8);
                let (known, none) = ([BlockArg::Value(left)], []);
                if *op == Op::And {
                    self.b.ins().brif(left, rest, &none, done, &known);
                } else {
                    self.b.ins().brif(left, done, &known, rest, &none);
                }
                self.b.switch_to_block(rest);
                let right = self.bool(right)?;
                self.b.ins().jump(done, &[BlockArg::Value(right)]);
                self.b.switch_to_block(done);
                Value::Bool(answer)
            }
            Expr::Binary(op, operands, left, right) => {
                let (left, right) = (self.value(left)?, self.value(right)?);
                let (left, right) = match (left, right) {
                    (Value::Int(left), Value::Int(right)) => (left, right),
                    (Value::Bool(left), Value::Bool(right)) => (left, right),
                    (Value::Text(a, a_length), Value::Text(b, b_length)) => {
                        let same = self.same_text([a, a_length], [b, b_length]);
                        return Ok(Value::Bool(if *op == Op::Eq {
                            same
                        } else {
                            self.b.ins().icmp_imm_s(IntCC::Equal, same, 0)
                        }));
                    }
                    _ => unreachable!("type {operands} has no operators"),
                };
                let condition = match op {
                    Op::Add | Op::Sub | Op::Mul => return Ok(self.checked(*op, left, right)),
                    Op::Eq => IntCC::Equal,
                    Op::Ne => IntCC::NotEqual,
                    Op::Lt => IntCC::SignedLessThan,
                    Op::Le => IntCC::SignedLessThanOrEqual,
                    Op::Gt => IntCC::SignedGreaterThan,
                    Op::Ge => IntCC::SignedGreaterThanOrEqual,
                    Op::And | Op::Or => unreachable!(),
                };
                Value::Bool(self.b.ins().icmp(condition, left, right))
            }
        })
    }

    fn same_text(&mut self, [a, a_length]: [Ssa; 2], [b, b_length]: [Ssa; 2]) -> Ssa {
        let (compare, done) = (self.b.create_block(), self.b.create_block());
        let answer = self.b.append_block_param(done, I8);
        let same_length = self.b.ins().icmp(IntCC::Equal, a_length, b_length);
        let different = [BlockArg::Value(same_length)];
        self.b
            .ins()
            .brif(same_length, compare, &[], done, &different);
        self.b.switch_to_block(compare);
        let memcmp = self.module.declare_func_in_func(self.memcmp, self.b.func);
        let order = self.b.ins().call(memcmp, &[a, b, a_length]);
        let order = self.b.inst_results(order)[0];
        let same = self.b.ins().icmp_imm_s(IntCC::Equal, order, 0);
        self.b.ins().jump(done, &[BlockArg::Value(same)]);
        self.b.switch_to_block(done);
        answer
    }
}

/// The reader made sure that nothing follows a statement that always returns.
fn returns(body: &[Stmt]) -> bool {
    body.last().is_some_and(|stmt| match stmt {
        Stmt::Const(..) => false,
        Stmt::If(branches, otherwise) => {
            returns(otherwise) && branches.iter().all(|(_, body)| returns(body))
        }
        Stmt::Match(_, _, arms) => arms.iter().all(|arm| returns(&arm.body)),
        Stmt::Return(_) | Stmt::List(_) | Stmt::Refuse(_) => true,
    })
}

/// Cells in a row that can hold any value of this type. The runtime computes the same.
fn width(actor: &Actor, ty: TypeId) -> usize {
    let fields = |case: &Case| case.fields.len();
    1 + actor.types[ty]
        .cases()
        .iter()
        .map(fields)
        .max()
        .unwrap_or(1)
}
