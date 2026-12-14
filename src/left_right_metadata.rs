//! Host-only reusable bounded metadata publication. No unsafe or external crates.
// A token retains its issuing identity, not a live reader lease.
// All control and payload operations use sequential consistency.
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst}};

#[derive(Clone)]
pub struct Snapshot { owner: Arc<()>, revision: u64, table: Table }
impl Snapshot {
    pub fn revision(&self) -> u64 { self.revision }
    pub fn table(&self) -> Table { self.table }
    pub fn lookup(&self, key: u64) -> Option<u64> { lookup(&self.table,key) }
}
pub const N: usize = 4;
pub type Table = [(u64,u64);N];
// Canonical sorted nonzero keys followed only by empty zero pairs.
pub fn valid(table: &Table) -> bool {
    let mut prev=0; let mut ended=false;
    for &(k,v) in table {
        if k==0 { if v!=0 { return false; } ended=true; }
        else if ended || k<=prev { return false; }
        else { prev=k; }
    }
    true
}
pub fn lookup(table: &Table, key: u64) -> Option<u64> {
    if key==0 { return None; }
    table.iter().find(|&&(k,_)| k==key).map(|&(_,v)| v)
}
#[derive(Debug, PartialEq, Eq)]
pub enum Publish { Published, Foreign, Stale, Exhausted, RepairPending, Busy, Invalid }
#[derive(Debug, PartialEq, Eq)]
pub enum Step { Idle, Waiting, Repaired, Busy }
struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> { fn drop(&mut self) { self.0.store(false, SeqCst); } }

/// Distinct trusted reader slots; callers must retain the store during access.
/// Copies own their payload and identity, not a reader lease. Repair may be
/// helped by another carrier. Progress depends on active readers retiring.
#[derive(Debug)]
pub struct Store<const S: usize> {
    owner: Arc<()>,
    tickets: [AtomicU64; S],
    cells: [[AtomicU64; 1+2*N]; 2],
    active: AtomicUsize,
    gate: AtomicBool,
    pending: AtomicBool,
    watching: AtomicBool,
    old: AtomicUsize,
    cursor: AtomicUsize,
    observed: AtomicU64,
}
impl<const S: usize> Store<S> {
    pub fn new(revision: u64, table: Table) -> Option<Self> {
        if S == 0 || !valid(&table) { return None; }
        Some(Self { owner: Arc::new(()), tickets: std::array::from_fn(|_| AtomicU64::new(0)),
            cells: std::array::from_fn(|_| std::array::from_fn(|i| AtomicU64::new(if i==0 { revision } else if i%2==1 { table[(i-1)/2].0 } else { table[(i-1)/2].1 }))),
            active: AtomicUsize::new(0), gate: AtomicBool::new(false),
            pending: AtomicBool::new(false), watching: AtomicBool::new(false),
            old: AtomicUsize::new(0), cursor: AtomicUsize::new(0), observed: AtomicU64::new(0) })
    }
    fn enter(&self) -> Option<Guard<'_>> {
        self.gate.compare_exchange(false, true, SeqCst, SeqCst).ok()?;
        Some(Guard(&self.gate))
    }
    pub fn read(&self, id: usize) -> Option<Snapshot> {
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
    pub fn publish(&self, token: &Snapshot, table: Table) -> Publish {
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
    pub fn step(&self) -> Step {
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
