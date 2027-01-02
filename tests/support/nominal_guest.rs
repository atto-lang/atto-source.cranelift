//! Compiles a nominal program to a native object, links it with a small C host
//! and runs it.
#![allow(dead_code)] // each test file uses its own part of this module
use std::{
    fs,
    os::{fd::OwnedFd, unix::net::UnixDatagram},
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// A record store that aborts on a wrong handle, type, shape or field, a small
/// array store, and the text calls that a program without text still opens and
/// closes.
pub const HOST: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef struct { int64_t schema, fields, values[32]; uint64_t writable; } Record;
static Record records[4096];
static int64_t count;
static Record *find(int64_t handle, int64_t schema) {
    if (handle < 1 || handle > count || records[handle - 1].schema != schema) abort();
    return &records[handle - 1];
}
int64_t ores_record_region_begin(void) { return 0; }
int64_t ores_record_region_end(void) { return 0; }
int64_t atto_native_stack_limit_v1(void) { return 0; }
/* Handles are never used again, so a released one stays refused. */
int64_t ores_record_region_mark(void) { return count; }
int32_t ores_record_region_release(int64_t mark) {
    if (mark < 0 || mark > count) abort();
    for (int64_t i = mark; i < count; ++i) records[i].schema = INT64_MIN;
    return 1;
}
int64_t ores_record_new_mutable(int64_t schema, int64_t fields, const int64_t *values, uint64_t writable) {
    if (count == 4096 || fields < 0 || fields > 32) abort();
    Record *record = &records[count++];
    record->schema = schema; record->fields = fields; record->writable = writable;
    for (int64_t i = 0; i < fields; ++i) record->values[i] = values[i];
    return count;
}
int64_t ores_record_new(int64_t schema, int64_t fields, const int64_t *values) {
    return ores_record_new_mutable(schema, fields, values, 0);
}
int64_t ores_record_schema(int64_t handle) {
    if (handle < 1 || handle > count) abort();
    return records[handle - 1].schema;
}
int64_t ores_record_check(int64_t handle, int64_t schema) { find(handle, schema); return 0; }
int64_t ores_record_check_shape(int64_t handle, int64_t schema, int64_t fields) {
    if (find(handle, schema)->fields != fields) abort();
    return 0;
}
int64_t ores_record_get(int64_t handle, int64_t schema, int64_t field) {
    Record *record = find(handle, schema);
    if (field < 0 || field >= record->fields) abort();
    return record->values[field];
}
typedef struct { int64_t value; int64_t status; } OresRecordField;
OresRecordField ores_record_read(int64_t handle, int64_t schema, int64_t fields, int64_t field) {
    OresRecordField read = {0, 0};
    read.status = fields < 0 ? ores_record_check(handle, schema) : ores_record_check_shape(handle, schema, fields);
    if (!read.status) read.value = ores_record_get(handle, schema, field);
    return read;
}
int64_t ores_record_set(int64_t handle, int64_t schema, int64_t field, int64_t value) {
    Record *record = find(handle, schema);
    if (!(record->writable >> field & 1)) abort();
    record->values[field] = value;
    return 0;
}
int64_t ores_string_region_begin(int64_t console) { (void)console; return 0; }
int64_t ores_string_region_end(void) { return 0; }
int32_t ores_string_region_is_healthy(void) { return 1; }
static struct { const char *data; int64_t size; } texts[256];
static int64_t texts_used;
int64_t ores_string_literal(const char *data, int64_t size) {
    if (texts_used == 256) abort();
    texts[texts_used].data = data; texts[texts_used].size = size; return ++texts_used;
}
int64_t ores_string_region_mark(void) { return texts_used; }
/* Kept text gets a new handle. Reading a released one stops the program. */
int32_t ores_string_region_release(int64_t mark, int64_t *kept, int64_t kept_count) {
    int64_t end = texts_used;
    if (mark < 0 || mark > end) abort();
    for (int64_t i = 0; i < kept_count; ++i) {
        int64_t old = kept[i];
        if (old <= mark || old > end) continue;
        int64_t moved = ores_string_literal(texts[old - 1].data, texts[old - 1].size);
        for (int64_t j = i; j < kept_count; ++j) if (kept[j] == old) kept[j] = moved;
    }
    for (int64_t i = mark; i < end; ++i) { texts[i].data = NULL; texts[i].size = INT32_MAX; }
    return 1;
}
/* ASCII only, so bytes and scalars agree. */
int64_t ores_string_scalar_length(int64_t text) { return texts[text - 1].size; }
static int64_t find_text(int64_t text, int64_t part, int64_t from) {
    int64_t size = texts[part - 1].size;
    for (int64_t at = from; at + size <= texts[text - 1].size; ++at)
        if (!memcmp(texts[text - 1].data + at, texts[part - 1].data, (size_t)size)) return at;
    return -1;
}
int32_t ores_string_region_view(int64_t text, const char **data, int64_t *size) {
    *data = texts[text - 1].data; *size = texts[text - 1].size; return 1;
}
int64_t ores_string_contains_literal(int64_t text, int64_t part) { return find_text(text, part, 0) >= 0; }
int64_t ores_string_from_i64(void) { abort(); }
int64_t ores_string_from_bool(void) { abort(); }
int64_t atto_string_from_double(void) { abort(); }
int64_t ores_string_concat(void) { abort(); }
int64_t ores_string_equal(int64_t left, int64_t right) {
    return texts[left - 1].size == texts[right - 1].size && find_text(left, right, 0) == 0;
}
int64_t ores_string_starts_with(void) { abort(); }
int64_t ores_string_replace_literal(void) { abort(); }
/* Starts with what compiled code reads: the elements, the capacity, the length.
 * A handle is never used again, so one that was dropped stays refused. */
static struct { int64_t *values; uint64_t capacity; int64_t length; } arrays[16384];
static int64_t dropped[16384], arrays_used, arrays_live;
static int64_t array(int64_t handle) {
    if (handle < 1 || handle > arrays_used || dropped[handle - 1]) abort();
    return handle - 1;
}
int32_t oreslang_int_array_try_region_open(void **region) { static int one; *region = &one; return 0; }
void oreslang_int_array_region_close(void *region) { (void)region; }
int32_t oreslang_int_array_try_new(void *region, int64_t *out) {
    (void)region;
    if (arrays_live == 64 || arrays_used == 16384) abort();
    if (!(arrays[arrays_used].values = malloc(64 * sizeof(int64_t)))) abort();
    arrays_live++; *out = ++arrays_used; return 0;
}
int32_t oreslang_int_array_try_add(void *region, int64_t handle, int64_t value) {
    int64_t at = array(handle); (void)region;
    if (arrays[at].length == 64) abort();
    /* Every push moves the elements, so an address kept across one is wrong. */
    int64_t *old = arrays[at].values, *moved = malloc(64 * sizeof(int64_t));
    if (!moved) abort();
    for (int64_t i = 0; i < arrays[at].length; i++) { moved[i] = old[i]; old[i] = -7777; }
    free(old); arrays[at].values = moved;
    moved[arrays[at].length++] = value; return 0;
}
int64_t oreslang_int_array_length(void *region, int64_t handle) { (void)region; return arrays[array(handle)].length; }
const void *atto_int_array_view(void *region, int64_t handle) { (void)region; return &arrays[array(handle)]; }
int32_t oreslang_int_array_try_get_copy(void *region, int64_t handle, int64_t index, int64_t *out) {
    int64_t at = array(handle); (void)region;
    if (index < 0 || index >= arrays[at].length) return 0;
    *out = arrays[at].values[index]; return 1;
}
void oreslang_int_array_set(void *region, int64_t handle, int64_t index, int64_t value) {
    int64_t at = array(handle); (void)region;
    if (index < 0 || index >= arrays[at].length) abort();
    arrays[at].values[index] = value;
}
int32_t oreslang_int_array_try_pop_owned(void *region, int64_t handle, int64_t owned, int64_t *out, int64_t size) {
    int64_t at = array(handle); (void)region; (void)owned; (void)size;
    if (arrays[at].length == 0) return 0;
    *out = arrays[at].values[--arrays[at].length]; return 1;
}
void oreslang_int_array_drop(void *region, int64_t handle) {
    int64_t at = array(handle); (void)region;
    dropped[at] = 1; arrays_live--; free(arrays[at].values);
    arrays[at].values = NULL; arrays[at].length = 0;
}
int32_t ores_string_split_literal(void *region, int64_t handle, int64_t text, int64_t separator) {
    int64_t from = 0, at, size = texts[separator - 1].size;
    if (size == 0 || arrays[array(handle)].length != 0) abort();
    while ((at = find_text(text, separator, from)) >= 0) {
        oreslang_int_array_try_add(region, handle, ores_string_literal(texts[text - 1].data + from, at - from));
        from = at + size;
    }
    return oreslang_int_array_try_add(region, handle,
        ores_string_literal(texts[text - 1].data + from, texts[text - 1].size - from));
}
int32_t ores_string_region_decode_codepoints(int64_t text, void *region, int64_t handle) {
    const unsigned char *at = (const unsigned char *)texts[text - 1].data, *end = at + texts[text - 1].size;
    while (at < end) {
        int more = *at < 0x80 ? 0 : *at < 0xe0 ? 1 : *at < 0xf0 ? 2 : 3;
        int64_t point = more ? *at & (0x3f >> more) : *at;
        for (++at; more-- > 0; ++at) point = point << 6 | (*at & 0x3f);
        oreslang_int_array_try_add(region, handle, point);
    }
    return 1;
}
int32_t oreslang_nominal_entry_v1(int64_t *);
#ifdef COVERAGE_SITES
/* Exits normally after a checked failure, to show the counts before it. */
extern int64_t atto_cov_counters_v1[COVERAGE_SITES];
int main(void) {
    int64_t value = -77;
    if (oreslang_nominal_entry_v1(&value) != 0) puts("checked failure");
    else printf("%lld\n", (long long)value);
    for (int i = 0; i < COVERAGE_SITES; ++i) printf("%lld\n", (long long)atto_cov_counters_v1[i]);
    return 0;
}
#else
int main(void) {
    int64_t value = -77;
    if (oreslang_nominal_entry_v1(&value) != 0) return 9;
    printf("%lld\n", (long long)value);
    return 0;
}
#endif
"#;

fn scratch() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "atto-nominal-guest-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).unwrap();
    directory
}

pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    compile_package(source, &[])
}

/// Compiles `source` as `guest.atto` in a package with these other files.
pub fn compile_package(source: &str, others: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let directory = scratch();
    let path = directory.join("guest.atto");
    fs::write(&path, source).unwrap();
    if !others.is_empty() {
        let manifest = "[package]\nname = \"guest\"\nversion = \"0.0.0\"\n";
        fs::write(directory.join(".atto.pkg.toml"), manifest).unwrap();
    }
    for (name, text) in others {
        let file = directory.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_dir_all(&directory).unwrap();
    if out.status.success() {
        return Ok(out.stdout);
    }
    assert!(out.stdout.is_empty(), "rejected source wrote an object");
    Err(String::from_utf8_lossy(&out.stderr).into_owned())
}

/// `None` is a checked guest failure.
pub fn run(source: &str) -> Option<i64> {
    run_package(source, &[])
}

/// `None` is a checked guest failure.
pub fn run_package(source: &str, others: &[(&str, &str)]) -> Option<i64> {
    let printed = print(source, others)?;
    Some(printed.trim().parse().unwrap())
}

/// Everything the program prints, ending with the value of `main`.
pub fn output(source: &str) -> String {
    print(source, &[]).expect("checked guest failure")
}

fn print(source: &str, others: &[(&str, &str)]) -> Option<String> {
    let object =
        compile_package(source, others).unwrap_or_else(|error| panic!("{source}\n{error}"));
    print_object(object)
}

/// `None` is a checked guest failure.
pub fn run_object(object: Vec<u8>) -> Option<i64> {
    Some(print_object(object)?.trim().parse().unwrap())
}

/// What each single write of the program holds. Every write to a datagram socket arrives alone.
pub fn writes(source: &str) -> Vec<String> {
    let object = compile(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
    let directory = link(object);
    let (here, there) = UnixDatagram::pair().unwrap();
    let status = Command::new(directory.join("guest"))
        .stdout(OwnedFd::from(there))
        .status()
        .unwrap();
    fs::remove_dir_all(&directory).unwrap();
    assert!(status.success(), "{status:?}");
    here.set_nonblocking(true).unwrap();
    let mut bytes = [0; 4096];
    let mut found = Vec::new();
    while let Ok(size) = here.recv(&mut bytes) {
        if size == 0 {
            break; // macOS: the other end is closed
        }
        found.push(String::from_utf8(bytes[..size].to_vec()).unwrap());
    }
    found
}

fn print_object(object: Vec<u8>) -> Option<String> {
    let directory = link(object);
    let out = Command::new(directory.join("guest")).output().unwrap();
    fs::remove_dir_all(&directory).unwrap();
    if out.status.code() == Some(9) {
        return None;
    }
    assert!(out.status.success(), "{out:?}");
    Some(String::from_utf8(out.stdout).unwrap())
}

/// A new folder that holds the program `guest`.
fn link(object: Vec<u8>) -> PathBuf {
    let directory = scratch();
    let file = |name: &str| directory.join(name);
    fs::write(file("host.c"), HOST).unwrap();
    fs::write(file("guest.o"), object).unwrap();
    let link = Command::new("cc")
        .args([file("host.c"), file("guest.o")])
        .arg("-o")
        .arg(file("guest"))
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    directory
}
