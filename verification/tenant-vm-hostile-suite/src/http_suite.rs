//! Tenants that call web servers, run from Rust. The guests are `relay.atto` and `relay_waits.atto` of
//! `tests/tenant-vm/lowered/typed` in atto-source.llvm: they get a page and tell another server, and where they cannot get
//! it, they tell the reason instead. The first sends messages to the web service, and the second waits with
//! `await http.get`.
//! Both servers are here. What the service itself refuses, and TLS, is tested there.
use atto_tenancy::{
    ActorTypes, Error, GuestTrust, HttpGrant, HttpScopes, Status, TenantActor, TenantGuest,
    TenantHttp, TenantVm, TenantVmHost,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `/page/NAME` is a page that says NAME, and what is posted to `/seen/NAME` is kept. A guest that waits can only get
/// pages, so it asks for `/seen/NAME?WHAT`, with `-` for a space.
struct Server {
    port: u16,
    seen: Arc<Mutex<HashMap<String, String>>>,
}

fn serve(mut stream: TcpStream, seen: &Mutex<HashMap<String, String>>) -> std::io::Result<()> {
    let (mut request, mut bytes) = (Vec::new(), [0; 4096]);
    let (head, body) = loop {
        let count = stream.read(&mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        request.extend_from_slice(&bytes[..count]);
        if request[0] == 0x16 {
            return Ok(()); // TLS, which this server has not
        }
        let text = String::from_utf8_lossy(&request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "));
        if body.len() >= length.map_or(0, |length| length.parse().expect("a length")) {
            break (head.to_string(), body.to_string());
        }
    };
    let path = head.split(' ').nth(1).unwrap_or_default();
    let page = match (path.strip_prefix("/page/"), path.strip_prefix("/seen/")) {
        (Some(name), _) => name,
        (_, Some(name)) => {
            let (name, said) = match name.split_once('?') {
                Some((name, said)) => (name, said.replace('-', " ")),
                None => (name, body),
            };
            seen.lock().expect("lock").insert(name.into(), said);
            ""
        }
        _ if path == "/never" => {
            let _ = stream.read(&mut bytes); // until the caller hangs up
            return Ok(());
        }
        _ => "no such page",
    };
    let answer = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{page}",
        page.len()
    );
    stream.write_all(answer.as_bytes())
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let port = listener.local_addr().expect("address").port();
        let seen = Arc::<Mutex<HashMap<String, String>>>::default();
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let kept = kept.clone();
                std::thread::spawn(move || serve(stream, &kept));
            }
        });
        Self { port, seen }
    }
    fn at(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

struct Suite {
    /// Whether the guest is the one that waits. It has the service after its own actors, and no arguments.
    waits: bool,
    host: TenantVmHost,
    http: TenantHttp,
    guest: TenantGuest,
    types: ActorTypes,
    server: Server,
}

struct Tenant<'a> {
    suite: &'a Suite,
    name: String,
    vm: TenantVm,
    http: TenantActor,
    relayer: TenantActor,
}

fn scopes(allow: &str) -> HttpScopes {
    HttpScopes {
        allow: Some(allow.into()),
        deny: None,
    }
}

impl Suite {
    fn load(guests: &Path, waits: bool) -> Self {
        let host = TenantVmHost::new(4, 100).expect("no host");
        let folder = guests.join(if waits {
            "atto_typed_relay_waits"
        } else {
            "atto_typed_relay"
        });
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).expect(name);
        let manifest = read("manifest.json");
        let field = |name: &str| {
            let start = format!("\"{name}\": \"");
            let after = manifest.split_once(&start).expect("manifest field").1;
            after.split_once('"').expect("manifest value").0
        };
        let library = folder.join(field("library"));
        let library = library.to_str().expect("the path is not UTF-8");
        let sha256 = field("sha256");
        let guest = host
            .load_guest(library, sha256, GuestTrust::Reviewed)
            .expect("the guest was refused");
        let types = ActorTypes::read(&read("actors.json"), sha256).expect("actors.json");
        let http = TenantHttp::new(&host, 2, None).expect("no HTTP service");
        Self {
            waits,
            host,
            http,
            guest,
            types,
            server: Server::start(),
        }
    }

    fn http_kind(&self) -> u32 {
        u32::from(self.waits)
    }
    fn relayer_kind(&self) -> u32 {
        1 - self.http_kind()
    }

    fn open(&self, name: &str) -> TenantVm {
        let deadline = Duration::from_secs(5);
        self.host.open(name, &self.guest, deadline).expect("open")
    }

    fn tenant(&self, name: &str, grant: &HttpGrant) -> Tenant<'_> {
        let vm = self.open(name);
        let http = self
            .http
            .open(&vm, self.http_kind(), &self.types, grant)
            .expect("the grant was refused");
        let relayer = vm.spawn(self.relayer_kind()).expect("spawn");
        if !self.waits {
            let init = self
                .types
                .arguments_with(self.relayer_kind(), "[{\"ActorRef\": 0}]", &[&http])
                .expect("arguments");
            relayer.call(&init, &mut []).expect("the first message");
        }
        Tenant {
            suite: self,
            name: name.into(),
            vm,
            http,
            relayer,
        }
    }
}

