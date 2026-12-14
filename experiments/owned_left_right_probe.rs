// HOST_ONLY scalar snapshot candidate; safe Rust, no unsafe or external crates.
// A token retains its issuing identity, not a live reader lease.
// All control and payload operations use sequential consistency.
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst}};
use std::thread;

#[derive(Clone)]
struct Snapshot { owner: Arc<()>, revision: u64, value: u64 }
#[derive(Debug, PartialEq, Eq)]
enum Publish { Published, Foreign, Stale, Exhausted, RepairPending, Busy }
#[derive(Debug, PartialEq, Eq)]
enum Step { Idle, Waiting, Repaired, Busy }
struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> { fn drop(&mut self) { self.0.store(false, SeqCst); } }

struct Store {
    owner: Arc<()>,
    tickets: [AtomicU64; 2],
    cells: [[AtomicU64; 2]; 2],
    active: AtomicUsize,
    gate: AtomicBool,
    pending: AtomicBool,
    watching: AtomicBool,
    old: AtomicUsize,
    cursor: AtomicUsize,
    observed: AtomicU64,
}
impl Store {
    fn new(revision: u64, value: u64) -> Self {
        Self { owner: Arc::new(()), tickets: std::array::from_fn(|_| AtomicU64::new(0)),
            cells: std::array::from_fn(|_| [AtomicU64::new(revision), AtomicU64::new(value)]),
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
        let v = self.cells[a][1].load(SeqCst);
        slot.store(t+2, SeqCst);
        Some(Snapshot { owner: self.owner.clone(), revision: r, value: v })
    }
    fn publish(&self, token: &Snapshot, value: u64) -> Publish {
        if !Arc::ptr_eq(&self.owner, &token.owner) { return Publish::Foreign; }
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
        self.cells[1-a][1].store(value, SeqCst);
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
        for j in 0..2 { self.cells[old][j].store(self.cells[1-old][j].load(SeqCst), SeqCst); }
        self.pending.store(false, SeqCst);
        Step::Repaired
    }
}

fn main() {
    use Publish::*;
    let a = Store::new(0,0); let b = Store::new(0,0);
    let t = a.read(0).unwrap();
    assert_eq!(b.publish(&t,99),Foreign);
    assert_eq!(a.publish(&t,1),Published);
    assert_eq!(a.publish(&t,2),Stale);
    let f = a.read(0).unwrap();
    assert_eq!(a.publish(&f,0),RepairPending);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&f,0),Published);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&t,99),Stale);
    let retired = Store::new(0,0).read(0).unwrap();
    assert_eq!(Store::new(0,0).publish(&retired,8),Foreign);
    let e = Store::new(u64::MAX-1,7);
    assert_eq!(e.publish(&e.read(0).unwrap(),8),Published);
    assert_eq!(e.step(),Step::Repaired);
    assert_eq!(e.publish(&e.read(0).unwrap(),9),Exhausted);
    assert_eq!(e.read(0).unwrap().value,8);
    let held = Store::new(0,0);
    let first = held.read(1).unwrap();
    held.tickets[0].store(1,SeqCst); // synthetic announced reader, no live payload access
    assert_eq!(held.publish(&first,1),Published);
    assert_eq!(held.step(),Step::Waiting);
    assert_eq!(held.publish(&held.read(1).unwrap(),2),RepairPending);
    held.tickets[0].store(2,SeqCst);
    assert_eq!(held.step(),Step::Repaired);
    held.tickets[0].store(u64::MAX-3,SeqCst);
    assert!(held.read(0).is_some());
    assert!(held.read(0).is_none());
    assert!(held.read(2).is_none());
    let counter = Store::new(0,0);
    thread::scope(|scope| {
        for id in 0..2 {
            let c = &counter;
            scope.spawn(move || {
                for _ in 0..10000 {
                    loop {
                        let v = c.read(id).unwrap();
                        assert_eq!(v.revision,v.value);
                        let p = c.publish(&v,v.value+1);
                        if p == Published { break; }
                        assert!(matches!(p,Stale|RepairPending|Busy));
                        c.step(); thread::yield_now();
                    }
                    c.step();
                }
            });
        }
    });
    counter.step();
    let end = counter.read(0).unwrap();
    assert_eq!((end.revision,end.value),(20000,20000));
    println!("PASS: Rust owned snapshot, delayed reader, exhaustion and 20000 increments");
}
