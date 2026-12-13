// HOST_ONLY bounded compiler-metadata table candidate; safe Rust, no unsafe or external crates.
// A token retains its issuing identity, not a live reader lease.
// All control and payload operations use sequential consistency.
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst}};
use std::thread;

#[derive(Clone)]
struct Snapshot { owner: Arc<()>, revision: u64, table: Table }
const N: usize = 4;
type Table = [(u64,u64);N];
// Canonical sorted nonzero keys followed only by empty zero pairs.
fn valid(table: &Table) -> bool {
    let mut prev=0; let mut ended=false;
    for &(k,v) in table {
        if k==0 { if v!=0 { return false; } ended=true; }
        else if ended || k<=prev { return false; }
        else { prev=k; }
    }
    true
}
fn lookup(table: &Table, key: u64) -> Option<u64> {
    if key==0 { return None; }
    table.iter().find(|&&(k,_)| k==key).map(|&(_,v)| v)
}
#[derive(Debug, PartialEq, Eq)]
enum Publish { Published, Foreign, Stale, Exhausted, RepairPending, Busy, Invalid }
#[derive(Debug, PartialEq, Eq)]
enum Step { Idle, Waiting, Repaired, Busy }
struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> { fn drop(&mut self) { self.0.store(false, SeqCst); } }

struct Store {
    owner: Arc<()>,
    tickets: [AtomicU64; 2],
    cells: [[AtomicU64; 1+2*N]; 2],
    active: AtomicUsize,
    gate: AtomicBool,
    pending: AtomicBool,
    watching: AtomicBool,
    old: AtomicUsize,
    cursor: AtomicUsize,
    observed: AtomicU64,
}
impl Store {
    fn new(revision: u64, table: Table) -> Self {
        assert!(valid(&table));
        Self { owner: Arc::new(()), tickets: std::array::from_fn(|_| AtomicU64::new(0)),
            cells: std::array::from_fn(|_| std::array::from_fn(|i| AtomicU64::new(if i==0 { revision } else if i%2==1 { table[(i-1)/2].0 } else { table[(i-1)/2].1 }))),
            active: AtomicUsize::new(0), gate: AtomicBool::new(false),
            pending: AtomicBool::new(false), watching: AtomicBool::new(false),
            old: AtomicUsize::new(0), cursor: AtomicUsize::new(0), observed: AtomicU64::new(0) }
    }
    fn enter(&self) -> Option<Guard<'_>> {
        self.gate.compare_exchange(false, true, SeqCst, SeqCst).ok()?;
        Some(Guard(&self.gate))
    }
    fn read(&self, id: usize) -> Option<Snapshot> {
        let slot = self.tickets.get(id)?;
        let t = slot.load(SeqCst);
        if t & 1 != 0 || t >= u64::MAX - 1 { return None; }
        slot.compare_exchange(t, t+1, SeqCst, SeqCst).ok()?;
        let a = self.active.load(SeqCst);
        let r = self.cells[a][0].load(SeqCst);
        let table = std::array::from_fn(|i| (self.cells[a][1+2*i].load(SeqCst),self.cells[a][2+2*i].load(SeqCst)));
        slot.store(t+2, SeqCst);
        Some(Snapshot { owner: self.owner.clone(), revision: r, table })
    }
    fn publish(&self, token: &Snapshot, table: Table) -> Publish {
        if !Arc::ptr_eq(&self.owner, &token.owner) { return Publish::Foreign; }
        if !valid(&table) { return Publish::Invalid; }
        let Some(_g) = self.enter() else { return Publish::Busy; };
        let a = self.active.load(SeqCst);
        let r = self.cells[a][0].load(SeqCst);
        if token.revision != r { return Publish::Stale; }
        if r == u64::MAX { return Publish::Exhausted; }
        if self.pending.load(SeqCst) { return Publish::RepairPending; }
        self.old.store(a, SeqCst);
        self.cursor.store(0, SeqCst);
        self.watching.store(false, SeqCst);
        self.cells[1-a][0].store(r+1, SeqCst);
        for (i,(k,v)) in table.into_iter().enumerate() { self.cells[1-a][1+2*i].store(k,SeqCst); self.cells[1-a][2+2*i].store(v,SeqCst); }
        self.pending.store(true, SeqCst);
        self.active.store(1-a, SeqCst);
        Publish::Published
    }
    fn step(&self) -> Step {
        let Some(_g) = self.enter() else { return Step::Busy; };
        if !self.pending.load(SeqCst) { return Step::Idle; }
        let mut i = self.cursor.load(SeqCst);
        while i < self.tickets.len() {
            if !self.watching.load(SeqCst) {
                self.observed.store(self.tickets[i].load(SeqCst), SeqCst);
                self.watching.store(true, SeqCst);
            }
            let t = self.observed.load(SeqCst);
            if t & 1 != 0 && self.tickets[i].load(SeqCst) == t { return Step::Waiting; }
            i += 1;
            self.cursor.store(i, SeqCst);
            self.watching.store(false, SeqCst);
        }
        let old = self.old.load(SeqCst);
        for j in 0..1+2*N { self.cells[old][j].store(self.cells[1-old][j].load(SeqCst), SeqCst); }
        self.pending.store(false, SeqCst);
        Step::Repaired
    }
}

fn main() {
    use Publish::*;
    let empty=[(0,0);N];
    let initial=[(1,0),(2,!0),(3,0),(4,!0)];
    let a=Store::new(0,empty); let b=Store::new(0,empty);
    let t=a.read(0).unwrap();
    assert_eq!(b.publish(&t,initial),Foreign);
    for bad in [[(1,2),(1,3),(0,0),(0,0)],[(2,1),(1,1),(0,0),(0,0)],[(0,2),(0,0),(0,0),(0,0)],[(0,0),(1,1),(0,0),(0,0)]] {
        assert_eq!(a.publish(&t,bad),Invalid);
        assert_eq!(a.read(0).unwrap().table,empty);
    }
    assert_eq!(a.publish(&t,initial),Published);
    let f=a.read(0).unwrap();
    assert_eq!(a.publish(&f,empty),RepairPending);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&f,empty),Published);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&t,initial),Stale);
    assert_eq!(lookup(&a.read(0).unwrap().table,1),None);
    assert_eq!(lookup(&empty,0),None);
    let e=Store::new(u64::MAX,empty);
    assert_eq!(e.publish(&e.read(0).unwrap(),initial),Exhausted);
    let c=Store::new(0,initial);
    thread::scope(|scope| {
        for id in 0..2 {
            let c=&c;
            scope.spawn(move || {
                for _ in 0..5000 {
                    loop {
                        let v=c.read(id).unwrap(); assert!(valid(&v.table));
                        assert_eq!(v.table[1].1,!v.table[0].1);
                        assert_eq!(v.table[3].1,!v.table[2].1);
                        let mut next=v.table;
                        next[id*2].1+=1; next[id*2+1].1=!next[id*2].1;
                        let p=c.publish(&v,next);
                        if p==Published { break; }
                        assert!(matches!(p,Stale|RepairPending|Busy)); c.step(); thread::yield_now();
                    }
                    c.step();
                }
            });
        }
    });
    c.step(); let end=c.read(0).unwrap();
    assert_eq!(end.revision,10000); assert_eq!(lookup(&end.table,1),Some(5000)); assert_eq!(lookup(&end.table,3),Some(5000));
    assert_eq!(end.table,[(1,5000),(2,!5000),(3,5000),(4,!5000)]);
    println!("PASS: Rust metadata batch atomicity, malformed tables, rollback and 10000 updates");
}
