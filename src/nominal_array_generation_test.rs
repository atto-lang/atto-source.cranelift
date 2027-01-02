//! Array handles must stay valid once a server has opened more than 2^32
//! requests. These tests link and run the emitted objects against a small
//! model of the record and array region ABI.
use super::*;
use std::process::Command;

#[path = "nominal_array_programs.rs"]
mod programs;
use programs::programs;

/// Keeps each value it is given and rejects any handle it did not issue.
const REGIONS: &str = "#include <stdint.h>
#include <stdlib.h>
/* Starts with what compiled code reads through a view. */
static struct { int64_t *values; uint64_t capacity; int64_t size, live, at[16]; } arrays[262144];
static int64_t tokens, records[65536][8], record_count, open_regions;
int32_t oreslang_int_array_try_region_open(int64_t* out) { ++open_regions; *out = 7; return 0; }
void oreslang_int_array_region_close(int64_t region) { if (region != 7) abort(); --open_regions; }
int32_t oreslang_int_array_try_new(int64_t region, int64_t* out) {
    if (region != 7 || tokens == 262143) return 1;
    *out = ++tokens; arrays[tokens].live = 1; arrays[tokens].values = arrays[tokens].at; return 0;
}
static int owned(int64_t region, int64_t token) {
    return region == 7 && token > 0 && token <= tokens && arrays[token].live;
}
const void* atto_int_array_view(int64_t region, int64_t token) {
    if (!owned(region, token)) abort();
    return &arrays[token];
}
int32_t oreslang_int_array_try_add(int64_t region, int64_t token, int64_t value) {
    if (!owned(region, token) || arrays[token].size == 16) return 1;
    arrays[token].at[arrays[token].size++] = value; return 0;
}
int64_t oreslang_int_array_length(int64_t region, int64_t token) {
    if (!owned(region, token)) abort();
    return arrays[token].size;
}
int32_t oreslang_int_array_try_get_copy(int64_t region, int64_t token, int64_t index, int64_t* out) {
    if (!owned(region, token) || index < 0 || index >= arrays[token].size) return 0;
    *out = arrays[token].at[index]; return 1;
}
void oreslang_int_array_drop(int64_t region, int64_t token) {
    if (!owned(region, token)) abort();
    arrays[token].live = 0; arrays[token].size = 0;
}
int64_t ores_record_region_begin(void) { return 0; }
int64_t ores_record_region_end(void) { return 0; }
int64_t atto_native_stack_limit_v1(void) { return 0; }
int64_t ores_record_region_mark(void) { return record_count; }
int32_t ores_record_region_release(int64_t mark) {
    /* A released handle stays refused. */
    for (int64_t i = mark + 1; i <= record_count; ++i) records[i][7] = INT64_MIN;
    return 1;
}
int64_t ores_record_new(int64_t schema, int64_t fields, const int64_t* values) {
    if (record_count == 65535 || fields > 7) return 0;
    ++record_count; records[record_count][7] = schema;
    for (int64_t i = 0; i < fields; ++i) records[record_count][i] = values[i];
    return record_count;
}
int64_t ores_record_new_mutable(int64_t schema, int64_t fields, const int64_t* values, uint64_t mask) {
    (void)mask; return ores_record_new(schema, fields, values);
}
int64_t ores_record_check(int64_t handle, int64_t schema) {
    return handle > 0 && handle <= record_count && records[handle][7] == schema ? 0 : 1;
}
int64_t ores_record_check_shape(int64_t handle, int64_t schema, int64_t fields) {
    (void)fields; return ores_record_check(handle, schema);
}
int64_t ores_record_get(int64_t handle, int64_t schema, int64_t field) {
    if (ores_record_check(handle, schema)) abort();
    return records[handle][field];
}
typedef struct { int64_t value; int64_t status; } OresRecordField;
OresRecordField ores_record_read(int64_t handle, int64_t schema, int64_t fields, int64_t field) {
    OresRecordField read = {0, 0};
    read.status = fields < 0 ? ores_record_check(handle, schema) : ores_record_check_shape(handle, schema, fields);
    if (!read.status) read.value = ores_record_get(handle, schema, field);
    return read;
}
int64_t ores_record_set(int64_t handle, int64_t schema, int64_t field, int64_t value) {
    if (ores_record_check(handle, schema)) abort();
    records[handle][field] = value; return 0;
}
/* The text of an error is never read here. */
int64_t ores_string_region_begin(int64_t bytes) { (void)bytes; return 0; }
int64_t ores_string_region_end(void) { return 0; }
int64_t ores_string_region_mark(void) { return 0; }
int32_t ores_string_region_release(int64_t mark, int64_t* kept, int64_t count) {
    (void)mark; (void)kept; (void)count; return 0;
}
int32_t ores_string_region_is_healthy(void) { return 1; }
int64_t ores_string_literal(const char* at, int64_t size) { (void)at; (void)size; return 1; }
#define UNUSED(name) int64_t name(void) { abort(); }
UNUSED(ores_string_concat) UNUSED(ores_string_contains_literal) UNUSED(ores_string_equal)
UNUSED(ores_string_from_bool) UNUSED(ores_string_from_i64) UNUSED(ores_string_replace_literal)
UNUSED(ores_string_scalar_length) UNUSED(ores_string_starts_with) UNUSED(ores_string_region_view)
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t value = -1;
    int32_t status = oreslang_nominal_entry_v1(&value);
    return status || open_regions ? 99 : (int)value;
}
";

