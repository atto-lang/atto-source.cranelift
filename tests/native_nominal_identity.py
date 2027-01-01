#!/usr/bin/env python3
"""Execute independently Cranelift-emitted objects against a pinned native record ABI."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

WITNESS = "define class Witness as final int marker = 0; end\n"
TWO = """
    val Shared<Witness> a = share! new Witness();
    val Shared<Witness> b = share! new Witness();
"""
POSITIVES = {
    "identity": WITNESS + """
        fnc same(Shared<Witness> a, Shared<Witness> b): bool {
            return a is b;
        }
        pub fnc main(): int {
            val Shared<Witness> a = share! new Witness();
            val Shared<Witness> b = share! a;
            val Shared<Witness> c = share! new Witness();
            if same(borrow! a, borrow! b) && !same(borrow! a, borrow! c) do return 42; fi
            return 1;
        }
    """,
    "field-identity": WITNESS + """
        define class Decision as
            val Shared<Witness> witness;
            pub same(Shared<Witness> expected): bool {
                return self.witness is expected;
            }
        end
        pub fnc main(): int {
            """ + TWO + """
            val Decision decision = new Decision(share! a);
            if decision.same(borrow! a) && !decision.same(borrow! b) do return 42; fi
            return 1;
        }
    """,
    "move-owner": WITNESS + """
        pub fnc main(): int {
            val Shared<Witness> a = share! new Witness();
            val Shared<Witness> alias = share! a;
            val Shared<Witness> moved = take! a;
            if moved is alias do return 42; fi
            return 1;
        }
    """,
    "share-owner": WITNESS + """
        pub fnc main(): int {
            val Witness a = new Witness();
            val Shared<Witness> shared = share! a;
            val Shared<Witness> alias = share! shared;
            if shared is alias do return 42; fi
            return 1;
        }
    """,
}
MUTABLE = """define class Counter as
    pub let int count = 0;
    pub add(mut self)(int n): void { set self.count <- self.count + n; return; }
end
"""
POSITIVES["mutable-method-loop"] = MUTABLE + """
    fnc bump(mut Counter c): void { c.add(3); return; }
    pub fnc main(): int {
        val c = new Counter();
        let int total = 0;
        for (let int i = 0; i < 7; set i++) {
            c.add(i);
            set total <- total + 2;
        }
        bump(borrow! mut c);
        let int v = total;
        let int v = v + 4;
        const Counter read = c;
        return v + read.count;
    }
"""
POSITIVES["scoped-exclusive-loan"] = MUTABLE + """
    pub fnc main(): int {
        val c = new Counter();
        if true do
            val alias = borrow! mut c;
            alias.add(42);
        fi
        return c.count;
    }
"""

POSITIVES["checked-typed-arrays"] = MUTABLE + """
    pub fnc main(): int {
        val nums = Array.of(1, 2, 3);
        let int sum = 0;
        for (const n of nums) { set sum <- sum + n; }
        val items = new Array<Counter>();
        items.add(new Counter());
        if true do
            val item = borrow! mut items[0];
            item.add(36);
        fi
        val read = items.get(0);
        return sum + read.count;
    }
"""
POSITIVES["multiple-array-regions"] = """
    fnc make(int value): Array<int> { return Array.of(value); }
    pub fnc main(): int {
        val nested = new Array<Array<int>>();
        for (let int i=0; i<130; set i++) { nested.add(make(i)); }
        return nested.get(100).get(0) - nested.get(58).get(0);
    }
"""
POSITIVES["unicode-scalar-length"] = r"""
    pub fnc main(): int {
        val String text = "Aé😀é\u0000\uFFFF";
        if text.length == 7 && text.starts_with("Aé😀") && !text.starts_with("😀") do return 42; fi
        return 0;
    }
"""

POSITIVES["tagged-sum-context"] = """
    fnc maybe(bool yes): Option<int> { if yes do return Some(42); fi return None; }
    fnc checked(bool yes): Result<Option<int>,String> { return yes ? Ok(maybe(true)) : Err("denied"); }
    pub fnc main(): int {
        val accepted = checked(true);
        val rejected = checked(false);
        val missing = maybe(false);
        if accepted.is_ok() && rejected.is_err() && missing.is_none() do
            return checked(true).unwrap().unwrap();
        fi
        return 0;
    }
