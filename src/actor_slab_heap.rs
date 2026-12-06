//! Bounded, size-class slab allocator for one actor incarnation: the Rust and
//! wasm32 twin of atto-source.llvm `runtime/ActorSlabHeap.hpp`.
//!
//! A 4-byte actor reference only saves memory if the allocator's own metadata
//! does not eat the saving. Objects carry no per-object header; 4 KiB slab
//! pages hold one size class each, with 64 bytes reserved at the start of
//! every page for its header (the header lives out of band here, but the
//! space is kept so offsets match the C++ heap exactly).
//!
//! * [`Ref32`] (Offset32) is `offset / 8 + 1`, the cross-backend word: no
//!   per-object metadata, for compiler-proven actor-local lifetimes. It rejects
//!   null, interior, unallocated and freed words, not ABA or foreign heap
//!   identity. Raw free cannot release a Handle32-owned allocation.
//! * [`Handle32`] is `(generation << slot_bits) | (slot + 1)` through an
//!   8-byte table entry: slot bits are sized to capacity, slots are reused
//!   FIFO, and an exhausted slot is quarantined, never wrapped.
//!
//! The allocation decisions (page order, partial lists, first-fit free runs,
//! handle table placement, FIFO reuse) mirror the C++ heap, so the same
//! operation sequence yields the same words on every backend; the golden test
//! below enforces that. Memory is a `Vec<u8>` committed in granules up to a
//! budget; references are offsets, so growth never invalidates them. The
//! module is `unsafe`-free and portable to wasm32, where `usize` is 32 bits.
//! Every failure returns an error and leaves the heap unchanged.

use core::num::NonZeroU32;

pub const PAGE_BYTES: usize = 4096;
pub const HEADER_BYTES: usize = 64;
pub const MAX_SMALL: usize = 2048;
pub const MAX_ALIGNMENT: usize = 64;
pub const CLASS_BYTES: [u16; 24] = [
    16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024,
    1280, 1536, 1792, 2048,
];
const CLASSES: usize = CLASS_BYTES.len();
const BITMAP_BITS: usize = (HEADER_BYTES - 16) * 8; // same capacity as the C++ header
const HANDLE_LIVE: u32 = 1 << 31; // internal entry flag; never part of a handle word
const NONE: u32 = 0; // page links and free lists are index + 1
/// Largest span a ref32 word can address: (2^32 - 1) quanta of 8 bytes.
const MAX_SPAN: u64 = (u32::MAX as u64) * 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlabError {
    OutOfMemory,
    BudgetExceeded,
    InvalidSize,
    InvalidAlignment,
    InvalidRef,
    StaleHandle,
    HandleTableFull,
    InvalidConfig,
    Retired,
}

/// Offset32 actor reference: `offset / 8 + 1`. Zero (null) is unrepresentable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Ref32(NonZeroU32);

impl Ref32 {
    /// Re-read a stored 4-byte field. NOT a proof: every use is validated.
    pub fn from_word(word: u32) -> Option<Self> {
        NonZeroU32::new(word).map(Ref32)
    }
    pub fn word(self) -> u32 {
        self.0.get()
    }
    fn from_offset(offset: usize) -> Option<Self> {
        if offset & 7 != 0 {
            return None;
        }
        let index = (offset / 8) as u64;
        if index >= u32::MAX as u64 {
            return None;
        }
        Self::from_word(index as u32 + 1)
    }
    fn offset(self) -> u64 {
        (self.0.get() as u64 - 1) * 8
    }
}

/// Handle32: generation-checked indirection for stale-reference protection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Handle32(pub u32);

