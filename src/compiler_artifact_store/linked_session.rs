//! Trusted-host linked scalar native object generation. Uses the existing
//! descriptor-relative authenticated store and independently pinned authority.
//! Full current source validation precedes every lookup. Only compiler-emitted
//! objects under a trusted signer are admitted; no guest cache authority.
use super::{ArtifactStore, authority::Authority, receipt};
use crate::{
    compiler_cache_key as key,
    functional_pipelines::{Fn as ScalarFn, Raw, ScalarType, ShiftOp},
    linked_native::aot_objects::{self, Abi, ObjectBuild},
    sha256::hex_digest,
};
use std::{collections::BTreeMap, path::Path};

const LIMIT: usize = 4 * 1024 * 1024;
const KEY_LIMIT: usize = 256 * 1024;
const OBJECT_LIMIT: usize = 1024 * 1024;
const MAGIC: &[u8] = b"atto.linked.aot.generation.v1\0";
type Entries = BTreeMap<Vec<u8>, Vec<u8>>;
fn error(s: &str) -> String {
    format!("E_LINK_CACHE: {s}")
}
fn count(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u32).to_be_bytes());
}
fn field(out: &mut Vec<u8>, s: &[u8]) {
    count(out, s.len());
    out.extend_from_slice(s);
}
fn text(out: &mut Vec<u8>, s: &str) {
    field(out, s.as_bytes());
}
fn ty(out: &mut Vec<u8>, t: ScalarType) {
    out.push(match t {
        ScalarType::Int => 0,
        ScalarType::Bool => 1,
        ScalarType::Text => 2,
    });
}
fn strings(out: &mut Vec<u8>, items: &[String]) {
    count(out, items.len());
    for s in items {
        text(out, s);
    }
}
fn types(out: &mut Vec<u8>, items: &[ScalarType]) {
    count(out, items.len());
    for &t in items {
        ty(out, t);
    }
}
fn raws(out: &mut Vec<u8>, items: &[Raw]) {
    count(out, items.len());
    for e in items {
        raw(out, e);
    }
}
fn raw(out: &mut Vec<u8>, e: &Raw) {
    // Exhaustive explicit tags; adding a variant requires updating this
    // match and bumping the format if its meaning changes.
    match e {
        Raw::Literal(v) => {
            out.push(0);
            out.extend_from_slice(&v.to_be_bytes());
        }
        Raw::Bool(v) => {
            out.push(1);
            out.push(u8::from(*v));
        }
        Raw::Text(value) => {
            out.push(26);
            text(out, value);
        }
        Raw::Typed(t, value) => {
            out.push(27);
            ty(out, *t);
            raw(out, value);
        }
        Raw::ReplaceLiteral(value, needle, replacement) => {
            out.push(28);
            raw(out, value);
            raw(out, needle);
            raw(out, replacement);
        }
        Raw::Not(v) => {
            out.push(2);
            raw(out, v);
        }
        Raw::Cover(site, v) => {
            out.push(29);
            out.extend_from_slice(&site.to_be_bytes());
            raw(out, v);
        }
        Raw::Eq(a, b) => binary(out, 3, a, b),
        Raw::Ne(a, b) => binary(out, 4, a, b),
        Raw::BitAnd(a, b) => binary(out, 5, a, b),
        Raw::Lt(a, b) => binary(out, 6, a, b),
        Raw::Le(a, b) => binary(out, 7, a, b),
        Raw::Gt(a, b) => binary(out, 8, a, b),
        Raw::Ge(a, b) => binary(out, 9, a, b),
        Raw::And(a, b) => binary(out, 10, a, b),
        Raw::Or(a, b) => binary(out, 11, a, b),
        Raw::Xor(a, b) => binary(out, 12, a, b),
        Raw::If(c, a, b) => {
            out.push(13);
            raw(out, c);
            raw(out, a);
            raw(out, b);
        }
        Raw::Name(n) => {
            out.push(14);
            text(out, n);
        }
        Raw::Add(a, b) => binary(out, 15, a, b),
        Raw::Sub(a, b) => binary(out, 16, a, b),
        Raw::Mul(a, b) => binary(out, 17, a, b),
        Raw::Div(a, b) => binary(out, 22, a, b),
        // Append distinct tags; preserve all existing partition encodings.
        Raw::Shift(op, a, b) => binary(
            out,
            match op {
                ShiftOp::Left => 23,
                ShiftOp::LogicalRight => 24,
                ShiftOp::ArithmeticRight => 25,
            },
            a,
            b,
        ),
        Raw::Call(n, a) => {
            out.push(18);
            text(out, n);
            raws(out, a);
        }
        Raw::NamedActual(n, a) => {
            out.push(19);
            text(out, n);
            raw(out, a);
        }
        Raw::Tuple(a) => {
            out.push(20);
            raws(out, a);
        }
        Raw::TuplePattern(a, n, b) => {
            out.push(21);
            raws(out, a);
            count(out, n.len());
            for label in n {
                match label {
                    None => out.push(0),
                    Some(label) => {
                        out.push(1);
                        text(out, label);
                    }
                }
            }
            raw(out, b);
        }
    }
}
fn binary(out: &mut Vec<u8>, tag: u8, a: &Raw, b: &Raw) {
    out.push(tag);
    raw(out, a);
    raw(out, b);
}
fn partition(f: &ScalarFn, abi: &[Abi]) -> Result<Vec<u8>, String> {
    // Called only after the bounded whole-program validator. No user-supplied
    // serialized AST or debug representation becomes a cache key.
    let mut out = b"atto.linked.partition.v1\0".to_vec();
    out.push(u8::from(f.public));
    text(&mut out, &f.name);
    strings(&mut out, &f.params);
    types(&mut out, &f.param_types);
    ty(&mut out, f.return_type);
    count(&mut out, f.locals.len());
    for (n, e) in &f.locals {
        text(&mut out, n);
        raw(&mut out, e);
    }
    raw(&mut out, &f.result);
    count(&mut out, abi.len());
    for (n, p, t, r) in abi {
        text(&mut out, n);
        strings(&mut out, p);
        types(&mut out, t);
        ty(&mut out, *r);
    }
    if out.len() > KEY_LIMIT {
        return Err(error("partition key budget"));
    }
    Ok(out)
}
fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if n > data.len() {
        return Err(error("truncated generation"));
    }
    let (a, b) = data.split_at(n);
    *data = b;
    Ok(a)
}
fn read_count(data: &mut &[u8]) -> Result<usize, String> {
    Ok(u32::from_be_bytes(take(data, 4)?.try_into().unwrap()) as usize)
}
fn read_field<'a>(data: &mut &'a [u8], limit: usize) -> Result<&'a [u8], String> {
    let n = read_count(data)?;
    if n == 0 || n > limit {
        return Err(error("field budget"));
    }
    take(data, n)
}
fn decode(mut data: &[u8]) -> Result<Entries, String> {
    if data.len() > LIMIT || take(&mut data, MAGIC.len())? != MAGIC {
        return Err(error("generation format"));
    }
    let n = read_count(&mut data)?;
    if n > 16 {
        return Err(error("entry budget"));
    }
    let mut entries = BTreeMap::new();
    for _ in 0..n {
        let k = read_field(&mut data, KEY_LIMIT)?.to_vec();
        let v = read_field(&mut data, OBJECT_LIMIT)?.to_vec();
        if entries
            .last_key_value()
            .is_some_and(|(prior, _)| prior >= &k)
        {
            return Err(error("noncanonical or duplicate key"));
        }
        entries.insert(k, v);
    }
    if !data.is_empty() {
        return Err(error("trailing generation bytes"));
    }
    Ok(entries)
}
fn encode(entries: &Entries) -> Option<Vec<u8>> {
    if entries.len() > 16 {
        return None;
    }
    let mut out = MAGIC.to_vec();
    count(&mut out, entries.len());
    for (k, v) in entries {
        if k.is_empty()
            || k.len() > KEY_LIMIT
            || v.is_empty()
            || v.len() > OBJECT_LIMIT
            || out
                .len()
                .saturating_add(8)
                .saturating_add(k.len())
                .saturating_add(v.len())
                > LIMIT
        {
            return None;
        }
        field(&mut out, k);
        field(&mut out, v);
    }
    Some(out)
}

