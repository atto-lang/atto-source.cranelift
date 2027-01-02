//! The shared native actor image: exported words, both entry points, and every
//! way a host can refuse a step. `scripts/test-native-actor-image-llvm-host.sh`
//! runs the same images inside the real LLVM runtime.

#![cfg(unix)]

use orescranelift::actor_scalar_profile_v1::{
    IMAGE_MAGIC, IMAGE_VERSION, emit_native_image, fnv1a64, native_actor_interface,
    native_image_manifest,
};
use std::{
    ffi::{CString, c_void},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
};

const COUNTER: &str = include_str!("fixtures/native-actor-image/counter-v1.atto");

/// Three fields: assigned by on_start, immutable, and a plain literal.
const LEDGER: &str = "
define actor Ledger as
  state { let int total = 1; val int step; let int seen = -7; }
  on_start(): void {
    self.handle_state(critical-write |s| -> { s.step = 10; s.total = s.step * 3; });
    return;
  }
  receive(ActorMail<int> mail): void {
    self.handle_state(critical-write |s| -> {
      s.total = s.total + mail.value * s.step;
      s.seen = s.total + 1;
    });
    self.send(self.handle_state(critical-read |s| -> s.total * 2 + s.seen));
    return;
  }
end
";

fn receive_only(body: &str) -> String {
    format!(
        "define actor T as state {{ let int a = 1; let int b = 2; }}
         receive(ActorMail<int> mail): void {{ {body} return; }} end"
    )
}

/// An image linked with the stand-in runtime, for one actor type.
struct Image {
    handle: *mut c_void,
    actor: &'static str,
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful dlopen and is closed once.
        unsafe { libc::dlclose(self.handle) };
    }
}

impl Image {
    fn load(source: &str, actor: &'static str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = temp_dir().join(format!("atto-native-image-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (object, module) = (dir.join("actor.o"), dir.join("actor.module"));
        std::fs::write(&object, emit_native_image(source).unwrap()).unwrap();
        let host =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-actor-image/host.c");
        let linked = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Werror", "-shared", "-fPIC", "-o"])
            .args([&module, &host, &object])
            .status()
            .unwrap();
        assert!(linked.success());
        let path = CString::new(module.as_os_str().as_bytes()).unwrap();
        // SAFETY: the module holds only code this test just compiled.
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        assert!(!handle.is_null(), "dlopen failed");
        std::fs::remove_dir_all(&dir).unwrap();
        let image = Image { handle, actor };
        image.host("host_reset");
        image
    }

    fn symbol(&self, name: &str) -> *mut c_void {
        let symbol = CString::new(name).unwrap();
        // SAFETY: the handle stays open while `self` is alive.
        let address = unsafe { libc::dlsym(self.handle, symbol.as_ptr()) };
        assert!(!address.is_null(), "missing {name}");
        address
    }

    fn words(&self, table: &str, count: usize) -> Vec<u64> {
        let at = self.symbol(&format!("atto_actor_{}_{table}_v1", self.actor)) as *const u64;
        assert!(at.is_aligned());
        // SAFETY: the callers know how many words each table has.
        unsafe { std::slice::from_raw_parts(at, count) }.to_vec()
    }

    fn host(&self, name: &str) -> i32 {
        // SAFETY: a host.c control without parameters that returns int.
        unsafe { std::mem::transmute::<*mut c_void, extern "C" fn() -> i32>(self.symbol(name))() }
    }

    fn begin(&self, refuse: i32) {
        // SAFETY: matches host_begin in host.c.
        unsafe {
            std::mem::transmute::<*mut c_void, extern "C" fn(i32)>(self.symbol("host_begin"))(
                refuse,
            )
        }
    }

    fn heap(&self) -> *mut c_void {
        // SAFETY: matches host_heap in host.c.
        unsafe {
            std::mem::transmute::<*mut c_void, extern "C" fn() -> *mut c_void>(
                self.symbol("host_heap"),
            )()
        }
    }

    fn init(&self) {
        type Init = extern "C" fn(*mut c_void, u64, u64);
        let entry = self.symbol(&format!("oreslang_actor_{}_init", self.actor));
        // SAFETY: the image format fixes this signature.
        unsafe { std::mem::transmute::<*mut c_void, Init>(entry)(self.heap(), 11, 22) }
    }

