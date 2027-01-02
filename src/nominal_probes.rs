//! Line breakpoints of a running program (docs/LIVE_BREAKPOINTS.md).
//!
//! In front of each statement the program reads one byte. An agent in the same
//! process sets that byte to arm the statement. Only then does the program copy
//! its readable variables and call the agent, which may hold the thread.
//!
//! The layouts and the two calls are those of `runtime/debug_probes_v1.h` in
//! atto-source.llvm, so the agent of atto-debugger works for both compilers.
use super::{Counters, LocalStorage, Lower, ObjectModule};
use crate::nominal_frontend::{Readable, ReadableKind};
use cranelift_codegen::cursor::{Cursor, FuncCursor};
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{
    AbiParam, BlockArg, Function, GlobalValue, InstBuilder, MemFlagsData, Opcode, StackSlot,
    StackSlotData, StackSlotKey, StackSlotKind, Value, condcodes::IntCC, types,
};
use cranelift_codegen::{Context, ir::FuncRef};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};

const ABI_VERSION: u32 = 1;
/// The same with text. An agent that does not know text must not show its addresses.
const ABI_VERSION_TEXT: u32 = 2;
/// `AttoDbgTextV1`: an address and a length.
const TEXT_BYTES: usize = 16;
/// The most variables of one site.
pub(crate) const MAX_FIELDS: usize = 64;

/// What a site is for the agent.
pub(crate) struct ProbeRow {
    /// Its position in the table.
    pub(crate) ordinal: u32,
    /// The site that names its function.
    pub(crate) function: u32,
    /// The function begins here.
    pub(crate) entry: bool,
    /// The variables that the table lists for it, at most `MAX_FIELDS`.
    pub(crate) fields: Vec<String>,
}
pub(crate) struct ProbeTable {
    /// By the number that `Instruction::Cover` has.
    pub(crate) rows: Vec<Option<ProbeRow>>,
    /// How many of them there are.
    pub(crate) count: usize,
    /// Some variable is text.
    pub(crate) texts: bool,
    /// The table for the agent, as JSON.
    pub(crate) manifest: String,
}

// `AttoDbgFrameV1`, then a word of this compiler.
const PREVIOUS: i32 = 0;
const FUNCTION_SITE: i32 = 8;
const CURRENT_SITE: i32 = 12;
const FRAME_BYTES: u32 = 16;
/// Where the thread keeps its innermost frame. Only the frame of a native function has it.
const TOP: i32 = 16;
/// Marks the frame of a native function for `link_frame`.
const NATIVE_FRAME: u64 = u64::from_be_bytes(*b"attodbgf");

/// The data of an object with line breakpoints.
#[derive(Clone, Copy)]
pub(super) struct Places<T> {
    armed: T,
    top: T,
    image: T,
    texts: bool,
}
impl<T> Places<T> {
    pub(super) fn map<U>(self, mut each: impl FnMut(T) -> U) -> Places<U> {
        Places {
            armed: each(self.armed),
            top: each(self.top),
            image: each(self.image),
            texts: self.texts,
        }
    }
}
/// The calls that the agent answers.
#[derive(Clone, Copy)]
pub(super) struct Hooks<T> {
    start: T,
    fire: T,
    /// Where a text is, without a change of the program's memory.
    view: Option<T>,
    /// The same for a text that an object keeps for itself.
    kept: Option<T>,
}
impl Hooks<FuncId> {
    /// `keeps`: objects of the program may keep text for themselves.
    pub(super) fn declare(
        module: &mut ObjectModule,
        counters: Counters<'_, DataId>,
        keeps: bool,
    ) -> Result<Self, String> {
        let texts = matches!(counters, Counters::Probes(places, _) if places.texts);
        let mut text = |needed, name, arguments| {
            let import = || super::declare(module, name, Linkage::Import, arguments, &[I32]);
            bool::then(needed, import).transpose()
        };
        let view = text(texts, "ores_string_region_view", 3)?;
        let kept = text(texts && keeps, "ores_record_region_retained_text", 5)?;
        let mut import = |name, arguments: &[types::Type]| {
            let mut signature = module.make_signature();
            let arguments = arguments.iter().map(|ty| AbiParam::new(*ty).uext());
            signature.params.extend(arguments);
            module
                .declare_function(name, Linkage::Import, &signature)
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            start: import("__atto_dbg_start_v1", &[I64])?,
            fire: import("__atto_dbg_fire_v1", &[I32, I64, I32, I64])?,
            view,
            kept,
        })
    }
    pub(super) fn references(self, module: &mut ObjectModule, ctx: &mut Context) -> Hooks<FuncRef> {
        let mut reference = |id| module.declare_func_in_func(id, &mut ctx.func);
        Hooks {
            start: reference(self.start),
            fire: reference(self.fire),
            view: self.view.map(&mut reference),
            kept: self.kept.map(&mut reference),
        }
    }
}