"""
POSITIVES["bounded-recursive-method"] = """
    define class Counter as
        pub triangular(int n):int { if n == 0 do return 0; fi return n + self.triangular(n-1); }
    end
    pub fnc main():int { val counter = new Counter(); return counter.triangular(8) + 6; }
"""

POSITIVES["explicit-constructor-static"] = """
    define class Product as
        val int amount;
        pub constructor(int amount) { self.amount = amount; }
        static fnc make(int amount): Product { return new Product(amount); }
        pub static fnc twice(int amount): Product { return Product.make(amount * 2); }
        pub amount_value():int {return self.amount;}
    end
    pub fnc main():int { return Product.twice(21).amount_value(); }
"""
POSITIVES["nominal-interface-dispatch"] = """
    define interface Work as result(): int; end
    define class A implements Work as pub result(): int { return 20; } end
    define class B implements Work as pub result(): int { return 22; } end
    pub fnc main():int {
        val values = new Array<Work>();
        values.add(new A()); values.add(new B());
        let int sum = 0;
        for (const item of values) { set sum <- sum + item.result(); }
        return sum;
    }
"""

NEGATIVES = {
    "scalar-identity": "pub fnc main(): int { if 1 is 1 do return 42; fi return 0; }",
    "value-equality": WITNESS + "pub fnc main(): int {" + TWO + "if a eq b do return 42; fi return 0;}",
    "raw-handle": WITNESS + "pub fnc main(): int {" + TWO + "return a + 1;}",
    "implicit-owner": WITNESS + "pub fnc main(): int {" + TWO + "val Shared<Witness> c = a; return 42;}",
    "duplicate-copy": WITNESS + "pub fnc main(): int {" + TWO + "val Shared<Witness> c = copy! a; return 42;}",
    "mutable-payload": "define class Witness as let int marker=0; end\npub fnc main(): int {" + TWO + "return 42;}",
    "mutable-loan": WITNESS + "fnc bad(mut Shared<Witness> a): int {return 42;} pub fnc main(): int {return 0;}",
    "dormant-mutable-payload": "define class Witness as let int marker=0; end\nfnc bad(Shared<Witness> a): int {return 42;} pub fnc main(): int {return 0;}",
    "nominal-mismatch": WITNESS + "define class Other as final int marker=0; end\npub fnc main(): int {" + TWO + "val Shared<Other> c = share! new Other(); if a is c do return 42; fi return 0;}",
    "moved-owner": WITNESS + "pub fnc main(): int {" + TWO + "val Shared<Witness> c = take! a; if c is a do return 42; fi return 0;}",
    "consumed-share-owner": WITNESS + "pub fnc main(): int {val Witness a = new Witness(); val Shared<Witness> shared = share! a; val Shared<Witness> other = share! a; return 42;}",
    "argument-loan-conflict": WITNESS + "fnc check(Shared<Witness> a, rebind Shared<Witness> b):int{return 42;} pub fnc main():int{" + TWO + "return check(borrow! a, take! a);}",
}

NEGATIVES.update({
    "read-formal-write": MUTABLE + "fnc bad(Counter c):void { c.add(1); return; } pub fnc main():int {return 42;}",
    "exclusive-required": MUTABLE + "fnc bump(mut Counter c):void { c.add(1); return; } pub fnc main():int {val c = new Counter(); bump(c); return 42;}",
    "read-alias-conflict": MUTABLE + "pub fnc main():int {val c=new Counter(); const Counter loan=c; c.add(1); return loan.count;}",
    "write-alias-conflict": MUTABLE + "pub fnc main():int {val c=new Counter(); val writer=borrow! mut c; val int n=c.count; writer.add(1); return n;}",
    "readonly-owner-write": MUTABLE + "pub fnc main():int {const Counter c=new Counter(); c.add(1); return 42;}",
    "fixed-rebind": "pub fnc main():int {val int n=1; set n <- 42; return n;}",
})

NEGATIVES.update({
    "array-element-type": "pub fnc main():int {val a = new Array<int>(); a.add(true); return 42;}",
    "array-heterogeneous": "pub fnc main():int {val a = Array.of(1, true); return 42;}",
    "array-live-element-loan": MUTABLE + "pub fnc main():int {val a=new Array<Counter>(); a.add(new Counter()); val loan=a.get(0); a.add(new Counter()); return loan.count;}",
    "array-iterator-mutation": "pub fnc main():int {val a=Array.of(1); for(const n of a){a.add(2);} return 42;}",
    "array-borrowed-element-transfer": MUTABLE + "pub fnc main():int {val a=new Array<Counter>(); val c=new Counter(); a.add(c); return 42;}",
})
NEGATIVES.update({
    "owner-let-readonly": "pub fnc main():int {let Array<int> a=new Array<int>(); a.add(1); return 42;}",
    "unresolved-sum": "pub fnc main():int {val a=Ok(42); return 42;}",
    "sum-wrong-type": "pub fnc main():int {val Option<int> a=Some(true); return 42;}",
    "recursive-routine": "routine f(int n):int {return f(n-1);} pub fnc main():int{return 42;}",
})

NEGATIVES.update({
    "constructor-uninitialized": "define class C as val int x; pub constructor() {} end pub fnc main():int {val c=new C(); return 42;}",
    "constructor-double-initialized": "define class C as val int x; pub constructor(){self.x=1; self.x=2;} end pub fnc main():int {val c=new C(); return 42;}",
    "constructor-private": "define class C as val int x; private constructor(){self.x=1;} end pub fnc main():int {val c=new C(); return 42;}",
    "direct-init-outside-constructor": "define class C as val int x=0; pub bad(mut self)():void {self.x=1;return;} end pub fnc main():int{return 42;}",
    "interface-signature-mismatch": "define interface I as value():int; end define class C implements I as pub value():bool{return true;} end pub fnc main():int{return 42;}",
    "interface-nominal-mismatch": "define interface I as value():int; end define class C as pub value():int{return 42;} end pub fnc main():int {val I v=new C(); return 42;}",
})

POSITIVES.update({
    "dynamic-copy-product": """
        fnc selector(): int { return 1; }
        pub fnc main(): int { const pair = tuple(7, 42); return pair[selector()]; }
    """,
    "checked-array-copy-and-owned-replacement": """
        define class Buffer as
            let mut Array<int> contents = new Array<int>();
            pub append(mut self)(int value): void { self.contents.add(value); return; }
            pub replace(mut self)(rebind Array<int> next): bool {
                set self.contents <- take! next;
                return true;
            }
            pub read(): int { return self.contents.get_copy(0).unwrap_or(-1); }
        end
        pub fnc main(): int {
            val buffer = new Buffer();
            buffer.append(1);
            val staged = Array.of(42);
            if !buffer.replace(take! staged) || buffer.read() != 42 do return 1; fi
            val numbers = Array.of(2);
            if numbers.get_copy(-1).unwrap_or(42) != 42 do return 2; fi
            return buffer.read();
        }
    """,
})

POSITIVES["array-field-replacement-keeps-other-arrays"] = """
    define class Buffer as
        let mut Array<int> contents = new Array<int>();
        pub replace(mut self)(rebind Array<int> next): void { set self.contents <- take! next; return; }
        pub read(): int { return self.contents.get(0); }
    end
    pub fnc main(): int {
        val before = Array.of(1);
        val buffer = new Buffer();
        val other = new Buffer();
        other.replace(Array.of(2));
        for (let int i=0; i<100; set i++) { buffer.replace(Array.of(i)); }
        val after = Array.of(3);
        if before.get(0) != 1 || other.read() != 2 || after.get(0) != 3 do return 1; fi
        return buffer.read() - 57;
    }
