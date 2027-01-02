//! Hot upgrade of a running tenant, from Rust. The guests are versions of `shop.atto` of `tests/tenant-vm/lowered/typed`
//! in atto-source.llvm. What the core does in every case is tested there.
use atto_tenancy::{
    ActorTypes, CallError, GuestTrust, Status, TenantActor, TenantGuest, TenantVmHost,
    UpgradeRefused, Upgraded,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const CART: u32 = 0;
const PATIENCE: Duration = Duration::from_secs(20);

fn load(host: &TenantVmHost, guests: &Path, name: &str) -> (TenantGuest, ActorTypes) {
    let folder = guests.join(name);
    let read = |file: &str| std::fs::read_to_string(folder.join(file)).expect(file);
    let manifest = read("manifest.json");
    let field = |name: &str| {
        let start = format!("\"{name}\": \"");
        let after = manifest.split_once(&start).expect("manifest field").1;
        after.split_once('"').expect("manifest value").0
    };
    let library = folder.join(field("library"));
    let library = library.to_str().expect("the path is not UTF-8");
    let guest = host
        .load_guest(library, field("sha256"), GuestTrust::Reviewed)
        .expect("the guest was refused");
    let types = ActorTypes::read(&read("actors.json"), field("sha256")).expect("actors.json");
    (guest, types)
}

fn main() {
    let guests = PathBuf::from(std::env::args().nth(1).expect("usage: LOWERED_GUESTS"));
    let host = TenantVmHost::new(4, 8).expect("no host");
    let (shop, types) = load(&host, &guests, "atto_typed_shop");
    let (next, _) = load(&host, &guests, "atto_typed_shop_next");
    let (other_state, _) = load(&host, &guests, "atto_typed_shop_state");
    let (other_message, other_types) = load(&host, &guests, "atto_typed_shop_message");

    let add = |item: &str, count: i32| {
        let json = format!("{{\"item\": \"{item}\", \"count\": {count}}}");
        types.message(CART, &json).expect("a message")
    };
    let text = |outcome: Result<Vec<u8>, CallError>| match outcome {
        Ok(frame) => types.reply(CART, &frame).expect("a reply"),
        Err(error) => error.status.to_string(),
    };
    let ask =
        |cart: &TenantActor, item: &str, count: i32| text(cart.start(&add(item, count)).wait());
    let open = |name: &str| {
        let vm = host
            .open(name, &shop, Duration::from_secs(5))
            .expect("open");
        let cart = vm.spawn(CART).expect("spawn");
        let init = types.arguments(CART, "[100]").expect("arguments");
        cart.start(&init).wait().expect("the first message");
        (vm, cart)
    };
    let (vm, cart) = open("shop");
    let (_neighbour, other_cart) = open("neighbour");
    assert_eq!(
        ask(&cart, "tea", 2),
        r#"{"kinds":2,"count":102,"last":"tea"}"#
    );

    let refused = |status| {
        Err(UpgradeRefused {
            status,
            kind: Some(CART),
        })
    };
    assert_eq!(
        vm.upgrade(&other_state, PATIENCE),
        refused(Status::StateChanged)
    );
    assert_eq!(ask(&cart, "", 0), r#"{"kinds":3,"count":102,"last":"tea"}"#);

    let upgraded = |code_generation| {
        Ok(Upgraded {
            code_generation,
            switched: 1,
            left: 0,
        })
    };
    assert_eq!(vm.upgrade(&next, PATIENCE), upgraded(2));
    drop(next); // the tenant keeps what it runs
    assert_eq!(
        ask(&cart, "jam", 1),
        r#"{"kinds":4,"count":1103,"last":"teajam"}"#
    );
    assert_eq!(ask(&cart, "no", -1), "ActorRestarted");
    assert_eq!(
        ask(&cart, "", 0),
        r#"{"kinds":5,"count":2103,"last":"teajam"}"#
    );

    // Back, with messages on their way.
    let sent: Vec<_> = (0..50).map(|_| cart.start(&add("", 1))).collect();
    assert_eq!(vm.upgrade(&shop, PATIENCE), upgraded(3));
    for turn in sent {
        turn.wait().expect("a message was lost");
    }
    let end = ask(&cart, "", 0);
    assert!(end.starts_with(r#"{"kinds":56,"#), "{end}");

    // A version with another Add. The old code finishes the old ones, and then only new ones are taken.
    let sent: Vec<_> = (0..50).map(|_| cart.start(&add("", 1))).collect();
    assert_eq!(vm.upgrade(&other_message, PATIENCE), upgraded(4));
    for turn in sent {
        turn.wait().expect("an old message was lost");
    }
    assert_eq!(ask(&cart, "", 0), "InterfaceChanged");
    let gift = r#"{"gift": true, "item": "", "count": 0}"#;
    let gift = other_types.message(CART, gift).expect("a message");
    let end = text(cart.start(&gift).wait());
    assert!(end.starts_with(r#"{"kinds":107,"#), "{end}");

    // Another tenant still has the code it was opened with.
    assert_eq!(
        ask(&other_cart, "tea", 2),
        r#"{"kinds":2,"count":102,"last":"tea"}"#
    );

    vm.kill();
    vm.wait_closed();
    let gone = vm
        .upgrade(&shop, PATIENCE)
        .expect_err("the tenant has ended");
    assert_eq!(gone.kind, None);
    println!("UPGRADE_SUITE_PASS");
}