/// Defines the armed bytes, the table and the list of frames.
pub(super) fn define(
    module: &mut ObjectModule,
    table: &ProbeTable,
) -> Result<Places<DataId>, String> {
    let mut add = |name, (writable, tls), align, data: &mut DataDescription| {
        data.set_align(align);
        let id = module.declare_data(name, Linkage::Local, writable, tls);
        let id = id.map_err(|e| e.to_string())?;
        module.define_data(id, data).map_err(|e| e.to_string())?;
        Ok::<_, String>(id)
    };
    let mut armed = DataDescription::new();
    armed.define_zeroinit(table.count.max(1));
    let armed = add("__atto_dbg_armed", (true, false), 1, &mut armed)?;
    let mut top = DataDescription::new();
    top.define_zeroinit(8);
    let top = add("__atto_dbg_top", (true, true), 8, &mut top)?;
    let mut manifest = DataDescription::new();
    // Its length does not count the zero, which keeps it apart from what follows.
    manifest.define(table.manifest.bytes().chain([0]).collect());
    let manifest = add("__atto_dbg_manifest", (false, false), 1, &mut manifest)?;
    // `AttoDbgImageV1`. The two addresses are filled in when the program is loaded.
    let mut words = [0; 32];
    let version = match table.texts {
        true => ABI_VERSION_TEXT,
        false => ABI_VERSION,
    };
    words[..4].copy_from_slice(&version.to_ne_bytes());
    words[4..8].copy_from_slice(&(table.count as u32).to_ne_bytes());
    words[24..].copy_from_slice(&(table.manifest.len() as u64).to_ne_bytes());
    let mut image = DataDescription::new();
    image.define(words.into());
    image.set_align(8);
    for (offset, data) in [(8, armed), (16, manifest)] {
        let data = module.declare_data_in_data(data, &mut image);
        image.write_data_addr(offset, data, 0);
    }
    // Writable, because the loader writes the addresses.
    let id = module.declare_data("__atto_dbg_image_v1", Linkage::Local, true, false);
    let id = id.map_err(|e| e.to_string())?;
    module.define_data(id, &image).map_err(|e| e.to_string())?;
    module.keep_frames(top);
    Ok(Places {
        armed,
        top,
        image: id,
        texts: table.texts,
    })
}

/// Hands the table to the agent. This comes before all code of the program.
pub(super) fn start(
    module: &mut ObjectModule,
    builder: &mut FunctionBuilder<'_>,
    imports: Option<Hooks<FuncRef>>,
    counters: Counters<'_, DataId>,
) {
    if let (Some(hooks), Counters::Probes(places, _)) = (imports, counters) {
        let image = module.declare_data_in_func(places.image, builder.func);
        let image = builder.ins().symbol_value(I64, image);
        builder.ins().call(hooks.start, &[image]);
    }
}