    fn message(&self, value: i64) -> i64 {
        type Message = extern "C" fn(*mut c_void, u64, u64, i64) -> i64;
        let entry = self.symbol(&format!("oreslang_actor_{}_on_message", self.actor));
        // SAFETY: the image format fixes this signature.
        unsafe { std::mem::transmute::<*mut c_void, Message>(entry)(self.heap(), 11, 22, value) }
    }

    fn state(&self, fields: i32) -> Vec<i64> {
        // SAFETY: matches host_value in host.c.
        let value: extern "C" fn(i32) -> i64 =
            unsafe { std::mem::transmute(self.symbol("host_value")) };
        (0..fields).map(|at| value(at)).collect()
    }
}

#[test]
fn the_exported_words_describe_the_actor() {
    let image = Image::load(LEDGER, "Ledger");
    assert_eq!(
        image.words("abi", 8),
        [
            IMAGE_MAGIC,
            IMAGE_VERSION,
            3,
            fnv1a64("atto.actor.state.v1|Ledger|0:total:int:mut|1:step:int:let|2:seen:int:mut|"),
            fnv1a64("atto.actor.protocol.v1|Ledger|on_message(int)->void"),
            0,
            fnv1a64(
                "atto.actor.control.v1|parent=runtime-root|child=Ledger|emits=ready,stopped,panic|accepts=init,stop|restart=new-incarnation"
            ),
            3,
        ]
    );
    // Only `seen` has a constant an upgraded actor may take: an upgrade does
    // not run on_start, which assigns the other two.
    let (total, step, seen) = (fnv1a64("total"), fnv1a64("step"), fnv1a64("seen"));
    assert_eq!(
        image.words("fields", 16),
        [
            3,
            total,
            0,
            1,
            0,
            0, //
            step,
            0,
            0,
            0,
            0, //
            seen,
            0,
            1,
            1,
            (-7_i64).cast_unsigned(),
        ]
    );
}

#[test]
fn an_incarnation_starts_once_and_runs_messages_in_order() {
    let image = Image::load(LEDGER, "Ledger");
    image.init();
    assert_eq!(image.state(3), [30, 10, -7]);
    assert_eq!(image.host("host_panics"), 0);
    // SAFETY: matches host_writable in host.c.
    let writable: extern "C" fn(i32) -> i32 =
        unsafe { std::mem::transmute(image.symbol("host_writable")) };
    assert_eq!([0, 1, 2].map(|at| writable(at)), [1, 0, 1]);

    image.begin(0);
    assert_eq!(image.message(2), 50 * 2 + 51, "assignments apply in order");
    assert_eq!(image.state(3), [50, 10, 51]);
    assert_eq!(image.host("host_writes"), 2, "the val field is not written");
    assert_eq!(image.host("host_frame_live"), 0);
}

#[test]
fn a_turn_that_overflows_panics_and_writes_nothing() {
    // The first assignment is fine; the second and the send overflow.
    for body in [
        "self.handle_state(critical-write |s| -> { s.a = s.a + 1; s.b = mail.value + 1; });",
        "self.handle_state(critical-write |s| -> { s.a = s.a + 1; }); self.send(mail.value + 1);",
    ] {
        let image = Image::load(&receive_only(body), "T");
        image.init();
        image.begin(0);
        assert_eq!(image.message(i64::MAX), 0);
        assert_eq!(image.host("host_panics"), 1);
        assert_eq!(image.host("host_writes"), 0);
        assert_eq!(image.state(2), [1, 2]);
    }
}

#[test]
fn a_panic_in_on_start_initializes_no_field() {
    let image = Image::load(
        "define actor T as state { let int a = 9223372036854775807; let int b = 0; }
         on_start(): void { self.handle_state(critical-write |s| -> { s.b = s.a + 1; }); return; }
         receive(ActorMail<int> mail): void { return; } end",
        "T",
    );
    image.init();
    assert_eq!(image.host("host_panics"), 1);
    assert_eq!(image.host("host_calls"), 0, "no field call was made");
}

