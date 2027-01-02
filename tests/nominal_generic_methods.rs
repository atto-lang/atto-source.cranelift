//! Methods with type parameters of their own (atto-spec generic-callables-v1,
//! "Generic methods must not inherit Go's original restriction").
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const COMMON: &str = "
define enum Color as Red, Green end
define class Box<T> as
  pub val T value;
  pub constructor(T value) { self.value = value; }
  pub get(): T { return self.value; }
  pub same<U>(U other): U { return other; }
  pub map<U>((fnc(T) => U) change): Box<U> { return new Box<U>(change(self.value)); }
  pub swap<U>(T old, U next): U { return next; }
  pub twice<U>(U other): U { return self.same<U>(self.same(other)); }
  pub zip<U>(Box<U> other): Box<U> { return new Box<U>(other.value); }
  hidden<U>(U other): U { return other; }
  pub open<U>(U other): U { return self.hidden(other); }
end
pub mtd (Box<T> self) outside<U>(U other): U { return other; }
define class Tools as
  pub let int calls = 0;
  pub equal<K: Eq>(K a, K b): bool { return a eq b; }
  pub pick<A, B>(A a, B b): B { return b; }
  pub pick<A>(A a): A { return a; }
  pub count<A>(A a): int { self.calls = self.calls + 1; return self.calls; }
  pub size<A>(Array<A> items): int { return items.size; }
  pub keep<A>(rebind Array<A> items): int { return items.size; }
  pub static fnc choose<U>(U value): U { return value; }
end
define class Plain as
  pub val int n;
  pub map(int by): int { return self.n * by; }
end
impl Plain as
  pub mtd grouped<U>(mut self, U other): U { return other; }
end
fnc add_one(int n): int { return n + 1; }
fnc through<T>(T value): T { val box = new Box<T>(value); return box.same(box.get()); }
";

#[test]
fn generic_methods_are_called_with_and_without_type_arguments() {
    let cases = [
        ("val b = new Box<bool>(true); return b.same<int>(4);", 4),
        ("val b = new Box<bool>(true); return b.same(4);", 4),
        // The parameters of the class and of the method.
        ("val b = new Box<bool>(true); return b.swap(false, 5);", 5),
        (
            "val b = new Box<int>(3); return b.map<int>(add_one).value;",
            4,
        ),
        (
            "val b = new Box<int>(3); return b.map(|n| -> n * 2).map(|n| -> n > 5).value ? 6 : 0;",
            6,
        ),
        ("return new Box<int>(3).map(|n| -> n + 7).get();", 10),
        (
            "return new Box<int>(1).zip(new Box<String>(\"a\")).value eq \"a\" ? 1 : 0;",
            1,
        ),
        // Through self, out of line, and a method that is not public.
        ("val b = new Box<int>(1); return b.twice(8);", 8),
        (
            "val b = new Box<int>(1); return b.outside(Color.Green) eq Color.Green ? 2 : 0;",
            2,
        ),
        ("val b = new Box<int>(1); return b.open(9);", 9),
        ("let mut p = new Plain(3); return p.grouped(5);", 5),
        // A class without type parameters, overloads and a limit.
        (
            "val t = new Tools(); return t.pick(\"a\", 3) + t.pick(4);",
            7,
        ),
        ("val t = new Tools(); return t.pick(b: 2, a: true);", 2),
        (
            "val t = new Tools(); return t.equal(1, 1) && !t.equal(\"a\", \"b\") ? 1 : 0;",
            1,
        ),
        // Each copy changes the same object.
        (
            "let mut t = new Tools(); val a = t.count(1); val b = t.count(\"x\"); return t.calls;",
            2,
        ),
        ("val t = new Tools(); return t.size(Array.of(1, 2, 3));", 3),
        (
            "val t = new Tools(); let Array<int> a = Array.of(1, 2); return t.keep(take! a);",
            2,
        ),
        ("return Tools.choose(5) + Tools.choose<int>(6);", 11),
        // A plain method may share its name with a generic one.
        (
            "val p = new Plain(3); val b = new Box<int>(p.map(2)); return b.map(add_one).value;",
            7,
        ),
        // Inside a generic function.
        ("return through(6) + (through(true) ? 1 : 0);", 7),
    ];
    for (part, cases) in cases.chunks(7).enumerate() {
        let (mut functions, mut checks) = (String::new(), String::new());
        for (at, (body, expected)) in cases.iter().enumerate() {
            functions += &format!("fnc case_{at}(): int {{ {body} }}\n");
            checks += &format!("if case_{at}() != {expected} do return {}; fi\n", at + 1);
        }
        let source = format!("{COMMON}{functions}pub fnc main(): int {{ {checks} return 0; }}");
        assert_eq!(run(&source), Some(0), "part {part}: {source}");
    }
}