/// A function in the list of frames. Code that is part of a larger native function
/// has one of its own there.
#[derive(Clone, Copy)]
struct Frame {
    slot: StackSlot,
    function: u32,
    current: u32,
}
/// The frames around the code that is being lowered.
#[derive(Default)]
pub(super) struct Frames {
    /// The first is that of the native function.
    open: Vec<Frame>,
    /// How many were open when these statements began.
    outside: usize,
    /// The stack slots of `open`, which later frames use again.
    slots: Vec<StackSlot>,
    /// The next site is in code that was called in place. A function value has no
    /// site of its own that says so.
    called: bool,
    /// How many values the checks of the function have. None is used after its check.
    brief: usize,
    /// Where the variables are copied to, and how many words fit.
    values: Option<(StackSlot, usize)>,
}
/// What the frames were when a list of statements began.
pub(super) struct Mark {
    outside: usize,
    current: Option<u32>,
}
impl Frames {
    /// Code that is called in place begins.
    pub(super) fn call(&mut self) {
        self.called = true;
    }
    /// It has ended.
    pub(super) fn called(&mut self) {
        self.called = false;
    }
    pub(super) fn brief(&self) -> usize {
        self.brief
    }
    pub(super) fn begin(&mut self) -> Mark {
        let outside = std::mem::replace(&mut self.outside, self.open.len());
        let current = self.open.last().map(|frame| frame.current);
        Mark { outside, current }
    }
    pub(super) fn end(&mut self, mark: Mark) {
        // The native function keeps its frame until it returns.
        self.open.truncate(self.outside.max(1));
        self.outside = mark.outside;
        if let (Some(frame), Some(current)) = (self.open.last_mut(), mark.current) {
            frame.current = current;
        }
    }
}