#[test]
fn every_refused_host_call_ends_the_turn() {
    let image = Image::load(COUNTER, "Counter");
    image.init();
    image.begin(0);
    assert_eq!(image.message(5), 5);
    let steps = image.host("host_calls");
    assert_eq!(steps, 6, "push, store, load, read, write, pop");
    for refused in 1..=steps {
        let before = image.state(1);
        image.begin(refused);
        assert_eq!(image.message(5), 0, "step {refused}");
        assert_eq!(image.host("host_calls"), refused, "nothing runs after it");
        // The host records a refused frame call itself. A refused field call is
        // reported by the image, exactly once.
        let field = (4..=5).contains(&refused);
        assert_eq!(
            image.host("host_panics"),
            i32::from(field),
            "step {refused}"
        );
        let written = i32::from(refused == steps);
        assert_eq!(image.host("host_writes"), written, "step {refused}");
        assert_eq!(image.state(1)[0] - before[0], i64::from(written) * 5);
    }
}

#[test]
fn a_refused_field_initialization_is_a_panic() {
    let image = Image::load(LEDGER, "Ledger");
    for refused in 1..=3 {
        image.host("host_reset");
        image.begin(refused);
        image.init();
        assert_eq!(image.host("host_calls"), refused);
        assert_eq!(image.host("host_panics"), 1);
    }
}

#[test]
fn a_source_no_restart_could_run_is_refused() {
    let receive = "receive(ActorMail<int> mail): void { return; }";
    for (source, why) in [
        (
            format!("define actor T as state {{ let int a; }} {receive} end"),
            "field a is never initialized",
        ),
        (
            format!(
                "define actor T as state {{ let int a; let int b; }}
                 on_start(): void {{ self.handle_state(critical-write |s| -> {{ s.b = s.a; s.a = 1; }}); return; }}
                 {receive} end"
            ),
            "on_start reads field a before it has a value",
        ),
        (format!("define actor T as {receive} end"), "1..=3 int fields"),
    ] {
        let refusal = emit_native_image(&source).unwrap_err();
        assert!(refusal.contains(why), "{refusal}");
    }
}

type Migrate = extern "C" fn(*mut c_void, *const i64, u64, *mut i64, u64) -> i32;

#[repr(C)]
struct Block {
    reverse: u64,
    field_count: u64,
    fields: *const u64,
    run: Migrate,
}

impl Block {
    fn run(&self, old: &[i64], built: usize) -> (i32, Vec<i64>) {
        let mut new = vec![-1; built];
        let status = (self.run)(
            std::ptr::null_mut(),
            old.as_ptr(),
            old.len() as u64,
            new.as_mut_ptr(),
            built as u64,
        );
        (status, new)
    }
}

#[test]
fn migration_blocks_are_exported_and_run() {
    let image = Image::load(
        "define actor T as state { let int sum = 0; let int extra = 4; let int kept = 0; }
         upgrade from (int kept, int total) as |old, s| -> { s.sum = old.total + old.kept; }
         downgrade to (int total, int kept) as |cur, s| -> { s.total = cur.sum - cur.kept; drop! cur.extra; }
         receive(ActorMail<int> mail): void { return; } end",
        "T",
    );
    let table = image.symbol("atto_actor_T_migrations_v1") as *const (u64, *const Block);
    // SAFETY: the image format fixes this layout, and `image` keeps it mapped.
    let blocks = unsafe { std::slice::from_raw_parts((*table).1, (*table).0 as usize) };
    let headers: Vec<_> = blocks
        .iter()
        .map(|b| {
            // SAFETY: a header has two words per field.
            let words = unsafe { std::slice::from_raw_parts(b.fields, 2 * b.field_count as usize) };
            (b.reverse, words.to_vec())
        })
        .collect();
    let (kept, total) = (fnv1a64("kept"), fnv1a64("total"));
    assert_eq!(
        headers,
        [(0, vec![kept, 0, total, 0]), (1, vec![total, 0, kept, 0])]
    );

    // Old state arrives in header order and leaves in field order, and back.
    assert_eq!(blocks[0].run(&[7, 30], 3), (0, vec![37, 4, 7]));
    assert_eq!(blocks[1].run(&[37, 4, 7], 2), (0, vec![30, 7]));
    // A failed or misshapen migration writes nothing.
    let unchanged = vec![-1; 3];
    assert_eq!(blocks[0].run(&[1, i64::MAX], 3), (1, unchanged.clone()));
    assert_eq!(blocks[0].run(&[1], 3), (1, unchanged));
    assert_eq!(blocks[0].run(&[1, 2], 2), (1, vec![-1; 2]));
    assert_eq!(image.host("host_calls"), 0, "a block never calls the host");
}

