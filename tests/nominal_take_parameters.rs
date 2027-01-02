//! `take! T x` in a signature: the function becomes the owner, and the call
//! says `take!` too (atto-spec, decision of 2027-01-02).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const ITEMS: &str = "
define class Item as pub let int x; end
define class Box as
  val Item item;
  pub constructor(take! Item item) { self.item = take! item; }
  pub get(): int { return self.item.x; }
end
fnc wrap(take! Item item): Box { return new Box(take! item); }
fnc wrap_named(item: take! Item): Box { return new Box(take! item); }
fnc wrap_next(take! mut Item item): Box { set item.x <- item.x + 1; return new Box(take! item); }
fnc wrap_other(take! rebind Item item): Box { set item <- new Item(item.x + 2); return new Box(take! item); }
fnc wrap_both(take! rebind mut Item item): Box {
  set item.x <- item.x + 1; set item <- new Item(item.x * 2); return new Box(take! item);
}
fnc wrap_both_named(rebind item: take! mut Item): Box {
  set item.x <- item.x + 1; set item <- new Item(item.x * 2); return new Box(take! item);
}
fnc look(take! Item item): int { return item.x; }
";

fn main_with(body: &str) -> String {
    format!("{ITEMS}\npub fnc main(): int {{ let mut Item a = new Item(41); {body} }}")
}

#[track_caller]
fn refuses(source: &str, reason: &str) {
    let error = compile(source).expect_err(source);
    assert!(error.contains(reason), "{source}\n{error}");
}

#[test]
fn the_function_becomes_the_owner() {
    for (call, expected) in [
        ("wrap", 41),
        ("wrap_named", 41),
        ("wrap_next", 42),
        ("wrap_other", 43),
        ("wrap_both", 84),
        ("wrap_both_named", 84),
    ] {
        let body = format!("let Box b = {call}(take! a); return b.get();");
        assert_eq!(run(&main_with(&body)), Some(expected), "{call}");
        let fresh = format!("return {call}(new Item(41)).get() + a.x;");
        assert_eq!(run(&main_with(&fresh)), Some(expected + 41), "{call}");
    }
}

#[test]
fn the_call_says_take_also_when_the_body_only_reads() {
    assert_eq!(run(&main_with("return look(take! a);")), Some(41));
    for call in ["look", "wrap", "wrap_next"] {
        for argument in ["a", "borrow! a"] {
            refuses(
                &main_with(&format!("val kept = {call}({argument}); return 0;")),
                "E_OWNERSHIP: parameter item takes ownership; pass it with take!",
            );
        }
        refuses(
            &main_with(&format!("val kept = {call}(take! a); return a.x;")),
            "E_MOVED",
        );
    }
    refuses(
        &main_with("const view = borrow! a; val n = look(take! a); return view.x;"),
        "E_BORROW",
    );
}

#[test]
fn take_gives_no_right_to_write_or_reassign() {
    for (parameter, body) in [
        ("take! Item item", "set item.x <- 1;"),
        ("take! rebind Item item", "set item.x <- 1;"),
        ("take! Item item", "set item <- new Item(1);"),
        ("take! mut Item item", "set item <- new Item(1);"),
    ] {
        refuses(
            &format!(
                "define class Item as pub let int x; end
                 fnc change({parameter}): void {{ {body} return; }}
                 pub fnc main(): int {{ change(new Item(41)); return 0; }}"
            ),
            "in callable change",
        );
    }
}

#[test]
fn an_interface_and_its_implementation_take_alike() {
    let source = |interface: &str, class: &str, call: &str| {
        format!(
            "{ITEMS}
             pub define interface Sink as accept({interface} item): int; end
             define class Taker implements Sink as
               pub accept({class} item): int {{ return item.x + 1; }}
             end
             fnc send(Sink sink, take! Item item): int {{ return sink.accept({call}); }}
             pub fnc main(): int {{
               let Sink sink = new Taker(); return send(sink, new Item(7));
             }}"
        )
    };
    assert_eq!(
        run(&source("take! Item", "take! Item", "take! item")),
        Some(8)
    );
    refuses(
        &source("take! Item", "take! Item", "item"),
        "E_OWNERSHIP: parameter item takes ownership",
    );
    refuses(
        &source("Item", "take! Item", "item"),
        "interface implementation signature mismatch",
    );
    refuses(
        &source("take! Item", "Item", "take! item"),
        "interface implementation signature mismatch",
    );
}

#[test]
fn a_generic_parameter_takes_objects_and_copies_numbers() {
    let source = |argument: &str| {
        format!(
            "define class Item as pub let int x; end
             define class Holder<T> as let mut Array<T> items = new Array<T>(); end
             pub mtd (Holder<T>) add(take! T item): void {{ self.items.add(take! item); return; }}
             pub mtd (Holder<T>) size(): int {{ return self.items.size; }}
             pub fnc main(): int {{
               let mut Holder<Item> objects = new Holder<Item>();
               let mut Holder<int> numbers = new Holder<int>();
               let mut Item a = new Item(1);
               objects.add({argument}); objects.add(new Item(2)); numbers.add(3);
               return objects.size() * 10 + numbers.size();
             }}"
        )
    };
    assert_eq!(run(&source("take! a")), Some(21));
    refuses(&source("a"), "takes ownership");
}

#[test]
fn what_cannot_be_taken_is_refused() {
    let source = |declaration: &str| {
        format!(
            "define class Item as pub let int x; end {declaration} pub fnc main(): int {{ return 0; }}"
        )
    };
    for (declaration, reason) in [
        ("fnc f(take! int n): int { return n; }", "always a copy"),
        ("fnc f(n: take! bool): bool { return n; }", "always a copy"),
        (
            "fnc f(take! take! Item x): int { return 1; }",
            "E_SIGNATURE",
        ),
        ("fnc f(take! x: Item): int { return 1; }", "E_SIGNATURE"),
        (
            "fnc f(rebind take! Item x): int { return 1; }",
            "E_SIGNATURE",
        ),
        (
            "fnc f((fnc(take! Item) => int) g): int { return 1; }",
            "E_UNSUPPORTED: a function value cannot take ownership",
        ),
    ] {
        refuses(&source(declaration), reason);
    }
    for declaration in [
        "fnc f(Item x): take! Item { return x; }",
        "define class Keeper as val take! Item item; end",
    ] {
        assert!(compile(&source(declaration)).is_err(), "{declaration}");
    }
}

#[test]
fn a_kept_lambda_owns_a_taken_parameter() {
    let source = "
        define class Shelf as pub let int size; end
        fnc adder(take! Shelf shelf): fnc(int) => int { return |int n| -> shelf.size + n; }
        pub fnc main(): int { val f = adder(new Shelf(40)); return f(2); }";
    assert_eq!(run(source), Some(42));
    refuses(
        &source.replace("take! Shelf", "Shelf"),
        "take it as a 'take!' parameter",
    );
}