impl Tenant<'_> {
    /// What the server then got, or `-` if nothing.
    fn relay(&self, from: &str) -> String {
        let server = &self.suite.server;
        let to = server.at(&format!("/seen/{}", self.name));
        let json = format!("{{\"source\": \"{from}\", \"to\": \"{to}\"}}");
        let message = self
            .suite
            .types
            .message(self.suite.relayer_kind(), &json)
            .expect("message");
        self.relayer.call(&message, &mut []).expect("the relayer");
        assert!(self.vm.wait_idle(Duration::from_secs(20)), "it goes on");
        let got = server.seen.lock().expect("lock").remove(&self.name);
        got.unwrap_or_else(|| "-".into())
    }
}

/// That each permission lands in the field with its name.
fn permissions(suite: &Suite) {
    let page = suite.server.at("/page/hello");
    let all = HttpGrant::new(scopes("127.0.0.1"));
    let tenant = suite.tenant("all", &all);
    assert_eq!(tenant.relay(&page), "200 hello");
    assert_eq!(tenant.relay("http://10.0.0.1/"), "permission_denied");
    assert_eq!(tenant.relay("ftp://127.0.0.1/"), "invalid_request");
    assert!(TenantHttp::has_tls(), "the core was built without TLS");
    let tls = page.replace("http://", "https://").replace("/page/", "/");
    assert_eq!(tenant.relay(&tls), "tls"); // the server has none
    assert_eq!(tenant.http.stop(), Status::Ok);
    assert_eq!(tenant.relay(&page), "-");

    let none = HttpGrant::new(HttpScopes::default());
    assert_eq!(suite.tenant("none", &none).relay(&page), "-");
    let hasty = HttpGrant {
        timeout: Duration::from_millis(200),
        ..all.clone()
    };
    let never = suite.server.at("/never");
    assert_eq!(suite.tenant("hasty", &hasty).relay(&never), "timeout");
    let small = HttpGrant {
        max_body_bytes: 4,
        ..all.clone()
    };
    let tenant = suite.tenant("small", &small);
    assert_eq!(tenant.relay(&page), "resource_limit");
    assert_eq!(tenant.relay(&suite.server.at("/page/four")), "200 four");

    let denied = HttpScopes {
        deny: Some("127.0.0.1".into()),
        ..scopes("127.0.0.1")
    };
    let port = suite.server.port;
    let less = [
        (scopes(&format!("a.com,127.0.0.1:{port}")), "200 hello"),
        (scopes("*"), "-"), // public servers only
        (scopes("127.0.0.1:1"), "-"),
        (HttpScopes::default(), "-"),
        (denied, "-"),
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
            let got = suite
                .tenant(&format!("less.{i}.{ceiling}"), &grant)
                .relay(&page);
            assert_eq!(&got, want, "ceiling {ceiling} with {scopes:?}");
        }
    }
}

fn refusals(suite: &Suite) {
    let vm = suite.open("refusals");
    let refused = |kind, grant: HttpGrant| match suite.http.open(&vm, kind, &suite.types, &grant) {
        Err(Error::GrantRefused(why)) => why,
        Err(error) => panic!("{error:?}"),
        Ok(_) => panic!("{grant:?} was allowed"),
    };
    let (http, relayer) = (suite.http_kind(), suite.relayer_kind());
    let nul = refused(http, HttpGrant::new(scopes("a.com\0.b.com")));
    assert_eq!(nul, "a text holds a NUL");
    let wrong = refused(http, HttpGrant::new(scopes("a.com,http://b.com")));
    assert_eq!(wrong, "\"http://b.com\" is no host, address or *");
    let other = refused(relayer, HttpGrant::new(scopes("*")));
    assert!(other.contains("HttpCall"), "{other}");
    let never = HttpGrant {
        timeout: Duration::ZERO,
        ..HttpGrant::new(scopes("*"))
    };
    assert_eq!(refused(http, never), "the grant allows no call at all");
    let missing = TenantHttp::new(&suite.host, 1, Some(Path::new("/none.pem")));
    assert!(matches!(missing.err(), Some(Error::GrantRefused(_))));
    vm.kill();
    vm.wait_closed();
    let grant = HttpGrant::new(scopes("*"));
    let ended = suite.http.open(&vm, http, &suite.types, &grant);
    assert!(matches!(ended, Err(Error::Refused(_))));
}

fn many_at_once(suite: &Suite) {
    std::thread::scope(|scope| {
        for number in 0..20 {
            scope.spawn(move || {
                let name = format!("many.{number}");
                let tenant = suite.tenant(&name, &HttpGrant::new(scopes("127.0.0.1")));
                let page = suite.server.at(&format!("/page/{name}"));
                for _ in 0..20 {
                    assert_eq!(tenant.relay(&page), format!("200 {name}"));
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
    }
    println!("HTTP_SUITE_PASS");
}
