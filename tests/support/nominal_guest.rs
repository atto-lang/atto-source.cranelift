//! Compiles a nominal program to a native object, links it with a small C host
//! and runs it.
#![allow(dead_code)] // each test file uses its own part of this module
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// A record store that aborts on a wrong handle, type, shape or field, a small
/// array store, and the text calls that a program without text still opens and
/// closes.
const HOST: &str = r#"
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
int64_t ores_string_literal(const char *data, int64_t size) {
    static int64_t used;
    if (used == 256) abort();
    texts[used].data = data; texts[used].size = size; return ++used;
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
int64_t ores_string_concat(void) { abort(); }
int64_t ores_string_equal(int64_t left, int64_t right) {
    return texts[left - 1].size == texts[right - 1].size && find_text(left, right, 0) == 0;
}
int64_t ores_string_starts_with(void) { abort(); }
int64_t ores_string_replace_literal(void) { abort(); }
static int64_t arrays[64][64], sizes[64], dropped[64], arrays_used;
static int64_t array(int64_t handle) {
    if (handle < 1 || handle > arrays_used || dropped[handle - 1]) abort();
    return handle - 1;
}
int32_t oreslang_int_array_try_region_open(void **region) { static int one; *region = &one; return 0; }
void oreslang_int_array_region_close(void *region) { (void)region; }
int32_t oreslang_int_array_try_new(void *region, int64_t *out) {
    (void)region;
    if (arrays_used == 64) abort();
    *out = ++arrays_used; return 0;
}
int32_t oreslang_int_array_try_add(void *region, int64_t handle, int64_t value) {
    int64_t at = array(handle); (void)region;
    if (sizes[at] == 64) abort();
    arrays[at][sizes[at]++] = value; return 0;
}
int64_t oreslang_int_array_length(void *region, int64_t handle) { (void)region; return sizes[array(handle)]; }
int32_t oreslang_int_array_try_get_copy(void *region, int64_t handle, int64_t index, int64_t *out) {
    int64_t at = array(handle); (void)region;
    if (index < 0 || index >= sizes[at]) return 0;
    *out = arrays[at][index]; return 1;
}
void oreslang_int_array_set(void *region, int64_t handle, int64_t index, int64_t value) {
    int64_t at = array(handle); (void)region;
    if (index < 0 || index >= sizes[at]) abort();
    arrays[at][index] = value;
}
void oreslang_int_array_drop(void *region, int64_t handle) { (void)region; dropped[array(handle)] = 1; }
int32_t ores_string_split_literal(void *region, int64_t handle, int64_t text, int64_t separator) {
    int64_t from = 0, at, size = texts[separator - 1].size;
    if (size == 0 || sizes[array(handle)] != 0) abort();
    while ((at = find_text(text, separator, from)) >= 0) {
        oreslang_int_array_try_add(region, handle, ores_string_literal(texts[text - 1].data + from, at - from));
        from = at + size;
    }
    return oreslang_int_array_try_add(region, handle,
        ores_string_literal(texts[text - 1].data + from, texts[text - 1].size - from));
}
int32_t oreslang_nominal_entry_v1(int64_t *);
int main(void) {
    int64_t value = -77;
    if (oreslang_nominal_entry_v1(&value) != 0) return 9;
    printf("%lld\n", (long long)value);
    return 0;
}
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
    let out = Command::new(file("guest")).output().unwrap();
    fs::remove_dir_all(&directory).unwrap();
    if out.status.code() == Some(9) {
        return None;
    }
    assert!(out.status.success(), "{source}\n{out:?}");
    Some(String::from_utf8(out.stdout).unwrap())
}
