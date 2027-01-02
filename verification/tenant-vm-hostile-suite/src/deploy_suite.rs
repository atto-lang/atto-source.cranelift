//! `atto deploy` for tenants, from Rust. The guests are those of `upgrade_suite.rs`. This suite is the process, its customers
//! and the operator. What the core does in every case is tested in atto-source.llvm.
use atto_tenancy::{
    ActorTypes, DeployEndpoint, DeployStore, Error, GuestTrust, Status, TenantActor, TenantDeploy,
    TenantGuest, TenantLimits, TenantVm, TenantVmHost,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::{fs::DirBuilderExt, net::UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const CART: u32 = 0;

struct Program {
    library: String,
    sha256: String,
    types: ActorTypes,
}
impl Program {
    fn read(guests: &Path, name: &str) -> Self {
        let folder = std::fs::canonicalize(guests.join(name)).expect(name);
        let read = |file: &str| std::fs::read_to_string(folder.join(file)).expect(file);
        let manifest = read("manifest.json");
        let field = |name: &str| {
            let start = format!("\"{name}\": \"");
            let after = manifest.split_once(&start).expect("manifest field").1;
            after.split_once('"').expect("manifest value").0.to_owned()
        };
        let library = folder.join(field("library"));
        let sha256 = field("sha256");
        Self {
            library: library.to_str().expect("the path is not UTF-8").to_owned(),
            types: ActorTypes::read(&read("actors.json"), &sha256).expect("actors.json"),
            sha256,
        }
    }
    fn load(&self, host: &TenantVmHost) -> TenantGuest {
        host.load_guest(&self.library, &self.sha256, GuestTrust::Reviewed)
            .expect("the guest was refused")
    }
}

struct Customer<'a> {
    cart: TenantActor,
    _vm: TenantVm,
    types: &'a ActorTypes,
}
impl<'a> Customer<'a> {
    fn open(deploy: &TenantDeploy, name: &str, types: &'a ActorTypes) -> Self {
        let limits = TenantLimits {
            restart_budget: 1000,
            restart_backoff_ms: 0,
            ..TenantLimits::default()
        };
        let vm = deploy.open("shop", name, &limits).expect("open");
        let cart = vm.spawn(CART).expect("spawn");
        let init = types.arguments(CART, "[100]").expect("arguments");
        cart.start(&init).wait().expect("the first message");
        Self {
            cart,
            _vm: vm,
            types,
        }
    }
    /// None if its code failed. The newer version fails if the count is negative.
    fn add(&self, count: i32) -> Option<i64> {
        let json = format!("{{\"item\": \"\", \"count\": {count}}}");
        let message = self.types.message(CART, &json).expect("a message");
        match self.cart.start(&message).wait() {
            Ok(frame) => {
                let reply = self.types.reply(CART, &frame).expect("a reply");
                let after = reply.split_once("\"count\":").expect("a count").1;
                Some(after.split_once(',').expect("a count").0.parse().unwrap())
            }
            Err(error) => {
                assert_eq!(error.status, Status::ActorRestarted);
                None
            }
        }
    }
    /// The newer version adds 1000 each time.
    fn is_newer(&self) -> bool {
        let before = self.add(0).expect("a reply");
        match self.add(0).expect("a reply") - before {
            0 => false,
            1000 => true,
            other => panic!("added {other}"),
        }
    }
}

/// The `atto-deploy` command, as far as this suite needs it.
struct Operator(PathBuf);
type Fields = HashMap<String, String>;
impl Operator {
    fn ask(&self, request: &str) -> Fields {
        let mut stream = UnixStream::connect(&self.0).expect("the socket");
        writeln!(stream, "atto-deploy-control/1\t{request}").expect("a request");
        let mut text = String::new();
        stream.read_to_string(&mut text).expect("an answer");
        let mut lines = text.strip_suffix("end\n").expect("all of it").lines();
        let first = lines.next().expect("a status").rsplit('\t').next().unwrap();
        let rest = lines.map(|line| line.split_once('\t').expect("a field"));
        std::iter::once(("status", first))
            .chain(rest)
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }
    fn inspect(&self) -> Fields {
        self.ask("inspect")
    }
    fn change(&self, verb: &str, rest: &str) -> Fields {
        let id = self.ask("issue\tshop")["operation"].replacen(':', "\t", 1);
        let epoch = &self.inspect()["epoch"];
        self.ask(&format!("{verb}\tshop\t{id}\t{epoch}{rest}"))
    }
    fn stage(&self, program: &Program) -> Fields {
        self.change(
            "stage",
            &format!("\t{}\t{}", program.sha256, program.library),
        )
    }
    fn canary(&self, program: &Program, meanwhile: impl Fn()) -> Fields {
        assert_eq!(self.stage(program)["status"], "OK");
        let started = self.change("canary-start", "\t2000,10000\t30,60000,0");
        assert_eq!(started["status"], "OK");
        loop {
            let now = self.inspect();
            if now["canary"] != "running" && now["canary"] != "rolling-back" {
                return now;
            }
            meanwhile();
        }
    }
}

/// A process that runs until `work` ends. It starts on the older version, unless another was promoted.
fn process(
    directory: &Path,
    shop: &Program,
    work: impl FnOnce(&TenantVmHost, &TenantDeploy, &Operator),
) {
    let host = TenantVmHost::new(4, 100).expect("no host");
    let socket = directory.join("socket");
    let store = DeployStore {
        directory: directory.join("store"),
        build: "one".into(),
    };
    let endpoint = DeployEndpoint::Socket(socket.clone());
    let deploy = TenantDeploy::new(&host, &endpoint, Some(&store)).expect("no endpoint");
    assert_eq!(deploy.offer("shop", &shop.load(&host)), Ok(None));
    let stop = AtomicBool::new(false);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                assert!(deploy.poll(Duration::from_millis(50)));
            }
        });
        struct Stop<'a>(&'a AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed); // also if `work` panics
            }
        }
        let _stop = Stop(&stop);
        work(&host, &deploy, &Operator(socket.clone()));
    });
    let customer = Customer::open(&deploy, "last", &shop.types);
    drop((deploy, host));
    assert!(!socket.exists());
    customer.add(0).expect("it goes on without the endpoint");
}

