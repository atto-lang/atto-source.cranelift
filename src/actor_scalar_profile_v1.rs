//! Restricted executable scalar actor profile v1, with in-place hot upgrade.
//!
//! The stage-0 scalar frontend still refuses `define actor` everywhere else.
//! This module admits exactly one closed actor shape, the same Counter shape
//! the Java and .NET hot-upgrade tests use:
//!
//! ```text
//! define [serial] actor T as
//!   [init { int seed; ... }]             // requires a leading take in on_start
//!   state { let int f [= <int literal>]; ... } // 1..=3 int fields
//!   [on_start(): void { [const data = self.take_init();] <write guard> ... return; }]
//!   receive(ActorMail<int> mail): void {
//!     <write guard> ...                   // assignments apply in order
//!     [self.send(<expr>);]
//!     return;
//!   }
//!   [upgrade from (int f, ...) as |old, s| -> { s.f = <expr>; ... drop! old.g; ... }]
//!   [downgrade to (int f, ...) as |cur, s| -> { ... }]
//! end
//! [pub routine main(): void { return; }]
//! ```
//!
//! State is reached only through guards, in serial actors too; `self.f` is
//! `E_SEALED`. A write guard is the statement
//! `self.handle_state(critical-write |s| -> { s.f = <expr>; ... });`, and the
//! sent expression reads state with
//! `self.handle_state(critical-read |s| -> <expr>)`. One message runs at a time
//! on one thread, so a guard takes no lock.
//! A hook may declare its guards: `on_start(): void using state.write {`.
//!
//! Each right-hand side is rewritten (`s.f` -> parameter `f`,
//! `mail.value` -> parameter `value`) into an ordinary scalar function
//! `fnc main(<fields>, value:int):int { return <expr>; }` for the existing
//! frontend, so the scalar profile alone decides which expressions are legal.
//!
//! [`emit_image`] compiles an actor ahead of time to position-independent
//! objects and a manifest. The program links them, or loads them as a module
//! linked beforehand (atto-spec ch. 24, governed precompiled modules), and
//! [`ActorGenerationV1::from_image`] runs them without any compiler. The JIT
//! path also accepts typed integer startup data. Linked objects use a v2 manifest for typed
//! inputs. The fixed native container remains v1 and refuses typed startup.
//!
//! [`emit_native_image`] compiles the same actor to the native code image LLVM
//! emits, for a host built on the LLVM runtime instead of this one.
//!
//! Hot upgrade replaces the generation between two dispatches; identities and
//! the derived migration rule are those of LLVM AttoActorCodeImageV1.hpp and
//! #2145 (carry same name and type, initialize new fields from constant
//! initializers, refuse removal, rename and retype). A migration block that
//! names exactly the other version's fields replaces the derived rule. An
//! upgrade happens inside one call, so when a block fails the actor simply
//! keeps its old state and code. Status codes are the
//! shared AttoActorHeapUpgradeStatus 0..6.

use std::any::Any;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::actor_arena::{ArenaError, FixedActorArena};
use crate::backend::{self, Compiled};
use crate::frontend;
use crate::frontend::primitive_spelling::{canonical_after, is_type_name};

/// Shared cross-backend upgrade status codes, defined once with the arena.
pub use crate::actor_arena::upgrade_v1::UpgradeStatus;

mod interface;
mod migration;
mod native_image;
pub use interface::{ABI_PROFILE, ActorInterface, INTERFACE_FORMAT, native_actor_interface};
use migration::{Block, BlockStep};
pub use native_image::{IMAGE_MAGIC, IMAGE_VERSION, emit_native_image, native_image_manifest};
type MigrationDecl = Block<Vec<Tok>>;

const MAX_FIELDS: usize = 3;
const MAX_SOURCE: usize = 16384;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FieldDecl {
    name: String,
    mutable: bool,
    constant_init: Option<i64>,
}

/// Native code for one handler. All share the scalar entry ABI.
enum Handler {
    /// Cranelift JIT. For experiments only: a deployment must not need a JIT.
    Jit(Box<Compiled>),
    /// Checked JIT startup expression with named projection slots. The
    /// linked image v1 has no representation for these arguments.
    Startup(Box<Compiled>, Vec<usize>),
    Projected(Box<Handler>, Vec<usize>),
    /// Code compiled ahead of time, from an image the caller keeps mapped.
    Linked {
        entry: ScalarEntry,
        _image: Rc<dyn Any>,
    },
}

type ScalarEntry = unsafe extern "C" fn(i64, i64, i64, i64, *mut i64) -> i32;

struct Assignment {
    field: usize,
    handler: Handler,
}

/// One compiled generation of a scalar actor type.
pub struct ActorGenerationV1 {
    inputs: Vec<String>,
    actor_type: String,
    fields: Vec<FieldDecl>,
    start: Vec<Assignment>,
    receive: Vec<Assignment>,
    send: Option<Handler>,
    migrations: Vec<Block<Handler>>,
    image_id: String,
}

impl ActorGenerationV1 {
    /// Parse and compile one actor source with the in-process JIT. For
    /// experiments and differential tests: deployments use [`emit_image`] and
    /// [`ActorGenerationV1::from_image`], which need no compiler at run time.
    pub fn compile_jit(source: &str) -> Result<Rc<Self>, String> {
        let decl = parse_actor_profile(source, true)?;
        let params: Vec<String> = decl.fields.iter().map(|f| f.name.clone()).collect();
        let compile_all = |list: Vec<(usize, Vec<Tok>)>| -> Result<Vec<Assignment>, String> {
            list.into_iter()
                .map(|(field, expr)| {
                    Ok(Assignment {
                        field,
                        handler: jit_assignment(&params, &expr)?,
                    })
                })
                .collect()
        };
        Ok(Rc::new(ActorGenerationV1 {
            image_id: crate::sha256::hex_digest(source.as_bytes()),
            start: compile_all(decl.start)?,
            receive: compile_all(decl.receive)?,
            send: decl.send.map(|e| jit_handler(&params, &e)).transpose()?,
            migrations: compile_blocks(&params, decl.migrations, |program| {
                backend::compile(&program).map(|code| Handler::Jit(Box::new(code)))
            })?,
            inputs: decl.inputs,
            actor_type: decl.actor_type,
            fields: decl.fields,
        }))
    }

    pub fn actor_type(&self) -> &str {
        &self.actor_type
    }

    pub fn image_id(&self) -> &str {
        &self.image_id
    }

    /// LLVM-identical `state_schema_canonical`.
    pub fn state_canonical(&self) -> String {
        state_canonical(&self.actor_type, &self.fields)
    }

    /// LLVM-identical `protocol_canonical` for receive(ActorMail<int>) -> void.
    pub fn protocol_canonical(&self) -> String {
        protocol_canonical(&self.actor_type)
    }

    /// LLVM-identical `supervisor_protocol_canonical`.
    pub fn control_canonical(&self) -> String {
        control_canonical(&self.actor_type)
    }

    pub fn state_schema_id(&self) -> u64 {
        fnv1a64(&self.state_canonical())
    }
    pub fn protocol_id(&self) -> u64 {
        fnv1a64(&self.protocol_canonical())
    }
    pub fn control_id(&self) -> u64 {
        fnv1a64(&self.control_canonical())
    }