#[test]
fn an_actor_without_blocks_exports_no_table() {
    let image = Image::load(COUNTER, "Counter");
    let name = c"atto_actor_Counter_migrations_v1";
    // SAFETY: the handle is open.
    assert!(unsafe { libc::dlsym(image.handle, name.as_ptr()) }.is_null());
}

#[test]
fn the_manifest_names_what_the_image_hashes() {
    let manifest = native_image_manifest(LEDGER).unwrap();
    let schema =
        fnv1a64("atto.actor.state.v1|Ledger|0:total:int:mut|1:step:int:let|2:seen:int:mut|");
    assert_eq!(
        manifest,
        format!(
            "atto.actor.state-manifest.v1
actor Ledger 0 {schema:016x} 3
protocol atto.actor.protocol.v1|Ledger|on_message(int)->void
control atto.actor.control.v1|parent=runtime-root|child=Ledger|emits=ready,stopped,panic|accepts=init,stop|restart=new-incarnation
field total int mut computed
field step int let computed
field seen int mut const -7
end
"
        )
    );
}

/// The compiler refuses a source path that runs through a symlink, and macOS's
/// default temporary folder does.
fn temp_dir() -> std::path::PathBuf {
    std::env::temp_dir().canonicalize().unwrap()
}

#[test]
fn an_image_is_deterministic() {
    assert_eq!(emit_native_image(LEDGER), emit_native_image(LEDGER));
}

