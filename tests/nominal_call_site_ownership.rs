//! `mut` and `rebind` parameters: the call says `borrow!` or `take!`, and the
//! body decides whether a loan is enough. Accepted programs are linked and run.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const ITEMS: &str = "
define class Item as pub let int x; end
define class Box as
  val Item item;
  pub constructor(rebind Item item) { self.item = take! item; }
  pub get(): int { return self.item.x; }
end
fnc wrap(rebind Item item): Box { return new Box(take! item); }
fnc wrap_next(mut Item item): Box { set item.x <- item.x + 1; return new Box(take! item); }
fnc look(rebind Item item): int { return item.x; }
fnc bump(mut Item item): void { set item.x <- item.x + 1; return; }
fnc both(rebind mut Item item): int { set item.x <- item.x + 5; return item.x; }
fnc give(rebind Item item): Item { return take! item; }
fnc pass(mut Item item): Box { return wrap(take! item); }
fnc plain(Item item): int { return item.x; }
";

fn main_with(body: &str) -> String {
    format!("{ITEMS}\npub fnc main(): int {{ let mut Item a = new Item(41); {body} }}")
}

#[track_caller]
fn returns(body: &str, expected: i64) {
    assert_eq!(run(&main_with(body)), Some(expected), "{body}");
}

#[track_caller]
fn refuses(source: &str, reason: &str) {
    let error = compile(source).expect_err(source);
    assert!(error.contains(reason), "{source}\n{error}");
}

#[test]
fn a_parameter_that_keeps_its_value_needs_a_transfer() {
    returns("let Box b = wrap(take! a); return b.get();", 41);
    returns("let Box b = wrap_next(take! a); return b.get();", 42);
    returns("let Item b = give(take! a); return b.x;", 41);
    returns("let Box b = pass(take! a); return b.get();", 41);
    returns("return wrap(new Item(3)).get() + a.x;", 44);
    for call in ["wrap", "wrap_next", "give", "pass"] {
        for argument in ["a", "borrow! a"] {
            refuses(
                &main_with(&format!("val kept = {call}({argument}); return 0;")),
                "E_OWNERSHIP: the body keeps parameter item",
            );
        }
        refuses(
            &main_with(&format!("val kept = {call}(take! a); return a.x;")),
            "E_MOVED",
        );
    }
}

#[test]
fn none_is_a_fresh_value_and_needs_no_transfer() {
    let source = |body: &str| {
        format!(
            "fnc keep(rebind Option<int> x): Option<int> {{ return take! x; }}
             fnc size(Option<int> x): int {{
               match x over on Some(v) -> {{ return v; }} on None -> {{ return 1; }} end
             }}
             pub fnc main(): int {{ {body} }}"
        )
    };
    for (body, expected) in [
        ("return size(keep(None));", 1),
        ("return size(keep(Some(7)));", 7),
        (
            "val Option<int> a = Some(7); return size(keep(take! a));",
            7,
        ),
    ] {
        assert_eq!(run(&source(body)), Some(expected), "{body}");
    }
    refuses(
        &source("val Option<int> a = None; return size(keep(a));"),
        "E_OWNERSHIP: the body keeps parameter x",
    );
}

#[test]
fn a_parameter_that_only_borrows_accepts_both() {
    returns("return look(a) + look(borrow! a) + a.x;", 123);
    returns("return look(take! a);", 41);
    returns("bump(borrow! a); return a.x;", 42);
    returns("bump(take! a); return 7;", 7);
    returns("val n = both(borrow! a); return n * 100 + a.x;", 4646);
    returns("return both(take! a) + both(new Item(1));", 52);
    // The transfer ends the caller's use, although the body only borrows.
    for call in ["look", "bump", "both"] {
        refuses(
            &main_with(&format!("{call}(take! a); return a.x;")),
            "E_MOVED",
        );
    }
    // Writing still needs an explicit loan.
    refuses(&main_with("bump(a); return a.x;"), "E_BORROW_MUT_REQUIRED");
}

#[test]
fn the_markers_grant_nothing_else() {
    refuses(
        &main_with("return plain(take! a);"),
        "declare the parameter mut or rebind",
    );
    // `rebind` alone gives no right to write, however the value arrives.
    for argument in ["a", "borrow! a", "take! a"] {
        refuses(
            &format!(
                "define class Item as pub let int x; end
                 fnc write(rebind Item item): void {{ set item.x <- 1; return; }}
                 pub fnc main(): int {{
                   let mut Item a = new Item(41); write({argument}); return 0;
                 }}"
            ),
            "in callable write",
        );
    }
    // A transfer cannot launder a loan, nor leave another loan behind.
    refuses(
        "define class Item as pub let int x; end
         fnc give(rebind Item item): Item { return take! item; }
         fnc leak(Item item): Item { return give(take! item); }
         pub fnc main(): int { return 0; }",
        "E_BORROW",
    );
    refuses(
        &main_with("const view = borrow! a; bump(take! a); return view.x;"),
        "E_BORROW",
    );
    // An operator is not part of a rebind parameter.
    for written in ["rebind take! Item item", "rebind borrow! Item item"] {
        refuses(
            &format!(
                "define class Item as pub let int x; end
                 fnc f({written}): int {{ return item.x; }}
                 pub fnc main(): int {{ return 0; }}"
            ),
            "belongs at the call",
        );
    }
}