/// Host-only authority envelope; the word itself is not an issuer credential.
#[derive(Clone, Debug)]
pub struct ScopedHandle32 {
    issuer: std::sync::Arc<()>,
    word: Handle32,
}
impl ScopedHandle32 {
    pub fn word(&self) -> u32 {
        self.word.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub reserve_bytes: usize,
    pub budget_bytes: usize,
    pub commit_granule: usize,
    pub handle_capacity: u32,
    /// 0 = every bit not needed for the slot.
    pub handle_generation_bits: u32,
}

impl Config {
    pub fn new(reserve_bytes: usize, budget_bytes: usize) -> Self {
        Config {
            reserve_bytes,
            budget_bytes,
            commit_granule: 64 * 1024,
            handle_capacity: 0,
            handle_generation_bits: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub reserved_bytes: usize,
    pub committed_bytes: usize,
    pub metadata_bytes: usize,
    pub live_block_bytes: usize,
    pub live_objects: usize,
    pub live_pages: usize,
    pub free_pages: usize,
    pub quarantined_handles: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Unused,
    Small,
    Large,
    LargeTail,
    Free,
    FreeTail,
    Meta,
}

#[derive(Clone, Copy)]
struct Page {
    kind: Kind,
    cls: u8,
    live: u16,
    free_head: u16,
    bump: u16,
    prev: u32,
    next: u32,
    run: u32, // large / free-run / meta length in pages
    bitmap: [u64; BITMAP_BITS / 64],
}

impl Page {
    const EMPTY: Page = Page {
        kind: Kind::Unused,
        cls: 0,
        live: 0,
        free_head: 0,
        bump: 0,
        prev: NONE,
        next: NONE,
        run: 0,
        bitmap: [0; BITMAP_BITS / 64],
    };
    fn bit(&self, i: usize) -> bool {
        (self.bitmap[i / 64] >> (i % 64)) & 1 == 1
    }
    fn set_bit(&mut self, i: usize, on: bool) {
        if on {
            self.bitmap[i / 64] |= 1 << (i % 64)
        } else {
            self.bitmap[i / 64] &= !(1 << (i % 64))
        }
    }
}

fn blocks_in_page(size: usize) -> u16 {
    ((PAGE_BYTES - HEADER_BYTES) / size).min(BITMAP_BITS) as u16
}

fn class_for(bytes: usize, align: usize) -> Option<u8> {
    CLASS_BYTES
        .iter()
        .position(|&c| c as usize >= bytes && (c as usize).checked_rem(align) == Some(0))
        .map(|c| c as u8)
}

pub struct ActorSlabHeap {
    issuer: std::sync::Arc<()>,
    mem: Vec<u8>,
    reserve: usize,
    budget: usize,
    payload_peak_budget: Option<usize>,
    aggregate_peak_budget: Option<usize>,
    granule: usize,
    retired: bool,
    pages: Vec<Page>,
    tracks_handle_ownership: bool,
    handle_owned: Vec<[u64; BITMAP_BITS / 64]>,
    max_pages: u32,
    high_water: u32,
    partial: [u32; CLASSES],
    free_runs: u32,
    handle_base: usize,
    handle_capacity: u32,
    slot_bits: u32,
    max_gen: u32,
    free_slot_head: u32,
    free_slot_tail: u32,
    quarantined: u32,
    stats: Stats,
}

impl ActorSlabHeap {
    pub fn new(config: Config) -> Result<Self, SlabError> {
        Self::new_with_ownership_metadata_budget(config, usize::MAX)
    }

    /// Separate conservative cap for ownership bitmap payload only.
    pub fn new_with_ownership_metadata_budget(
        config: Config,
        cap: usize,
    ) -> Result<Self, SlabError> {
        Self::new_with_ownership_metadata_profile(config, cap, false)
    }

    /// Fixed mode reserves the entire sidecar once, with no replacement payload peak.
    pub fn new_with_ownership_metadata_profile(
        config: Config,
        cap: usize,
        fixed: bool,
    ) -> Result<Self, SlabError> {
        Self::new_with_budgets(config, cap, fixed, None, None)
    }

    /// Opt-in cap on simultaneous old and replacement Vec<u8> payload
    /// allocations, excluding metadata, allocator overhead and process RSS.
    /// The normal logical committed-byte budget is unchanged. A growth that
    /// fits its final size but not the temporary peak fails before allocation.
    pub fn new_with_payload_peak_budget(
        config: Config,
        peak_cap: usize,
    ) -> Result<Self, SlabError> {
        Self::new_with_budgets(config, usize::MAX, false, Some(peak_cap), None)
    }

    /// Opt-in aggregate requested backing capacity: payload, page descriptors,
    /// and ownership bitmap, including simultaneous replacement vectors.
    /// Excludes allocator overhead, heap object and external temporal metadata.
    pub fn new_with_aggregate_peak_budget(config: Config, cap: usize) -> Result<Self, SlabError> {
        Self::new_with_budgets(config, usize::MAX, false, None, Some(cap))
    }

    pub fn aggregate_backing_capacity_bytes(&self) -> Option<usize> {
        self.mem
            .capacity()
            .checked_add(
                self.pages
                    .capacity()
                    .checked_mul(core::mem::size_of::<Page>())?,
            )?
            .checked_add(
                self.handle_owned
                    .capacity()
                    .checked_mul(core::mem::size_of::<[u64; BITMAP_BITS / 64]>())?,
            )
    }

    fn stage_vector<T: Copy>(
        old: &Vec<T>,
        target: usize,
        remaining: &mut usize,
    ) -> Result<Option<Vec<T>>, SlabError> {
        if target <= old.capacity() {
            return Ok(None);
        }
        let bytes = target
            .checked_mul(core::mem::size_of::<T>())
            .ok_or(SlabError::BudgetExceeded)?;
        if bytes > *remaining {
            return Err(SlabError::BudgetExceeded);
        }
        let mut next = Vec::new();
        next.try_reserve_exact(target)
            .map_err(|_| SlabError::OutOfMemory)?;
        let actual = next
            .capacity()
            .checked_mul(core::mem::size_of::<T>())
            .ok_or(SlabError::BudgetExceeded)?;
        *remaining = remaining
            .checked_sub(actual)
            .ok_or(SlabError::BudgetExceeded)?;
        next.extend_from_slice(old);
        Ok(Some(next))
    }

    fn take_fresh_pages_aggregate(
        &mut self,
        count: u32,
        needed: usize,
        cap: usize,
    ) -> Result<u32, SlabError> {
        let first = self.high_water;
        let end = needed * PAGE_BYTES;
        let target = if end <= self.mem.len() {
            self.mem.len()
        } else {
            (((end as u64).div_ceil(self.granule as u64) * self.granule as u64)
                .min(self.reserve as u64) as usize)
                .min(self.budget)
        };
        let mut remaining = cap
            .checked_sub(
                self.aggregate_backing_capacity_bytes()
                    .ok_or(SlabError::BudgetExceeded)?,
            )
            .ok_or(SlabError::BudgetExceeded)?;
        // Preflight ALL requested replacement layouts before any allocation.
        let bitmap = if self.tracks_handle_ownership {
            needed
                .max(self.handle_owned.capacity().saturating_mul(2))
                .min(self.max_pages as usize)
        } else {
            0
        };
        let requested = |capacity: usize, target: usize, size: usize| -> Option<usize> {
            if target <= capacity {
                Some(0)
            } else {
                target.checked_mul(size)
            }
        };
        let peak = requested(
            self.handle_owned.capacity(),
            bitmap,
            core::mem::size_of::<[u64; BITMAP_BITS / 64]>(),
        )
        .and_then(|n| {
            n.checked_add(requested(
                self.pages.capacity(),
                needed,
                core::mem::size_of::<Page>(),
            )?)
        })
        .and_then(|n| n.checked_add(requested(self.mem.capacity(), target, 1)?))
        .ok_or(SlabError::BudgetExceeded)?;
        if peak > remaining {
            return Err(SlabError::BudgetExceeded);
        }
        let bitmap_next = Self::stage_vector(&self.handle_owned, bitmap, &mut remaining)?;
        let pages_next = Self::stage_vector(&self.pages, needed, &mut remaining)?;
        let mem_next = Self::stage_vector(&self.mem, target, &mut remaining)?;
        // No fallible allocation after this point. All staged and old buffers
        // were charged simultaneously; dropping old buffers reduces the peak.
        if let Some(next) = bitmap_next {
            self.handle_owned = next;
        }
        if let Some(next) = pages_next {
            self.pages = next;
        }
        if let Some(next) = mem_next {
            self.mem = next;
        }
        self.mem.resize(target, 0);
        self.pages.resize(needed, Page::EMPTY);
        if self.tracks_handle_ownership {
            self.handle_owned.resize(needed, [0; BITMAP_BITS / 64]);
        }
        self.stats.committed_bytes = target;
        self.high_water += count;
        Ok(first)
    }

    fn new_with_budgets(
        config: Config,
        cap: usize,
        fixed: bool,
        payload_peak_budget: Option<usize>,
        aggregate_peak_budget: Option<usize>,
    ) -> Result<Self, SlabError> {
        let reserve = config.reserve_bytes / PAGE_BYTES * PAGE_BYTES;
        if reserve == 0
            || config.budget_bytes == 0
            || config.budget_bytes > reserve
            || reserve as u64 > MAX_SPAN
            || reserve / PAGE_BYTES > u32::MAX as usize - 1
        {
            return Err(SlabError::InvalidConfig);
        }
        let max_pages = (reserve / PAGE_BYTES) as u32;
        if config.handle_capacity != 0 && max_pages as usize * (BITMAP_BITS / 8) > cap {
            return Err(SlabError::BudgetExceeded);
        }
        let mut heap = ActorSlabHeap {
            issuer: std::sync::Arc::new(()),
            mem: Vec::new(),
            reserve,
            budget: config.budget_bytes,
            payload_peak_budget,
            aggregate_peak_budget,
            granule: ((config.commit_granule.max(PAGE_BYTES)) / PAGE_BYTES * PAGE_BYTES)
                .min(reserve),
            retired: false,
            pages: Vec::new(),
            tracks_handle_ownership: config.handle_capacity != 0,
            handle_owned: Vec::new(),
            max_pages,
            high_water: 0,
            partial: [NONE; CLASSES],
            free_runs: NONE,
            handle_base: 0,
            handle_capacity: 0,
            slot_bits: 0,
            max_gen: 0,
            free_slot_head: NONE,
            free_slot_tail: NONE,
            quarantined: 0,
            stats: Stats {
                reserved_bytes: reserve,
                metadata_bytes: max_pages as usize,
                ..Stats::default()
            },
        };
        if fixed && config.handle_capacity != 0 {
            heap.handle_owned
                .try_reserve_exact(max_pages as usize)
                .map_err(|_| SlabError::OutOfMemory)?;
            if heap.handle_owned.capacity() != max_pages as usize {
                return Err(SlabError::OutOfMemory);
            }
        }
        if config.handle_capacity != 0 {
            heap.init_handles(config.handle_capacity, config.handle_generation_bits)?;
        }
        Ok(heap)
    }

    fn init_handles(&mut self, capacity: u32, gen_bits_cfg: u32) -> Result<(), SlabError> {
        let mut bits = 0u32;
        while (1u64 << bits) <= capacity as u64 {
            bits += 1;
        }
        if bits >= 31 {
            return Err(SlabError::InvalidConfig);
        }
        let mut gen_bits = 32 - bits;
        if gen_bits_cfg != 0 {
            if gen_bits_cfg < 2 || gen_bits_cfg > gen_bits {
                return Err(SlabError::InvalidConfig);
            }
            gen_bits = gen_bits_cfg;
        }
        // Widen before multiplication; especially important on wasm32.
        let table = u64::from(capacity) * 8 + HEADER_BYTES as u64;
        if table > self.reserve as u64 {
            return Err(SlabError::InvalidConfig);
        }
        let count = table.div_ceil(PAGE_BYTES as u64) as u32;
        let first = self.take_pages(count)?;
        self.pages[first as usize] = Page {
            kind: Kind::Meta,
            run: count,
            ..Page::EMPTY
        };
        for p in 1..count {
            self.pages[(first + p) as usize].kind = Kind::LargeTail;
        }
        self.handle_base = first as usize * PAGE_BYTES + HEADER_BYTES;
        self.handle_capacity = capacity;
        self.slot_bits = bits;
        self.max_gen = ((1u64 << gen_bits) - 1) as u32;
        for s in 0..capacity {
            let next = if s + 1 < capacity { s + 2 } else { NONE };
            self.write_entry(s, next, 1);
        }
        self.free_slot_head = 1;
        self.free_slot_tail = capacity;
        self.stats.metadata_bytes += count as usize * PAGE_BYTES;
        self.stats.live_pages += count as usize;
        Ok(())
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
    /// Reserved worst-case sidecar payload, excluding allocator overhead.
    pub fn ownership_metadata_reservation_bytes(&self) -> usize {
        if self.retired || !self.tracks_handle_ownership {
            0
        } else {
            self.max_pages as usize * (BITMAP_BITS / 8)
        }
    }
    /// Capacity of the current backing vector, excluding allocator overhead.
    pub fn ownership_metadata_bytes(&self) -> usize {
        self.handle_owned.capacity() * (BITMAP_BITS / 8)
    }
    pub fn handle_slot_bits(&self) -> u32 {
        self.slot_bits
    }
    pub fn handle_max_generation(&self) -> u32 {
        self.max_gen
    }

    /// Current backing capacity, not logical commitment or total physical RSS.
    pub fn payload_capacity_bytes(&self) -> usize {
        self.mem.capacity()
    }

    // ---- memory -----------------------------------------------------------
    fn commit_through(&mut self, end: usize) -> Result<(), SlabError> {
        let committed = self.mem.len();
        if end <= committed {
            return Ok(());
        }
        if end > self.reserve {
            return Err(SlabError::OutOfMemory);
        }
        let mut target = ((end as u64).div_ceil(self.granule as u64) * self.granule as u64)
            .min(self.reserve as u64) as usize;
        if target > self.budget {
            if end > self.budget {
                return Err(SlabError::BudgetExceeded);
            }
            target = self.budget;
        }
        if let Some(cap) = self.payload_peak_budget {
            if target > self.mem.capacity() {
                // Avoid realloc's unspecified in-place versus moving behavior.
                // Vec<u8> try_reserve_exact requests the exact layout; check
                // reported capacity as well before staging any published bytes.
                let remaining = cap
                    .checked_sub(self.mem.capacity())
                    .ok_or(SlabError::BudgetExceeded)?;
                if target > remaining {
                    return Err(SlabError::BudgetExceeded);
                }
                let mut next = Vec::new();
                next.try_reserve_exact(target)
                    .map_err(|_| SlabError::OutOfMemory)?;
                if next.capacity() > remaining {
                    return Err(SlabError::BudgetExceeded);
                }
                next.extend_from_slice(&self.mem);
                next.resize(target, 0);
                self.mem = next;
            } else {
                self.mem.resize(target, 0);
            }
        } else {
            if self.mem.try_reserve_exact(target - committed).is_err() {
                return Err(SlabError::OutOfMemory);
            }
            self.mem.resize(target, 0);
        }
        self.stats.committed_bytes = target;
        Ok(())
    }

    fn take_pages(&mut self, count: u32) -> Result<u32, SlabError> {
        let mut link = self.free_runs;
        while link != NONE {
            let first = link - 1;
            let have = self.pages[first as usize].run;
            if have >= count {
                self.unlink_free_run(first);
                if have > count {
                    self.push_free_run(first + count, have - count);
                }
                self.stats.free_pages -= count as usize;
                return Ok(first);
            }
            link = self.pages[first as usize].next;
        }
        if count > self.max_pages - self.high_water {
            return Err(SlabError::OutOfMemory);
        }
        let first = self.high_water;
        let needed = (first + count) as usize;
        if needed * PAGE_BYTES > self.budget {
            return Err(SlabError::BudgetExceeded);
        }
        if let Some(cap) = self.aggregate_peak_budget {
            return self.take_fresh_pages_aggregate(count, needed, cap);
        }
        // Reserve fallibly before publishing any new live page. Grow the sidecar
        // geometrically, capped at max_pages; check actual capacity before use.
        let mut replacement = None;
        if self.tracks_handle_ownership && needed > self.handle_owned.capacity() {
            let slots = needed
                .max(self.handle_owned.capacity().saturating_mul(2))
                .min(self.max_pages as usize);
            let mut next = Vec::new();
            next.try_reserve_exact(slots)
                .map_err(|_| SlabError::OutOfMemory)?;
            if next.capacity() > self.max_pages as usize {
                return Err(SlabError::OutOfMemory);
            }
            next.extend_from_slice(&self.handle_owned);
            replacement = Some(next);
        }
        if needed > self.pages.len() {
            self.pages
                .try_reserve(needed - self.pages.len())
                .map_err(|_| SlabError::OutOfMemory)?;
        }
        self.commit_through(needed * PAGE_BYTES)?;
        if let Some(next) = replacement {
            self.handle_owned = next;
        }
        self.high_water += count;
        if self.pages.len() < needed {
            self.pages.resize(needed, Page::EMPTY);
            if self.tracks_handle_ownership {
                self.handle_owned.resize(needed, [0; BITMAP_BITS / 64]);
            }
        }
        Ok(first)
    }

    fn push_free_run(&mut self, first: u32, mut count: u32) {
        let after = first + count;
        if after < self.high_water && self.pages[after as usize].kind == Kind::Free {
            let more = self.pages[after as usize].run;
            self.unlink_free_run(after);
            count += more;
        }
        self.pages[first as usize] = Page {
            kind: Kind::Free,
            run: count,
            next: self.free_runs,
            prev: NONE,
            ..Page::EMPTY
        };
        for p in 1..count {
            self.pages[(first + p) as usize].kind = Kind::FreeTail;
        }
        if self.free_runs != NONE {
            self.pages[(self.free_runs - 1) as usize].prev = first + 1;
        }
        self.free_runs = first + 1;
    }

    fn unlink_free_run(&mut self, first: u32) {
        let (prev, next) = (
            self.pages[first as usize].prev,
            self.pages[first as usize].next,
        );
        if prev != NONE {
            self.pages[(prev - 1) as usize].next = next
        } else {
            self.free_runs = next
        }
        if next != NONE {
            self.pages[(next - 1) as usize].prev = prev;
        }
        self.pages[first as usize].kind = Kind::Unused;
    }

    fn partial_push(&mut self, cls: u8, index: u32) {
        let head = self.partial[cls as usize];
        self.pages[index as usize].prev = NONE;
        self.pages[index as usize].next = head;
        if head != NONE {
            self.pages[(head - 1) as usize].prev = index + 1;
        }
        self.partial[cls as usize] = index + 1;
    }

    fn partial_remove(&mut self, cls: u8, index: u32) {
        let (prev, next) = (
            self.pages[index as usize].prev,
            self.pages[index as usize].next,
        );
        if prev != NONE {
            self.pages[(prev - 1) as usize].next = next
        } else {
            self.partial[cls as usize] = next
        }
        if next != NONE {
            self.pages[(next - 1) as usize].prev = prev;
        }
        self.pages[index as usize].prev = NONE;
        self.pages[index as usize].next = NONE;
    }

    fn zero(&mut self, at: usize, len: usize) {
        self.mem[at..at + len].fill(0);
    }

    // ---- Offset32 ---------------------------------------------------------
    pub fn allocate(&mut self, bytes: usize, align: usize) -> Result<Ref32, SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        if bytes == 0 {
            return Err(SlabError::InvalidSize);
        }
        if align == 0 || !align.is_power_of_two() || align > MAX_ALIGNMENT {
            return Err(SlabError::InvalidAlignment);
        }
        let align = align.max(8);
        let cls = match if bytes <= MAX_SMALL {
            class_for(bytes, align)
        } else {
            None
        } {
            Some(c) => c,
            None => return self.allocate_large(bytes),
        };
        let index = if self.partial[cls as usize] != NONE {
            self.partial[cls as usize] - 1
        } else {
            let index = self.take_pages(1)?;
            self.pages[index as usize] = Page {
                kind: Kind::Small,
                cls,
                ..Page::EMPTY
            };
            self.partial_push(cls, index);
            self.stats.metadata_bytes += HEADER_BYTES;
            self.stats.live_pages += 1;
            index
        };
        let size = CLASS_BYTES[cls as usize] as usize;
        let page_base = index as usize * PAGE_BYTES + HEADER_BYTES;
        let page = self.pages[index as usize];
        let block = if page.free_head != 0 {
            let block = (page.free_head - 1) as usize;
            let at = page_base + block * size;
            let next = u16::from_le_bytes([self.mem[at], self.mem[at + 1]]);
            self.pages[index as usize].free_head = next;
            block
        } else {
            self.pages[index as usize].bump += 1;
            page.bump as usize
        };
        let p = &mut self.pages[index as usize];
        p.set_bit(block, true);
        p.live += 1;
        if p.free_head == 0 && p.bump == blocks_in_page(size) {
            self.partial_remove(cls, index);
        }
        let offset = page_base + block * size;
        self.zero(offset, size);
        self.stats.live_block_bytes += size;
        self.stats.live_objects += 1;
        Ref32::from_offset(offset).ok_or(SlabError::InvalidRef)
    }

    fn allocate_large(&mut self, bytes: usize) -> Result<Ref32, SlabError> {
        if self.reserve < HEADER_BYTES || bytes > self.reserve - HEADER_BYTES {
            return Err(SlabError::OutOfMemory);
        }
        let count = (bytes + HEADER_BYTES).div_ceil(PAGE_BYTES) as u32;
        let first = self.take_pages(count)?;
        self.pages[first as usize] = Page {
            kind: Kind::Large,
            run: count,
            ..Page::EMPTY
        };
        for p in 1..count {
            self.pages[(first + p) as usize].kind = Kind::LargeTail;
        }
        let payload = count as usize * PAGE_BYTES - HEADER_BYTES;
        let offset = first as usize * PAGE_BYTES + HEADER_BYTES;
        self.zero(offset, payload);
        self.stats.metadata_bytes += HEADER_BYTES;
        self.stats.live_pages += count as usize;
        self.stats.live_block_bytes += payload;
        self.stats.live_objects += 1;
        Ref32::from_offset(offset).ok_or(SlabError::InvalidRef)
    }

    /// (page, block or run length, usable bytes, large)
    fn locate(&self, r: Ref32) -> Result<(u32, usize, usize, bool), SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        let offset = r.offset();
        if offset >= self.reserve as u64 {
            return Err(SlabError::InvalidRef);
        }
        let offset = offset as usize;
        let index = (offset / PAGE_BYTES) as u32;
        let within = offset % PAGE_BYTES;
        if index >= self.high_water || within < HEADER_BYTES {
            return Err(SlabError::InvalidRef);
        }
        let page = &self.pages[index as usize];
        match page.kind {
            Kind::Small => {
                let size = CLASS_BYTES[page.cls as usize] as usize;
                if (within - HEADER_BYTES).checked_rem(size) != Some(0) {
                    return Err(SlabError::InvalidRef);
                }
                let block = (within - HEADER_BYTES) / size;
                if block >= page.bump as usize || !page.bit(block) {
                    return Err(SlabError::InvalidRef);
                }
                Ok((index, block, size, false))
            }
            // Meta (the handle table) is never an object, even at +64.
            Kind::Large if within == HEADER_BYTES => Ok((
                index,
                page.run as usize,
                page.run as usize * PAGE_BYTES - HEADER_BYTES,
                true,
            )),
            _ => Err(SlabError::InvalidRef),
        }
    }

    fn is_handle_owned(&self, page: u32, block: usize) -> bool {
        self.tracks_handle_ownership
            && ((self.handle_owned[page as usize][block / 64] >> (block % 64)) & 1 != 0)
    }

    fn set_handle_owned(&mut self, page: u32, block: usize, owned: bool) {
        let word = &mut self.handle_owned[page as usize][block / 64];
        let mask = 1u64 << (block % 64);
        if owned {
            *word |= mask;
        } else {
            *word &= !mask;
        }
    }

    pub fn free(&mut self, r: Ref32) -> Result<(), SlabError> {
        self.free_internal(r, false)
    }

    fn free_internal(&mut self, r: Ref32, via_handle: bool) -> Result<(), SlabError> {
        let (index, block, bytes, large) = self.locate(r)?;
        let ownership_block = if large { 0 } else { block };
        if self.is_handle_owned(index, ownership_block) != via_handle {
            return Err(SlabError::InvalidRef);
        }
        if via_handle {
            self.set_handle_owned(index, ownership_block, false);
        }
        if large {
            let run = block as u32;
            self.zero(index as usize * PAGE_BYTES + HEADER_BYTES, bytes);
            self.push_free_run(index, run);
            self.stats.free_pages += run as usize;
            self.stats.live_pages -= run as usize;
            self.stats.metadata_bytes -= HEADER_BYTES;
            self.stats.live_block_bytes -= bytes;
            self.stats.live_objects -= 1;
            return Ok(());
        }
        let size = bytes;
        let at = index as usize * PAGE_BYTES + HEADER_BYTES + block * size;
        self.zero(at, size);
        let page = &mut self.pages[index as usize];
        let was_full = page.free_head == 0 && page.bump == blocks_in_page(size);
        page.set_bit(block, false);
        page.live -= 1;
        let (live, cls, next) = (page.live, page.cls, page.free_head);
        self.stats.live_block_bytes -= size;
        self.stats.live_objects -= 1;
        if live == 0 {
            if !was_full {
                self.partial_remove(cls, index);
            }
            self.push_free_run(index, 1);
            self.stats.free_pages += 1;
            self.stats.live_pages -= 1;
            self.stats.metadata_bytes -= HEADER_BYTES;
            return Ok(());
        }
        self.mem[at..at + 2].copy_from_slice(&next.to_le_bytes());
        self.pages[index as usize].free_head = (block + 1) as u16;
        if was_full {
            self.partial_push(cls, index);
        }
        Ok(())
    }

    /// Checked view: `len` must fit inside the live block.
    pub fn bytes(&self, r: Ref32, len: usize) -> Result<&[u8], SlabError> {
        let (_, _, usable, _) = self.locate(r)?;
        if len > usable {
            return Err(SlabError::InvalidSize);
        }
        let at = r.offset() as usize;
        Ok(&self.mem[at..at + len])
    }
    pub fn bytes_mut(&mut self, r: Ref32, len: usize) -> Result<&mut [u8], SlabError> {
        let (_, _, usable, _) = self.locate(r)?;
        if len > usable {
            return Err(SlabError::InvalidSize);
        }
        let at = r.offset() as usize;
        Ok(&mut self.mem[at..at + len])
    }

    // ---- Handle32 ---------------------------------------------------------
    fn entry(&self, slot: u32) -> (u32, u32) {
        let at = self.handle_base + slot as usize * 8;
        let m = &self.mem;
        (
            u32::from_le_bytes([m[at], m[at + 1], m[at + 2], m[at + 3]]),
            u32::from_le_bytes([m[at + 4], m[at + 5], m[at + 6], m[at + 7]]),
        )
    }
    fn write_entry(&mut self, slot: u32, word: u32, generation: u32) {
        let at = self.handle_base + slot as usize * 8;
        self.mem[at..at + 4].copy_from_slice(&word.to_le_bytes());
        self.mem[at + 4..at + 8].copy_from_slice(&generation.to_le_bytes());
    }

    pub fn allocate_handle(&mut self, bytes: usize, align: usize) -> Result<Handle32, SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        if self.handle_capacity == 0 || self.free_slot_head == NONE {
            return Err(SlabError::HandleTableFull);
        }
        let obj = self.allocate(bytes, align)?;
        let slot = self.free_slot_head - 1;
        let (next, generation) = self.entry(slot);
        self.free_slot_head = next;
        if next == NONE {
            self.free_slot_tail = NONE;
        }
        let (page, block, _, large) = self.locate(obj).expect("fresh allocation must resolve");
        self.set_handle_owned(page, if large { 0 } else { block }, true);
        self.write_entry(slot, obj.word(), generation | HANDLE_LIVE);
        Ok(Handle32((generation << self.slot_bits) | (slot + 1)))
    }