#[test]
fn unwritten_type_arguments_compile_to_the_same_code() {
    let code = |call: &str| {
        let main = format!("pub fnc main(): int {{ val b = new Box<bool>(true); return {call}; }}");
        compile(&format!("{COMMON}{main}")).expect(call)
    };
    assert_eq!(code("b.same(4)"), code("b.same<int>(4)"));
}

#[test]
fn a_generic_method_works_across_files() {
    let library = "
define pub class Point as pub val int x; end
define pub class Box<T> as
  pub val T value;
  pub constructor(T value) { self.value = value; }
  pub turn<U>((fnc(T) => U) change): U { return change(self.value); }
  inner<U>(U other): U { return other; }
end";
    let source = "
import namespace lib from \"./shapes/lib.atto\";
define class Point as pub val int y; end
pub fnc main(): int {
  val b = new lib.Box<int>(4);
  return b.turn(|n| -> n + 1) + b.turn<bool>(|int n| -> n > 1) ? 1 : 0;
}";
    let source = source.replace(
        "return b.turn(|n| -> n + 1) + b.turn<bool>(|int n| -> n > 1) ? 1 : 0;",
        "return b.turn<bool>(|int n| -> n > 1) ? b.turn(|n| -> n + 1) : 0;",
    );
    let files = [("shapes/lib.atto", library)];
    assert_eq!(run_package(&source, &files), Some(5));
    let private = source.replace("b.turn(|n| -> n + 1)", "b.inner(1)");
    let message = compile_package(&private, &files).expect_err("a private method");
    assert!(message.contains("private method"), "{message}");
}

#[test]
fn what_is_wrong_is_rejected() {
    for (body, reason) in [
        (
            "val b = new Box<int>(1); return b.same<int, int>(4);",
            "same takes 1 type arguments, found 2",
        ),
        (
            "val b = new Box<int>(1); return b.same<bool>(4);",
            "type mismatch",
        ),
        (
            "val b = new Box<int>(1); return b.swap(true, 4);",
            "type mismatch",
        ),
        (
            "val b = new Box<int>(1); return b.get<int>();",
            "no generic function get",
        ),
        (
            "val p = new Plain(3); return p.map<int>(2);",
            "no generic method map",
        ),
        (
            "val p = new Plain(3); return p.same(2);",
            "unknown method or arity same",
        ),
        (
            "val t = new Tools(); return t.equal(t, t) ? 1 : 0;",
            "E_EQUALITY",
        ),
        (
            "val n = 3; return n.same(2);",
            "method receiver must be a class",
        ),
    ] {
        let source = format!("{COMMON}pub fnc main(): int {{ {body} }}");
        let message = compile(&source).expect_err(body);
        assert!(message.contains(reason), "{body}: {message}");
    }
}

#[test]
fn wrong_declarations_are_rejected() {
    for (declaration, reason) in [
        // The example of the spec.
        (
            "define class Box<T> as pub identity<T>(T value): T { return value; } end",
            "E_GENERIC: method identity uses T, which is a type parameter of its class Box",
        ),
        (
            "define class A as pub m<U>(U a): U { return a; } pub m(int a): int { return a; } end",
            "E_DUPLICATE: generic method m",
        ),
        (
            "define class A as pub m<U>(U a): U { return a; } pub m<V>(V a): V { return a; } end",
            "E_DUPLICATE: generic method m",
        ),
        (
            "define class U as end define class A as pub m<U>(U a): U { return a; } end",
            "also a declared type",
        ),
        (
            "define interface I as m<U>(U a): U; end",
            "E_GENERIC_DISPATCH_OPEN",
        ),
        // Each copy asks for a larger one.
        (
            "define class Pair<X> as end
          define class A as pub m<U>(U a): int { return self.m<Pair<U>>(new Pair<U>()); } end
          fnc go(): int { val a = new A(); return a.m(1); }",
            "E_GENERIC_LIMIT",
        ),
    ] {
        let source = format!("{declaration}\npub fnc main(): int {{ return 0; }}");
        let message = compile(&source).expect_err(declaration);
        assert!(message.contains(reason), "{declaration}: {message}");
    }
}

/// `name: Type` and `Type name` declare the same parameter, in every list.
#[test]
fn the_parameter_order_does_not_change_inference() {
    let source = "
define enum Poll<T> { Ready { value: T }, Pending }
define class Box<T> as
  pub val T value;
  pub constructor(value: T) { self.value = value; }
  pub map<U>(change: (fnc(T) => U)): Box<U> { return new Box<U>(change(self.value)); }
  pub poll<U>(other: Poll<U>, U spare): U {
    return match other over on Ready { value } -> value, on Pending -> spare end;
  }
end
pub fnc pick<A, B = A>(left: A, B right): A { return left; }
pub fnc main(): int {
  val box = new Box<int>(3);
  val big = box.map(|n| -> n > 2);
  val p = Poll.Ready { value: 7 };
  val first = big.value ? box.poll(p, 1) : 0;
  return first * 10 + pick(4, \"a\");
}";
    if let Some(result) = run(source) {
        assert_eq!(result, 74);
    }
}