    fn apply(&self, list: &[Assignment], state: &mut [i64], value: i64) -> Result<(), String> {
        for a in list {
            let next = run_handler(&a.handler, state, value)?;
            state[a.field] = next;
        }
        Ok(())
    }
}

fn state_canonical(actor_type: &str, fields: &[FieldDecl]) -> String {
    let mut s = format!("atto.actor.state.v1|{actor_type}|");
    for (i, f) in fields.iter().enumerate() {
        s.push_str(&format!(
            "{i}:{}:int:{}|",
            f.name,
            if f.mutable { "mut" } else { "let" }
        ));
    }
    s
}

fn protocol_canonical(actor_type: &str) -> String {
    format!("atto.actor.protocol.v1|{actor_type}|on_message(int)->void")
}

fn control_canonical(actor_type: &str) -> String {
    format!(
        "atto.actor.control.v1|parent=runtime-root|child={actor_type}|emits=ready,stopped,panic|accepts=init,stop|restart=new-incarnation"
    )
}

/// FNV-1a-64 (offset 0xcbf29ce484222325, prime 0x100000001b3) over UTF-8.
pub fn fnv1a64(canonical: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in canonical.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

const INPUT_FORMAT: &str = "atto.cranelift.actor.image.v2";
const IMAGE_FORMAT: &str = "atto.cranelift.actor.image.v1";

/// One actor version compiled ahead of time: relocatable objects to link into
/// the program or a shared module, and the manifest that describes them.
pub struct ActorImageV1 {
    pub manifest: String,
    pub objects: Vec<Vec<u8>>,
}

fn target() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

fn handler_symbol(image_id: &str, index: usize) -> String {
    format!("atto_actor_{image_id}_h{index}")
}

/// Compile one actor source to position-independent objects. No JIT is used.
pub fn emit_image(source: &str) -> Result<ActorImageV1, String> {
    emit_declaration(source, parse_actor_profile(source, true)?)
}

/// [`emit_image`], but only if a live actor of an older version can be upgraded
/// to this one (atto-cbc21 HU02, HU03). `older_manifest` is the manifest of the
/// deployed image. A refusal gives every reason and compiles nothing. It
/// applies the rule [`ScalarActorV1::upgrade`] applies, which still runs then.
///
/// Rebuilding the deployed version itself is accepted, so a repeated build does
/// not fail. The live upgrade refuses that image, because it is installed.
pub fn emit_upgrade_image(source: &str, older_manifest: &str) -> Result<ActorImageV1, String> {
    let decl = parse_actor_profile(source, true)?;
    let older = parse_manifest(older_manifest)
        .map_err(|why| format!("E_UPGRADE_MANIFEST_INVALID: {why}"))?;
    if decl.inputs != older.inputs {
        return Err(deny("E_UPGRADE_INIT_SCHEMA"));
    }
    let name = &older.actor_type;
    if decl.actor_type != *name {
        return Err(format!(
            "E_UPGRADE_ACTOR_REMOVED: actor {name}: not defined by this version"
        ));
    }
    // Message protocol and supervisor contract follow from the actor type here.
    let covered = migration::upgrades_from(&decl.migrations, &older.fields);
    let missing = if decl.migrations.iter().all(|b| b.reverse) {
        ", which needs an explicit migrator"
    } else {
        ", and no 'upgrade from' block names exactly the previous fields"
    };
    let derived = plan_migration(&older.fields, &decl.fields, |at| {
        decl.start.iter().any(|(field, _)| *field == at)
    });
    if let (false, Err(refusals)) = (covered, derived) {
        let reasons: Vec<String> = refusals
            .iter()
            .map(|refusal| match refusal {
                Refusal::Removed(field) => format!(
                    "E_UPGRADE_MIGRATE_MISSING: actor {name}: field '{field}' was removed or renamed{missing}"
                ),
                Refusal::Unsourced(field) => format!(
                    "E_UPGRADE_FIELD_UNSOURCED: actor {name}: new field '{field}' has no literal initializer to start from"
                ),
                Refusal::Started(field) => format!(
                    "E_UPGRADE_FIELD_UNSOURCED: actor {name}: new field '{field}' is set by on_start, which an upgrade does not run"
                ),
            })
            .collect();
        return Err(reasons.join("\n"));
    }
    emit_declaration(source, decl)
}

fn emit_declaration(source: &str, decl: ActorDecl) -> Result<ActorImageV1, String> {
    let image_id = crate::sha256::hex_digest(source.as_bytes());
    let params: Vec<String> = decl.fields.iter().map(|f| f.name.clone()).collect();
    let version = if decl.inputs.is_empty() {
        IMAGE_FORMAT
    } else {
        INPUT_FORMAT
    };
    let mut manifest = format!(
        "{version}\ntarget\t{}\nimage\t{image_id}\nactor\t{}\n",
        target(),
        decl.actor_type
    );
    for name in &decl.inputs {
        manifest.push_str(&format!("input\t{name}\n"));
    }
    for f in &decl.fields {
        let init = f.constant_init.map_or("-".to_owned(), |v| v.to_string());
        manifest.push_str(&format!(
            "field\t{}\t{}\t{init}\n",
            f.name,
            if f.mutable { "mut" } else { "let" }
        ));
    }
    let handlers = decl
        .start
        .iter()
        .map(|(field, expr)| ("start", field.to_string(), expr))
        .chain(
            decl.receive
                .iter()
                .map(|(field, expr)| ("receive", field.to_string(), expr)),
        )
        .chain(decl.send.iter().map(|expr| ("send", "-".to_owned(), expr)));
    let mut objects = Vec::new();
    for (index, (role, field, expr)) in handlers.enumerate() {
        let symbol = handler_symbol(&image_id, index);
        let (program, slots) = assignment_program(&params, expr)?;
        if !slots.is_empty() {
            let args = slots
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",");
            manifest.push_str(&format!("project\t{args}\n"));
        }
        let object = backend::emit_qualified_provider(&program, &symbol)?;
        manifest.push_str(&format!(
            "handler\t{role}\t{field}\t{}\n",
            crate::sha256::hex_digest(&object)
        ));
        objects.push(object);
    }
    for block in compile_blocks(&params, decl.migrations, |program| {
        let object =
            backend::emit_qualified_provider(&program, &handler_symbol(&image_id, objects.len()))?;
        let digest = crate::sha256::hex_digest(&object);
        objects.push(object);
        Ok(digest)
    })? {
        manifest.push_str(&format!(
            "migration\t{}\t{}\n",
            block.keyword(),
            block.header.join(",")
        ));
        for step in &block.steps {
            manifest.push_str(&match step {
                BlockStep::Carry(from) => format!("step\tcarry\t{from}\n"),
                BlockStep::Initialize(word) => format!("step\tinit\t{word}\n"),
                BlockStep::Compute(digest) => format!("step\tcompute\t{digest}\n"),
            });
        }
    }
    manifest.push_str("end\n");
    Ok(ActorImageV1 { manifest, objects })
}

