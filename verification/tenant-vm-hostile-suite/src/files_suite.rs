//! Tenants that read and write files, run from Rust. The guests are `copier.atto` and `copier_waits.atto` of
//! `tests/tenant-vm/lowered/typed` in atto-source.llvm: they copy a file, and where they cannot read it, they write the
//! reason instead. The first sends messages to the file service, and the second waits with `await`. What the service itself
//! refuses is tested there.
use atto_tenancy::{
    ActorTypes, Error, FileGrant, FileScopes, GuestTrust, Status, TenantActor, TenantFiles,
    TenantGuest, TenantVm, TenantVmHost,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILES: u32 = 0;
const COPIER: u32 = 1;

struct Suite {
    host: TenantVmHost,
    files: TenantFiles,
    guest: TenantGuest,
    types: ActorTypes,
    folder: PathBuf,
    /// Whether the guest is the one that waits. It has the service after its own actors, and no arguments.
    waits: bool,
}

struct Tenant<'a> {
    suite: &'a Suite,
    vm: TenantVm,
    files: TenantActor,
    copier: TenantActor,
}

fn scopes(allow_read: &str, allow_write: &str) -> FileScopes {
    FileScopes {
        allow_read: Some(allow_read.into()),
        allow_write: Some(allow_write.into()),
        ..FileScopes::default()
    }
}

impl Suite {
    fn load(guests: &Path, waits: bool) -> Self {
        let guests = guests.join(if waits {
            "atto_typed_copier_waits"
        } else {
            "atto_typed_copier"
        });
        let host = TenantVmHost::new(4, 100).expect("no host");
        let read = |name: &str| std::fs::read_to_string(guests.join(name)).expect(name);
        let manifest = read("manifest.json");
        let field = |name: &str| {
            let start = format!("\"{name}\": \"");
            let after = manifest.split_once(&start).expect("manifest field").1;
            after.split_once('"').expect("manifest value").0
        };
        let library = guests.join(field("library"));
        let library = library.to_str().expect("the path is not UTF-8");
        let sha256 = field("sha256");
        let guest = host
            .load_guest(library, sha256, GuestTrust::Reviewed)
            .expect("the guest was refused");
        let types = ActorTypes::read(&read("actors.json"), sha256).expect("actors.json");
        let files = TenantFiles::new(&host, 2).expect("no file service");
        // Not in /tmp, which is a link on macOS.
        let here = std::env::current_dir().expect("the current folder");
        let folder = here.join(format!("files-suite-{}", std::process::id()));
        std::fs::create_dir(&folder).expect("create a folder");
        Self {
            host,
            files,
            guest,
            types,
            folder,
            waits,
        }
    }

    /// The numbers of the service and of the copier.
    fn kinds(&self) -> (u32, u32) {
        if self.waits {
            (COPIER, FILES)
        } else {
            (FILES, COPIER)
        }
    }

    /// A new folder with `in/a.txt`, which holds its name, and an empty folder `out`.
    fn root(&self, name: &str) -> PathBuf {
        let root = self.folder.join(name);
        std::fs::create_dir_all(root.join("in")).expect("create a folder");
        std::fs::create_dir_all(root.join("out")).expect("create a folder");
        std::fs::write(root.join("in/a.txt"), name).expect("write a file");
        root
    }

    fn open(&self, name: &str) -> TenantVm {
        let deadline = Duration::from_secs(5);
        self.host.open(name, &self.guest, deadline).expect("open")
    }

    fn tenant(&self, name: &str, grant: &FileGrant) -> Tenant<'_> {
        let vm = self.open(name);
        let (service, copier) = self.kinds();
        let files = self
            .files
            .open(&vm, service, &self.types, grant)
            .expect("the grant was refused");
        let copier = vm.spawn(copier).expect("spawn");
        if !self.waits {
            let init = self
                .types
                .arguments_with(COPIER, "[{\"ActorRef\": 0}]", &[&files])
                .expect("arguments");
            copier.call(&init, &mut []).expect("the first message");
        }
        Tenant {
            suite: self,
            vm,
            files,
            copier,
        }
    }
}

impl Tenant<'_> {
    /// What the copy holds afterwards, or `-` if there is none.
    fn copy(&self, root: &Path, from: &str) -> String {
        let to = root.join("out/copy.txt");
        let _ = std::fs::remove_file(&to);
        let json = format!("{{\"source\": \"{from}\", \"to\": \"out/copy.txt\"}}");
        let (_, copier) = self.suite.kinds();
        let message = self.suite.types.message(copier, &json).expect("message");
        self.copier.call(&message, &mut []).expect("the copier");
        assert!(self.vm.wait_idle(Duration::from_secs(10)), "it goes on");
        std::fs::read_to_string(to).unwrap_or_else(|_| "-".into())
    }
}