    pub fn allocate_scoped_handle(
        &mut self,
        bytes: usize,
        align: usize,
    ) -> Result<ScopedHandle32, SlabError> {
        let word = self.allocate_handle(bytes, align)?;
        Ok(ScopedHandle32 {
            issuer: self.issuer.clone(),
            word,
        })
    }
    pub fn resolve_scoped_handle(&self, h: &ScopedHandle32) -> Result<Ref32, SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        if !std::sync::Arc::ptr_eq(&self.issuer, &h.issuer) {
            return Err(SlabError::InvalidRef);
        }
        self.resolve_handle(h.word)
    }
    pub fn free_scoped_handle(&mut self, h: &ScopedHandle32) -> Result<(), SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        if !std::sync::Arc::ptr_eq(&self.issuer, &h.issuer) {
            return Err(SlabError::InvalidRef);
        }
        self.free_handle(h.word)
    }

    pub fn resolve_handle(&self, h: Handle32) -> Result<Ref32, SlabError> {
        if self.retired {
            return Err(SlabError::Retired);
        }
        let slot1 = h.0 & ((1u32 << self.slot_bits) - 1);
        if self.handle_capacity == 0 || slot1 == 0 || slot1 > self.handle_capacity {
            return Err(SlabError::InvalidRef);
        }
        let (word, generation) = self.entry(slot1 - 1);
        if generation & HANDLE_LIVE == 0 || (h.0 >> self.slot_bits) != (generation & !HANDLE_LIVE) {
            return Err(SlabError::StaleHandle);
        }
        let r = Ref32::from_word(word).ok_or(SlabError::StaleHandle)?;
        let (page, block, _, large) = self.locate(r).map_err(|_| SlabError::StaleHandle)?;
        if !self.is_handle_owned(page, if large { 0 } else { block }) {
            return Err(SlabError::StaleHandle);
        }
        Ok(r)
    }

    pub fn free_handle(&mut self, h: Handle32) -> Result<(), SlabError> {
        let r = self.resolve_handle(h)?;
        self.free_internal(r, true)?;
        let slot = (h.0 & ((1u32 << self.slot_bits) - 1)) - 1;
        let (_, generation) = self.entry(slot);
        let generation = generation & !HANDLE_LIVE;
        if generation == self.max_gen {
            self.write_entry(slot, NONE, 0); // quarantine: never wrap, never reuse
            self.quarantined += 1;
            self.stats.quarantined_handles = self.quarantined;
            return Ok(());
        }
        self.write_entry(slot, NONE, generation + 1);
        if self.free_slot_tail != NONE {
            let tail = self.free_slot_tail - 1;
            let (_, tail_gen) = self.entry(tail);
            self.write_entry(tail, slot + 1, tail_gen);
        } else {
            self.free_slot_head = slot + 1;
        }
        self.free_slot_tail = slot + 1;
        Ok(())
    }

    /// Actor STOP: drop everything. Idempotent.
    pub fn retire(&mut self) {
        self.mem = Vec::new();
        self.pages = Vec::new();
        self.handle_owned = Vec::new();
        self.retired = true;
        self.stats = Stats::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heap(reserve: usize, budget: usize) -> ActorSlabHeap {
        ActorSlabHeap::new(Config::new(reserve, budget)).expect("config")
    }

    #[test]
    fn mixed_release_authority_preserves_handle_and_raw_reuse() {
        for size in [16, 40, 2048, 3000, 8192] {
            for capacity in [1, 2, 4] {
                let mut c = Config::new(1 << 20, 1 << 20);
                c.commit_granule = 4096;
                c.handle_capacity = capacity;
                c.handle_generation_bits = 2;
                let mut h = ActorSlabHeap::new(c).unwrap();
                let handle = h.allocate_handle(size, 8).unwrap();
                let raw = h.resolve_handle(handle).unwrap();
                h.bytes_mut(raw, 1).unwrap()[0] = 42;
                let before = h.stats();
                assert_eq!(h.free(raw), Err(SlabError::InvalidRef));
                assert_eq!(h.stats(), before);
                assert_eq!(h.resolve_handle(handle), Ok(raw));
                assert_eq!(h.bytes(raw, 1).unwrap(), &[42]);
                let ordinary = h.allocate(size, 8).unwrap();
                assert_ne!(ordinary, raw);
                h.free(ordinary).unwrap();
                h.free_handle(handle).unwrap();
                assert_eq!(h.resolve_handle(handle), Err(SlabError::StaleHandle));
                let replacement = h.allocate(size, 8).unwrap();
                assert_eq!(h.free_handle(handle), Err(SlabError::StaleHandle));
                assert_eq!(h.bytes(replacement, 1).unwrap(), &[0]);
                h.free(replacement).unwrap();
                assert_eq!(h.stats().live_objects, 0);
            }
        }
    }

    #[test]
    fn scoped_heap_authority() {
        let c = Config {
            handle_capacity: 1,
            handle_generation_bits: 2,
            ..Config::new(1 << 20, 1 << 20)
        };
        let mut a = ActorSlabHeap::new(c).unwrap();
        let mut b = ActorSlabHeap::new(c).unwrap();
        let x = a.allocate_scoped_handle(16, 8).unwrap();
        let y = b.allocate_scoped_handle(16, 8).unwrap();
        assert_eq!(x.word(), y.word());
        let before = b.stats();
        assert_eq!(b.resolve_scoped_handle(&x), Err(SlabError::InvalidRef));
        assert_eq!(b.free_scoped_handle(&x), Err(SlabError::InvalidRef));
        assert_eq!(b.stats(), before);
        assert!(b.resolve_scoped_handle(&y).is_ok());
        let alias = x.clone();
        a.free_scoped_handle(&x).unwrap();
        let z = a.allocate_scoped_handle(16, 8).unwrap();
        assert_eq!(a.free_scoped_handle(&alias), Err(SlabError::StaleHandle));
        assert!(a.resolve_scoped_handle(&z).is_ok());
        a.retire();
        assert_eq!(a.resolve_scoped_handle(&z), Err(SlabError::Retired));
        drop(a);
        let mut restarted = ActorSlabHeap::new(c).unwrap();
        let fresh = restarted.allocate_scoped_handle(16, 8).unwrap();
        assert_eq!(fresh.word(), x.word());
        assert_eq!(restarted.free_scoped_handle(&x), Err(SlabError::InvalidRef));
        assert!(restarted.resolve_scoped_handle(&fresh).is_ok());
    }

    #[test]
    fn fixed_ownership_metadata() {
        let reserve = 1 << 20;
        let charge = reserve / 4096 * 48;
        let c = Config::new(reserve, reserve);
        let raw = ActorSlabHeap::new_with_ownership_metadata_profile(c, 0, true).unwrap();
        assert_eq!(raw.ownership_metadata_bytes(), 0);
        let c = Config {
            handle_capacity: 4,
            handle_generation_bits: 2,
            ..c
        };
        assert!(matches!(
            ActorSlabHeap::new_with_ownership_metadata_profile(c, charge - 1, true),
            Err(SlabError::BudgetExceeded)
        ));
        let mut h = ActorSlabHeap::new_with_ownership_metadata_profile(c, charge, true).unwrap();
        assert_eq!(h.ownership_metadata_bytes(), charge);
        let mut handles = Vec::new();
        for i in 1..=4 {
            handles.push(h.allocate_handle(8192 * i, 8).unwrap());
            assert_eq!(h.ownership_metadata_bytes(), charge);
        }
        for x in handles {
            h.free_handle(x).unwrap();
        }
        assert_eq!(h.ownership_metadata_bytes(), charge);
        h.retire();
        assert_eq!(h.ownership_metadata_bytes(), 0);
    }

    #[test]
    fn ownership_metadata_budget() {
        let reserve = 1 << 20;
        let charge = reserve / PAGE_BYTES * 48;
        let c = Config::new(reserve, reserve);
        let raw = ActorSlabHeap::new_with_ownership_metadata_budget(c, 0).unwrap();
        assert_eq!(raw.ownership_metadata_bytes(), 0);
        assert_eq!(raw.ownership_metadata_reservation_bytes(), 0);
        let c = Config {
            handle_capacity: 4,
            handle_generation_bits: 2,
            ..c
        };
        assert!(matches!(
            ActorSlabHeap::new_with_ownership_metadata_budget(c, charge - 1),
            Err(SlabError::BudgetExceeded)
        ));
        let mut h = ActorSlabHeap::new_with_ownership_metadata_budget(c, charge).unwrap();
        assert_eq!(h.ownership_metadata_reservation_bytes(), charge);
        assert_eq!(h.ownership_metadata_bytes(), 48);
        let x = h.allocate_handle(8192, 8).unwrap();
        assert!(h.ownership_metadata_bytes() > 48 && h.ownership_metadata_bytes() <= charge);
        h.free_handle(x).unwrap();
        h.retire();
        assert_eq!(h.ownership_metadata_bytes(), 0);
        assert_eq!(h.ownership_metadata_reservation_bytes(), 0);
    }

    #[test]
    fn width_safe_extent_preflight() {
        let reserve = 0xffff_f000usize;
        let mut config = Config::new(reserve, 64 * 1024);
        config.commit_granule = usize::MAX;
        let mut heap = ActorSlabHeap::new(config).unwrap();
        assert_eq!(heap.allocate(reserve, 8), Err(SlabError::OutOfMemory));
        assert_eq!(
            heap.allocate(reserve - HEADER_BYTES, 8),
            Err(SlabError::BudgetExceeded)
        );
        assert_eq!(heap.stats().committed_bytes, 0);
        let raw = heap.allocate(16, 8).unwrap();
        assert_eq!(heap.stats().committed_bytes, 64 * 1024);
        heap.free(raw).unwrap();
        config.handle_capacity = 1 << 29;
        assert!(matches!(
            ActorSlabHeap::new(config),
            Err(SlabError::InvalidConfig)
        ));
        assert!(matches!(
            ActorSlabHeap::new(Config {
                handle_capacity: (1 << 29) + 1,
                ..config
            }),
            Err(SlabError::InvalidConfig)
        ));
    }

    #[test]
    fn slab_alignment_admission_is_fail_closed() {
        assert!(Ref32::from_offset(0).is_some());
        assert!(Ref32::from_offset(8).is_some());
        for offset in [1, 7, 9, usize::MAX] {
            assert!(Ref32::from_offset(offset).is_none());
        }
        assert_eq!(class_for(8, 0), None);
        for align in [8usize, 16, 32, 64] {
            let class = class_for(17, align).expect("aligned class");
            let bytes = CLASS_BYTES[class as usize] as usize;
            assert!(bytes >= 17);
            assert_eq!(bytes.checked_rem(align), Some(0));
        }
    }

    // Shared boundary inventory with Java #2751. This tests the word codec,
    // not physical capacity or authenticated owner admission.
    #[test]
    fn compressed32_reference_width_boundary_parity() {
        let words: [i128; 15] = [
            0,
            1,
            2,
            0x0fff_ffff,
            0x1000_0000,
            0x1000_0001,
            0x1fff_ffff,
            0x2000_0000,
            0x2000_0001,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_fffe,
            0xffff_ffff,
            0x1_0000_0000,
            -1,
        ];
        let mut accepted = 0;
        for word in words {
            let actual = u32::try_from(word).ok().and_then(Ref32::from_word);
            if !(1..=i128::from(u32::MAX)).contains(&word) {
                assert!(actual.is_none());
                continue;
            }
            let r = actual.expect("nonzero u32 word");
            let offset = u64::try_from((word - 1) * 8).unwrap();
            assert_eq!(r.offset(), offset);
            assert_eq!(u64::from(r.word()), u64::try_from(word).unwrap());
            if let Ok(native_offset) = usize::try_from(offset) {
                assert_eq!(Ref32::from_offset(native_offset), Some(r));
                assert_eq!(Ref32::from_offset(native_offset | 1), None);
            } else {
                // wasm32 cannot represent every decoded logical offset as usize.
                assert!(offset > usize::MAX as u64);
            }
            accepted += 1;
        }
        assert_eq!(accepted, 12);
        assert_eq!(Ref32::from_offset(0).unwrap().word(), 1);
        assert_eq!(Ref32::from_offset(1), None);
        assert_eq!(Ref32::from_word(0x2000_0000).unwrap().offset(), 0xffff_fff8);
        assert_eq!(
            Ref32::from_word(0x2000_0001).unwrap().offset(),
            0x1_0000_0000
        );
        let span = u64::from(u32::MAX) * 8;
        assert_eq!(Ref32::from_word(u32::MAX).unwrap().offset() + 8, span);
        if let Ok(native_span) = usize::try_from(span) {
            assert_eq!(Ref32::from_offset(native_span), None);
        }
    }

    // Same operation inventory as Java #2763; independent issuance oracle.
    #[test]
    fn actual_handle_history_refinement() {
        use std::collections::VecDeque;
        fn history(ops: &[usize], exhaust: bool, checks: &mut usize) {
            let mut c = Config::new(16384, 16384);
            c.commit_granule = 4096;
            c.handle_capacity = 2;
            c.handle_generation_bits = 2;
            let mut heap = ActorSlabHeap::new(c).unwrap();
            assert_eq!(
                (heap.handle_slot_bits(), heap.handle_max_generation()),
                (2, 3)
            );
            let mut queue = VecDeque::from([1usize, 2]);
            let mut active = Vec::<u32>::new();
            let mut issued = [0u32; 3];
            let mut retired = false;
            for &op in ops {
                let before = heap.stats();
                match op {
                    0 => {
                        let r = heap.allocate_handle(16, 8);
                        if retired || queue.is_empty() {
                            assert_eq!(
                                r,
                                Err(if retired {
                                    SlabError::Retired
                                } else {
                                    SlabError::HandleTableFull
                                })
                            );
                            assert_eq!(heap.stats(), before);
                        } else {
                            let slot = queue.pop_front().unwrap();
                            issued[slot] += 1;
                            let expected = 4 * issued[slot] + slot as u32;
                            assert_eq!(r, Ok(Handle32(expected)));
                            active.push(expected);
                        }
                    }
                    1 | 2 => {
                        if active.is_empty() {
                            assert_eq!(
                                heap.free_handle(Handle32(0)),
                                Err(if retired {
                                    SlabError::Retired
                                } else {
                                    SlabError::InvalidRef
                                })
                            );
                            assert_eq!(heap.stats(), before);
                        } else {
                            let i = if op == 1 { 0 } else { active.len() - 1 };
                            let word = active[i];
                            if retired {
                                assert_eq!(
                                    heap.free_handle(Handle32(word)),
                                    Err(SlabError::Retired)
                                );
                                assert_eq!(heap.stats(), before);
                            } else {
                                assert_eq!(heap.free_handle(Handle32(word)), Ok(()));
                                active.remove(i);
                                let slot = (word % 4) as usize;
                                if issued[slot] < 3 {
                                    queue.push_back(slot);
                                }
                            }
                        }
                    }
                    3 => {
                        assert_eq!(
                            heap.free_handle(Handle32(0)),
                            Err(if retired {
                                SlabError::Retired
                            } else {
                                SlabError::InvalidRef
                            })
                        );
                        assert_eq!(heap.stats(), before);
                    }
                    4 => {
                        let expected = if retired {
                            SlabError::Retired
                        } else if queue.is_empty() {
                            SlabError::HandleTableFull
                        } else {
                            SlabError::InvalidSize
                        };
                        assert_eq!(heap.allocate_handle(0, 8), Err(expected));
                        assert_eq!(heap.stats(), before);
                    }
                    5 => {
                        heap.retire();
                        retired = true;
                    }
                    _ => unreachable!(),
                }
                let mut first = None;
                for generation in 1..=3 {
                    for slot in 1..=2 {
                        let word = generation * 4 + slot;
                        let actual = heap.resolve_handle(Handle32(word));
                        if retired {
                            assert_eq!(actual, Err(SlabError::Retired));
                        } else if active.contains(&word) {
                            let r = actual.expect("live handle");
                            assert_ne!(Some(r), first);
                            first = Some(r);
                        } else {
                            assert_eq!(actual, Err(SlabError::StaleHandle));
                        }
                        *checks += 1;
                    }
                }
                assert_eq!(
                    heap.stats().live_objects,
                    if retired { 0 } else { active.len() }
                );
            }
            if exhaust {
                assert_eq!(heap.stats().quarantined_handles, 2);
                assert_eq!(heap.stats().live_objects, 0);
            }
        }
        let mut checks = 0;
        for n in 0..7776 {
            let mut v = n;
            let mut ops = [0; 5];
            for op in &mut ops {
                *op = v % 6;
                v /= 6;
            }
            history(&ops, false, &mut checks);
        }
        history(&[0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0], true, &mut checks);
        assert_eq!(checks, 233358);
        println!("HANDLE_HISTORY_PASS histories=7776 directed=1 comparisons={checks}");
    }

    #[test]
    fn wide_ref32_rejection_preserves_live_allocation() {
        // The logical codec is wider than a 32-bit host pointer. Reject the
        // decoded extent before narrowing, even if its low bits name a live
        // allocation. This test uses only a single committed page.
        let mut h = heap(PAGE_BYTES, PAGE_BYTES);
        let raw = h.allocate(16, 8).unwrap();
        h.bytes_mut(raw, 16).unwrap().fill(0x5a);
        let live = h.stats().live_objects;
        for high in 1..=7u32 {
            let word = raw.word().checked_add(high << 29).unwrap();
            let wide = Ref32::from_word(word).unwrap();
            assert_eq!(wide.offset(), raw.offset() + (u64::from(high) << 32));
            assert_eq!(h.bytes(wide, 16), Err(SlabError::InvalidRef));
            assert!(matches!(h.bytes_mut(wide, 16), Err(SlabError::InvalidRef)));
            assert_eq!(h.free(wide), Err(SlabError::InvalidRef));
            assert_eq!(h.stats().live_objects, live);
            assert_eq!(h.bytes(raw, 16).unwrap(), &[0x5a; 16]);
        }
        h.free(raw).unwrap();
        assert_eq!(h.stats().live_objects, 0);
    }

    #[test]
    fn words_are_four_bytes_on_every_host() {
        assert_eq!(core::mem::size_of::<Ref32>(), 4);
        assert_eq!(core::mem::size_of::<Option<Ref32>>(), 4);
        assert_eq!(core::mem::size_of::<Handle32>(), 4);
    }

    #[test]
    fn allocate_zeroed_resolve_and_double_free() {
        let mut h = heap(1 << 20, 1 << 20);
        assert_eq!(h.stats().committed_bytes, 0);
        let a = h.allocate(24, 8).unwrap();
        assert!(h.bytes(a, 24).unwrap().iter().all(|&b| b == 0));
        h.bytes_mut(a, 24).unwrap().fill(0xAB);
        assert!(h.bytes(a, 32).is_ok());
        assert_eq!(h.bytes(a, 33), Err(SlabError::InvalidSize));
        h.free(a).unwrap();
        assert_eq!(h.free(a), Err(SlabError::InvalidRef));
        assert_eq!(h.allocate(0, 8), Err(SlabError::InvalidSize));
        assert_eq!(h.allocate(8, 3), Err(SlabError::InvalidAlignment));
        assert_eq!(h.allocate(8, 128), Err(SlabError::InvalidAlignment));
        for align in [8usize, 16, 32, 64] {
            for size in [1usize, 17, 50, 100, 700, 2048] {
                let r = h.allocate(size, align).unwrap();
                assert_eq!(r.offset() % align as u64, 0);
                h.free(r).unwrap();
            }
        }
        assert_eq!(h.stats().live_objects, 0);
    }

    #[test]
    fn packing_and_cross_class_page_reuse() {
        let mut h = heap(1 << 20, 1 << 20);
        let refs: Vec<_> = (0..253).map(|_| h.allocate(16, 8).unwrap()).collect();
        assert_eq!(h.stats().live_pages, 2); // 252 per page
        let committed = h.stats().committed_bytes;
        for r in &refs {
            h.free(*r).unwrap();
        }
        assert_eq!((h.stats().live_pages, h.stats().free_pages), (0, 2));
        let big: Vec<_> = (0..4).map(|_| h.allocate(1000, 8).unwrap()).collect();
        assert_eq!(h.stats().committed_bytes, committed);
        for r in big {
            h.free(r).unwrap();
        }
    }

    #[test]
    fn forged_interior_and_tail_page_refs_fail_closed() {
        let mut h = heap(1 << 20, 1 << 20);
        let a = h.allocate(32, 8).unwrap();
        for w in [a.word() + 1, 1, u32::MAX, a.word() + 512] {
            assert_eq!(
                h.free(Ref32::from_word(w).unwrap()),
                Err(SlabError::InvalidRef),
                "word {w}"
            );
        }
        let big = h.allocate(3 * 4096, 8).unwrap();
        h.bytes_mut(big, 3 * 4096).unwrap().fill(0x01);
        let tail = Ref32::from_word(big.word() + (4096 / 8) as u32).unwrap();
        assert_eq!(h.free(tail), Err(SlabError::InvalidRef));
        h.free(big).unwrap();
        h.free(a).unwrap();
    }

    #[test]
    fn aggregate_peak_accounts_for_all_three_backings_and_denial_is_atomic() {
        let mut c = Config::new(4 * PAGE_BYTES, 4 * PAGE_BYTES);
        c.commit_granule = PAGE_BYTES;
        c.handle_capacity = 4;
        let page = core::mem::size_of::<Page>();
        let bitmap = BITMAP_BITS / 8;
        let first_peak = PAGE_BYTES + page + bitmap;
        let second_peak = first_peak + 2 * (PAGE_BYTES + page + bitmap);
        let mut denied = ActorSlabHeap::new_with_aggregate_peak_budget(c, second_peak - 1).unwrap();
        let before = denied.stats();
        for _ in 0..16 {
            assert_eq!(
                denied.allocate_handle(16, 8),
                Err(SlabError::BudgetExceeded)
            );
            assert_eq!(denied.stats(), before);
            assert_eq!(denied.aggregate_backing_capacity_bytes(), Some(first_peak));
        }
        let mut h = ActorSlabHeap::new_with_aggregate_peak_budget(c, second_peak).unwrap();
        let root = h.allocate_handle(16, 8).unwrap();
        let raw = h.resolve_handle(root).unwrap();
        h.bytes_mut(raw, 4).unwrap().copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(h.aggregate_backing_capacity_bytes(), Some(2 * first_peak));
        let before = h.stats();
        assert_eq!(
            h.allocate_handle(PAGE_BYTES, 8),
            Err(SlabError::BudgetExceeded)
        );
        assert_eq!(h.stats(), before);
        assert_eq!(h.resolve_handle(root).unwrap(), raw);
        assert_eq!(h.bytes(raw, 4).unwrap(), &[1, 2, 3, 4]);
        h.free_handle(root).unwrap();
        h.retire();
        assert_eq!(h.aggregate_backing_capacity_bytes(), Some(0));
        assert!(matches!(
            ActorSlabHeap::new_with_aggregate_peak_budget(c, first_peak - 1),
            Err(SlabError::BudgetExceeded)
        ));
    }

    #[test]
    fn strict_payload_peak_budget_rejects_net_only_growth() {
        let mut c = Config::new(4 * PAGE_BYTES, 4 * PAGE_BYTES);
        c.commit_granule = PAGE_BYTES;
        let mut h = ActorSlabHeap::new_with_payload_peak_budget(c, 2 * PAGE_BYTES).unwrap();
        let root = h.allocate(PAGE_BYTES - HEADER_BYTES, 8).unwrap();
        h.bytes_mut(root, 4).unwrap().copy_from_slice(&[1, 2, 3, 4]);
        let before = h.stats();
        for _ in 0..16 {
            assert_eq!(
                h.allocate(PAGE_BYTES - HEADER_BYTES, 8),
                Err(SlabError::BudgetExceeded)
            );
            assert_eq!(h.stats(), before);
            assert_eq!(h.payload_capacity_bytes(), PAGE_BYTES);
            assert_eq!(h.bytes(root, 4).unwrap(), &[1, 2, 3, 4]);
        }
        h.free(root).unwrap();
        let retry = h.allocate(PAGE_BYTES - HEADER_BYTES, 8).unwrap();
        assert_eq!(retry, root);
        assert_eq!(h.bytes(retry, 4).unwrap(), &[0; 4]);
        h.retire();
        assert_eq!(h.payload_capacity_bytes(), 0);
    }

    #[test]
    fn strict_payload_peak_budget_exact_fit_and_default_compatibility() {
        let mut c = Config::new(4 * PAGE_BYTES, 4 * PAGE_BYTES);
        c.commit_granule = PAGE_BYTES;
        let mut h = ActorSlabHeap::new_with_payload_peak_budget(c, 3 * PAGE_BYTES).unwrap();
        let a = h.allocate(PAGE_BYTES - HEADER_BYTES, 8).unwrap();
        h.bytes_mut(a, 1).unwrap()[0] = 73;
        let b = h.allocate(PAGE_BYTES - HEADER_BYTES, 8).unwrap();
        assert_eq!(h.payload_capacity_bytes(), 2 * PAGE_BYTES);
        assert_eq!(h.bytes(a, 1).unwrap(), &[73]);
        assert_eq!(h.bytes(b, 1).unwrap(), &[0]);
        assert_eq!(
            h.allocate(PAGE_BYTES - HEADER_BYTES, 8),
            Err(SlabError::BudgetExceeded)
        );
        let mut legacy = ActorSlabHeap::new(c).unwrap();
        for _ in 0..4 {
            legacy.allocate(PAGE_BYTES - HEADER_BYTES, 8).unwrap();
        }
        assert_eq!(legacy.stats().committed_bytes, 4 * PAGE_BYTES);
    }

    #[test]
    fn budget_failure_is_atomic() {
        let mut h = heap(1 << 20, 64 * 1024);
        let mut refs = Vec::new();
        let err = loop {
            match h.allocate(512, 8) {
                Ok(r) => refs.push(r),
                Err(e) => break e,
            }
        };
        assert_eq!(err, SlabError::BudgetExceeded);
        let before = h.stats();
        assert_eq!(h.allocate(100_000, 8), Err(SlabError::BudgetExceeded));
        assert_eq!(h.stats(), before);
        h.free(*refs.last().unwrap()).unwrap();
        assert!(h.allocate(512, 8).is_ok());
    }

    #[test]
    fn handles_fifo_stale_quarantine() {
        let mut c = Config::new(1 << 20, 1 << 20);
        c.handle_capacity = 4;
        let mut h = ActorSlabHeap::new(c).unwrap();
        assert_eq!(
            (h.handle_slot_bits(), h.handle_max_generation()),
            (3, (1 << 29) - 1)
        );
        let slot = |x: Handle32| x.0 & 7;
        let a = h.allocate_handle(40, 8).unwrap();
        let b = h.allocate_handle(40, 8).unwrap();
        assert_eq!((slot(a), slot(b)), (1, 2));
        h.free_handle(a).unwrap();
        assert_eq!(h.resolve_handle(a), Err(SlabError::StaleHandle));
        let (c1, d, e) = (
            h.allocate_handle(40, 8).unwrap(),
            h.allocate_handle(40, 8).unwrap(),
            h.allocate_handle(40, 8).unwrap(),
        );
        assert_eq!((slot(c1), slot(d), slot(e)), (3, 4, 1));
        assert_ne!(e, a);
        assert_eq!(h.allocate_handle(40, 8), Err(SlabError::HandleTableFull));

        let mut c = Config::new(1 << 20, 1 << 20);
        c.handle_capacity = 2;
        c.handle_generation_bits = 2;
        let mut small = ActorSlabHeap::new(c).unwrap();
        let mut n = 0;
        while let Ok(x) = small.allocate_handle(16, 8) {
            n += 1;
            small.free_handle(x).unwrap();
        }
        assert_eq!((n, small.stats().quarantined_handles), (6, 2));
        assert!(small.allocate(16, 8).is_ok());
    }

    #[test]
    fn handle_table_requires_live_entry() {
        let mut config = Config::new(1 << 20, 1 << 20);
        config.handle_capacity = 3;
        config.handle_generation_bits = 12;
        let mut heap = ActorSlabHeap::new(config).unwrap();
        let bits = heap.handle_slot_bits();
        for generation in 1..=4095u32 {
            for slot in 1..=3u32 {
                let candidate = Handle32((generation << bits) | slot);
                let before = heap.stats();
                assert_eq!(heap.resolve_handle(candidate), Err(SlabError::StaleHandle));
                assert_eq!(heap.free_handle(candidate), Err(SlabError::StaleHandle));
                assert_eq!(heap.stats(), before);
                let issued = heap.allocate_handle(32, 8).unwrap();
                assert_eq!(issued, candidate);
                let r = heap.resolve_handle(issued).unwrap();
                assert!(heap.bytes(r, 32).unwrap().iter().all(|b| *b == 0));
                heap.bytes_mut(r, 32).unwrap().fill(0x5a);
                heap.free_handle(issued).unwrap();
                assert_eq!(heap.resolve_handle(issued), Err(SlabError::StaleHandle));
            }
        }
        assert_eq!(heap.stats().quarantined_handles, 3);
        assert_eq!(heap.stats().live_objects, 0);
        assert_eq!(heap.allocate_handle(32, 8), Err(SlabError::HandleTableFull));
    }

    #[test]
    fn stress_integrity() {
        let mut h = heap(8 << 20, 8 << 20);
        let mut live: Vec<(Ref32, usize, u8)> = Vec::new();
        let mut lcg: u32 = 12345;
        let mut next = || {
            lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lcg >> 8
        };
        for _ in 0..100_000 {
            if live.is_empty() || next() % 100 < 55 {
                let bytes = if next() % 100 < 95 {
                    1 + next() as usize % 256
                } else {
                    2049 + next() as usize % 9000
                };
                if let Ok(r) = h.allocate(bytes, 8) {
                    let tag = next() as u8;
                    h.bytes_mut(r, bytes).unwrap().fill(tag);
                    live.push((r, bytes, tag));
                }
            } else {
                let i = next() as usize % live.len();
                let (r, bytes, tag) = live.swap_remove(i);
                assert!(h.bytes(r, bytes).unwrap().iter().all(|&b| b == tag));
                h.free(r).unwrap();
            }
        }
        for (r, _, _) in live {
            h.free(r).unwrap();
        }
        assert_eq!((h.stats().live_objects, h.stats().live_pages), (0, 0));
    }

    #[test]
    fn retire_is_terminal() {
        let mut h = heap(1 << 20, 1 << 20);
        let r = h.allocate(100, 8).unwrap();
        h.retire();
        assert_eq!(h.allocate(16, 8), Err(SlabError::Retired));
        assert_eq!(h.free(r), Err(SlabError::Retired));
        assert_eq!(h.stats().committed_bytes, 0);
    }

    #[test]
    fn golden_matches_cpp_heap() {
        let expected: Vec<u32> = include_str!("../tests/fixtures/actor_slab_heap_golden_v1.txt")
            .split_whitespace()
            .map(|w| w.parse().unwrap())
            .collect();
        assert_eq!(
            super::conformance::golden_script_v1(),
            expected,
            "Rust and C++ slab heaps disagree on ref32 words"
        );
    }
}