impl ActorGenerationV1 {
    /// Build a generation from code that is already compiled and linked, either
    /// into this program or into a loaded module. Nothing is compiled here.
    /// `lookup` resolves a symbol; `image` keeps the code mapped for as long as
    /// any generation, and so any actor, still uses it.
    ///
    /// # Safety
    /// The manifest and code must come from the same [`emit_image`] call by a
    /// trusted compiler, and every address `lookup` returns must stay valid
    /// while `image` is alive. The manifest is checked for consistency and
    /// target, but it is not a signature: authenticate the image first.
    pub unsafe fn from_image(
        manifest: &str,
        lookup: &dyn Fn(&str) -> Option<*const ()>,
        image: Rc<dyn Any>,
    ) -> Result<Rc<Self>, String> {
        let ManifestV1 {
            inputs,
            actor_type,
            fields,
            image_id,
            handlers,
            migrations,
        } = parse_manifest(manifest)?;
        let mut generation = ActorGenerationV1 {
            inputs,
            actor_type,
            fields,
            start: Vec::new(),
            receive: Vec::new(),
            send: None,
            migrations: Vec::new(),
            image_id,
        };
        let linked = |generation: &ActorGenerationV1, index: usize| {
            let symbol = handler_symbol(&generation.image_id, index);
            let address = lookup(&symbol)
                .filter(|p| !p.is_null())
                .ok_or_else(|| bad_manifest(&format!("missing symbol {symbol}")))?;
            Ok::<_, String>(Handler::Linked {
                // SAFETY: the caller guarantees this is `emit_image` code.
                entry: unsafe { std::mem::transmute::<*const (), ScalarEntry>(address) },
                _image: Rc::clone(&image),
            })
        };
        let mut next = handlers.len();
        for (index, role) in handlers.into_iter().enumerate() {
            let handler = linked(&generation, index)?;
            match role {
                Role::Start(field, slots) => {
                    let handler = if slots.is_empty() {
                        handler
                    } else {
                        Handler::Projected(Box::new(handler), slots)
                    };
                    generation.start.push(Assignment { field, handler });
                }
                Role::Receive(field) => generation.receive.push(Assignment { field, handler }),
                Role::Send => generation.send = Some(handler),
            }
        }
        for block in migrations {
            let block = block.try_map(|_, ()| {
                next += 1;
                linked(&generation, next - 1)
            })?;
            generation.migrations.push(block);
        }
        Ok(Rc::new(generation))
    }
}

/// What a handler's result is for.
enum Role {
    Start(usize, Vec<usize>),
    Receive(usize),
    Send,
}

/// A checked image manifest, before any code is resolved.
struct ManifestV1 {
    inputs: Vec<String>,
    actor_type: String,
    fields: Vec<FieldDecl>,
    image_id: String,
    handlers: Vec<Role>,
    migrations: Vec<Block<()>>,
}

fn bad_manifest(why: &str) -> String {
    deny(&format!("actor image manifest: {why}"))
}

fn parse_manifest(manifest: &str) -> Result<ManifestV1, String> {
    let bad = bad_manifest;
    let body = manifest
        .strip_suffix("end\n")
        .ok_or_else(|| bad("truncated"))?;
    let mut lines = body.lines();
    let mut header = |key: &str| {
        lines
            .next()
            .and_then(|l| l.strip_prefix(key))
            .map(str::to_owned)
            .ok_or_else(|| bad(&format!("expected `{}`", key.trim_end())))
    };
    let typed = manifest.starts_with(INPUT_FORMAT);
    if !header(if typed { INPUT_FORMAT } else { IMAGE_FORMAT })?.is_empty() {
        return Err(bad("unknown format"));
    }
    let built_for = header("target\t")?;
    if built_for != target() {
        return Err(bad(&format!(
            "the image was built for {built_for}, this compiler builds for {}",
            target()
        )));
    }
    let image_id = header("image\t")?;
    let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex(&image_id) {
        return Err(bad("malformed image id"));
    }
    let actor_type = header("actor\t")?;
    let ident = |s: &str| {
        !is_keyword(s)
            && s.bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if !ident(&actor_type) {
        return Err(bad("malformed actor type"));
    }
    let mut fields: Vec<FieldDecl> = Vec::new();
    let mut handlers = Vec::new();
    let mut migrations: Vec<Block<()>> = Vec::new();
    let mut inputs: Vec<String> = Vec::new();
    let mut projection = Vec::new();
    for line in lines {
        if !projection.is_empty() && !line.starts_with("handler\tstart\t") {
            return Err(bad("projection must immediately precede startup"));
        }
        let columns: Vec<&str> = line.split('\t').collect();
        match columns[..] {
            ["input", name] if typed && fields.is_empty() && migrations.is_empty() => {
                if inputs.len() >= 256 || !ident(name) || inputs.iter().any(|n| n == name) {
                    return Err(bad("invalid startup field"));
                }
                inputs.push(name.to_owned());
            }
            ["project", args] if typed && !fields.is_empty() && migrations.is_empty() => {
                for raw in args.split(',') {
                    let k: usize = raw.parse().map_err(|_| bad("invalid projection"))?;
                    if projection.len() >= 4
                        || k >= inputs.len()
                        || projection.contains(&k)
                        || k.to_string() != raw
                    {
                        return Err(bad("invalid projection slot"));
                    }
                    projection.push(k);
                }
            }
            ["field", name, mutability, init] if handlers.is_empty() => {
                if !ident(name) || fields.iter().any(|f| f.name == name) {
                    return Err(bad("malformed or repeated field"));
                }
                fields.push(FieldDecl {
                    name: name.to_owned(),
                    mutable: match mutability {
                        "mut" => true,
                        "let" => false,
                        _ => return Err(bad("unknown mutability")),
                    },
                    constant_init: match init {
                        "-" => None,
                        v => Some(v.parse().map_err(|_| bad("malformed initializer"))?),
                    },
                });
            }
            ["migration", direction, header] => {
                let header: Vec<String> = header.split(',').map(str::to_owned).collect();
                let repeated = |(i, name)| header[..i].contains(name);
                if header.len() > MAX_FIELDS
                    || header.iter().any(|name| !ident(name))
                    || header.iter().enumerate().any(repeated)
                {
                    return Err(bad("malformed migration header"));
                }
                migrations.push(Block {
                    reverse: match direction {
                        "upgrade" => false,
                        "downgrade" => true,
                        _ => return Err(bad("unknown migration direction")),
                    },
                    header,
                    steps: Vec::new(),
                });
            }
            ["step", kind, operand] if !migrations.is_empty() => {
                let block = migrations.last_mut().expect("checked above");
                let (own, other) = (fields.len(), block.header.len());
                let (read, built) = if block.reverse {
                    (own, other)
                } else {
                    (other, own)
                };
                if block.steps.len() == built {
                    return Err(bad("too many migration steps"));
                }
                block.steps.push(match kind {
                    "carry" => BlockStep::Carry(
                        operand
                            .parse()
                            .ok()
                            .filter(|from| *from < read)
                            .ok_or_else(|| bad("migration carries an unknown field"))?,
                    ),
                    "init" => BlockStep::Initialize(
                        operand.parse().map_err(|_| bad("malformed initializer"))?,
                    ),
                    "compute" if hex(operand) => BlockStep::Compute(()),
                    _ => return Err(bad("unknown migration step")),
                });
            }
            ["handler", role, field, digest] if hex(digest) && migrations.is_empty() => {
                let index = || {
                    field
                        .parse::<usize>()
                        .ok()
                        .filter(|i| *i < fields.len())
                        .ok_or_else(|| bad("handler names an unknown field"))
                };
                handlers.push(match (role, handlers.last()) {
                    ("start", None | Some(Role::Start(..))) => {
                        Role::Start(index()?, std::mem::take(&mut projection))
                    }
                    ("receive", None | Some(Role::Start(..) | Role::Receive(_))) => {
                        let field = index()?;
                        if !fields[field].mutable {
                            return Err(bad("receive assigns a val field"));
                        }
                        Role::Receive(field)
                    }
                    ("send", None | Some(Role::Start(..) | Role::Receive(_))) if field == "-" => {
                        Role::Send
                    }
                    _ => return Err(bad("handler out of order")),
                });
            }
            _ => return Err(bad("unknown line")),
        }
    }
    if !projection.is_empty() || (typed && inputs.is_empty()) {
        return Err(bad("incomplete startup schema"));
    }
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(bad("an actor needs 1..=3 fields"));
    }
    if migrations.iter().any(|b| {
        b.steps.len()
            != if b.reverse {
                b.header.len()
            } else {
                fields.len()
            }
    }) {
        return Err(bad("incomplete migration"));
    }
    Ok(ManifestV1 {
        inputs,
        actor_type,
        fields,
        image_id,
        handlers,
        migrations,
    })
}

