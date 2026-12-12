#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Public host API only. Compile the real modules as an independent library.
printf '#[path = "%s/src/layout.rs"] pub mod layout;\n#[path = "%s/src/owner_storage_v1.rs"] pub mod owner_storage_v1;\n' "$root" "$root" > "$tmp/lib.rs"
rustc --edition=2024 --crate-name owner_proof --crate-type rlib -D warnings "$tmp/lib.rs" -o "$tmp/libowner_proof.rlib"
cat > "$tmp/setup.rs" <<'RS'
use owner_proof::layout::{AddressWidth, LayoutMode, ScalarField};
use owner_proof::owner_storage_v1::{Field, OwnerStorage, Row, Schema, Value};
fn owner() -> (OwnerStorage, Row) {
    let schema = Schema { nominal: "Pair".into(), exported: false, fields: vec![
        Field { name: "x".into(), kind: ScalarField::I64, mutable: true },
    ] };
    let mut a = OwnerStorage::new(schema, 2, LayoutMode::Soa, AddressWidth::Bits64).unwrap();
    let row = a.append(1, 0, &[Value::I64(11)]).unwrap();
    (a, row)
}
RS
compile() {
  rustc --edition=2024 --extern "owner_proof=$tmp/libowner_proof.rlib" "$tmp/case.rs" -o "$tmp/case" 2>"$tmp/err"
}
positive() {
  cat "$tmp/setup.rs" > "$tmp/case.rs"
  printf '%s\n' 'fn main() { let (mut a,r) = owner(); let mut w=a.write_lease(r,0).unwrap(); w.write(Value::I64(42)).unwrap(); assert_eq!(a.read_lease(r,0).unwrap().read(),Value::I64(42)); }' >> "$tmp/case.rs"
  compile || { cat "$tmp/err"; exit 1; }
  "$tmp/case"
}
negative() {
  local name="$1" code="$2" body="$3"
  cat "$tmp/setup.rs" > "$tmp/case.rs"
  printf '%s\n' "$body" >> "$tmp/case.rs"
  if compile; then echo "UNSAFE_PROGRAM_ACCEPTED $name"; exit 1; fi
  grep -Fq "$code" "$tmp/err" || { cat "$tmp/err"; exit 1; }
  echo "BORROW_CONTROL_DENIED $name $code"
}
positive
negative append_while_read E0502 'fn main() { let (mut a,r)=owner(); let l=a.read_lease(r,0).unwrap(); let _=a.append(2,1,&[Value::I64(8)]); let _=l.read(); }'
negative write_while_read E0502 'fn main() { let (mut a,r)=owner(); let l=a.read_lease(r,0).unwrap(); let _=a.write_lease(r,0); let _=l.read(); }'
negative overlapping_writers E0499 'fn main() { let (mut a,r)=owner(); let l=a.write_lease(r,0).unwrap(); let _=a.write_lease(r,0); let _=l.read(); }'
negative owner_drop_while_read E0505 'fn main() { let (a,r)=owner(); let l=a.read_lease(r,0).unwrap(); drop(a); let _=l.read(); }'
negative escaping_local_lease E0515 "fn escape() -> owner_proof::owner_storage_v1::ReadLease<'static> { let (a,r)=owner(); a.read_lease(r,0).unwrap() } fn main() {}"
negative cross_thread_lease E0277 'fn main() { let (a,r)=owner(); let l=a.read_lease(r,0).unwrap(); std::thread::scope(|s| { s.spawn(move || l.read()); }); }'
negative zeroed_append_while_read E0502 'fn main() { let (mut a,r)=owner(); let l=a.read_lease(r,0).unwrap(); let _=a.append_zeroed_row(2,1); let _=l.read(); }'
negative finish_scope_while_read E0505 'fn main() { let (mut a,r)=owner(); let (scope,c)=a.open_scope(); let l=scope.read_lease(r,0).unwrap(); c.cancel(); scope.finish(); let _=l.read(); }'
negative cross_thread_scope E0277 'fn main() { let (mut a,_)=owner(); let (scope,_)=a.open_scope(); std::thread::scope(|s| { s.spawn(move || scope.finish()); }); }'
negative finish_parent_while_child E0505 'fn main() { let (mut a,r)=owner(); let (mut parent,_)=a.open_scope(); let (child,_)=parent.open_child().unwrap(); parent.finish(); let _=child.read_lease(r,0); }'
negative parent_access_while_child E0502 'fn main() { let (mut a,r)=owner(); let (mut parent,_)=a.open_scope(); let (child,_)=parent.open_child().unwrap(); let _=parent.read_lease(r,0); child.finish(); }'
echo OWNER_STORAGE_BORROW_CHECK_PASS positive=1 negative=11