/// Cross-backend conformance: every backend's slab heap must turn this exact
/// op script into exactly these words (fixture
/// `tests/fixtures/actor_slab_heap_golden_v1.txt`, generated by the C++ heap).
pub mod conformance {
    use super::*;

    /// Words per op: allocate -> ref32 word; free -> 0;
    /// allocate_handle -> handle word then its resolved ref32 word; free_handle -> 1.
    pub fn golden_script_v1() -> Vec<u32> {
        let mut c = Config::new(16 << 20, 16 << 20);
        c.handle_capacity = 64;
        let mut h = ActorSlabHeap::new(c).expect("golden config");
        let mut out = Vec::new();
        let mut live: Vec<Ref32> = Vec::new();
        let mut handles: Vec<Handle32> = Vec::new();
        let mut lcg: u32 = 7;
        let mut next = || {
            lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lcg >> 8
        };
        let sizes = [
            8usize, 16, 24, 40, 64, 100, 200, 512, 1000, 2048, 3000, 9000,
        ];
        let aligns = [8usize, 16, 32, 64];
        for _ in 0..2000 {
            match next() % 10 {
                0..=4 => {
                    let size = sizes[next() as usize % sizes.len()];
                    let align = aligns[next() as usize % aligns.len()];
                    let r = h.allocate(size, align).expect("golden allocate");
                    out.push(r.word());
                    live.push(r);
                }
                5..=6 if !live.is_empty() => {
                    let i = next() as usize % live.len();
                    h.free(live.swap_remove(i)).expect("golden free");
                    out.push(0);
                }
                7 => {
                    if let Ok(x) = h.allocate_handle(sizes[next() as usize % 6], 8) {
                        out.push(x.0);
                        out.push(h.resolve_handle(x).expect("golden resolve").word());
                        handles.push(x);
                    }
                }
                8 if !handles.is_empty() => {
                    let i = next() as usize % handles.len();
                    h.free_handle(handles.swap_remove(i))
                        .expect("golden free_handle");
                    out.push(1);
                }
                _ => {}
            }
        }
        out
    }