/// Result of a committed upgrade.
#[derive(Debug, PartialEq, Eq)]
pub struct UpgradeReceipt {
    pub migrated: bool,
    pub retired_image_id: String,
}

type StateArena = FixedActorArena<i64, MAX_FIELDS>;

/// An upgrade keeps the incarnation (atto-spec #662). Supervised replacement
/// creates a new scalar actor with its own actor ID and arena.
const INCARNATION: u64 = 1;
static NEXT_ACTOR_ID: AtomicU64 = AtomicU64::new(1);

/// One live actor incarnation: identity is this value; state, mailbox and
/// outputs survive an upgrade, only the generation changes.
pub struct ScalarActorV1 {
    generation: Rc<ActorGenerationV1>,
    actor_id: u64,
    arena_id: u64,
    /// Actor-owned words. `None` only inside `upgrade`, while `migrate_v1`
    /// owns the arena by value; every path there puts an arena back.
    state: Option<StateArena>,
    mailbox: VecDeque<i64>,
    outputs: VecDeque<i64>,
    retired: bool,
}

impl ScalarActorV1 {
    /// Spawn and run construction: constant initializers, then on_start.
    pub fn spawn(generation: Rc<ActorGenerationV1>) -> Result<Self, String> {
        Self::spawn_with_init(generation, &[])
    }

    /// Validate and copy named values before any handler runs. Nothing in
    /// the live actor retains this input or borrows the caller's storage.
    pub fn spawn_with_init(
        generation: Rc<ActorGenerationV1>,
        args: &[(&str, i64)],
    ) -> Result<Self, String> {
        let values = Self::capture(&generation, args)?;
        Self::initialize(generation, &values)
    }

    fn capture(generation: &ActorGenerationV1, args: &[(&str, i64)]) -> Result<Vec<i64>, String> {
        let mut values = vec![None; generation.inputs.len()];
        for &(name, value) in args {
            let slot = generation
                .inputs
                .iter()
                .position(|n| n == name)
                .ok_or_else(|| deny("E_INIT_UNKNOWN"))?;
            if values[slot].replace(value).is_some() {
                return Err(deny("E_SPAWN_OPTION_DUPLICATE"));
            }
        }
        let values = values
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| deny("E_INIT_MISSING"))?;
        Ok(values)
    }

    fn initialize(generation: Rc<ActorGenerationV1>, values: &[i64]) -> Result<Self, String> {
        // A fresh incarnation must initialize every field; an upgrade-only
        // candidate may leave carried fields to its predecessor.
        for (i, f) in generation.fields.iter().enumerate() {
            if f.constant_init.is_none() && !generation.start.iter().any(|a| a.field == i) {
                return Err(deny(&format!("field {} is never initialized", f.name)));
            }
        }
        let mut words: Vec<i64> = generation
            .fields
            .iter()
            .map(|f| f.constant_init.unwrap_or(0))
            .collect();
        for assignment in &generation.start {
            words[assignment.field] = match &assignment.handler {
                Handler::Projected(handler, slots) => {
                    let args: Vec<_> = slots.iter().map(|&k| values[k]).collect();
                    let (last, prefix) = args
                        .split_last()
                        .ok_or_else(|| bad_manifest("empty projection"))?;
                    run_handler(handler, prefix, *last)?
                }
                Handler::Startup(code, projections) => {
                    let args: Vec<_> = projections.iter().map(|&k| values[k]).collect();
                    code.run(&args)?
                }
                handler => run_handler(handler, &words, 0)?,
            };
        }
        let actor_id = NEXT_ACTOR_ID.fetch_add(1, Ordering::Relaxed);
        let arena_id = 1;
        let mut arena = StateArena::new(actor_id, INCARNATION, arena_id).map_err(arena_error)?;
        for word in words {
            arena.try_insert(word).map_err(|(e, _)| arena_error(e))?;
        }
        Ok(ScalarActorV1 {
            generation,
            actor_id,
            arena_id,
            state: Some(arena),
            mailbox: VecDeque::new(),
            outputs: VecDeque::new(),
            retired: false,
        })
    }

    pub fn generation(&self) -> &Rc<ActorGenerationV1> {
        &self.generation
    }

    pub fn send(&mut self, value: i64) -> Result<(), String> {
        if self.retired {
            return Err("actor retired".into());
        }
        self.mailbox.push_back(value);
        Ok(())
    }

    pub fn pending(&self) -> usize {
        self.mailbox.len()
    }

    /// Run one queued message to completion on the current generation.
    pub fn dispatch_next(&mut self) -> Result<bool, String> {
        if self.retired {
            return Err("actor retired".into());
        }
        let Some(value) = self.mailbox.pop_front() else {
            return Ok(false);
        };
        let generation = Rc::clone(&self.generation);
        let mut next = self.load()?;
        generation.apply(&generation.receive, &mut next, value)?;
        let output = generation
            .send
            .as_ref()
            .map(|send| run_handler(send, &next, value))
            .transpose()?;
        // Nothing is stored or emitted until the whole turn has succeeded.
        self.store(&next)?;
        self.outputs.extend(output);
        Ok(true)
    }

    fn load(&self) -> Result<Vec<i64>, String> {
        let arena = self.state.as_ref().ok_or("actor state is unavailable")?;
        (0..self.generation.fields.len())
            .map(|i| {
                let handle = arena.field_handle_v1(i).ok_or("actor field is vacant")?;
                arena.get(handle).copied().map_err(arena_error)
            })
            .collect()
    }

    fn store(&mut self, words: &[i64]) -> Result<(), String> {
        let arena = self.state.as_mut().ok_or("actor state is unavailable")?;
        for (i, word) in words.iter().enumerate() {
            let handle = arena.field_handle_v1(i).ok_or("actor field is vacant")?;
            *arena.get_mut(handle).map_err(arena_error)? = *word;
        }
        Ok(())
    }

    pub fn take_output(&mut self) -> Option<i64> {
        self.outputs.pop_front()
    }

    /// Stop for good: pending mail is erased and no further turn runs. Output
    /// emitted by earlier turns stays readable.
    pub fn retire(&mut self) {
        self.retired = true;
        self.mailbox.clear();
    }

    /// In-place upgrade between two dispatches (the only time `&mut self` is
    /// available, so no turn can be in flight). Nothing changes unless Ok.
    pub fn upgrade(
        &mut self,
        candidate: Rc<ActorGenerationV1>,
    ) -> Result<UpgradeReceipt, (UpgradeStatus, String)> {
        let refuse = |s: UpgradeStatus, why: &str| Err((s, why.to_owned()));
        if self.retired {
            return refuse(UpgradeStatus::Retired, "actor retired");
        }
        let current = Rc::clone(&self.generation);
        if candidate.inputs != current.inputs {
            return refuse(UpgradeStatus::Identity, "startup schema changed");
        }
        if candidate.actor_type != current.actor_type {
            return refuse(UpgradeStatus::Identity, "actor type changed");
        }
        if candidate.image_id == current.image_id {
            return refuse(UpgradeStatus::Identity, "candidate is the installed image");
        }
        if candidate.protocol_canonical() != current.protocol_canonical() {
            return refuse(UpgradeStatus::Identity, "DATA protocol changed");
        }
        if candidate.control_canonical() != current.control_canonical() {
            return refuse(UpgradeStatus::Identity, "CONTROL contract changed");
        }
        let migrated = candidate.state_canonical() != current.state_canonical();
        // Plan first, so rule refusals happen while the arena is untouched.
        let block = migration::find(&current, &candidate);
        let plan = if migrated && block.is_none() {
            plan_migration(&current.fields, &candidate.fields, |at| {
                candidate.start.iter().any(|a| a.field == at)
            })
            .map_err(|refusals| (UpgradeStatus::Shape, refusals[0].to_string()))?
        } else {
            Vec::new()
        };
        let Some(mut arena) = self.state.take() else {
            return refuse(UpgradeStatus::Retired, "actor state is unavailable");
        };
        let (old_count, new_count) = (current.fields.len(), candidate.fields.len());
        let status = if migrated {
            // A fresh arena id fences every handle minted by the old arena.
            let next_arena_id = self.arena_id.wrapping_add(1);
            let moved = arena.migrate_v1::<i64, MAX_FIELDS, _>(
                self.actor_id,
                INCARNATION,
                INCARNATION,
                next_arena_id,
                old_count,
                new_count,
                |old, new| {
                    if let Some(block) = &block {
                        let words = block.run(|at| old.get(at).copied()).ok_or(())?;
                        for (i, word) in words[..new_count].iter().enumerate() {
                            new.set(i, *word).map_err(|_| ())?;
                        }
                    }
                    for (i, step) in plan.iter().enumerate() {
                        let word = match *step {
                            Step::Carry(from) => *old.get(from).ok_or(())?,
                            Step::Initialize(word) => word,
                        };
                        new.set(i, word).map_err(|_| ())?;
                    }
                    Ok(())
                },
            );
            match moved {
                Ok(fresh) => {
                    self.state = Some(fresh);
                    self.arena_id = next_arena_id;
                    UpgradeStatus::Ok
                }
                Err((old, status)) => {
                    self.state = Some(old);
                    status
                }
            }
        } else {
            let status = arena.adopt_v1(self.actor_id, INCARNATION, old_count, new_count);
            self.state = Some(arena);
            status
        };
        if status == UpgradeStatus::Declined {
            return refuse(
                status,
                "the migration block failed; the actor keeps its state and code",
            );
        }
        if status != UpgradeStatus::Ok {
            return refuse(status, "actor state arena refused the upgrade");
        }
        self.generation = candidate;
        Ok(UpgradeReceipt {
            migrated,
            retired_image_id: current.image_id.clone(),
        })
    }
}

