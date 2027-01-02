# Hostile tenant suite, from Rust

Runs the shared attack table from `atto-source.llvm` (`tests/tenant-vm/hostile-suite`) against the shared
tenant-VM core, through this repository's host library (`native/tenancy`), and then checks what that library
promises. The rules of the attacks are in that folder's README.

```sh
cmake -S LLVM/tools/tenant-vm -B core && cmake --build core            # libtenantvm
# LLVM/tests/tenant-vm lowers the guest, to lowered/hostile_bounds
TENANT_VM_LIB_DIR=$PWD/core cargo run --release -- GUEST SHA256 CASES_TSV
```

`src/atto_suite.rs` runs the compiled `.atto` actors of `tests/tenant-vm/atto-suite` in the same way, and has to get the answers in
its `cases.tsv`. GUESTS is the folder that holds `atto_counter` and the others:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin atto-suite -- GUESTS ATTO_CASES_TSV
```

Passing does not admit untrusted tenants to this backend. That also needs the Spectre tests and an outside
security review.

## One command

`native/tenancy` also builds `atto-tenant-run`. It compiles an `.atto` file, starts one of its actors in a tenant VM inside
its own process, sends it the messages and prints the answers. It needs `atto-lower-guest` and `oreslang-llvmc` from
`atto-source.llvm`, and wabt and clang, in `PATH`:

```sh
cd native/tenancy && TENANT_VM_LIB_DIR=CORE cargo run --release --bin atto-tenant-run -- counter.atto 5 7 -2
```

`check-run-command.sh` in `tests/tenant-vm/atto-suite` of `atto-source.llvm` runs all shared cases through it.

If the actor takes typed messages, they are JSON. `init:` comes before the actor's arguments. These guests need
`atto-nominal-wasm` from `atto-source.rs`:

```sh
atto-tenant-run shop.atto 'init:[10]' '{"item":"tea","count":2}' -- --typed-compiler atto-nominal-wasm
```

`atto-suite` runs `typed-cases.tsv` in the same way as `cases.tsv`.

## Files

A tenant reaches only the files that its host grants. `TenantFiles` in `native/tenancy` does that, and `atto-tenant-run` has
`--files` and the permissions. This copies `in/a.txt` with the guest `copier.atto` from `tests/tenant-vm/lowered/typed`:

```sh
atto-tenant-run --kind 1 --files 0 --allow-read=in --allow-write=out copier.atto 'init:[{"ActorRef": 0}]' \
  '{"source":"in/a.txt","to":"out/a.txt"}' -- --typed-compiler atto-nominal-wasm --scratch-bytes 131072
```

`files-suite` checks it with the same guest. It makes a folder in the current one, and removes it if all is well:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin files-suite -- GUESTS
```

## Web servers

`TenantHttp` is the same for web servers, and `atto-tenant-run` has `--http` and `--allow-net`. This gets a page and posts
it elsewhere, with the guest `relay.atto`:

```sh
atto-tenant-run --kind 1 --http 0 --allow-net=example.com,localhost relay.atto 'init:[{"ActorRef": 0}]' \
  '{"source":"https://example.com/","to":"http://localhost:8000/"}' -- --typed-compiler atto-nominal-wasm --scratch-bytes 131072
```

`http-suite` checks it with the same guest, and with servers of its own on 127.0.0.1:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin http-suite -- GUESTS
```

## New code for a tenant that runs

`TenantVm::upgrade` gives the actors of a running tenant the code of another guest. They keep their references, their
waiting messages and their state. Both guests have to be built with an `atto-nominal-wasm` that names the state of each
actor, and the core refuses a guest whose messages or state have another form.

`upgrade-suite` checks it with versions of `shop.atto` that the core's own tests build:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin upgrade-suite -- GUESTS
```

## `atto deploy` for tenants

`TenantDeploy` lets an operator do the same from outside, with the `atto-deploy` command: some tenants first, all of them
later, and back if the new code fails. Offer each program once, open its tenants through the `TenantDeploy`, and keep a
thread in `TenantDeploy::poll`. `docs/ATTO_DEPLOY_CONTROL_V1.md` in `atto-source.llvm` describes the commands.

`deploy-suite` checks it with the same guests as `upgrade-suite`, and is the operator itself:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin deploy-suite -- GUESTS
```

## What runs beside a guest

Two hardware threads of one core share its caches, so what runs on one can measure the other. On Linux 5.14 and later the system
can keep the second one idle while a guest runs. `TenantVmHost::with_core_scheduling` asks for that, and `beside_guests` says what it got. It costs throughput, so it is off by default. In a virtual machine the
hypervisor has to do the same, or other machines can still run there.

A processor also remembers where branches went, and that can steer what it runs ahead of time for the next tenant. `TenantVmHost::with_protection`
asks it to forget that between two tenants, and `predictors` says what the host got. This needs Linux with a small
[kernel module](https://github.com/atto-lang/atto-source.llvm/blob/main/tools/tenant-vm/kernel/README.md), and a free core for each
carrier. It is one layer of several, and untrusted guests stay refused.

## AttoAssembly, experimental

`atto-suite` also runs `tests/tenant-vm/assembly/cases.tsv`, with a guest that `atto-lower-assembly` of `atto-source.llvm` made from
AttoAssembly programs. That tool writes the same folder as `atto-lower-guest`, so this library needs nothing else to load it.
AttoAssembly is not an approved format for untrusted code. Load such guests only as reviewed ones:

```sh
TENANT_VM_LIB_DIR=$PWD/core cargo run --release --bin atto-suite -- GUESTS ASSEMBLY_CASES_TSV
```