impl Lower<'_, '_> {
    /// Lets a debugger stop here, in front of a statement or at the start of a function.
    pub(super) fn probe(
        &mut self,
        places: Places<GlobalValue>,
        row: &ProbeRow,
        readable: &[Readable],
    ) -> Result<(), String> {
        let mut others = self.builder.func.dfg.num_values();
        let frame = self.frame_of(row);
        let address = self.builder.ins().symbol_value(I64, places.armed);
        // An ordinary load, as the debugger only ever changes this one byte. The frame is
        // written right before it, so no earlier load can stand in for it, in a loop either.
        let flags = MemFlagsData::new();
        let armed = self
            .builder
            .ins()
            .load(types::I8, flags, address, row.ordinal as i32);
        let hit = self.builder.create_block();
        let go = self.builder.create_block();
        self.builder.set_cold_block(hit);
        self.builder.ins().brif(armed, hit, &[], go, &[]);
        self.builder.switch_to_block(hit);
        self.builder.seal_block(hit);
        let found = row.fields.iter().map(|name| {
            let variable = readable.iter().find(|one| one.name == *name);
            variable.ok_or("E_DEBUG_INVENTORY: no such variable (compiler bug)")
        });
        let found = found.collect::<Result<Vec<_>, _>>()?;
        // The texts are behind the values.
        let mut end = found.len() * 8;
        let texts = |one: &&&Readable| one.kind == ReadableKind::Text;
        let values = self.values_slot(end + found.iter().filter(texts).count() * TEXT_BYTES);
        for (at, variable) in found.into_iter().enumerate() {
            let before = self.builder.func.dfg.num_values();
            let value = self.load_local(variable.local)?;
            // Around a loop this may add a value that lasts as long as the variable.
            others += self.builder.func.dfg.num_values() - before;
            let value = if variable.kind == ReadableKind::Text {
                end += TEXT_BYTES;
                let text = self
                    .builder
                    .ins()
                    .stack_addr(I64, values, (end - TEXT_BYTES) as i32);
                self.probe_text(value, variable.field, text)?
            } else if let Some((class, field)) = variable.field {
                let field = self.builder.ins().iconst(I64, field as i64);
                self.read_field(value, class as i64 + 1, None, field)
            } else {
                value
            };
            self.builder
                .ins()
                .stack_store(I64, value, values, (at * 8) as i32);
        }
        let fire = self.imports.probes.ok_or("E_DEBUG_INVENTORY")?.fire;
        let site = self.builder.ins().iconst(I32, i64::from(row.ordinal));
        let values = self.builder.ins().stack_addr(I64, values, 0);
        let count = self.builder.ins().iconst(I32, row.fields.len() as i64);
        let frame = self.builder.ins().stack_addr(I64, frame.slot, 0);
        self.builder.ins().call(fire, &[site, values, count, frame]);
        self.builder.ins().jump(go, &[]);
        self.builder.switch_to_block(go);
        self.builder.seal_block(go);
        self.frames.brief += self.builder.func.dfg.num_values() - others;
        Ok(())
    }
    /// The frame that this site is in, which the program has on its list from here on.
    fn frame_of(&mut self, row: &ProbeRow) -> Frame {
        let begins = std::mem::take(&mut self.frames.called) || row.entry;
        let depth = match self.frames.open.len() {
            0 => 0,
            // One frame can run two functions in turn: `init`, then `on_start`.
            open if begins && open > self.frames.outside => open - 1,
            open if begins => open,
            open => {
                let frame = &mut self.frames.open[open - 1];
                frame.current = row.ordinal;
                let frame = *frame;
                self.write_site(CURRENT_SITE, frame.current, frame.slot);
                self.back_in_frame();
                return frame;
            }
        };
        let frame = Frame {
            slot: self.frame_slot(depth),
            function: row.function,
            current: row.ordinal,
        };
        self.frames.open.truncate(depth);
        self.frames.open.push(frame);
        self.enter(depth);
        self.back_in_frame();
        frame
    }
    fn frame_slot(&mut self, depth: usize) -> StackSlot {
        if let Some(slot) = self.frames.slots.get(depth) {
            return *slot;
        }
        let mut data = StackSlotData::new(StackSlotKind::ExplicitSlot, FRAME_BYTES, 3);
        if depth == 0 {
            data.size += 8;
            data.key = Some(StackSlotKey::new(NATIVE_FRAME));
        }
        let slot = self.builder.create_sized_stack_slot(data);
        self.frames.slots.push(slot);
        slot
    }
    /// Writes where a text is to `text`, and gives `text`, or 0 if there is none.
    fn probe_text(
        &mut self,
        value: Value,
        field: Option<(usize, usize)>,
        text: Value,
    ) -> Result<Value, String> {
        let hooks = self.imports.probes.ok_or("E_DEBUG_INVENTORY")?;
        let view = hooks.view.ok_or("E_DEBUG_INVENTORY: no text")?;
        let size = self.builder.ins().iadd_imm_s(text, 8);
        let done = self.builder.create_block();
        self.builder.append_block_param(done, I64);
        let handle = match field {
            None => value,
            Some((class, field)) => {
                let schema = class as i64 + 1;
                let index = self.builder.ins().iconst(I64, field as i64);
                if let Some(kept) = hooks.kept {
                    let of = self.builder.ins().iconst(I64, schema);
                    let found = super::call(self.builder, kept, &[value, of, index, text, size]);
                    let known = self.builder.ins().icmp_imm_s(IntCC::Equal, found, 1);
                    let other = self.builder.create_block();
                    let known_text = [BlockArg::Value(text)];
                    self.builder
                        .ins()
                        .brif(known, done, &known_text, other, &[]);
                    self.builder.switch_to_block(other);
                    self.builder.seal_block(other);
                }
                self.read_field(value, schema, None, index)
            }
        };
        let none = self.builder.ins().iconst(I64, 0);
        let look = self.builder.create_block();
        self.builder
            .ins()
            .brif(handle, look, &[], done, &[BlockArg::Value(none)]);
        self.builder.switch_to_block(look);
        self.builder.seal_block(look);
        let known = super::call(self.builder, view, &[handle, text, size]);
        let found = self.builder.ins().select(known, text, none);
        self.builder.ins().jump(done, &[BlockArg::Value(found)]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(self.builder.block_params(done)[0])
    }
    /// A slot for the variables of one site. All sites of the function share it.
    fn values_slot(&mut self, bytes: usize) -> StackSlot {
        let fields = bytes.div_ceil(8).max(1);
        let (slot, fit) = self.frames.values.unwrap_or_else(|| {
            let data = StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3);
            (self.builder.create_sized_stack_slot(data), 1)
        });
        let fit = fit.max(fields);
        self.builder.func.sized_stack_slots[slot].size = fit as u32 * 8;
        self.frames.values = Some((slot, fit));
        slot
    }
    fn write_site(&mut self, offset: i32, site: u32, slot: StackSlot) {
        let site = self.builder.ins().iconst(I32, i64::from(site));
        self.builder.ins().stack_store(I64, site, slot, offset);
    }
    /// Writes the frame at this depth.
    fn enter(&mut self, depth: usize) {
        let frame = self.frames.open[depth];
        self.write_site(FUNCTION_SITE, frame.function, frame.slot);
        self.write_site(CURRENT_SITE, frame.current, frame.slot);
        if depth > 0 {
            let outer = self.frames.open[depth - 1].slot;
            let outer = self.builder.ins().stack_addr(I64, outer, 0);
            self.builder
                .ins()
                .stack_store(I64, outer, frame.slot, PREVIOUS);
        }
    }
    /// Code that was called in place is done, or an error left it.
    pub(super) fn back_in_frame(&mut self) {
        let in_place = matches!(self.locals, LocalStorage::Root(..)) || self.frames.slots.len() > 1;
        if let (true, [native, ..]) = (in_place, &self.frames.open[..]) {
            let (native, frame) = (
                native.slot,
                self.frames.open[self.frames.open.len() - 1].slot,
            );
            let flags = MemFlagsData::new();
            let top = self.builder.ins().stack_load(I64, I64, native, TOP);
            let frame = self.builder.ins().stack_addr(I64, frame, 0);
            self.builder.ins().store(flags, frame, top, 0);
        }
    }
    /// The program goes on here in a new call of the native function.
    pub(super) fn resumed(&mut self) {
        for depth in 0..self.frames.open.len() {
            self.enter(depth);
        }
        self.back_in_frame();
    }
}

