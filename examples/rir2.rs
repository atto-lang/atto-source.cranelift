use std::io::{self, Read, Write};

type Row = (u8, u8, u8);
struct Region {
    width: u8,
    count: u8,
    rows: Vec<Row>,
}

fn decimal(bytes: &[u8]) -> Option<u8> {
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(10 * (bytes[0] - b'0') + bytes[1] - b'0')
}

fn parse(src: &[u8]) -> Option<Region> {
    if !(17..=1547).contains(&src.len())
        || !(src.len() - 11).is_multiple_of(6)
        || !src.starts_with(b"RIR2 ")
        || src[7] != b' '
        || src[10] != 10
    {
        return None;
    }
    let width = decimal(&src[5..7])?;
    let count = decimal(&src[8..10])?;
    if !matches!(width, 8 | 16 | 32 | 64) || !(2..=16).contains(&count) {
        return None;
    }
    let mut rows = Vec::new();
    for row in src[11..].as_chunks::<6>().0 {
        let d = decimal(&row[1..3])?;
        let s = decimal(&row[3..5])?;
        if !matches!(row[0], b'a' | b's' | b'x' | b'w')
            || row[5] != 10
            || d >= count
            || s >= count
            || d == s
        {
            return None;
        }
        rows.push((row[0], d, s));
    }
    Some(Region { width, count, rows })
}

// Build-time RIR2 filter. The generated C ABI takes one pointer to count
// writable, non-aliased, canonical u64 slots. No JIT or runtime parser.
use cranelift_codegen::ir::{AbiParam, InstBuilder, MemFlagsData, types};
use cranelift_codegen::settings;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

fn define(
    module: &mut ObjectModule,
    region: &Region,
    reverse: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut ctx = module.make_context();
    ctx.func
        .signature
        .params
        .push(AbiParam::new(module.target_config().pointer_type()));
    let name = if reverse {
        "rir2_inverse"
    } else {
        "rir2_forward"
    };
    let id = module.declare_function(name, Linkage::Export, &ctx.func.signature)?;
    let mut local = FunctionBuilderContext::new();
    let mut f = FunctionBuilder::new(&mut ctx.func, &mut local);
    let entry = f.create_block();
    f.append_block_params_for_function_params(entry);
    f.switch_to_block(entry);
    f.seal_block(entry);
    let base = f.block_params(entry)[0];
    let flags = MemFlagsData::new();
    let mut slots: Vec<_> = (0..region.count)
        .map(|i| f.ins().load(types::I64, flags, base, i32::from(i) * 8))
        .collect();
    for i in 0..region.rows.len() {
        let (op, d, s) = region.rows[if reverse {
            region.rows.len() - 1 - i
        } else {
            i
        }];
        let (d, s) = (usize::from(d), usize::from(s));
        if op == b'w' {
            slots.swap(d, s);
            continue;
        }
        let (x, y) = (slots[d], slots[s]);
        let word = match (op, reverse) {
            (b'a', false) | (b's', true) => f.ins().iadd(x, y),
            (b's', false) | (b'a', true) => f.ins().isub(x, y),
            (b'x', _) => f.ins().bxor(x, y),
            _ => unreachable!(),
        };
        slots[d] = if region.width == 64 {
            word
        } else {
            f.ins().band_imm_u(word, (1i64 << region.width) - 1)
        };
    }
    for (i, value) in slots.into_iter().enumerate() {
        f.ins().store(flags, value, base, (i * 8) as i32);
    }
    f.ins().return_(&[]);
    f.finalize(module.target_config());
    module.define_function(id, &mut ctx)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    io::stdin().take(1548).read_to_end(&mut input)?;
    let region = parse(&input).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let isa = cranelift_native::builder()?.finish(settings::Flags::new(settings::builder()))?;
    let mut module = ObjectModule::new(ObjectBuilder::new(isa, "rir2", default_libcall_names())?);
    define(&mut module, &region, false)?;
    define(&mut module, &region, true)?;
    let bytes = module.finish().emit()?;
    let mut output = io::stdout().lock();
    output.write_all(&bytes)?;
    output.flush()?;
    Ok(())
}