/// Host-owned, serial supervision. A failed turn returns its original error.
/// On replacement, restore committed scalar values into freshly initialized
/// storage. Mailboxes, output queues and staged writes belong to the old turn.
pub struct SupervisedScalarV1 {
    child: Option<ScalarActorV1>,
    snapshot: Box<[i64]>,
    remaining: u8,
}

impl SupervisedScalarV1 {
    pub fn start(
        code: Rc<ActorGenerationV1>,
        args: &[(&str, i64)],
        limit: u8,
    ) -> Result<Self, String> {
        if !(1..=128).contains(&limit) || code.inputs.is_empty() {
            return Err(deny("E_INIT_SUPERVISOR"));
        }
        let snapshot = ScalarActorV1::capture(&code, args)?.into_boxed_slice();
        let child = ScalarActorV1::initialize(code, &snapshot)?;
        Ok(Self {
            child: Some(child),
            snapshot,
            remaining: limit,
        })
    }

    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.snapshot)
    }

    pub fn deliver(&mut self, value: i64) -> Result<Option<i64>, String> {
        let mut child = self.child.take().ok_or("actor retired")?;
        child.send(value)?;
        match child.dispatch_next() {
            Ok(_) => {
                let result = child.take_output();
                self.child = Some(child);
                Ok(result)
            }
            Err(error) => {
                child.retire();
                if self.remaining > 0 && error == "i64 arithmetic overflow" {
                    self.remaining -= 1;
                    let next = ScalarActorV1::initialize(child.generation.clone(), &self.snapshot);
                    if self.remaining == 0 || next.is_err() {
                        self.snapshot = Box::default();
                    }
                    // dispatch_next publishes its staged fields only after
                    // the handler and output both succeed. The retired worker
                    // therefore still holds exactly its last committed state.
                    let mut next = next?;
                    next.store(&child.load()?)?;
                    self.child = Some(next);
                } else {
                    self.snapshot = Box::default();
                }
                Err(error)
            }
        }
    }
}

fn arena_error(error: ArenaError) -> String {
    format!("actor state arena: {error:?}")
}

/// How one new field gets its value.
enum Step {
    Carry(usize),
    Initialize(i64),
}

/// Why one field cannot take part in a derived migration.
enum Refusal {
    Removed(String),
    Unsourced(String),
    /// New, and assigned by `on_start`, which an upgrade does not run.
    Started(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Removed(name) => write!(f, "removed field {name} needs an explicit drop"),
            Refusal::Unsourced(name) => write!(
                f,
                "new field {name} has no compile-time constant initializer"
            ),
            Refusal::Started(name) => write!(
                f,
                "new field {name} is set by on_start, which an upgrade does not run"
            ),
        }
    }
}

/// Derived migration: carry same name (all fields are int), initialize a new
/// field from its constant initializer, refuse an implicit removal. Every
/// refusal is reported, removals first, so a rename names its removed field.
fn plan_migration(
    old: &[FieldDecl],
    new: &[FieldDecl],
    started: impl Fn(usize) -> bool,
) -> Result<Vec<Step>, Vec<Refusal>> {
    let mut refusals: Vec<Refusal> = old
        .iter()
        .filter(|o| !new.iter().any(|n| n.name == o.name))
        .map(|o| Refusal::Removed(o.name.clone()))
        .collect();
    let mut steps = Vec::new();
    for (at, n) in new.iter().enumerate() {
        match (old.iter().position(|o| o.name == n.name), n.constant_init) {
            (Some(from), _) => steps.push(Step::Carry(from)),
            (None, Some(_)) if started(at) => refusals.push(Refusal::Started(n.name.clone())),
            (None, Some(word)) => steps.push(Step::Initialize(word)),
            (None, None) => refusals.push(Refusal::Unsourced(n.name.clone())),
        }
    }
    if refusals.is_empty() {
        Ok(steps)
    } else {
        Err(refusals)
    }
}