/// Puts the frame of this native function on the list of its thread, from its start to
/// each of its returns.
pub(super) fn link_frame(function: &mut Function, top: GlobalValue) {
    let key = Some(StackSlotKey::new(NATIVE_FRAME));
    let mut slots = function.sized_stack_slots.iter();
    let Some(slot) = slots.find_map(|(slot, data)| (data.key == key).then_some(slot)) else {
        return;
    };
    let flags = MemFlagsData::new();
    let mut cursor = FuncCursor::new(function);
    let Some(entry) = cursor.layout().entry_block() else {
        return;
    };
    cursor.goto_first_insertion_point(entry);
    let top = cursor.ins().tls_value(I64, top);
    let previous = cursor.ins().load(I64, flags, top, 0);
    cursor.ins().stack_store(I64, previous, slot, PREVIOUS);
    cursor.ins().stack_store(I64, top, slot, TOP);
    let none = cursor.ins().iconst(I64, 0);
    cursor.ins().stack_store(I64, none, slot, FUNCTION_SITE);
    let frame = cursor.ins().stack_addr(I64, slot, 0);
    cursor.ins().store(flags, frame, top, 0);
    let blocks: Vec<_> = cursor.layout().blocks().collect();
    for block in blocks {
        let Some(last) = cursor.layout().last_inst(block) else {
            continue;
        };
        if cursor.func.dfg.insts[last].opcode() == Opcode::Return {
            cursor.goto_inst(last);
            let previous = cursor.ins().stack_load(I64, I64, slot, PREVIOUS);
            let top = cursor.ins().stack_load(I64, I64, slot, TOP);
            cursor.ins().store(flags, previous, top, 0);
        }
    }
}