    /// Canonical status codes shared by every backend (golden v2).
    pub fn code(e: SlabError) -> u32 {
        match e {
            SlabError::OutOfMemory => 1,
            SlabError::BudgetExceeded => 2,
            SlabError::InvalidSize => 3,
            SlabError::InvalidAlignment => 4,
            SlabError::InvalidRef => 5,
            SlabError::StaleHandle => 6,
            SlabError::HandleTableFull => 7,
            SlabError::Retired => 8,
            SlabError::InvalidConfig => 99,
        }
    }

    fn fail(e: SlabError) -> u32 {
        0x8000_0000 | code(e)
    }

    fn remember(v: &mut Vec<u32>, w: u32) {
        v.push(w);
        if v.len() > 8 {
            v.remove(0);
        }
    }

    /// Golden v2: failure paths and edge cases. Same script as the C++
    /// `tests/actor_slab_heap_golden_v2_test.cpp`; see that file for the format.
    pub fn golden_script_v2() -> Vec<u32> {
        let mut c = Config::new(256 * 1024, 128 * 1024);
        c.commit_granule = 16 * 1024;
        c.handle_capacity = 8;
        c.handle_generation_bits = 3;
        let mut h = ActorSlabHeap::new(c).expect("golden v2 config");
        let mut out = Vec::new();
        let mut lcg: u32 = 99;
        let mut next = || {
            lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lcg >> 8
        };
        let sizes = [
            0usize, 1, 8, 16, 17, 33, 48, 63, 64, 65, 100, 127, 128, 129, 255, 256, 257, 500, 1000,
            2047, 2048, 2049,
        ];
        let aligns = [1usize, 8, 16, 32, 64, 128, 3];
        let larges = [3000usize, 4033, 4032, 8000, 12000, 20000];
        let (mut live, mut freed, mut handles, mut freed_handles) = (
            Vec::<u32>::new(),
            Vec::<u32>::new(),
            Vec::<u32>::new(),
            Vec::<u32>::new(),
        );
        let word = |w: u32| Ref32::from_word(w).expect("nonzero word");
        for _ in 0..3000 {
            let v = next() % 16;
            if v <= 5 {
                let s = sizes[next() as usize % 22];
                let a = aligns[next() as usize % 7];
                match h.allocate(s, a) {
                    Ok(r) => {
                        out.push(r.word());
                        live.push(r.word());
                    }
                    Err(e) => out.push(fail(e)),
                }
            } else if v <= 8 {
                if live.is_empty() {
                    continue;
                }
                let i = next() as usize % live.len();
                let w = live[i];
                out.push(h.free(word(w)).map_or_else(fail, |_| 0));
                live.swap_remove(i);
                remember(&mut freed, w);
            } else if v == 9 {
                if freed.is_empty() {
                    continue;
                }
                let w = freed[next() as usize % freed.len()];
                let r = h.free(word(w));
                out.push(r.map_or_else(fail, |_| 0));
                if r.is_ok() {
                    if let Some(i) = live.iter().position(|&l| l == w) {
                        live.swap_remove(i);
                    }
                }
            } else if v <= 11 {
                match h.allocate_handle(sizes[1 + next() as usize % 12], 8) {
                    Ok(x) => {
                        out.push(x.0);
                        handles.push(x.0);
                    }
                    Err(e) => out.push(fail(e)),
                }
            } else if v <= 13 {
                if handles.is_empty() {
                    continue;
                }
                let i = next() as usize % handles.len();
                let w = handles[i];
                out.push(h.free_handle(Handle32(w)).map_or_else(fail, |_| 0));
                handles.swap_remove(i);
                remember(&mut freed_handles, w);
            } else if v == 14 {
                if freed_handles.is_empty() {
                    continue;
                }
                let w = freed_handles[next() as usize % freed_handles.len()];
                out.push(
                    h.resolve_handle(Handle32(w))
                        .map_or_else(fail, |r| r.word()),
                );
            } else {
                match h.allocate(larges[next() as usize % 6], 8) {
                    Ok(r) => {
                        out.push(r.word());
                        live.push(r.word());
                    }
                    Err(e) => out.push(fail(e)),
                }
            }
        }
        let st = h.stats();
        out.extend([
            st.live_objects as u32,
            st.live_pages as u32,
            st.free_pages as u32,
            st.quarantined_handles,
            st.committed_bytes as u32,
        ]);
        out
    }
}

