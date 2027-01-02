//! Compiles an `.atto` file and runs one of its actors in a tenant VM inside this process.
//! The .NET and Java compilers have the same command, with the same arguments and the same output.
use atto_tenancy::{
    ActorTypes, CallError, End, FileGrant, FileScopes, GuestTrust, HttpGrant, HttpScopes,
    TenantActor, TenantFiles, TenantHttp, TenantVmHost,
};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const USAGE: &str =
    "usage: atto-tenant-run [options] FILE.atto MESSAGE... [-- OPTIONS FOR atto-lower-guest]

Compiles FILE.atto, starts one of its actors in a tenant VM and sends it the messages in order. Prints one line for
each answer and then how the tenant ended. Only for code that you have reviewed: untrusted tenants are not allowed yet.

  MESSAGE             an integer, or empty, or bytes:N for N zero bytes. JSON if the actor takes typed messages, and
                      init:[...] for the actor's arguments, which come first
  --kind N            which actor, in source order from 0 (0); the program's main comes after its actors
  --deadline-ms N     CPU time for one message (1000)
  --lower-guest FILE  the build tool from atto-source.llvm, tools/tenant-vm/lower-guest (atto-lower-guest)

Files, for an actor that asks for them by messages. It can reach none, unless these allow it:
  --files N           this kind of actor reads and writes the files. The messages can give it to others, as
                      {\"ActorRef\": 0}. Each message is then sent after all work of the one before it is done
  --files-root FOLDER all paths are relative to it, and cannot leave it (.)
  --allow-read[=PATH], --allow-write[=PATH]   this folder or file, or everything
  --deny-read[=PATH], --deny-write[=PATH]     wins over what is allowed

Web servers, in the same way:
  --http N            this kind of actor calls them. It is {\"ActorRef\": 0}, or 1 if there is --files as well
  --allow-net[=LIST]  as in example.com,*.example.org:443, or every public server. Those of this machine or a private
                      network have to be allowed by address as well, or as localhost
  --deny-net[=LIST]   wins over what is allowed
  --ca-file FILE      the certificates to trust, in place of the system's

Exit status: 0 every message was answered, 1 one was not, 2 wrong arguments, 3 the program was refused";

struct Options {
    file: String,
    messages: Vec<String>,
    kind: u32,
    deadline: Duration,
    lower_guest: String,
    lower_options: Vec<String>,
    files: Option<u32>,
    files_root: Option<String>,
    scopes: FileScopes,
    http: Option<u32>,
    servers: HttpScopes,
    ca_file: Option<String>,
}

enum Failure {
    /// Exit status 2.
    Arguments(String),
    /// Exit status 3.
    Refused(String),
}
fn refused(why: impl ToString) -> Failure {
    Failure::Refused(why.to_string())
}

fn message(
    types: Option<&ActorTypes>,
    kind: u32,
    text: &str,
    actors: &[&TenantActor],
) -> Result<Vec<u8>, Failure> {
    let bad = |why: &str| Failure::Arguments(format!("not a message: {text}{why}"));
    if text == "empty" {
        return Ok(Vec::new());
    }
    if let Some(length) = text.strip_prefix("bytes:") {
        return Ok(vec![0; length.parse::<u16>().map_err(|_| bad(""))?.into()]);
    }
    let Some(types) = types else {
        return Ok(text
            .parse::<i64>()
            .map_err(|_| bad(""))?
            .to_le_bytes()
            .into());
    };
    match text.strip_prefix("init:") {
        Some(arguments) => types.arguments_with(kind, arguments, actors),
        None => types.message_with(kind, text, actors),
    }
    .map_err(|why| bad(&format!("\n{why}")))
}

impl Options {
    fn read(mut arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut file = None;
        let mut options = Self {
            file: String::new(),
            messages: Vec::new(),
            kind: 0,
            deadline: Duration::from_secs(1),
            lower_guest: "atto-lower-guest".into(),
            lower_options: Vec::new(),
            files: None,
            files_root: None,
            scopes: FileScopes::default(),
            http: None,
            servers: HttpScopes::default(),
            ca_file: None,
        };
        while let Some(argument) = arguments.next() {
            if argument == "--" {
                options.lower_options = arguments.collect();
                break;
            }
            if !argument.starts_with("--") {
                match file {
                    None => file = Some(argument),
                    Some(_) => options.messages.push(argument),
                }
                continue;
            }
            let (name, scope) = match argument.split_once('=') {
                Some((name, scope)) => (name, Some(scope.to_string())),
                None => (argument.as_str(), None),
            };
            let permission = match name {
                "--allow-read" => Some(&mut options.scopes.allow_read),
                "--allow-write" => Some(&mut options.scopes.allow_write),
                "--deny-read" => Some(&mut options.scopes.deny_read),
                "--deny-write" => Some(&mut options.scopes.deny_write),
                "--allow-net" => Some(&mut options.servers.allow),
                "--deny-net" => Some(&mut options.servers.deny),
                _ => None,
            };
            if let Some(permission) = permission {
                let scope = match scope {
                    None => "*".into(),
                    Some(scope) if scope.is_empty() => return Err(format!("{name}= is empty")),
                    Some(scope) => scope,
                };
                if permission.replace(scope).is_some() {
                    return Err(format!("{name} can be given only once"));
                }
                continue;
            }
            let value = arguments
                .next()
                .ok_or_else(|| format!("{argument} needs a value"))?;
            let number = || {
                value
                    .parse::<u32>()
                    .map_err(|_| format!("bad number for {argument}: {value}"))
            };
            match argument.as_str() {
                "--kind" => options.kind = number()?,
                "--deadline-ms" => options.deadline = Duration::from_millis(number()?.into()),
                "--lower-guest" => options.lower_guest = value,
                "--files" => options.files = Some(number()?),
                "--files-root" => options.files_root = Some(value),
                "--http" => options.http = Some(number()?),
                "--ca-file" => options.ca_file = Some(value),
                _ => return Err(format!("bad option: {argument}")),
            }
        }
        options.file = file.ok_or("no file")?;
        let about_files = options.files_root.is_some() || options.scopes != FileScopes::default();
        if options.files.is_none() && about_files {
            return Err("permissions for files need --files".into());
        }
        let about_servers = options.ca_file.is_some() || options.servers != HttpScopes::default();
        if options.http.is_none() && about_servers {
            return Err("permissions for web servers need --http".into());
        }
        Ok(options)
    }
}

/// A new folder that only this user can enter, because the library in it is loaded into this process.
struct Folder(PathBuf);
impl Folder {
    fn new() -> std::io::Result<Self> {
        let mut attempt = 0;
        loop {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos());
            let name = format!("atto-tenant-run-{}-{now:x}", std::process::id());
            let path = std::env::temp_dir().join(name);
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 100 => {
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds the guest and returns its library and SHA-256, and its types if it has typed messages.
fn build(options: &Options, out: &Path) -> Result<(String, String, Option<ActorTypes>), String> {
    let tool = &options.lower_guest;
    let status = Command::new(tool)
        .arg(&options.file)
        .arg("--out")
        .arg(out)
        .args(&options.lower_options)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("cannot run {tool}: {error}"))?;
    if !status.success() {
        return Err(format!("{} was not built", options.file));
    }
    let manifest = std::fs::read_to_string(out.join("manifest.json"))
        .map_err(|error| format!("no manifest: {error}"))?;
    // The tool writes both values itself, and neither can hold a quote or an escape.
    let field = |name: &str| {
        let after = manifest.split_once(&format!("\"{name}\": \""))?.1;
        Some(after.split_once('"')?.0.to_string())
    };
    let (Some(library), Some(sha256)) = (field("library"), field("sha256")) else {
        return Err("the manifest names no library".into());
    };
    let library = out.join(library);
    let library = library
        .to_str()
        .ok_or("the temporary folder is not UTF-8")?;
    let types = match std::fs::read_to_string(out.join("actors.json")) {
        Ok(actors) => Some(ActorTypes::read(&actors, &sha256).map_err(|why| why.to_string())?),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("cannot read actors.json: {error}")),
    };
    Ok((library.into(), sha256, types))
}

fn describe(types: Option<&ActorTypes>, kind: u32, outcome: Result<Vec<u8>, CallError>) -> String {
    match (outcome, types) {
        (Err(error), _) => error.status.to_string(),
        (Ok(reply), Some(_)) if reply.is_empty() => "empty".into(),
        (Ok(reply), Some(types)) => types
            .reply(kind, &reply)
            .unwrap_or_else(|why| format!("{} bytes: {why}", reply.len())),
        (Ok(reply), None) => match <[u8; 8]>::try_from(reply.as_slice()) {
            Ok(bytes) => i64::from_le_bytes(bytes).to_string(),
            Err(_) => format!("{} bytes", reply.len()),
        },
    }
}

/// Returns whether every message was answered.
fn run(options: &Options) -> Result<bool, Failure> {
    let folder = Folder::new().map_err(|why| refused(format!("no temporary folder: {why}")))?;
    let (library, sha256, types) = build(options, &folder.0).map_err(refused)?;
    let (kind, types) = (options.kind, types.as_ref());
    let host = TenantVmHost::new(1, 1).map_err(refused)?;
    let guest = host
        .load_guest(&library, &sha256, GuestTrust::Reviewed)
        .map_err(refused)?;
    let vm = host
        .open("run", &guest, options.deadline)
        .map_err(refused)?;
    let actor = vm
        .spawn(kind)
        .map_err(|error| refused(format!("no actor {kind}: {error}")))?;
    let service = TenantFiles::new(&host, 1).map_err(refused)?;
    let files = match (options.files, types) {
        (None, _) => None,
        (Some(_), None) => return Err(refused("--files needs an actor with typed messages")),
        (Some(files), Some(types)) => {
            let root = options.files_root.as_deref().unwrap_or(".");
            let root = std::fs::canonicalize(root)
                .map_err(|why| Failure::Arguments(format!("no folder {root}: {why}")))?;
            let grant = FileGrant::new(root, options.scopes.clone());
            Some(
                service
                    .open(&vm, files, types, &grant)
                    .map_err(|why| Failure::Arguments(why.to_string()))?,
            )
        }
    };
    let ca_file = options.ca_file.as_deref().map(Path::new);
    let caller = match options.http {
        None => None,
        Some(_) => Some(
            TenantHttp::new(&host, 1, ca_file)
                .map_err(|why| Failure::Arguments(why.to_string()))?,
        ),
    };
    let http = match (options.http, types, &caller) {
        (Some(http), Some(types), Some(caller)) => Some(
            caller
                .open(&vm, http, types, &HttpGrant::new(options.servers.clone()))
                .map_err(|why| Failure::Arguments(why.to_string()))?,
        ),
        (Some(_), ..) => return Err(refused("--http needs an actor with typed messages")),
        (None, ..) => None,
    };
    let actors: Vec<_> = files.iter().chain(&http).collect();
    let messages = options
        .messages
        .iter()
        .map(|text| message(types, kind, text, &actors))
        .collect::<Result<Vec<_>, _>>()?;
    let mut answered = true;
    for message in &messages {
        let outcome = actor.start(message).wait();
        answered &= outcome.is_ok();
        println!("{}", describe(types, kind, outcome));
        if !actors.is_empty() && !vm.wait_idle(Duration::from_secs(30)) {
            eprintln!("its work is not done after 30 seconds");
            answered = false;
        }
    }
    vm.begin_shutdown();
    let end = vm.wait_closed();
    println!("end: {end}");
    Ok(answered && end == End::None)
}

fn main() -> ExitCode {
    let options = Options::read(std::env::args().skip(1)).map_err(Failure::Arguments);
    match options.and_then(|options| run(&options)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(Failure::Arguments(why)) => {
            eprintln!("{why}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Refused(why)) => {
            eprintln!("REFUSED: {why}");
            ExitCode::from(3)
        }
    }
}