"""

FAILURES = {
    "dynamic-product-bounds": "fnc selector():int{return 4;} pub fnc main():int {const pair=tuple(1,2); return pair[selector()];}",
    "array-bounds": "pub fnc main():int {val a=Array.of(1); return a.get(-1);}",
    "sum-unwrap-failure": "pub fnc main():int {val Option<int> a=None; return a.unwrap();}",
    "recursive-depth": "fnc f(int n):int{return f(n+1);} pub fnc main():int{return f(0);}",
    "array-budget": "pub fnc main():int {val outer=new Array<Array<int>>(); for(let int i=0;i<4097;set i++){outer.add(new Array<int>());} return 42;}",
}

HOST = """#include <stdint.h>
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t value = -1;
    return oreslang_nominal_entry_v1(&value) == 0 && value == 42 ? 0 : 1;
}
"""



def write_package_fixture(work):
    """Two import paths to the same resolved class preserve one nominal schema."""
    app, router, wrapper = (work / name for name in ("app", "router", "wrapper"))
    for package in (app, router, wrapper):
        package.mkdir()
    (app / ".atto.pkg.toml").write_text("""
[package]
name = "@acme.demo.app"
version = "1.0.0"
[dependencies]
"@acme.demo.router" = { path = "../router" }
"@acme.demo.wrapper" = { path = "../wrapper" }
""")
    (router / ".atto.pkg.toml").write_text("""