pub struct PersistentLinkedSession {
    store: ArtifactStore,
    authority: Authority,
    scope: String,
    cache_key: [u8; 32],
    linked_key: [u8; 32],
}
impl PersistentLinkedSession {
    /// The host independently attests the immutable compiler installation
    /// and full toolchain/host ISA closure. The unit is a caller-approved
    /// standalone source unit, not a general package resolver identity.
    pub fn open(
        cache: &Path,
        authority: &Path,
        scope: &str,
        unit: &str,
        compiler: &str,
        toolchain: &str,
    ) -> Result<Self, String> {
        let store = ArtifactStore::open(cache).map_err(|e| e.to_string())?;
        let authority = Authority::open(authority).map_err(|e| e.to_string())?;
        authority.distinct_from(&store).map_err(|e| e.to_string())?;
        let make_key = |stage: &str| -> Result<[u8; 32], String> {
            let encoded = key::encode(&key::Input {
                stage,
                owner: scope,
                unit_kind: "source-unit",
                unit,
                compiler,
                toolchain,
                target: &hex_digest(b"linux-x86_64"),
                configuration: &hex_digest(b"closed-linked-scalar-pic-v1"),
                sources: &hex_digest(b"generation-by-exact-partition-v1"),
                bindings: &hex_digest(b"checked-direct-local-abi"),
                generated: None,
                dependencies: &[],
            })
            .map_err(str::to_owned)?;
            let mut cache_key = [0; 32];
            for (i, b) in cache_key.iter_mut().enumerate() {
                *b = u8::from_str_radix(&encoded[2 * i..2 * i + 2], 16)
                    .map_err(|e| e.to_string())?;
            }
            Ok(cache_key)
        };
        let cache_key = make_key("linked-native-object-generation-v1")?;
        let linked_key = make_key("linked-native-link-qualified-generation-v1")?;
        Ok(Self {
            store,
            authority,
            scope: scope.into(),
            cache_key,
            linked_key,
        })
    }
    pub fn build(
        &self,
        source: &str,
        current_pin: &[u8; 32],
        master: [u8; 32],
        cold: bool,
    ) -> Result<ObjectBuild, String> {
        self.build_inner(source, current_pin, master, cold, &self.cache_key, |_| {
            Ok(())
        })
        .map(|(generation, ())| generation)
    }
    /// The trusted host linker must consume the whole current object set
    /// and return the bounded bytes of an actually linked executable, or
    /// return an error. Caller attests the full immutable installation.
    /// No executable is persisted; separate cache stage from object-only.
    pub fn build_executable(
        &self,
        source: &str,
        current_pin: &[u8; 32],
        master: [u8; 32],
        cold: bool,
        link: impl FnOnce(&[Vec<u8>]) -> Result<Vec<u8>, String>,
    ) -> Result<(ObjectBuild, Vec<u8>), String> {
        self.build_inner(
            source,
            current_pin,
            master,
            cold,
            &self.linked_key,
            |objects| {
                let executable = link(objects)?;
                if executable.is_empty() || executable.len() > 16 * 1024 * 1024 {
                    return Err(error("executable budget"));
                }
                Ok(executable)
            },
        )
    }
    fn build_inner<T>(
        &self,
        source: &str,
        current_pin: &[u8; 32],
        master: [u8; 32],
        cold: bool,
        cache_key: &[u8; 32],
        finish: impl FnOnce(&[Vec<u8>]) -> Result<T, String>,
    ) -> Result<(ObjectBuild, T), String> {
        let (program, bindings) = aot_objects::plan(source)?;
        let lease = self
            .authority
            .lease(&self.scope, current_pin, master)
            .map_err(|e| e.to_string())?;
        let secret = lease.secret();
        let old = if cold {
            None
        } else {
            self.store
                .load(cache_key, &secret)
                .map_err(|e| e.to_string())?
        };
        let prior = match &old {
            Some(bytes) => decode(bytes)?,
            None => BTreeMap::new(),
        };
        let mut next = Entries::new();
        let mut objects = Vec::new();
        let (mut compiled, mut reused) = (0, 0);
        for (f, abi) in program.iter().zip(&bindings) {
            let k = partition(f, abi)?;
            let bytes = if let Some(bytes) = prior.get(&k) {
                reused += 1;
                bytes.clone()
            } else {
                compiled += 1;
                aot_objects::emit(&program, f, abi)?
            };
            if next.insert(k, bytes.clone()).is_some() {
                return Err(error("duplicate current partition"));
            }
            objects.push(bytes);
        }
        // In the link-qualified stage, execute the trusted linker before
        // publication, including on cache hits. Authority lease stays live.
        // Stale concurrent source writers can still cause safe cache misses;
        // no monotonic revision or crash-consistency claim.
        let artifact = finish(&objects)?;
        let retained = if let Some(bytes) = encode(&next) {
            if old.as_deref() != Some(bytes.as_slice()) {
                let envelope = receipt::seal(cache_key, &bytes, &secret).map_err(str::to_owned)?;
                self.store
                    .publish(cache_key, &envelope, &secret)
                    .map_err(|e| e.to_string())?;
            }
            true
        } else {
            false
        };
        Ok((
            ObjectBuild {
                objects,
                compiled,
                reused,
                retained,
            },
            artifact,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compiler_cache_ledger, sha256::sha256};
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt},
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[test]
    fn text_ast_partition_tags_are_distinct_and_ordered() {
        let encode_raw = |value: Raw| {
            let mut bytes = Vec::new();
            raw(&mut bytes, &value);
            bytes
        };
        let t = |value: &str| Raw::Text(value.to_owned());
        let replace = |needle: &str, replacement: &str| {
            Raw::ReplaceLiteral(
                Box::new(t("ab")),
                Box::new(t(needle)),
                Box::new(t(replacement)),
            )
        };
        let cases = [
            t("ab"),
            t("a"),
            Raw::Name("ab".into()),
            Raw::Typed(ScalarType::Text, Box::new(t("ab"))),
            Raw::Typed(ScalarType::Int, Box::new(t("ab"))),
            replace("a", "b"),
            replace("b", "a"),
            Raw::Cover(0, Box::new(t("ab"))),
            Raw::Cover(1, Box::new(t("ab"))),
        ];
        let encoded: std::collections::BTreeSet<_> = cases.into_iter().map(encode_raw).collect();
        assert_eq!(encoded.len(), 9);
    }
    const SCOPE: &str = "workspace:linked";
    const MASTER: [u8; 32] = [7; 32];
    const A: &str = "fnc f(int x): int {return x+39;} fnc g():int{return f(1)+1;} pub fnc main():int{return g()+1;}";
    const REVERSED: &str = "pub fnc main():int{return g()+1;} fnc g():int{return f(1)+1;} fnc f(int x): int {return x+39;}";
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp() -> Temp {
        let p = std::env::temp_dir().join(format!(
            "atto-clif-persist-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap();
        Temp(p)
    }
    fn pin() -> [u8; 32] {
        sha256(&compiler_cache_ledger::record(SCOPE, 1, MASTER).unwrap())
    }
    fn open(root: &Path) -> PersistentLinkedSession {
        PersistentLinkedSession::open(
            &root.join("cache"),
            &root.join("authority"),
            SCOPE,
            "main.atto",
            &"a".repeat(64),
            &"b".repeat(64),
        )
        .unwrap()
    }
    fn initialize(root: &Path) {
        for n in ["cache", "authority"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(root.join(n))
                .unwrap();
        }
        Authority::open(&root.join("authority"))
            .unwrap()
            .provision(SCOPE, 1, MASTER, &pin())
            .unwrap();
    }
    fn run(r: &ObjectBuild, expected: i64) {
        let t = temp();
        let host = t.0.join("host.c");
        let bin = t.0.join("guest");
        fs::write(&host,format!("#include <stdint.h>\nextern int32_t atto_link_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) {{int64_t v=-1; return atto_link_entry(0,0,0,0,&v)==0 && v=={expected} ? 0 : 1;}}\n")).unwrap();
        let mut cc = Command::new("cc");
        cc.arg(host);
        for (i, b) in r.objects.iter().enumerate() {
            let p = t.0.join(format!("{i}.o"));
            fs::write(&p, b).unwrap();
            cc.arg(p);
        }
        assert!(cc.arg("-o").arg(&bin).status().unwrap().success());
        assert!(Command::new(bin).status().unwrap().success());
    }
    #[test]
    fn authenticated_restart_and_edit() {
        if let Some(root) = std::env::var_os("ATTO_CLIF_LINKED_RESTART") {
            let s = open(Path::new(&root));
            let r = s.build(REVERSED, &pin(), MASTER, false).unwrap();
            assert_eq!((r.compiled, r.reused, r.retained), (0, 3, true));
            run(&r, 42);
            println!("CLIF_PERSIST_CHILD=3/3|guest=42");
            return;
        }
        let t = temp();
        initialize(&t.0);
        let s = open(&t.0);
        let a = s.build(A, &pin(), MASTER, false).unwrap();
        assert_eq!((a.compiled, a.reused, a.retained), (3, 0, true));
        run(&a, 42);
        let slot = t.0.join("cache").join(super::super::slot(&s.cache_key));
        let before = fs::read(&slot).unwrap();
        let inode = fs::metadata(&slot).unwrap().ino();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "compiler_artifact_store::linked_session::tests::authenticated_restart_and_edit",
                "--nocapture",
            ])
            .env("ATTO_CLIF_LINKED_RESTART", &t.0)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
        assert!(String::from_utf8_lossy(&child.stdout).contains("CLIF_PERSIST_CHILD=3/3|guest=42"));
        assert_eq!(fs::read(&slot).unwrap(), before);
        assert_eq!(fs::metadata(&slot).unwrap().ino(), inode);
        assert!(
            s.build(&A.replace("f(1)", "missing(1)"), &pin(), MASTER, false)
                .is_err()
        );
        assert_eq!(fs::read(&slot).unwrap(), before);
        let edit = REVERSED.replace("x+39", "x+40");
        let b = s.build(&edit, &pin(), MASTER, false).unwrap();
        assert_eq!((b.compiled, b.reused), (1, 2));
        run(&b, 43);
        assert_eq!(
            b.objects,
            s.build(&edit, &pin(), MASTER, true).unwrap().objects
        );
        assert!(s.build(&edit, &[0; 32], MASTER, false).is_err());
        println!("CLIF_PERSIST_LINKED|restart=3/3|edit=1/2|guest=42/43");
    }
    #[test]
    fn generation_exact_size_and_count_boundaries() {
        let mut entries = Entries::new();
        for i in 0_u8..3 {
            entries.insert(vec![i], vec![i; OBJECT_LIMIT]);
        }
        let header = MAGIC.len() + 4;
        let remaining = LIMIT - header - 4 * 9 - 3 * OBJECT_LIMIT;
        assert!(remaining > 0 && remaining < OBJECT_LIMIT);
        entries.insert(vec![3], vec![3; remaining]);
        let bytes = encode(&entries).unwrap();
        assert_eq!(bytes.len(), LIMIT);
        assert_eq!(decode(&bytes).unwrap(), entries);
        entries.get_mut(&vec![3]).unwrap().push(3);
        assert!(encode(&entries).is_none());
        let mut oversized = bytes;
        oversized.push(0);
        assert!(decode(&oversized).is_err());

        let mut small = Entries::new();
        for i in 0_u8..16 {
            small.insert(vec![i], vec![i]);
        }
        assert_eq!(decode(&encode(&small).unwrap()).unwrap(), small);
        small.insert(vec![16], vec![16]);
        assert!(encode(&small).is_none());
        println!("GENERATION_BOUNDARY_PASS exact_bytes=4194304 max_entries=16");
    }

    #[test]
    fn generation_bounds_and_canonical_keys() {
        let e = Entries::from([(vec![1], vec![2]), (vec![3], vec![4])]);
        let bytes = encode(&e).unwrap();
        assert_eq!(decode(&bytes).unwrap(), e);
        for n in 0..bytes.len() {
            assert!(decode(&bytes[..n]).is_err());
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra).is_err());
        let mut duplicate = MAGIC.to_vec();
        count(&mut duplicate, 2);
        for _ in 0..2 {
            field(&mut duplicate, &[1]);
            field(&mut duplicate, &[2]);
        }
        assert!(decode(&duplicate).is_err());
        let (a, abi) = aot_objects::plan(A).unwrap();
        let (b, bb) = aot_objects::plan(REVERSED).unwrap();
        let ka: Vec<_> = a
            .iter()
            .zip(&abi)
            .map(|(f, b)| partition(f, b).unwrap())
            .collect();
        let kb: Vec<_> = b
            .iter()
            .zip(&bb)
            .map(|(f, b)| partition(f, b).unwrap())
            .collect();
        assert_eq!(ka, kb);
    }