#[test]
fn each_parameter_is_decided_on_its_own() {
    let source = |arguments: &str, after: &str| {
        format!(
            "{ITEMS}
             fnc merge(mut Item kept, mut Item used, rebind Item seen): Box {{
               set used.x <- used.x + seen.x;
               set kept.x <- kept.x + used.x;
               return new Box(take! kept);
             }}
             pub fnc main(): int {{
               let mut Item a = new Item(1);
               let mut Item b = new Item(10);
               let mut Item c = new Item(100);
               let Box made = merge({arguments});
               return made.get() {after};
             }}"
        )
    };
    assert_eq!(
        run(&source("take! a, borrow! b, c", "* 1000 + b.x + c.x")),
        Some(111_210)
    );
    assert_eq!(run(&source("take! a, take! b, take! c", "")), Some(111));
    refuses(
        &source("borrow! a, borrow! b, c", ""),
        "keeps parameter kept",
    );
    refuses(&source("take! a, take! b, c", "+ b.x"), "E_MOVED");
    refuses(
        &source("take! a, borrow! b, b", ""),
        "read conflicts with exclusive object loan",
    );
}

#[test]
fn a_rebind_scalar_is_a_local_copy() {
    let source = "
        fnc count(rebind int n, int by): int {
          for (let int i = 0; i < 3; set i <- i + 1) { set n <- n + by; }
          return n;
        }
        pub fnc main(): int { let int k = 4; return count(k, 2) * 10 + k; }";
    assert_eq!(run(source), Some(104));
    refuses(&source.replace("rebind int", "int"), "rebindable");
    // `rebind` stays usable as a name.
    assert_eq!(
        run("fnc same(int rebind): int { return rebind; } pub fnc main(): int { return same(6); }"),
        Some(6)
    );
    assert_eq!(
        run("define class rebind as pub val int x; end
             fnc read(rebind r): int { return r.x; }
             pub fnc main(): int { val r = new rebind(8); return read(r); }"),
        Some(8)
    );
}

#[test]
fn an_interface_parameter_says_what_the_call_must_do() {
    let source = |declared: &str, body: &str, call: &str| {
        format!(
            "{ITEMS}
             pub define interface Sink as accept({declared} item): int; end
             define class Taker implements Sink as
               pub accept({declared} item): int {{ {body} }}
             end
             fnc send(Sink sink, mut Item item): int {{ return sink.accept({call}); }}
             pub fnc main(): int {{
               let Sink sink = new Taker(); return send(sink, new Item(7));
             }}"
        )
    };
    let keeps = "val Box b = new Box(take! item); return b.get();";
    let reads = "return item.x + 1;";
    // Nothing shows whether an implementation keeps a `rebind` parameter.
    assert_eq!(run(&source("rebind Item", keeps, "take! item")), Some(7));
    assert_eq!(run(&source("rebind Item", reads, "take! item")), Some(8));
    refuses(
        &source("rebind Item", reads, "item"),
        "E_OWNERSHIP: through an interface, rebind parameter item always receives the value; pass it with take!",
    );
    // `mut` can be lent, so no implementation may keep it.
    assert_eq!(run(&source("mut Item", reads, "borrow! item")), Some(8));
    assert_eq!(run(&source("mut Item", reads, "take! item")), Some(8));
    refuses(
        &source("mut Item", keeps, "take! item"),
        "interface implementation signature mismatch",
    );
}

#[test]
fn a_child_interface_repeats_the_same_ownership() {
    let source = |child: &str| {
        format!(
            "{ITEMS}
             pub define interface Sink as accept(mut Item item): int; end
             pub define interface Wide extends Sink as accept({child} item): int; end
             define class Taker implements Wide as
               pub accept(mut Item item): int {{ return item.x + 1; }}
             end
             fnc send(Wide sink, mut Item item): int {{ return sink.accept(take! item); }}
             pub fnc main(): int {{
               let Wide sink = new Taker(); return send(sink, new Item(7));
             }}"
        )
    };
    assert_eq!(run(&source("mut Item")), Some(8));
    for child in ["Item", "rebind Item", "rebind mut Item"] {
        refuses(&source(child), "two different signatures");
    }
}

#[test]
fn generic_copies_and_methods_follow_the_same_rule() {
    let source = |argument: &str| {
        format!(
            "define class Item as pub let int x; end
             define class Holder<T> as let mut Array<T> items = new Array<T>(); end
             pub mtd (Holder<T>) add(rebind T item): void {{ self.items.add(take! item); return; }}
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
    refuses(&source("a"), "keeps parameter item");
}

#[test]
fn a_transfer_may_cross_a_suspension_and_a_write_loan_may_not() {
    let source = |argument: &str| {
        format!(
            "define class Item as pub let int x; end
             susp fnc later(mut Item item): int {{
               await process.sleep_async(1);
               set item.x <- item.x + 1;
               return item.x;
             }}
             pub susp fnc main(): int {{
               let mut Item a = new Item(41);
               return await later({argument});
             }}"
        )
    };
    let transferred = compile(&source("take! a"));
    assert!(transferred.is_ok(), "{transferred:?}");
    assert!(compile(&source("borrow! a")).is_err());
}

#[test]
fn a_transferred_argument_is_passed_like_an_owned_one() {
    // The callee may still be suspended when its caller returns, so a transfer
    // must not become a loan of the caller's frame. The object is the same
    // whichever way the parameter accepts ownership.
    let source = |parameter: &str| {
        format!(
            "define class Item as pub let int x; end
             susp fnc later({parameter} item): int {{
               await process.sleep_async(1);
               return item.x;
             }}
             pub susp fnc main(): int {{
               let mut Item a = new Item(41); val n = await later(take! a); return n;
             }}"
        )
    };
    let owned = compile(&source("rebind Item")).unwrap();
    for parameter in ["mut Item", "rebind mut Item"] {
        assert!(compile(&source(parameter)).unwrap() == owned, "{parameter}");
    }
}

#[test]
fn keeping_the_value_on_one_path_is_keeping_it() {
    let source = |call: &str| {
        format!(
            "{ITEMS}
             fnc maybe(rebind Item item, bool keep): int {{
               if keep do val Box b = new Box(take! item); return b.get(); fi
               return item.x + 1;
             }}
             pub fnc main(): int {{ let mut Item a = new Item(41); return maybe({call}, false); }}"
        )
    };
    assert_eq!(run(&source("take! a")), Some(42));
    refuses(&source("a"), "E_OWNERSHIP");
}

#[test]
fn a_body_that_fails_both_ways_reports_its_own_error() {
    refuses(
        "define class Item as pub let int x; end
         fnc twice(mut Item item): Item { val b = take! item; return take! item; }
         pub fnc main(): int { return 0; }",
        "in callable twice",
    );
}

#[test]
fn a_missing_method_is_reported_when_a_body_calls_it() {
    refuses(
        "define class Item as pub let int x; end
         define interface Sink as accept(mut Item item): int; end
         define class Empty implements Sink as pub let int n; end
         fnc send(mut Sink sink, mut Item item): int { return sink.accept(take! item); }
         pub fnc main(): int { return 0; }",
        "missing interface implementation accept",
    );
}

#[test]
fn a_signature_names_the_form_to_write_instead_of_an_operator() {
    let source = |parameter: &str| {
        format!(
            "define class Item as pub let int x; end
             fnc f({parameter}): int {{ return 1; }}
             pub fnc main(): int {{ return 0; }}"
        )
    };
    for (operator, instead) in [
        ("borrow!", "write 'T x'"),
        ("borrow! mut", "write 'mut T x'"),
        ("take!", "write 'rebind T x'"),
        ("move!", "write 'rebind T x'"),
        ("share!", "write 'Shared<T> x'"),
        ("copy!", "write 'T x' and copy at the call"),
        ("copy!!", "write 'T x' and copy at the call"),
    ] {
        for parameter in [
            format!("{operator} Item item"),
            format!("{operator} item: Item"),
            format!("item: {operator} Item"),
            format!("int first, {operator} Item item"),
        ] {
            refuses(&source(&parameter), instead);
            refuses(&source(&parameter), "E_SIGNATURE");
        }
    }
    // Methods, constructors and a scalar parameter follow the same rule.
    for declaration in [
        "define class Keeper as val int n; pub constructor(take! int n) { self.n = n; } end",
        "define class Reader as val int n; pub read(self, borrow! Item item): int { return 1; } end",
        "fnc scalar(take! int n): int { return n; }",
        "fnc generic<T>(take! T value): int { return 1; }",
    ] {
        refuses(
            &format!(
                "define class Item as pub let int x; end {declaration} pub fnc main(): int {{ return 0; }}"
            ),
            "E_SIGNATURE",
        );
    }
}