[package]
name = "@acme.demo.router"
version = "1.0.0"
[namespaces]
routing = "routing.atto"
[exports]
routing = "routing"
""")
    (wrapper / ".atto.pkg.toml").write_text("""
[package]
name = "@acme.demo.wrapper"
version = "1.0.0"
[dependencies]
"@acme.demo.router" = { path = "../router" }
[namespaces]
wrapper = "wrapper.atto"
[exports]
wrapper = "wrapper"
""")
    (router / "routing.atto").write_text("""
namespace routing;
define pub module routing as
  pub define class Witness as final int marker=0; end
  pub fnc generation(): Shared<Witness> { return share! new Witness(); }
end
""")
    (wrapper / "wrapper.atto").write_text("""
namespace wrapper;
import module routing from pkg "@acme.demo.router/routing";
define pub module wrapper as
  pub fnc same(Shared<routing.Witness> a, Shared<routing.Witness> b): bool {
    return a is b;
  }
end
""")
    entry = app / "main.atto"
    entry.write_text("""
import module routing from pkg "@acme.demo.router/routing";
import module wrapper from pkg "@acme.demo.wrapper/wrapper";
pub fnc main(): int {
  val Shared<routing.Witness> a = routing.generation();
  val Shared<routing.Witness> b = share! a;
  val Shared<routing.Witness> c = routing.generation();
  if wrapper.same(borrow! a, borrow! b) && !wrapper.same(borrow! a, borrow! c) do return 42; fi
  return 0;
}
""")
    return entry

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--cc", default="cc")
    parser.add_argument("--sanitize", action="store_true")
    args = parser.parse_args()
    compiler = args.compiler.resolve()
    runtime = args.runtime.resolve()
    flags = ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"] if args.sanitize else []
    env = dict(os.environ)
    if args.sanitize:
        leaks = "0" if sys.platform == "darwin" else "1"
        env["ASAN_OPTIONS"] = f"detect_leaks={leaks}:halt_on_error=1:abort_on_error=1"
        env["UBSAN_OPTIONS"] = "halt_on_error=1:abort_on_error=1"
    with tempfile.TemporaryDirectory(prefix="atto-cranelift-nominal-") as temporary:
        work = Path(temporary).resolve()
        host = work / "host.c"
        host.write_text(HOST)
        fixtures = []
        for name, source in (POSITIVES | NEGATIVES | FAILURES).items():
            path = work / f"{name}.atto"
            path.write_text(source)
            fixtures.append((name, path))
        fixtures.append(("package-identity", write_package_fixture(work)))
        for name, path in fixtures:
            result = subprocess.run([compiler, "emit-hosted-nominal-object-v1", path], capture_output=True, timeout=30)
            if name in NEGATIVES:
                assert result.returncode != 0 and not result.stdout, (name, result)
                continue
            assert result.returncode == 0 and result.stdout, (name, result.stderr)
            object_path = path.with_suffix(".o")
            object_path.write_bytes(result.stdout)
            for opt in ("-O0", "-O2"):
                binary = work / f"{name}{opt}"
                active_host = host
                if name in FAILURES:
                    active_host = work / "failure.c"
                    active_host.write_text(HOST.replace("== 0 && value == 42", "!= 0 && value == -1"))
                subprocess.run([args.cc, opt, *flags, "-I", runtime.parent.parent, "-pthread", active_host, object_path, runtime / "NativeRecordRegion.c", runtime / "NativeIntArrayRegion.c", runtime / "NativeStringRegion.c", "-o", binary], check=True, timeout=30)
                guest = subprocess.run([binary], capture_output=True, env=env, timeout=10)
                assert guest.returncode == 0 and not guest.stdout and not guest.stderr, (name, guest)
    print(f"Verified {len(POSITIVES) + 1} native nominal guests at O0/O2 and {len(NEGATIVES)} rejected cases, {len(FAILURES)} checked runtime failures")


if __name__ == "__main__":
    main()