#[cfg(test)]
mod golden_v3_tests {
    #[test]
    fn golden_v3_matches_cpp_heap() {
        let expected: Vec<u32> = include_str!("../tests/fixtures/actor_slab_heap_golden_v3.txt")
            .split_whitespace()
            .map(|w| w.parse().unwrap())
            .collect();
        let got = super::conformance::golden_script_v2();
        assert_eq!(got.len(), expected.len(), "golden v3 length");
        if let Some(i) = (0..got.len()).find(|&i| got[i] != expected[i]) {
            panic!("golden v3 word {i}: {} != {}", got[i], expected[i]);
        }
    }
}

#[allow(unexpected_cfgs)]
#[cfg(kani)]
mod kani_arithmetic {
    use super::*;

    #[kani::proof]
    fn offset_encoding_exact_domain() {
        let offset: usize = kani::any();
        let result = Ref32::from_offset(offset);
        let mathematical = offset as u128;
        let valid = mathematical % 8 == 0 && mathematical / 8 < u32::MAX as u128;
        assert_eq!(result.is_some(), valid);
        if let Some(r) = result {
            assert_eq!(r.word() as u128, mathematical / 8 + 1);
            assert_eq!(r.offset() as u128, mathematical);
        }
    }

    #[kani::proof]
    fn word_decoding_exact_domain() {
        let word: u32 = kani::any();
        let result = Ref32::from_word(word);
        assert_eq!(result.is_some(), word != 0);
        if let Some(r) = result {
            assert_eq!(r.word(), word);
            let mathematical = (word as u128 - 1) * 8;
            assert_eq!(r.offset() as u128, mathematical);
            if mathematical <= usize::MAX as u128 {
                assert_eq!(Ref32::from_offset(r.offset() as usize), Some(r));
            }
        }
    }