fn run_handler(handler: &Handler, state: &[i64], value: i64) -> Result<i64, String> {
    match handler {
        Handler::Startup(..) | Handler::Projected(..) => Err(deny("E_INIT_TAKE")),
        Handler::Jit(code) => {
            let mut args = state.to_vec();
            args.push(value);
            code.run(&args)
        }
        Handler::Linked { entry, .. } => {
            let mut args = [0_i64; MAX_FIELDS + 1];
            args[..state.len()].copy_from_slice(state);
            args[state.len()] = value;
            let mut out = 0_i64;
            // SAFETY: `from_image` requires every symbol to be code emitted by
            // `emit_image`, which has exactly this signature, and `_image`
            // keeps it mapped. `out` is valid for the call.
            let status = unsafe { entry(args[0], args[1], args[2], args[3], &mut out) };
            backend::scalar_entry_result(status, out)
        }
    }
}

/// Compile the assignments of every block. `params` are this actor's fields.
fn compile_blocks<Code>(
    params: &[String],
    blocks: Vec<MigrationDecl>,
    mut compile: impl FnMut(frontend::Program) -> Result<Code, String>,
) -> Result<Vec<Block<Code>>, String> {
    blocks
        .into_iter()
        .map(|block| {
            let (read, built) = if block.reverse {
                (params.to_vec(), block.header.clone())
            } else {
                (block.header.clone(), params.to_vec())
            };
            block.try_map(|at, expr| {
                handler_program(&read, &expr)
                    .and_then(&mut compile)
                    .map_err(|why| format!("migration of actor field '{}': {why}", built[at]))
            })
        })
        .collect()
}

fn jit_assignment(params: &[String], expr: &[Tok]) -> Result<Handler, String> {
    let (program, slots) = assignment_program(params, expr)?;
    let code = Box::new(backend::compile(&program)?);
    Ok(if slots.is_empty() {
        Handler::Jit(code)
    } else {
        Handler::Startup(code, slots)
    })
}

fn assignment_program(
    params: &[String],
    expr: &[Tok],
) -> Result<(frontend::Program, Vec<usize>), String> {
    let mut projections = Vec::new();
    for t in expr {
        if let Tok::Input(slot) = t {
            if !projections.contains(slot) {
                projections.push(*slot);
            }
        }
    }
    if projections.is_empty() {
        return Ok((handler_program(params, expr)?, Vec::new()));
    }
    // The scalar JIT accepts at most four arguments. Never bind arbitrary
    // user identifiers to these generated names or confuse them with fields.
    if projections.len() > 4 {
        return Err(deny(
            "at most four distinct startup operands per expression",
        ));
    }
    let names: Vec<_> = projections.iter().map(|i| format!("arg{i}")).collect();
    let mut text = format!("fnc main({}):int{{return ", names.join(":int, ") + ":int");
    for token in expr {
        match token {
            Tok::Input(i) => text.push_str(&format!("arg{i}")),
            Tok::Number(n) => text.push_str(n),
            Tok::Punct(c) => text.push(*c as char),
            _ => {
                return Err(deny(
                    "startup inputs cannot be mixed with state in this ABI",
                ));
            }
        }
        text.push(' ');
    }
    text.push_str(";}");
    Ok((frontend::parse(&text)?, projections))
}

fn jit_handler(params: &[String], expr: &[Tok]) -> Result<Handler, String> {
    backend::compile(&handler_program(params, expr)?).map(|code| Handler::Jit(Box::new(code)))
}

fn handler_program(params: &[String], expr: &[Tok]) -> Result<frontend::Program, String> {
    let mut text = String::from("fnc main(");
    for p in params {
        text.push_str(&format!("{p}:int, "));
    }
    text.push_str("value:int):int{return ");
    for t in expr {
        match t {
            Tok::Input(_) => return Err(deny("E_INIT_TAKE")),
            Tok::Field(f) => text.push_str(f),
            Tok::MailValue => text.push_str("value"),
            Tok::Word(w) | Tok::Number(w) => text.push_str(w),
            Tok::Punct(c) => text.push(*c as char),
        }
        text.push(' ');
    }
    text.push_str(";}");
    frontend::parse(&text)
}

// ---- restricted lexer and parser ----

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Input(usize),
    Word(String),
    Number(String),
    Punct(u8),
    /// `self.<member>` as written; inside a guard, the state field `<member>`.
    Field(String),
    /// `mail.value`
    MailValue,
}

fn deny(why: &str) -> String {
    format!("E_CRANELIFT_ACTOR_PROFILE_V1: {why}")
}

fn lex(source: &str) -> Result<Vec<Tok>, String> {
    if source.len() > MAX_SOURCE
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !b"\t\r\n".contains(&b)))
    {
        return Err(deny("source must be bounded printable ASCII"));
    }
    if source.contains("//") || source.contains("/*") || source.contains('"') {
        return Err(deny("comments and strings are outside the profile"));
    }
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            // A guard's effect is one word: `critical - write` is not it.
            if &source[start..i] == "critical" {
                i += ["-write", "-read"]
                    .iter()
                    .find(|effect| source[i..].starts_with(**effect))
                    .map_or(0, |effect| effect.len());
            }
            let previous = (out.last() == Some(&Tok::Punct(b'.'))).then_some(".");
            out.push(Tok::Word(
                canonical_after(previous, &source[start..i]).to_owned(),
            ));
        } else if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            out.push(Tok::Number(source[start..i].to_owned()));
        } else {
            out.push(Tok::Punct(b));
            i += 1;
        }
    }
    // Fold `self . f` and `mail . value` into single tokens.
    let mut folded = Vec::with_capacity(out.len());
    let mut k = 0;
    while k < out.len() {
        if let (Some(Tok::Word(a)), Some(Tok::Punct(b'.')), Some(Tok::Word(c))) =
            (out.get(k), out.get(k + 1), out.get(k + 2))
        {
            if a == "self" {
                folded.push(Tok::Field(c.clone()));
                k += 3;
                continue;
            }
            if a == "mail" && c == "value" {
                folded.push(Tok::MailValue);
                k += 3;
                continue;
            }
        }
        folded.push(out[k].clone());
        k += 1;
    }
    Ok(folded)
}

struct ActorDecl {
    inputs: Vec<String>,
    actor_type: String,
    fields: Vec<FieldDecl>,
    start: Vec<(usize, Vec<Tok>)>,
    receive: Vec<(usize, Vec<Tok>)>,
    send: Option<Vec<Tok>>,
    migrations: Vec<MigrationDecl>,
}

struct Cursor {
    toks: Vec<Tok>,
    at: usize,
}

impl Cursor {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Word(x)) if x == w) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn punct(&mut self, c: u8) -> bool {
        if self.peek() == Some(&Tok::Punct(c)) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect_word(&mut self, w: &str) -> Result<(), String> {
        if self.word(w) {
            Ok(())
        } else {
            Err(deny(&format!("expected `{w}`")))
        }
    }
    fn expect_punct(&mut self, c: u8) -> Result<(), String> {
        if self.punct(c) {
            Ok(())
        } else {
            Err(deny(&format!("expected `{}`", c as char)))
        }
    }
    fn ident(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(Tok::Word(w)) if !is_keyword(w) && !is_type_name(w) => {
                let w = w.clone();
                self.at += 1;
                Ok(w)
            }
            _ => Err(deny("expected an identifier")),
        }
    }
    /// Tokens up to (not including) the next top-level `;`.
    fn expr_until_semicolon(&mut self) -> Result<Vec<Tok>, String> {
        let start = self.at;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            match t {
                Tok::Punct(b'(') => depth += 1,
                Tok::Punct(b')') => depth -= 1,
                Tok::Punct(b';') if depth == 0 => break,
                Tok::Punct(b'{' | b'}') => {
                    return Err(deny("blocks are outside the expression profile"));
                }
                _ => {}
            }
            self.at += 1;
        }
        if depth != 0 || self.at == start || self.peek().is_none() {
            return Err(deny("malformed expression"));
        }
        let expr = self.toks[start..self.at].to_vec();
        self.at += 1; // `;`
        Ok(expr)
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "define"
            | "actor"
            | "as"
            | "end"
            | "let"
            | "val"
            | "int"
            | "receive"
            | "on_start"
            | "return"
            | "self"
            | "mail"
            | "void"
    )
}

