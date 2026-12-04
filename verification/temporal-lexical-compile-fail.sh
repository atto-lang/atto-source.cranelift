#!/usr/bin/env bash
set -euo pipefail
edition="${1:?rust edition}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# A successful same-module control proves compiler/toolchain and dependencies
# work before any negative is counted. No generated artifacts in source tree.
cat > "$tmp/prefix" <<EOF
#[path="$root/src/actor_slab_heap.rs"] mod actor_slab_heap;
#[path="$root/src/actor_slab_temporal_heap.rs"] mod actor_slab_temporal_heap;
use actor_slab_heap::{Config,ScopedHandle32};
use actor_slab_temporal_heap::{TemporalHeap,Mode,LoanView};
EOF
make_case(){
    cat "$tmp/prefix" > "$tmp/case.rs"
    cat >> "$tmp/case.rs"
}
make_case <<'EOF'
fn main(){
 let mut c=Config::new(65536,65536); c.commit_granule=4096;c.handle_capacity=2;c.handle_generation_bits=2;
 let h=TemporalHeap::new(c,2,2).unwrap();let t=h.allocate(4).unwrap();
 h.with_loan(&t,Mode::Write,|mut v|{v.write(0,42).unwrap();assert_eq!(v.read(0).unwrap(),42);}).unwrap();
 assert_eq!(h.counts().unwrap(),(true,1,0));
}
EOF
rustc --edition="$edition" -Awarnings "$tmp/case.rs" -o "$tmp/control"
"$tmp/control"
fail(){
    local name="$1" pattern="$2"
    if rustc --edition="$edition" -Awarnings "$tmp/case.rs" -o "$tmp/$name" >"$tmp/$name.log" 2>&1; then
        echo "unexpected admission $name"; exit 1
    fi
    test ! -e "$tmp/$name"
    grep -E "$pattern" "$tmp/$name.log"
    echo "LEXICAL_COMPILE_FAIL_PASS $name"
}
make_case <<'EOF'
fn escape(h:&TemporalHeap,t:&ScopedHandle32)->LoanView<'static>{
 h.with_loan(t,Mode::Read,|v|v).unwrap()
}
fn main(){}
EOF
fail returned_view 'lifetime may not live long enough|borrowed data escapes'
make_case <<'EOF'
fn escape(h:&TemporalHeap,t:&ScopedHandle32){
 let mut saved=None;
 h.with_loan(t,Mode::Read,|v|saved=Some(v)).unwrap();
 drop(saved);
}
fn main(){}
EOF
fail stored_view 'E0521|borrowed data escapes'
make_case <<'EOF'
fn escape(h:&TemporalHeap,t:&ScopedHandle32){
 h.with_loan(t,Mode::Read,|v|std::thread::spawn(move || v.read(0))).unwrap();
}
fn main(){}
EOF
fail detached_thread 'E0521|borrowed data escapes|lifetime may not live long enough'
make_case <<'EOF'
fn escape(h:&TemporalHeap,t:&ScopedHandle32){
 h.with_loan(t,Mode::Read,|v|{let _owned=v.lease;}).unwrap();
}
fn main(){}
EOF
fail private_lease 'E0616|private field'
make_case <<'EOF'
fn escape(h:&TemporalHeap,t:&ScopedHandle32){
 h.with_loan(t,Mode::Read,|v|{let x=v;let _y=v;drop(x);}).unwrap();
}
fn main(){}
EOF
fail duplicated_view 'E0382|use of moved value'
echo 'TEMPORAL_LEXICAL_STATIC_PASS controls=1 rejected=5'