    #[kani::proof]
    #[kani::unwind(26)]
    fn class_admission_and_minimality() {
        let bytes: usize = kani::any();
        let align: usize = kani::any();
        kani::assume(bytes >= 1 && bytes <= MAX_SMALL);
        kani::assume(align >= 8 && align <= MAX_ALIGNMENT && align.is_power_of_two());
        let index =
            class_for(bytes, align).expect("largest class fits admitted small request") as usize;
        assert!(index < CLASS_BYTES.len());
        let size = CLASS_BYTES[index] as usize;
        assert!(size >= bytes && size % align == 0);
        for i in 0..index {
            let smaller = CLASS_BYTES[i] as usize;
            assert!(smaller < bytes || smaller % align != 0);
        }
        let blocks = blocks_in_page(size) as usize;
        assert!(blocks > 0 && blocks <= BITMAP_BITS);
        assert!(HEADER_BYTES + blocks * size <= PAGE_BYTES);
        let block: usize = kani::any();
        kani::assume(block < blocks);
        let start = HEADER_BYTES + block * size;
        assert_eq!(start % align, 0);
        assert!(start + size <= PAGE_BYTES);
    }

    // Non-vacuity controls require actual counterexamples. Run separately.
    #[kani::proof]
    fn mutant_wrong_ref_word() {
        let offset: usize = kani::any();
        kani::assume(offset <= 1024 && offset % 8 == 0);
        let r = Ref32::from_offset(offset).unwrap();
        assert_eq!(r.word() as usize, offset / 8);
    }

    #[kani::proof]
    #[kani::unwind(26)]
    fn mutant_wrong_class_size() {
        let bytes: usize = kani::any();
        kani::assume(bytes >= 1 && bytes <= MAX_SMALL);
        let i = class_for(bytes, 8).unwrap() as usize;
        assert_eq!(CLASS_BYTES[i] as usize, bytes);
    }
}