/// That each permission lands in the field with its name.
fn permissions(suite: &Suite) {
    let root = suite.root("one");
    let all = FileGrant::new(&root, scopes("*", "*"));
    let tenant = suite.tenant("all", &all);
    assert_eq!(tenant.copy(&root, "in/a.txt"), "one");
    assert_eq!(tenant.copy(&root, "in/none.txt"), "not_found");
    assert_eq!(tenant.copy(&root, "../one/in/a.txt"), "invalid_path");
    assert_eq!(tenant.files.stop(), Status::Ok);
    assert_eq!(tenant.copy(&root, "in/a.txt"), "-");

    let none = FileGrant::new(&root, FileScopes::default());
    assert_eq!(suite.tenant("none", &none).copy(&root, "in/a.txt"), "-");
    let few = FileGrant {
        max_written_bytes: 2,
        ..all.clone()
    };
    assert_eq!(suite.tenant("few", &few).copy(&root, "in/a.txt"), "-");

    let less = [
        (scopes("in", "out"), "one"),
        (scopes("out", "*"), "permission_denied"),
        (scopes("*", "in"), "-"),
        (
            FileScopes {
                deny_read: Some("in".into()),
                ..scopes("*", "*")
            },
            "permission_denied",
        ),
        (
            FileScopes {
                deny_write: Some("out".into()),
                ..scopes("*", "*")
            },
            "-",
        ),
    ];
    for (i, (scopes, want)) in less.iter().enumerate() {
        for ceiling in 0..6 {
            let mut grant = all.clone();
            *[
                &mut grant.host,
                &mut grant.artifact,
                &mut grant.launch,
                &mut grant.tenant,
                &mut grant.actor,
                &mut grant.delegation,
            ][ceiling] = scopes.clone();
            let tenant = suite.tenant(&format!("less.{i}.{ceiling}"), &grant);
            let got = tenant.copy(&root, "in/a.txt");
            assert_eq!(&got, want, "ceiling {ceiling} with {scopes:?}");
        }
    }
}

fn refusals(suite: &Suite) {
    let root = suite.root("refusals");
    let vm = suite.open("refusals");
    let refused = |kind, root: &Path, scopes| {
        let grant = FileGrant::new(root, scopes);
        match suite.files.open(&vm, kind, &suite.types, &grant) {
            Err(Error::GrantRefused(why)) => why,
            Err(error) => panic!("{error:?}"),
            Ok(_) => panic!("{grant:?} was allowed"),
        }
    };
    let all = || scopes("*", "*");
    let nul = refused(FILES, &root, scopes("in\0", "*"));
    assert_eq!(nul, "a text holds a NUL");
    let wrong = refused(FILES, &root, scopes("..", "*"));
    assert!(wrong.ends_with("is not valid: Invalid argument"), "{wrong}");
    let missing = refused(FILES, &root.join("none"), all());
    assert!(missing.contains("No such file"), "{missing}");
    assert_eq!(
        refused(COPIER, &root, all()),
        "Copier does not receive ReadText"
    );
    let arguments = "[{\"ActorRef\": 0}]";
    let nobody = suite.types.arguments_with(COPIER, arguments, &[]);
    let why = nobody.expect_err("an actor that is not there").to_string();
    assert_eq!(why, "init[0]: there is no target 0");
    let copier = vm.spawn(COPIER).expect("spawn");
    let other = suite.types.arguments_with(COPIER, arguments, &[&copier]);
    let why = other.expect_err("an actor of another kind").to_string();
    assert!(why.contains("target 0 is a Copier"), "{why}");
    vm.kill();
    vm.wait_closed();
    assert!(vm.wait_idle(Duration::ZERO));
    let ended = suite
        .files
        .open(&vm, FILES, &suite.types, &FileGrant::new(&root, all()));
    assert!(matches!(ended, Err(Error::Refused(_))));
}

fn many_at_once(suite: &Suite) {
    std::thread::scope(|scope| {
        for number in 0..20 {
            scope.spawn(move || {
                let name = format!("many.{number}");
                let root = suite.root(&name);
                let tenant = suite.tenant(&name, &FileGrant::new(&root, scopes("in", "out")));
                for _ in 0..20 {
                    assert_eq!(tenant.copy(&root, "in/a.txt"), name);
                }
            });
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 2, "usage: GUESTS_FOLDER");
    for waits in [false, true] {
        let suite = Suite::load(Path::new(&args[1]), waits);
        permissions(&suite);
        if !waits {
            refusals(&suite);
        }
        many_at_once(&suite);
        std::fs::remove_dir_all(&suite.folder).expect("remove the folder");
    }
    println!("FILES_SUITE_PASS");
}