    fn link(objects: &[Vec<u8>], omit_entry: bool) -> Result<Vec<u8>, String> {
        let t = temp();
        let host = t.0.join("host.c");
        let bin = t.0.join("guest");
        fs::write(&host,"#include <stdint.h>\nextern int32_t atto_link_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t v=-1;return atto_link_entry(0,0,0,0,&v)==0?(int)v:255;}\n").unwrap();
        let mut cc = Command::new("cc");
        cc.arg(host);
        let count = objects.len() - usize::from(omit_entry);
        for (i, b) in objects.iter().take(count).enumerate() {
            let p = t.0.join(format!("{i}.o"));
            fs::write(&p, b).unwrap();
            cc.arg(p);
        }
        if !cc.arg("-o").arg(&bin).status().unwrap().success() {
            return Err(error("actual linker failed"));
        }
        fs::read(bin).map_err(|e| e.to_string())
    }
    // Test fixture only: another test's fork may transiently inherit the
    // writable file description before exec closes its CLOEXEC descriptor.
    // Never retry a launched guest, a nonzero exit, or another OS error.
    fn execute_fixture(
        bin: &Path,
        mut on_busy: impl FnMut(),
    ) -> std::io::Result<std::process::ExitStatus> {
        for _ in 0..100 {
            match Command::new(bin).status() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    on_busy();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                result => return result,
            }
        }
        Command::new(bin).status()
    }

    fn execute(bytes: &[u8], expected: i32) {
        use std::os::unix::fs::PermissionsExt;
        let t = temp();
        let bin = t.0.join("guest");
        fs::write(&bin, bytes).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(execute_fixture(&bin, || {}).unwrap().code(), Some(expected));
    }

    #[test]
    fn executable_fixture_recovers_only_from_busy_writer() {
        use std::os::unix::fs::PermissionsExt;
        let t = temp();
        let source = t.0.join("exit.c");
        let bin = t.0.join("guest");
        fs::write(&source, "int main(void){return 42;}").unwrap();
        assert!(
            Command::new("cc")
                .arg(&source)
                .arg("-o")
                .arg(&bin)
                .status()
                .unwrap()
                .success()
        );
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let mut writer = Some(fs::OpenOptions::new().write(true).open(&bin).unwrap());
        let mut retries = 0;
        let result = execute_fixture(&bin, || {
            retries += 1;
            drop(writer.take());
        })
        .unwrap();
        assert_eq!(retries, 1);
        assert_eq!(result.code(), Some(42));
        let missing = t.0.join("missing");
        let error = execute_fixture(&missing, || panic!("unexpected retry")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
    // Exercise the actual production raw encoder, not a duplicate encoder.
    // These are structural shapes, not claims of source-language admission.
    #[test]
    fn partition_raw_bounded_prefix_free_encoding() {
        let names = ["a", "ab", "b", "bc", "", "é", "e\u{301}", "α"];
        let mut leaves = vec![
            Raw::Literal(0),
            Raw::Literal(-1),
            Raw::Literal(i64::MAX),
            Raw::Literal(i64::MIN),
            Raw::Bool(false),
            Raw::Bool(true),
            Raw::Tuple(vec![]),
        ];
        leaves.extend(names.iter().map(|n| Raw::Name((*n).into())));
        type Binary = fn(Box<Raw>, Box<Raw>) -> Raw;
        let binary: [Binary; 14] = [
            Raw::Eq,
            Raw::Ne,
            Raw::BitAnd,
            Raw::Lt,
            Raw::Le,
            Raw::Gt,
            Raw::Ge,
            Raw::And,
            Raw::Or,
            Raw::Xor,
            Raw::Add,
            Raw::Sub,
            Raw::Mul,
            Raw::Div,
        ];
        let mut encoded = std::collections::BTreeSet::new();
        let mut tags = std::collections::BTreeSet::new();
        let mut insert = |e: Raw| {
            let mut bytes = Vec::new();
            raw(&mut bytes, &e);
            tags.insert(bytes[0]);
            assert!(encoded.insert(bytes), "bounded raw encoding collision");
        };
        for a in &leaves {
            insert(a.clone());
            insert(Raw::Not(Box::new(a.clone())));
            insert(Raw::Tuple(vec![a.clone()]));
            for n in names {
                insert(Raw::Call(n.into(), vec![a.clone()]));
                insert(Raw::NamedActual(n.into(), Box::new(a.clone())));
            }
            for b in &leaves {
                for op in binary {
                    insert(op(Box::new(a.clone()), Box::new(b.clone())));
                }
                insert(Raw::Tuple(vec![a.clone(), b.clone()]));
                for label in [None, Some(String::new())] {
                    insert(Raw::TuplePattern(
                        vec![a.clone()],
                        vec![label],
                        Box::new(b.clone()),
                    ));
                }
                for c in &leaves {
                    insert(Raw::If(
                        Box::new(a.clone()),
                        Box::new(b.clone()),
                        Box::new(c.clone()),
                    ));
                }
            }
        }
        assert_eq!(encoded.len(), 7485);
        assert_eq!(tags, (0_u8..=22).collect());
        // In lexicographic order, any strict prefix must prefix its immediate
        // successor, so checking adjacent distinct keys suffices for this set.
        for (a, b) in encoded.iter().zip(encoded.iter().skip(1)) {
            assert!(!b.starts_with(a), "ambiguous bounded raw prefix");
        }
        println!("RAW_ENCODING_PASS cases=7485 tags=23 adjacent_prefix_checks=7484");
    }

    #[test]
    fn partition_raw_division_has_distinct_append_only_tag() {
        let literal = |v: i64| Box::new(Raw::Literal(v));
        let serialize = |e: &Raw| {
            let mut out = Vec::new();
            raw(&mut out, e);
            out
        };
        let d = serialize(&Raw::Div(literal(84), literal(2)));
        let m = serialize(&Raw::Mul(literal(84), literal(2)));
        assert_eq!(d[0], 22);
        assert_eq!(m[0], 17);
        assert_eq!(&d[1..], &m[1..]);
        assert_ne!(d, serialize(&Raw::Div(literal(2), literal(84))));
        let mut expected = vec![22, 0];
        expected.extend_from_slice(&84_i64.to_be_bytes());
        expected.push(0);
        expected.extend_from_slice(&2_i64.to_be_bytes());
        assert_eq!(d, expected);
    }

    #[test]
    fn link_qualified_build_holds_authority_lease() {
        let t = temp();
        initialize(&t.0);
        let s = open(&t.0);
        let authority = Authority::open(&t.0.join("authority")).unwrap();
        let old = pin();
        let next_master = [8; 32];
        let next = sha256(&compiler_cache_ledger::record(SCOPE, 2, next_master).unwrap());
        for cold in [true, false] {
            let (build, exe) = s
                .build_executable(A, &old, MASTER, cold, |objects| {
                    assert_eq!(
                        authority
                            .rotate(SCOPE, &old, MASTER, 2, next_master, &next)
                            .unwrap_err()
                            .kind(),
                        std::io::ErrorKind::WouldBlock
                    );
                    link(objects, false)
                })
                .unwrap();
            assert_eq!(
                (build.compiled, build.reused),
                if cold { (3, 0) } else { (0, 3) }
            );
            execute(&exe, 42);
        }
        let mut rotated = false;
        for _ in 0..100 {
            match authority.rotate(SCOPE, &old, MASTER, 2, next_master, &next) {
                Ok(()) => {
                    rotated = true;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => panic!("unexpected authority rotation failure: {e}"),
            }
        }
        assert!(rotated);
        assert!(
            s.build_executable(A, &old, MASTER, false, |_| {
                panic!("stale pin reached linker")
            })
            .is_err()
        );
        assert!(
            s.build_executable(A, &next, next_master, false, |_| {
                panic!("old receipt reached linker")
            })
            .is_err()
        );
        let (rebuilt, exe) = s
            .build_executable(A, &next, next_master, true, |objects| link(objects, false))
            .unwrap();
        assert_eq!((rebuilt.compiled, rebuilt.reused), (3, 0));
        execute(&exe, 42);
        let (warm, exe) = s
            .build_executable(A, &next, next_master, false, |objects| link(objects, false))
            .unwrap();
        assert_eq!((warm.compiled, warm.reused), (0, 3));
        execute(&exe, 42);
        println!(
            "LINK_AUTHORITY_LEASE_PASS native_executions=4 blocked_rotations=2 stale_rejections=2"
        );
    }

    #[test]
    fn linked_build_lease_fences_authority_rotation() {
        use std::io::ErrorKind;
        let t = temp();
        initialize(&t.0);
        let s = open(&t.0);
        let old_pin = pin();
        let next_master = [9; 32];
        let next_pin = sha256(&compiler_cache_ledger::record(SCOPE, 2, next_master).unwrap());
        let authority_path = t.0.join("authority");
        let rotate = || {
            Authority::open(&authority_path)?.rotate(
                SCOPE,
                &old_pin,
                MASTER,
                2,
                next_master,
                &next_pin,
            )
        };
        let mut linker_called = false;
        let (first, executable) = s
            .build_executable(A, &old_pin, MASTER, false, |objects| {
                linker_called = true;
                // Independent open-file description in a second thread.
                std::thread::scope(|scope| {
                    let result = scope.spawn(rotate).join().unwrap();
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
                });
                link(objects, false)
            })
            .unwrap();
        assert!(linker_called);
        assert_eq!((first.compiled, first.reused), (3, 0));
        execute(&executable, 42);

        // Other parallel test subprocesses may briefly inherit an open
        // description before exec. Retry only lock contention.
        let mut rotated = false;
        for _ in 0..100 {
            match rotate() {
                Ok(()) => {
                    rotated = true;
                    break;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => panic!("authority rotation: {e}"),
            }
        }
        assert!(rotated, "authority lease not released after publication");
        assert!(
            s.build_executable(A, &old_pin, MASTER, false, |_| {
                panic!("obsolete authority must not invoke linker")
            })
            .is_err()
        );
        assert!(
            s.build_executable(A, &next_pin, next_master, false, |_| {
                panic!("obsolete receipt must not invoke linker")
            })
            .is_err()
        );
        let (cold, executable) = s
            .build_executable(A, &next_pin, next_master, true, |o| link(o, false))
            .unwrap();
        assert_eq!((cold.compiled, cold.reused), (3, 0));
        execute(&executable, 42);
        let (warm, executable) = s
            .build_executable(REVERSED, &next_pin, next_master, false, |o| link(o, false))
            .unwrap();
        assert_eq!((warm.compiled, warm.reused), (0, 3));
        assert_eq!(cold.objects, warm.objects);
        execute(&executable, 42);
        println!("LINKED_LEASE_PASS rotations=1 denied=3 native=3 reuse=3");
    }

    #[test]
    fn link_qualified_publication_and_native_failure() {
        let t = temp();
        initialize(&t.0);
        let s = open(&t.0);
        assert_ne!(s.cache_key, s.linked_key);
        let slot = t.0.join("cache").join(super::super::slot(&s.linked_key));
        assert!(
            s.build_executable(A, &pin(), MASTER, false, |o| link(o, true))
                .err()
                .unwrap()
                .contains("actual linker failed")
        );
        assert!(!slot.exists());
        let (a, exe) = s
            .build_executable(A, &pin(), MASTER, false, |o| link(o, false))
            .unwrap();
        assert_eq!((a.compiled, a.reused, a.retained), (3, 0, true));
        execute(&exe, 42);
        let before = fs::read(&slot).unwrap();
        let inode = fs::metadata(&slot).unwrap().ino();
        let edit = REVERSED.replace("x+39", "x+40");
        assert!(
            s.build_executable(&edit, &pin(), MASTER, false, |o| link(o, true))
                .is_err()
        );
        assert!(
            s.build_executable(&edit, &pin(), MASTER, false, |_| Ok(Vec::new()))
                .is_err()
        );
        assert_eq!(fs::read(&slot).unwrap(), before);
        assert_eq!(fs::metadata(&slot).unwrap().ino(), inode);
        let (b, exe) = s
            .build_executable(REVERSED, &pin(), MASTER, false, |o| link(o, false))
            .unwrap();
        assert_eq!((b.compiled, b.reused), (0, 3));
        execute(&exe, 42);
        assert_eq!(fs::read(&slot).unwrap(), before);
        assert_eq!(fs::metadata(&slot).unwrap().ino(), inode);
        let (c, exe) = s
            .build_executable(&edit, &pin(), MASTER, false, |o| link(o, false))
            .unwrap();
        assert_eq!((c.compiled, c.reused), (1, 2));
        execute(&exe, 43);
        println!("CLIF_LINK_TRANSACTION|failed_initial=absent|failed_edit=preserved|guest=42/43");
    }
}

#[cfg(test)]
mod dto_shift_partition_tests {
    use super::*;
    #[test]
    fn shift_kind_and_operand_order_have_distinct_cache_encodings() {
        let mut encodings = std::collections::BTreeSet::new();
        for op in [
            ShiftOp::Left,
            ShiftOp::LogicalRight,
            ShiftOp::ArithmeticRight,
        ] {
            for (a, b) in [(1, 63), (63, 1)] {
                let value = Raw::Shift(op, Box::new(Raw::Literal(a)), Box::new(Raw::Literal(b)));
                let mut bytes = Vec::new();
                raw(&mut bytes, &value);
                assert!(encodings.insert(bytes));
            }
        }
        assert_eq!(encodings.len(), 6);
        let mut old = Vec::new();
        raw(
            &mut old,
            &Raw::Div(Box::new(Raw::Literal(1)), Box::new(Raw::Literal(63))),
        );
        assert!(!encodings.contains(&old));
    }
}
