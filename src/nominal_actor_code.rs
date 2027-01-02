//! One SHA-256 for the code of each actor type of a program, so that an
//! operator can compare a running process with a new source (`atto deploy
//! changed`).
//!
//! It covers everything that the code of a type can reach: its hooks, shared
//! functions, constants, and the descriptions of its state and messages.
//! Internal symbols are numbered as the search meets them, so their names and a
//! change elsewhere in the program do not count. What cannot be followed is an
//! error, because a wrong "unchanged" would leave old code running.
//!
//! It is taken from the code as generated, before it is optimized. A newer
//! optimizer alone does not change it.
//!
//! atto-source.cranelift and atto-source.llvm have the same copy of this file.
use crate::sha256::sha256;
use cranelift_codegen::ir::{
    Constant, ExternalName, FuncRef, Function, GlobalValue, GlobalValueData, Inst, InstructionData,
    Opcode, SigRef, Signature, UserExternalNameRef, ValueDef,
};
use cranelift_codegen::isa::CallConv;
use cranelift_module::{
    DataDescription, DataId, FuncId, Init, Linkage, ModuleDeclarations, ModuleRelocTarget,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::ops::Range;

const COUNT: &str = "oreslang_source_mail_actor_count_v1";
/// Follows from the code of each type, which is covered already.
const OUTSIDE: &str = "atto_source_mail_outside_v1";
/// Exported tables with one row for each actor type, in the same order.
const TABLES: [&str; 4] = [
    "oreslang_source_mail_actor_table_v1",
    "atto_source_mail_contract_table_v1",
    "atto_source_mail_schema_table_v1",
    "atto_source_mail_arguments_v1",
];
/// Runtime calls that take an actor type by its position, and where.
const BY_POSITION: [(&str, usize); 2] = [
    ("ores_source_mail_spawn", 0),
    ("ores_source_mail_reserve", 0),
];

pub(super) struct ActorCode {
    /// The code outside the actors.
    pub(super) main: [u8; 32],
    pub(super) actors: Vec<(String, [u8; 32])>,
}

impl std::fmt::Display for ActorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut line = |kind: &str, digest: &[u8; 32]| {
            write!(f, "{kind}\t")?;
            digest.iter().try_for_each(|byte| write!(f, "{byte:02x}"))?;
            writeln!(f)
        };
        line("main", &self.main)?;
        self.actors
            .iter()
            .try_for_each(|(name, digest)| line(&format!("actor\t{name}"), digest))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Symbol {
    Function(u32),
    Data(u32),
}
enum Piece {
    Text(String),
    Symbol(Symbol),
    /// The name of the actor type at this position, or of all types.
    Actor(Option<usize>),
}

/// Every function and constant of a module, as it was defined.
#[derive(Default)]
pub(super) struct Recorder {
    functions: BTreeMap<u32, Result<Vec<Piece>, String>>,
    data: BTreeMap<u32, DataDescription>,
}

impl Recorder {
    pub(super) fn function(
        &mut self,
        id: FuncId,
        function: &Function,
        declarations: &ModuleDeclarations,
    ) {
        self.functions
            .insert(id.as_u32(), function_pieces(function, declarations));
    }

    pub(super) fn data(&mut self, id: DataId, data: &DataDescription) {
        self.data.insert(id.as_u32(), data.clone());
    }

    /// `names` are the actor types by position.
    pub(super) fn finish(
        &self,
        declarations: &ModuleDeclarations,
        names: &[String],
    ) -> Result<ActorCode, String> {
        let mut main = Vec::new();
        for (id, declaration) in declarations.get_functions() {
            if declaration.linkage == Linkage::Export {
                main.push(Piece::Symbol(Symbol::Function(id.as_u32())));
            }
        }
        let mut rows: Vec<Vec<Piece>> = names.iter().map(|_| Vec::new()).collect();
        let mut tables = BTreeSet::new();
        for (id, declaration) in declarations.get_data_objects() {
            // What an instrumented object adds for itself is not recorded.
            let Some(data) = self.data.get(&id.as_u32()) else {
                continue;
            };
            let name = declaration.name.as_deref().unwrap_or_default();
            if declaration.linkage != Linkage::Export || [COUNT, OUTSIDE].contains(&name) {
                continue;
            }
            if TABLES.contains(&name) {
                tables.insert(name);
                let size = data.init.size() / names.len().max(1);
                if size * names.len() != data.init.size() {
                    return Err(format!("E_ACTOR_CODE: rows of {name}"));
                }
                for (index, row) in rows.iter_mut().enumerate() {
                    row.push(Piece::Text(format!("{name}\n")));
                    row.extend(data_pieces(data, index * size..(index + 1) * size)?);
                }
            } else {
                // Nobody knows which actors it is for, so it is for all.
                main.push(Piece::Symbol(Symbol::Data(id.as_u32())));
                for row in &mut rows {
                    row.push(Piece::Symbol(Symbol::Data(id.as_u32())));
                }
            }
        }
        if tables.len() != TABLES.len() {
            return Err("E_ACTOR_CODE: a table of the actor types is missing".into());
        }
        let digest = |roots: &[Piece]| self.digest(roots, declarations, names);
        Ok(ActorCode {
            main: digest(&main)?,
            actors: names
                .iter()
                .zip(&rows)
                .map(|(name, row)| Ok((name.clone(), digest(row)?)))
                .collect::<Result<_, String>>()?,
        })
    }

    /// Of `roots` and all that they can reach.
    fn digest(
        &self,
        roots: &[Piece],
        declarations: &ModuleDeclarations,
        names: &[String],
    ) -> Result<[u8; 32], String> {
        let mut text = String::from("atto-actor-code/1\n");
        let mut numbers = BTreeMap::new();
        let mut queue = Vec::new();
        let mut add = |pieces: &[Piece], queue: &mut Vec<Symbol>| {
            for piece in pieces {
                match piece {
                    Piece::Text(part) => text.push_str(part),
                    Piece::Symbol(symbol) => {
                        let next = numbers.len();
                        let number = *numbers.entry(*symbol).or_insert_with(|| {
                            queue.push(*symbol);
                            next
                        });
                        let _ = write!(text, "@{number}");
                    }
                    Piece::Actor(Some(position)) => {
                        let _ = write!(text, " <{}>", names.get(*position).map_or("?", |n| n));
                    }
                    Piece::Actor(None) => {
                        let _ = write!(text, " <{}>", names.join(","));
                    }
                }
            }
            text.push('\n');
        };
        add(roots, &mut queue);
        let mut done = 0;
        while let Some(symbol) = queue.get(done).copied() {
            done += 1;
            match symbol {
                Symbol::Function(id) => {
                    let declaration = declarations.get_function_decl(FuncId::from_u32(id));
                    match self.functions.get(&id) {
                        Some(pieces) => add(pieces.as_ref()?, &mut queue),
                        None if declaration.linkage == Linkage::Import => {
                            let name = declaration.name.as_deref().unwrap_or_default();
                            let import = format!("import {name}{}", shape(&declaration.signature));
                            add(&[Piece::Text(import)], &mut queue);
                        }
                        None => return Err("E_ACTOR_CODE: a function has no body".into()),
                    }
                }
                Symbol::Data(id) => {
                    let data = self
                        .data
                        .get(&id)
                        .ok_or("E_ACTOR_CODE: data without content")?;
                    let declaration = declarations.get_data_decl(DataId::from_u32(id));
                    let mut pieces = vec![Piece::Text(format!(
                        "data writable={} tls={} align={}\n",
                        declaration.writable,
                        declaration.tls,
                        data.align.unwrap_or(1)
                    ))];
                    pieces.extend(data_pieces(data, 0..data.init.size())?);
                    add(&pieces, &mut queue);
                }
            }
        }
        Ok(sha256(text.as_bytes()))
    }
}

/// The bytes in `range`, and what the addresses between them refer to.
fn data_pieces(data: &DataDescription, range: Range<usize>) -> Result<Vec<Piece>, String> {
    let mut addresses = Vec::new();
    for (offset, reference) in &data.function_relocs {
        addresses.push((
            *offset as usize,
            target(&data.function_decls[*reference])?,
            0,
        ));
    }
    for (offset, reference, addend) in &data.data_relocs {
        addresses.push((
            *offset as usize,
            target(&data.data_decls[*reference])?,
            *addend,
        ));
    }
    addresses.sort_unstable();
    let mut pieces = vec![Piece::Text(format!("{} bytes ", range.len()))];
    match &data.init {
        Init::Zeros { .. } => {}
        Init::Bytes { contents } => {
            let bytes = contents.get(range.clone()).ok_or("E_ACTOR_CODE: range")?;
            let mut hex = String::with_capacity(bytes.len() * 2);
            for byte in bytes {
                let _ = write!(hex, "{byte:02x}");
            }
            pieces.push(Piece::Text(hex));
        }
        Init::Uninitialized => return Err("E_ACTOR_CODE: data without content".into()),
    }
    for (offset, symbol, addend) in addresses {
        if range.contains(&offset) {
            let at = offset - range.start;
            pieces.push(Piece::Text(format!("\n{at}+{addend}=")));
            pieces.push(Piece::Symbol(symbol));
        }
    }
    pieces.push(Piece::Text("\n".into()));
    Ok(pieces)
}

/// The calling convention belongs to the machine, not to the program.
fn shape(signature: &Signature) -> String {
    let mut signature = signature.clone();
    signature.call_conv = CallConv::SystemV;
    signature.to_string()
}

fn target(target: &ModuleRelocTarget) -> Result<Symbol, String> {
    match target {
        ModuleRelocTarget::User {
            namespace: 0,
            index,
        } => Ok(Symbol::Function(*index)),
        ModuleRelocTarget::User {
            namespace: 1,
            index,
        } => Ok(Symbol::Data(*index)),
        _ => Err("E_ACTOR_CODE: unknown address in data".into()),
    }
}

fn function_pieces(
    function: &Function,
    declarations: &ModuleDeclarations,
) -> Result<Vec<Piece>, String> {
    if !function.dynamic_stack_slots.is_empty() {
        return Err("E_ACTOR_CODE: dynamic stack slot".into());
    }
    let mut pieces = Vec::new();
    let mut text = format!("function{}\n", shape(&function.signature));
    for (slot, data) in function.sized_stack_slots.iter() {
        let _ = writeln!(text, "{slot} = {data}");
    }
    for block in function.layout.blocks() {
        let _ = write!(text, "{block}:");
        for value in function.dfg.block_params(block) {
            let _ = write!(text, " {value}:{}", function.dfg.value_type(*value));
        }
        text.push('\n');
        for inst in function.layout.block_insts(block) {
            let line = function.dfg.display_inst(inst).to_string();
            let mut rest = line.as_str();
            while let Some(start) = rest.find(|c: char| c.is_ascii_alphanumeric()) {
                let word = &rest[start..];
                let end = word
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(word.len());
                text.push_str(&rest[..start]);
                // Signatures and references are numbered by what the whole
                // program declares, so they stand for what they name.
                match reference(function, &word[..end])? {
                    Some(Piece::Text(part)) => text.push_str(&part),
                    Some(piece) => {
                        pieces.push(Piece::Text(std::mem::take(&mut text)));
                        pieces.push(piece);
                    }
                    None => text.push_str(&word[..end]),
                }
                rest = &word[end..];
            }
            text.push_str(rest);
            if let Some(position) = actor_position(function, inst, declarations)? {
                pieces.push(Piece::Text(std::mem::take(&mut text)));
                pieces.push(Piece::Actor(position));
            }
            text.push('\n');
        }
    }
    pieces.push(Piece::Text(text));
    Ok(pieces)
}

fn reference(function: &Function, word: &str) -> Result<Option<Piece>, String> {
    let number = |kind: &str| word.strip_prefix(kind)?.parse::<u32>().ok();
    if let Some(at) = number("fn") {
        return Ok(Some(Piece::Symbol(called(
            function,
            FuncRef::from_u32(at),
        )?)));
    }
    if let Some(at) = number("gv") {
        return match &function.global_values[GlobalValue::from_u32(at)] {
            GlobalValueData::Symbol {
                name: ExternalName::User(name),
                offset,
                ..
            } if offset.bits() == 0 => Ok(Some(Piece::Symbol(named(function, *name)?))),
            _ => Err("E_ACTOR_CODE: unknown global value".into()),
        };
    }
    if let Some(at) = number("sig") {
        let signature = &function.dfg.signatures[SigRef::from_u32(at)];
        return Ok(Some(Piece::Text(shape(signature))));
    }
    if let Some(at) = number("const") {
        let bytes = function.dfg.constants.get(Constant::from_u32(at));
        return Ok(Some(Piece::Text(format!("{:?}", bytes.as_slice()))));
    }
    Ok(None)
}

fn called(function: &Function, reference: FuncRef) -> Result<Symbol, String> {
    match function.dfg.ext_funcs[reference].name {
        ExternalName::User(name) => named(function, name),
        _ => Err("E_ACTOR_CODE: unknown function".into()),
    }
}

fn named(function: &Function, name: UserExternalNameRef) -> Result<Symbol, String> {
    let name = &function.params.user_named_funcs()[name];
    match name.namespace {
        0 => Ok(Symbol::Function(name.index)),
        1 => Ok(Symbol::Data(name.index)),
        _ => Err("E_ACTOR_CODE: unknown name".into()),
    }
}

/// The position that a call passes for an actor type: one, or `Some(None)` when
/// it is not a constant.
fn actor_position(
    function: &Function,
    inst: Inst,
    declarations: &ModuleDeclarations,
) -> Result<Option<Option<usize>>, String> {
    let dfg = &function.dfg;
    let (InstructionData::Call { func_ref, .. } | InstructionData::FuncAddr { func_ref, .. }) =
        dfg.insts[inst]
    else {
        return Ok(None);
    };
    let Symbol::Function(id) = called(function, func_ref)? else {
        return Ok(None);
    };
    let declaration = declarations.get_function_decl(FuncId::from_u32(id));
    let found = BY_POSITION
        .iter()
        .find(|(name, _)| declaration.name.as_deref() == Some(name));
    let Some((_, at)) = found else {
        return Ok(None);
    };
    let Some(value) = dfg.inst_args(inst).get(*at) else {
        return Ok(Some(None));
    };
    Ok(Some(match dfg.value_def(dfg.resolve_aliases(*value)) {
        ValueDef::Result(from, _) => match dfg.insts[from] {
            InstructionData::UnaryImm {
                opcode: Opcode::Iconst,
                imm,
            } => usize::try_from(imm.bits()).ok(),
            _ => None,
        },
        _ => None,
    }))
}