#[test]
fn the_command_writes_a_new_object_or_nothing() {
    let dir = temp_dir().join(format!("atto-native-image-cli-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let run = |source: &Path, output: &Path| {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-native-actor-image-v1")
            .args([source, output])
            .output()
            .unwrap()
    };
    let (good, bad) = (dir.join("good.atto"), dir.join("bad.atto"));
    std::fs::write(&good, COUNTER).unwrap();
    std::fs::write(&bad, COUNTER.replace("= 0", "")).unwrap();
    let object = dir.join("counter.o");
    assert!(!run(&bad, &object).status.success());
    assert!(!object.exists());
    assert!(run(&good, &object).status.success());
    assert_eq!(
        std::fs::read(&object).unwrap(),
        emit_native_image(COUNTER).unwrap()
    );
    assert!(!run(&good, &object).status.success(), "never overwrites");

    // With a manifest, both files appear or neither does.
    let (second, names) = (dir.join("second.o"), dir.join("counter.manifest"));
    let with_names = || {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-native-actor-image-v1")
            .args([&good, &second, &names])
            .status()
            .unwrap()
    };
    std::fs::write(&names, "taken").unwrap();
    assert!(!with_names().success());
    assert!(!second.exists());
    std::fs::remove_file(&names).unwrap();
    assert!(with_names().success());
    assert_eq!(
        std::fs::read_to_string(&names).unwrap(),
        native_image_manifest(COUNTER).unwrap()
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The same sources and reviewed files as atto-source.llvm.
const REVIEWED: [(&str, &str, &str, &str); 2] = [
    (
        "Ledger",
        include_str!("fixtures/native-actor-interface/ledger.atto"),
        include_str!("fixtures/native-actor-interface/ledger.attoabi"),
        include_str!("fixtures/native-actor-interface/ledger.attoi"),
    ),
    (
        "Quiet",
        include_str!("fixtures/native-actor-interface/quiet.atto"),
        include_str!("fixtures/native-actor-interface/quiet.attoabi"),
        include_str!("fixtures/native-actor-interface/quiet.attoi"),
    ),
];

#[test]
fn the_interface_files_are_the_reviewed_ones() {
    for (_, source, attoabi, attoi) in REVIEWED {
        let files = native_actor_interface(source).unwrap();
        assert_eq!(files.attoabi, attoabi);
        assert_eq!(files.attoi, attoi);
    }
}

#[test]
fn the_abi_file_holds_the_exported_words() {
    for (actor, source, attoabi, _) in REVIEWED {
        let image = Image::load(source, actor);
        let word = image.words("abi", 8);
        for (name, value) in [
            ("state_schema_id", word[3]),
            ("protocol_id", word[4]),
            ("control_id", word[6]),
        ] {
            assert!(
                attoabi.contains(&format!("\"{name}\":\"{value:016x}\"")),
                "{name}"
            );
        }
        let rows: Vec<&str> = attoabi
            .lines()
            .filter(|line| line.starts_with("{\"name\""))
            .collect();
        assert_eq!((rows.len() as u64, word[7]), (word[2], word[2]));
        let table = image.words("fields", 1 + 5 * rows.len());
        for (row, words) in rows.iter().zip(table[1..].chunks(5)) {
            let constant = if words[3] == 1 {
                words[4].cast_signed().to_string()
            } else {
                "null".into()
            };
            let expected = format!(
                "\"name_id\":\"{:016x}\",\"type\":\"int64\",\"mutable\":{},\"upgrade_value\":{constant}}}",
                words[0],
                words[2] == 1,
            );
            assert!(row.trim_end_matches(',').ends_with(&expected), "{row}");
        }
        let traits = image.words("traits", 2);
        assert!(attoabi.contains(&format!("\"replies\":{},", traits[1] == 1)));
        assert_eq!(traits, [16, u64::from(actor == "Ledger")]);
    }
}

#[test]
fn each_digest_covers_its_own_part() {
    let [(_, ledger, _, attoi), _] = REVIEWED;
    let digest = |file: &str, part: &str| {
        let key = format!("\"{part}_sha256\"");
        file.lines()
            .find(|l| l.starts_with(&key))
            .unwrap()
            .trim_end_matches([',', '}'])
            .to_owned()
    };
    // (edit, moves the message digest, moves the state digest)
    for (from, to, messages, state) in [
        ("mail.value * s.step", "mail.value - s.step", false, false),
        (
            "self.send(self.handle_state(critical-read |s| -> s.total));",
            "",
            true,
            false,
        ),
        ("seen = -7", "seen = -8", false, true),
        ("val int step", "let int step", false, true),
        ("amount", "sum", false, true),
    ] {
        let edited = ledger.replace(from, to);
        assert_ne!(edited, ledger);
        let edited = native_actor_interface(&edited).unwrap().attoi;
        assert_eq!(
            digest(&edited, "messages") != digest(attoi, "messages"),
            messages,
            "{from}"
        );
        assert_eq!(
            digest(&edited, "state") != digest(attoi, "state"),
            state,
            "{from}"
        );
    }
}

#[test]
fn a_source_without_an_image_has_no_interface() {
    let receive = "receive(ActorMail<int> mail): void { return; }";
    for source in [
        format!("define actor T as state {{ let int a; }} {receive} end"),
        format!("define actor T as state {{ let bool a = true; }} {receive} end"),
        format!("define actor T as {receive} end"),
        format!(
            "define actor T as state {{ let int a = 1; }} {receive} end define actor U as state {{ let int a = 1; }} {receive} end"
        ),
        "define actor T as state { let int a = 1; } receive(ActorMail<String> mail): void { return; } end"
            .into(),
    ] {
        assert!(native_actor_interface(&source).is_err(), "{source}");
        assert!(emit_native_image(&source).is_err(), "{source}");
    }
}

#[test]
fn the_interface_command_writes_both_files_or_neither() {
    let dir = temp_dir().join(format!("atto-actor-interface-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let (source, abi, interface) = (
        dir.join("a.atto"),
        dir.join("a.attoabi"),
        dir.join("a.attoi"),
    );
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-native-actor-interface-v1")
            .args([&source, &abi, &interface])
            .output()
            .unwrap()
            .status
            .success()
    };
    let (_, ledger, attoabi, attoi) = REVIEWED[0];
    std::fs::write(&source, ledger.replace("int seen", "bool seen")).unwrap();
    assert!(!run());
    assert!(!abi.exists() && !interface.exists());
    std::fs::write(&source, ledger).unwrap();
    std::fs::write(&interface, "taken").unwrap();
    assert!(!run(), "never overwrites");
    assert!(!abi.exists());
    std::fs::remove_file(&interface).unwrap();
    assert!(run());
    assert_eq!(std::fs::read_to_string(&abi).unwrap(), attoabi);
    assert_eq!(std::fs::read_to_string(&interface).unwrap(), attoi);
    std::fs::remove_dir_all(&dir).unwrap();
}