fn main() {
    let guests = PathBuf::from(std::env::args().nth(1).expect("usage: LOWERED_GUESTS"));
    let read = |name| Program::read(&guests, name);
    let (shop, next) = (read("atto_typed_shop"), read("atto_typed_shop_next"));
    let other_state = read("atto_typed_shop_state");
    let directory = PathBuf::from(format!("/tmp/atto-rust-deploy-{}", std::process::id()));
    let private = |path: &Path| std::fs::DirBuilder::new().mode(0o700).create(path);
    private(&directory).expect("a directory");
    private(&directory.join("store")).expect("a store");

    process(&directory, &shop, |host, deploy, operator| {
        let open = |i: i32| Customer::open(deploy, &format!("customer-{i}"), &shop.types);
        let mut customers: Vec<_> = (0..40).map(open).collect();
        let newer = |customers: &[Customer]| customers.iter().filter(|c| c.is_newer()).count();

        let again = DeployEndpoint::Socket(operator.0.clone());
        let Err(Error::DeployRefused(why)) = TenantDeploy::new(host, &again, None) else {
            panic!("two endpoints with one socket");
        };
        assert!(!why.is_empty());
        let taken = deploy.offer("shop", &shop.load(host));
        assert!(matches!(taken, Err(Error::DeployRefused(_))), "{taken:?}");
        let unknown = deploy.open("other", "x", &TenantLimits::default());
        assert!(matches!(
            unknown,
            Err(Error::Refused(Status::InvalidArgument))
        ));
        let refused = operator.stage(&other_state);
        assert_eq!(refused["status"], "INCOMPATIBLE");
        assert!(refused["reason"].contains("keeps its state in another form"));

        // By hand. Tenants that come later are treated like the others.
        assert_eq!(operator.stage(&next)["status"], "OK");
        assert_eq!(newer(&customers), 0);
        let moved = operator.change("traffic", "\t3000");
        let some = newer(&customers);
        assert!(some > 2 && some < 25, "{some}");
        assert_eq!(moved["on_candidate"], some.to_string());
        customers.extend((40..60).map(open));
        let on_candidate = operator.inspect()["on_candidate"].clone();
        assert_eq!(on_candidate, newer(&customers).to_string());
        assert_eq!(operator.change("traffic", "\t0")["status"], "OK");
        assert_eq!(newer(&customers), 0);
        assert_eq!(operator.change("abort", "")["status"], "OK");

        // A canary that fails, and one that does not.
        let all_add = |count| {
            for customer in &customers {
                customer.add(count);
            }
        };
        let end = operator.canary(&next, || all_add(-1));
        assert_eq!((&*end["canary"], &*end["stable"]), ("rolled-back", "host"));
        assert_eq!(newer(&customers), 0);
        let end = operator.canary(&next, || all_add(1));
        assert_eq!(
            (&*end["canary"], &end["stable"]),
            ("promoted", &next.sha256)
        );
        assert_eq!(newer(&customers), customers.len());
    });
    process(&directory, &shop, |_, deploy, operator| {
        let customer = Customer::open(deploy, "customer-1", &shop.types);
        assert!(customer.is_newer(), "the promoted version was forgotten");
        assert_eq!(operator.inspect()["unconfirmed_starts"], "1");
        assert!(deploy.started());
        assert!(!operator.inspect().contains_key("unconfirmed_starts"));
    });
    std::fs::remove_dir_all(&directory).expect("clean up");
    println!("DEPLOY_SUITE_PASS");
}
