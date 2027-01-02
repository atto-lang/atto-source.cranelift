//! The code of a `finally` or a `defer` in an ownership graph.
//!
//! It runs on every way out of its body, and each way leads to another place.
//! The checker checks the code once, with what any way out may have done. A
//! graph needs one copy for each way, or a path could come in by a `break` and
//! go on after the body as if it had ended normally.
use super::{Audit, Block, Node, Op, Scope};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

/// A function with more blocks has no graph. Cleanups inside cleanups multiply.
const MAX_BLOCKS: usize = 2048;

/// A way out of a body.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Exit {
    Normal,
    Throw,
    Return,
    Continue,
    Break,
}
const EXITS: [Exit; 5] = [
    Exit::Normal,
    Exit::Throw,
    Exit::Return,
    Exit::Continue,
    Exit::Break,
];

/// Where a path that leaves goes first, and what ends before it gets there.
#[derive(Clone)]
pub(super) struct Target {
    pub(super) block: usize,
    /// The locals that stay.
    pub(super) entry: Scope,
    /// How many of the calls around the path stay.
    pub(super) calls: usize,
}
/// A body whose cleanup is not checked yet.
pub(super) struct Protected {
    entry: Scope,
    calls: usize,
    loops: usize,
    handlers: usize,
    /// A block for each of `EXITS`.
    exits: [usize; EXITS.len()],
}
/// A cleanup that is being checked. Its blocks start at `first`.
pub(in super::super) struct Cleanup {
    entry: Scope,
    exits: Vec<(Exit, usize)>,
    first: usize,
    first_loan: u32,
}
impl Audit {
    pub(in super::super) fn protect_enter(&mut self, scope: &Scope) {
        self.statement_end();
        let exits = EXITS.map(|_| self.block());
        self.protected.push(Protected {
            entry: scope.clone(),
            calls: self.call_loans.len(),
            loops: self.loops.len(),
            handlers: self.handlers.len(),
            exits,
        });
        self.may_throw(scope);
    }
    /// The cleanup that a path leaving by `exit` runs next.
    pub(super) fn cleanup_before(&self, exit: Exit) -> Option<Target> {
        let inner = self.protected.last().filter(|body| match exit {
            Exit::Normal | Exit::Return => true,
            Exit::Throw => body.handlers == self.handlers.len(),
            Exit::Continue | Exit::Break => body.loops == self.loops.len(),
        })?;
        let at = EXITS.iter().position(|other| *other == exit);
        Some(Target {
            block: inner.exits[at.expect("one block for each exit")],
            entry: inner.entry.clone(),
            calls: inner.calls,
        })
    }
    pub(super) fn leave_to(&mut self, target: &Target, scope: &Scope) {
        self.statement_end();
        self.end_calls_after(target.calls);
        self.cleanup(scope, &target.entry, true);
        self.jump(target.block);
    }
    /// The body ended, and the checker goes on with its cleanup.
    pub(in super::super) fn cleanup_enter(&mut self, scope: &Scope) -> Cleanup {
        self.statement_end();
        self.may_throw(scope);
        if self.current.is_some()
            && let Some(target) = self.cleanup_before(Exit::Normal)
        {
            self.leave_to(&target, scope);
        }
        let body = self.protected.pop().expect("audited body with a cleanup");
        let exits = EXITS
            .into_iter()
            .zip(body.exits)
            .filter(|(_, block)| self.has_way_to(*block))
            .collect::<Vec<_>>();
        let first = self.block();
        // If the checker stops in the cleanup, every way out leads to that place.
        for (_, block) in &exits {
            self.blocks[*block].visited = true;
            self.connect(*block, first);
        }
        self.enter(first);
        let first_loan = self.next_loan;
        // A statement of the cleanup can throw to an outer handler.
        self.may_throw(&body.entry);
        Cleanup {
            entry: body.entry,
            exits,
            first,
            first_loan,
        }
    }
    /// Give each way out its own copy of the cleanup, and continue on that way.
    pub(in super::super) fn cleanup_leave(&mut self, scope: &Scope, cleanup: &Cleanup) {
        self.statement_end();
        let end = self.leave_branch(scope, &cleanup.entry);
        let blocks = cleanup.first..self.blocks.len();
        let loans = cleanup.first_loan..self.next_loan;
        if blocks.end + blocks.len() * cleanup.exits.len() > MAX_BLOCKS {
            self.unsupported("too many copies of cleanups for an ownership graph");
            self.current = end;
            return;
        }
        let mut ways = Vec::new();
        for (at, (exit, block)) in cleanup.exits.iter().enumerate() {
            let first = match at {
                0 => cleanup.first,
                _ => self.copy_blocks(blocks.clone(), loans.clone()),
            };
            self.blocks[*block].successors = vec![first];
            ways.push((*exit, end.map(|end| end - cleanup.first + first)));
        }
        let mut normal = None;
        for (exit, end) in ways {
            let Some(end) = end else { continue };
            self.enter(end);
            match exit {
                Exit::Normal => normal = self.current.take(),
                Exit::Throw => self.throw_edge(&cleanup.entry),
                Exit::Return => self.return_scope(&cleanup.entry),
                Exit::Continue => self.loop_edge(&cleanup.entry, true),
                Exit::Break => self.loop_edge(&cleanup.entry, false),
            }
        }
        self.current = normal;
    }
    /// Copy `blocks` to the end and return the first new one. A loan or an owner
    /// begins in one place, so those that begin in these blocks get new numbers.
    fn copy_blocks(&mut self, blocks: Range<usize>, loans: Range<u32>) -> usize {
        let defined = |blocks: &[Block]| {
            let nodes = blocks.iter().flat_map(|block| &block.nodes);
            nodes
                .filter_map(|node| match node.op {
                    Op::Init(owner) | Op::Move(_, owner) => Some(owner),
                    _ => None,
                })
                .collect::<BTreeSet<_>>()
        };
        let mut before = defined(&self.blocks[..blocks.start]);
        before.extend(defined(&self.blocks[blocks.end..]));
        let owners = defined(&self.blocks[blocks.clone()])
            .difference(&before)
            .map(|owner| (*owner, self.fresh_owner()))
            .collect::<HashMap<_, _>>();
        let owner = |owner: u32| owners.get(&owner).copied().unwrap_or(owner);
        for (old, new) in &owners {
            for kind in [&mut self.handles, &mut self.plain] {
                if kind.contains(old) {
                    kind.insert(*new);
                }
            }
        }
        let loans = loans
            .map(|loan| {
                let number = self.new_loan();
                if self.named_loans.contains(&loan) {
                    self.named_loans.insert(number);
                }
                if let Some(cell) = self.cells.get(&loan).copied() {
                    self.cells.insert(number, owner(cell));
                }
                (loan, number)
            })
            .collect::<HashMap<_, _>>();
        let loan = |loan: u32| loans.get(&loan).copied().unwrap_or(loan);
        let new_first = self.blocks.len();
        for id in blocks.clone() {
            let block = &self.blocks[id];
            let nodes = block.nodes.iter().map(|node| Node {
                source: node.source,
                op: match &node.op {
                    Op::Init(of) => Op::Init(owner(*of)),
                    Op::Read(of) => Op::Read(owner(*of)),
                    Op::Borrow(of, by, mutable) => Op::Borrow(owner(*of), loan(*by), *mutable),
                    Op::ReadThrough(of, by) => Op::ReadThrough(owner(*of), loan(*by)),
                    Op::EndBorrow(by) => Op::EndBorrow(loan(*by)),
                    Op::Release(by) => Op::Release(loan(*by)),
                    Op::Move(from, into) => Op::Move(owner(*from), owner(*into)),
                    Op::Drop(of) => Op::Drop(owner(*of)),
                    Op::Hold(by) => Op::Hold(by.iter().map(|by| loan(*by)).collect()),
                    Op::Suspend => Op::Suspend,
                    Op::Return => Op::Return,
                },
            });
            let successors = block
                .successors
                .iter()
                .map(|next| match blocks.contains(next) {
                    true => next - blocks.start + new_first,
                    false => *next,
                });
            let copy = Block {
                nodes: nodes.collect(),
                successors: successors.collect(),
                visited: block.visited,
            };
            self.blocks.push(copy);
        }
        new_first
    }
}