const SCRATCH_HOST: &str = "#include <stdint.h>
#include <string.h>
extern int32_t begin_probe(int64_t*);
static int admitted(int64_t generation) {
    int64_t context[8192];
    memset(context, 0, sizeof context);
    context[GENERATION] = generation;
    int32_t opened = begin_probe(context);
    return opened && context[GENERATION] == generation + 1 && context[ACTIVE] == 1;
}
int main(void) {
    const int64_t limit = (INT64_C(1) << 46) - 1;
    if (!admitted(1)) return 1;
    if (!admitted(INT32_MAX - INT64_C(1)) || !admitted(INT32_MAX)) return 2;
    if (!admitted(UINT32_MAX) || !admitted(INT64_C(1) << 32)) return 3;
    if (!admitted(limit - 1)) return 4;
    if (admitted(limit) || admitted(INT64_MAX) || admitted(-1)) return 5;
    return 42;
}
";

/// Builds arrays, replaces an array field, and reads through every handle.
/// The replaced array's slot is cleared, so its token must not be dropped twice.
const GUEST: &str = "define class Pair as
  pub let Array<int> left;
  pub val mut Array<int> right;
end
pub fnc main(): int {
  val pair = new Pair(new Array<int>(), new Array<int>());
  val next = new Array<int>();
  next.add(40);
  next.add(2);
  set pair.left <- take! next;
  pair.right.add(5);
  return pair.left[0] + pair.left[1] + pair.right.size - 1;
}";

fn run(name: &str, object: &[u8], host: &str, defines: &[String]) -> i32 {
    let directory = std::env::temp_dir().join(format!(
        "atto-array-generation-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let guest = directory.join("guest.o");
    let source = directory.join("host.c");
    let binary = directory.join("guest");
    std::fs::write(&guest, object).unwrap();
    std::fs::write(&source, host).unwrap();
    let built = Command::new("cc")
        .args(defines)
        .args([&source, &guest])
        .arg("-o")
        .arg(&binary)
        .status()
        .unwrap();
    assert!(built.success(), "{name}: link failed");
    let status = Command::new(&binary).status().unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    status.code().unwrap_or(-1)
}

#[test]
fn array_handles_work_past_the_32_bit_generation_range() {
    let program = crate::nominal_frontend::parse(GUEST, &[]).expect("checked array guest");
    for (name, generation) in [
        ("first", 1),
        ("i31", 1 << 31),
        ("u32", i64::from(u32::MAX)),
        ("past-u32", (1 << 32) + 1),
        ("last", ARRAY_GENERATION_LIMIT),
    ] {
        FIRST_ARRAY_GENERATION.set(generation);
        let object = emit(&program).expect("array guest object");
        FIRST_ARRAY_GENERATION.set(1);
        assert_eq!(
            run(name, &object, REGIONS, &[]),
            42,
            "generation {generation}"
        );
    }
}

#[test]
fn request_scratch_opens_past_the_32_bit_generation_range() {
    let mut module = object_module().unwrap();
    let probe = declare(&mut module, "begin_probe", Linkage::Export, 1, &[I32]).unwrap();
    let mut context = module.make_context();
    context.func.signature = module.make_signature();
    context.func.signature.params.push(AbiParam::new(I64));
    context.func.signature.returns.push(AbiParam::new(I32));
    let mut builder_context = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
    let entry = builder.create_block();
    let fail = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let arrays = builder.block_params(entry)[0];
    http_program::begin_array_scratch(&mut builder, arrays, fail);
    let opened = builder.ins().iconst(I32, 1);
    builder.ins().return_(&[opened]);
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let refused = builder.ins().iconst(I32, 0);
    builder.ins().return_(&[refused]);
    builder.finalize(module.target_config());
    module.define_function(probe, &mut context).unwrap();
    let object = module.finish().unwrap().emit().unwrap();
    let defines = [
        format!("-DGENERATION={}", ARRAY_GENERATION / 8),
        format!("-DACTIVE={}", ARRAY_SCRATCH_ACTIVE / 8),
    ];
    assert_eq!(run("begin", &object, SCRATCH_HOST, &defines), 42);
}

#[test]
fn dropped_arrays_give_their_slots_back() {
    let mut wrong = Vec::new();
    for (index, (what, source)) in programs().enumerate() {
        let program = crate::nominal_frontend::parse(source, &[])
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        let object = emit(&program).unwrap_or_else(|error| panic!("{what}: {error}"));
        let code = run(&format!("reuse-{index}"), &object, REGIONS, &[]);
        if code != 42 {
            wrong.push(format!("{what}: {code}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn functions_that_drop_their_arrays_free_them() {
    for (what, source) in programs() {
        let program = crate::nominal_frontend::parse(source, &[]).unwrap();
        let lifetimes = array_lifetime::ArrayLifetimes::new(&program, array_lifetime::Kind::Arrays);
        assert!(
            (0..program.functions.len()).any(|index| lifetimes.call_frees(&program, index)),
            "{what}: nothing is freed"
        );
    }
}