fn parse_actor(source: &str) -> Result<ActorDecl, String> {
    parse_actor_profile(source, false)
}

fn parse_actor_profile(source: &str, jit: bool) -> Result<ActorDecl, String> {
    let mut c = Cursor {
        toks: lex(source)?,
        at: 0,
    };
    c.expect_word("define")?;
    c.word("serial");
    c.expect_word("actor")?;
    let actor_type = c.ident()?;
    c.expect_word("as")?;
    let mut inputs = Vec::new();
    if c.word("init") {
        if !jit {
            return Err(deny(
                "E_INIT_UNSUPPORTED_IMAGE: typed startup requires a linked v2 image or JIT",
            ));
        }
        c.expect_punct(b'{')?;
        while !c.punct(b'}') {
            if !c.word("int") {
                return Err(deny("E_INIT_TYPE"));
            }
            let key = c.ident()?;
            if inputs.contains(&key) {
                return Err(deny("E_INIT_DUPLICATE"));
            }
            if inputs.len() == 256 {
                return Err(deny("E_INIT_SCHEMA"));
            }
            inputs.push(key);
            c.expect_punct(b';')?;
        }
        if inputs.is_empty() {
            return Err(deny("E_INIT_SCHEMA"));
        }
    }
    let mut fields: Vec<FieldDecl> = Vec::new();
    if c.word("let") || c.word("val") {
        return Err("E_ACTOR_FIELD: an actor keeps its fields in a state block: state { let int count = 0; }".into());
    }
    let has_state = c.word("state");
    if has_state {
        c.expect_punct(b'{')?;
    }
    while has_state && !c.punct(b'}') {
        let mutable = c.word("let");
        if !mutable {
            c.expect_word("val")?;
        }
        c.expect_word("int")?;
        let name = c.ident()?;
        if name == "value" || name == "main" {
            return Err(deny("field name collides with a handler parameter"));
        }
        if fields.iter().any(|f| f.name == name) {
            return Err(deny("duplicate field"));
        }
        let constant_init = if c.punct(b'=') {
            Some(int_literal(&mut c)?)
        } else {
            None
        };
        c.expect_punct(b';')?;
        fields.push(FieldDecl {
            name,
            mutable,
            constant_init,
        });
    }
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(deny("an actor needs 1..=3 int fields"));
    }
    // Blocks are read last: whether a literal counts depends on `on_start`.
    let mut blocks = Vec::new();
    skip_blocks(&mut c, &mut blocks);
    let mut start = Vec::new();
    if c.word("on_start") {
        for p in *b"():" {
            c.expect_punct(p)?;
        }
        c.expect_word("void")?;
        let effects = state_effects(&mut c)?;
        let body = c.at;
        c.expect_punct(b'{')?;
        let binding = if inputs.is_empty() {
            None
        } else {
            if !(c.word("const") || c.word("val")) {
                return Err(deny("E_INIT_TAKE"));
            }
            let binding = c.ident()?;
            c.expect_punct(b'=')?;
            if !matches!(c.peek(),Some(Tok::Field(w)) if w == "take_init") {
                return Err(deny("E_INIT_TAKE"));
            }
            c.at += 1;
            for ch in *b"();" {
                if !c.punct(ch) {
                    return Err(deny("E_INIT_TAKE"));
                }
            }
            Some(binding)
        };
        while let Some(Tok::Field(_)) = c.peek() {
            let schema = binding.as_deref().map(|name| (name, inputs.as_slice()));
            write_guard(&mut c, &fields, false, &mut start, schema)?;
        }
        c.expect_word("return")?;
        c.expect_punct(b';')?;
        c.expect_punct(b'}')?;
        check_state_effects(effects, &c.toks[body..c.at], "on_start")?;
    } else if !inputs.is_empty() {
        return Err(deny("E_INIT_TAKE"));
    }
    skip_blocks(&mut c, &mut blocks);
    c.expect_word("receive")?;
    c.expect_punct(b'(')?;
    c.expect_word("ActorMail")?;
    c.expect_punct(b'<')?;
    c.expect_word("int")?;
    c.expect_punct(b'>')?;
    c.expect_word("mail")?;
    for p in *b"):" {
        c.expect_punct(p)?;
    }
    c.expect_word("void")?;
    let effects = state_effects(&mut c)?;
    let body = c.at;
    c.expect_punct(b'{')?;
    let mut receive = Vec::new();
    let mut send = None;
    loop {
        match c.peek() {
            Some(Tok::Field(f))
                if f == "send" && c.toks.get(c.at + 1) == Some(&Tok::Punct(b'(')) =>
            {
                c.at += 1;
                let expr = open_read_guards(c.expr_until_semicolon()?)?;
                check_expr(&expr, &fields, true)?;
                send = Some(expr);
                break;
            }
            Some(Tok::Field(_)) => write_guard(&mut c, &fields, true, &mut receive, None)?,
            _ => break,
        }
    }
    c.expect_word("return")?;
    c.expect_punct(b';')?;
    c.expect_punct(b'}')?;
    check_state_effects(effects, &c.toks[body..c.at], "receive")?;
    skip_blocks(&mut c, &mut blocks);
    let rest = c.at;
    let literals: Vec<Option<i64>> = fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            f.constant_init
                .filter(|_| !start.iter().any(|(field, _)| *field == i))
        })
        .collect();
    let mut migrations = Vec::new();
    for at in blocks {
        c.at = at;
        let block = migration::parse(&mut c, &fields, &literals, &migrations)?;
        migrations.push(block);
    }
    c.at = rest;
    c.expect_word("end")?;
    if c.word("pub") {
        c.expect_word("routine")?;
        c.expect_word("main")?;
        for p in *b"():" {
            c.expect_punct(p)?;
        }
        c.expect_word("void")?;
        for p in *b"{" {
            c.expect_punct(p)?;
        }
        c.expect_word("return")?;
        c.expect_punct(b';')?;
        c.expect_punct(b'}')?;
    }
    if c.peek().is_some() {
        return Err(deny("trailing source after the actor declaration"));
    }
    for (i, f) in fields.iter().enumerate() {
        if !f.mutable && receive.iter().any(|(k, _)| *k == i) {
            return Err(deny(&format!(
                "val field {} cannot be reassigned in receive",
                f.name
            )));
        }
    }
    Ok(ActorDecl {
        inputs,
        actor_type,
        fields,
        start,
        receive,
        send,
        migrations,
    })
}

/// Step over migration blocks, noting where each one starts.
fn skip_blocks(c: &mut Cursor, blocks: &mut Vec<usize>) {
    while migration::at_block(c) {
        blocks.push(c.at);
        while c.peek().is_some_and(|t| *t != Tok::Punct(b'}')) {
            c.at += 1;
        }
        c.at += 1;
    }
}

/// `using state.read, state.write` after a hook's result: the guard kinds it allows.
fn state_effects(c: &mut Cursor) -> Result<Option<Vec<String>>, String> {
    if !c.word("using") {
        return Ok(None);
    }
    let mut declared = Vec::new();
    loop {
        c.expect_word("state")?;
        c.expect_punct(b'.')?;
        let mode = c.ident()?;
        if mode != "read" && mode != "write" {
            return Err(deny(&format!("unknown function effect 'state.{mode}'")));
        }
        if declared.contains(&mode) {
            return Err(deny(&format!("duplicate function effect 'state.{mode}'")));
        }
        declared.push(mode);
        if !c.punct(b',') {
            return Ok(Some(declared));
        }
    }
}

/// A hook that declares its effects declares every guard kind in its `body`.
fn check_state_effects(
    declared: Option<Vec<String>>,
    body: &[Tok],
    hook: &str,
) -> Result<(), String> {
    let Some(declared) = declared else {
        return Ok(());
    };
    for mode in ["write", "read"] {
        let guard = Tok::Word(format!("critical-{mode}"));
        if body.contains(&guard) && !declared.iter().any(|d| d == mode) {
            return Err(format!(
                "E_STATE_EFFECT: {hook} uses critical-{mode} and must declare 'using state.{mode}'"
            ));
        }
    }
    Ok(())
}

fn sealed(member: &str) -> String {
    format!(
        "E_SEALED: actor state '{member}' cannot be read or written directly; use \
         self.handle_state(critical-read |s| -> ...) or critical-write"
    )
}

/// `handle_state(<effect> |s| ->`, after `self.`. Returns the loan's name.
fn guard_head(c: &mut Cursor, effect: &str) -> Result<String, String> {
    match c.peek() {
        Some(Tok::Field(m)) if m == "handle_state" => c.at += 1,
        Some(Tok::Field(m)) => return Err(sealed(m)),
        _ => return Err(deny("expected self.handle_state")),
    }
    c.expect_punct(b'(')?;
    c.expect_word(effect)?;
    c.expect_punct(b'|')?;
    let loan = c.ident()?;
    for p in *b"|->" {
        c.expect_punct(p)?;
    }
    Ok(loan)
}

/// Rewrite `<loan>.f` to the state field `f`. Guards do not nest, so `self`
/// has no use in here, and the loan has no use except to name a field.
fn through_loan(body: &[Tok], loan: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::with_capacity(body.len());
    let mut rest = body;
    loop {
        rest = match rest {
            [] => return Ok(out),
            [Tok::Field(_), ..] => return Err(deny("actor state guard may not use self")),
            [Tok::Word(w), Tok::Punct(b'.'), Tok::Word(f), rest @ ..] if w == loan => {
                out.push(Tok::Field(f.clone()));
                rest
            }
            [Tok::Word(w), ..] if w == loan => {
                return Err(deny("a state loan may only name a field"));
            }
            [tok, rest @ ..] => {
                out.push(tok.clone());
                rest
            }
        }
    }
}

/// `self.handle_state(critical-write |s| -> { s.f = <expr>; ... });`
fn write_guard(
    c: &mut Cursor,
    fields: &[FieldDecl],
    allow_mail: bool,
    out: &mut Vec<(usize, Vec<Tok>)>,
    startup: Option<(&str, &[String])>,
) -> Result<(), String> {
    let loan = guard_head(c, "critical-write")?;
    if startup.is_some_and(|(binding, _)| binding == loan) {
        return Err(deny("E_INIT_TAKE: state loan shadows startup binding"));
    }
    c.expect_punct(b'{')?;
    while !c.punct(b'}') {
        if !c.word(&loan) {
            return Err(deny("a write guard may only assign state fields"));
        }
        c.expect_punct(b'.')?;
        let name = c.ident()?;
        let field = fields
            .iter()
            .position(|f| f.name == name)
            .ok_or_else(|| deny(&format!("unknown field {name}")))?;
        c.expect_punct(b'=')?;
        let mut expr = through_loan(&c.expr_until_semicolon()?, &loan)?;
        if let Some((binding, inputs)) = startup {
            let mut resolved = Vec::new();
            let mut rest = expr.as_slice();
            while !rest.is_empty() {
                match rest {
                    [Tok::Word(w), Tok::Punct(b'.'), Tok::Word(key), tail @ ..] if w == binding => {
                        let slot = inputs
                            .iter()
                            .position(|n| n == key)
                            .ok_or_else(|| deny("E_INIT_UNKNOWN"))?;
                        resolved.push(Tok::Input(slot));
                        rest = tail;
                    }
                    [Tok::Word(w), ..] if w == binding => return Err(deny("E_INIT_TAKE")),
                    [first, tail @ ..] => {
                        resolved.push(first.clone());
                        rest = tail;
                    }
                    [] => break,
                }
            }
            expr = resolved;
        }
        check_expr(&expr, fields, allow_mail)?;
        out.push((field, expr));
    }
    c.expect_punct(b')')?;
    c.expect_punct(b';')
}

/// Replace each `self.handle_state(critical-read |s| -> <expr>)` in an
/// expression by `(<expr>)` over the fields.
fn open_read_guards(expr: Vec<Tok>) -> Result<Vec<Tok>, String> {
    let mut out = Vec::with_capacity(expr.len());
    let mut c = Cursor { toks: expr, at: 0 };
    while let Some(tok) = c.peek().cloned() {
        if !matches!(tok, Tok::Field(_)) {
            out.push(tok);
            c.at += 1;
            continue;
        }
        let loan = guard_head(&mut c, "critical-read")?;
        let start = c.at;
        let mut depth = 0;
        while let Some(tok) = c.peek() {
            match tok {
                Tok::Punct(b'(') => depth += 1,
                Tok::Punct(b')') if depth == 0 => break,
                Tok::Punct(b')') => depth -= 1,
                _ => {}
            }
            c.at += 1;
        }
        if c.at == start {
            return Err(deny("malformed expression"));
        }
        out.push(Tok::Punct(b'('));
        out.extend(through_loan(&c.toks[start..c.at], &loan)?);
        out.push(Tok::Punct(b')'));
        c.expect_punct(b')')?;
    }
    Ok(out)
}

fn check_expr(expr: &[Tok], fields: &[FieldDecl], allow_mail: bool) -> Result<(), String> {
    for t in expr {
        match t {
            Tok::Field(f) if !fields.iter().any(|d| &d.name == f) => {
                return Err(deny(&format!("unknown field {f}")));
            }
            Tok::MailValue if !allow_mail => return Err(deny("mail.value outside receive")),
            Tok::Word(w) if w == "self" || w == "mail" || w == "value" => {
                return Err(deny("bare self/mail/value is outside the profile"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn int_literal(c: &mut Cursor) -> Result<i64, String> {
    let negative = c.punct(b'-');
    match c.peek().cloned() {
        Some(Tok::Number(n)) => {
            c.at += 1;
            let v: i64 = n
                .parse()
                .map_err(|_| deny("integer literal out of range"))?;
            Ok(if negative { -v } else { v })
        }
        _ => Err(deny(
            "field initializer must be a compile-time integer literal",
        )),
    }
}
