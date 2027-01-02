//! Loans of locals that `set` may change.
//!
//! The recorder names one loan per such local, a cell, for whichever loan the
//! local has at that moment. A graph needs a loan with one lender and one place
//! where it starts. This pass follows every path and puts those in.
//!
//! Where paths meet that left different loans in a cell that is still needed,
//! each path holds its loan to its end, and one new loan per possible lender
//! starts there. So the local is usable only if its loan was open on every path,
//! and each possible lender stays lent, which is also the rule of the checker.
use super::{Audit, Block, Node, Op};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The loans that each cell has: their lenders and their numbers.
type Held = BTreeMap<u32, BTreeSet<(u32, u32)>>;
/// The loans that start where paths meet, by block and cell, then by lender.
type Joins = BTreeMap<(usize, u32), BTreeMap<u32, u32>>;

impl Audit {
    pub(super) fn resolve_cells(&mut self) {
        if self.cells.is_empty() || self.unavailable.is_some() {
            return;
        }
        let order = self.reachable_in_order();
        let mut before = vec![Vec::new(); self.blocks.len()];
        for &id in &order {
            for &next in &self.blocks[id].successors {
                before[next].push(id);
            }
        }
        let needed = self.cells_needed(&order);
        let starts = self.number_loans(&order);
        let mut joins = Joins::new();
        let ends = loop {
            let ends = self.follow(&order, &before, &needed, &starts, &joins);
            if !self.add_joins(&order, &before, &needed, &ends, &mut joins) {
                break ends;
            }
        };
        if !self.lenders_are_there(&order, &before, &joins) {
            self.unsupported("one of several lenders is gone on a path");
            return;
        }
        let rewritten = order
            .iter()
            .map(|&id| {
                let held = Self::held_at(id, &before, &needed, &ends, &joins);
                (id, self.rewrite(id, held, &starts, Some(&joins)).0)
            })
            .collect::<Vec<_>>();
        for (id, nodes) in rewritten {
            self.blocks[id].nodes = nodes;
        }
        self.hold_to_joins(&order, &ends, &joins);
    }
    /// The blocks that a path from the start reaches. Each comes after the ones
    /// that lead to it, except over the edge back of a loop.
    fn reachable_in_order(&self) -> Vec<usize> {
        let (mut order, mut seen) = (Vec::new(), HashSet::from([0]));
        let mut stack = vec![(0, 0)];
        while let Some((id, at)) = stack.pop() {
            let Some(&next) = self.blocks[id].successors.get(at) else {
                order.push(id);
                continue;
            };
            stack.push((id, at + 1));
            if self.blocks[next].visited && seen.insert(next) {
                stack.push((next, 0));
            }
        }
        order.reverse();
        order
    }
    /// The cells whose loans are needed at the start of each block.
    fn cells_needed(&self, order: &[usize]) -> Vec<BTreeSet<u32>> {
        // A cell that borrows from another cell needs the loans of that one.
        let by_owner = self
            .cells
            .iter()
            .map(|(cell, owner)| (*owner, *cell))
            .collect::<HashMap<_, _>>();
        let mut from = HashMap::<u32, BTreeSet<u32>>::new();
        for node in order.iter().flat_map(|id| &self.blocks[*id].nodes) {
            if let Op::Borrow(lender, loan, _) = node.op
                && self.cells.contains_key(&loan)
                && let Some(cell) = by_owner.get(&lender)
            {
                from.entry(loan).or_default().insert(*cell);
            }
        }
        let mut needed = vec![BTreeSet::new(); self.blocks.len()];
        loop {
            let mut changed = false;
            for &id in order.iter().rev() {
                let block = &self.blocks[id];
                let mut open = Self::needed_after(block, &needed);
                for node in block.nodes.iter().rev() {
                    self.step_back(&node.op, &mut open);
                    let mut more = open.iter().copied().collect::<Vec<_>>();
                    while let Some(cell) = more.pop() {
                        let lenders = from.get(&cell).into_iter().flatten();
                        more.extend(lenders.copied().filter(|cell| open.insert(*cell)));
                    }
                }
                open.retain(|loan| self.cells.contains_key(loan));
                if open != needed[id] {
                    needed[id] = open;
                    changed = true;
                }
            }
            if !changed {
                return needed;
            }
        }
    }
    /// A number for each loan that a cell gets, by block and position.
    fn number_loans(&mut self, order: &[usize]) -> HashMap<(usize, usize), u32> {
        let (mut starts, mut used) = (HashMap::new(), HashSet::new());
        for &id in order {
            for at in 0..self.blocks[id].nodes.len() {
                if let Op::Borrow(_, cell, _) = self.blocks[id].nodes[at].op
                    && self.cells.contains_key(&cell)
                {
                    let loan = if used.insert(cell) {
                        cell
                    } else {
                        self.new_named_loan()
                    };
                    starts.insert((id, at), loan);
                }
            }
        }
        starts
    }
    fn new_named_loan(&mut self) -> u32 {
        let loan = self.next_loan;
        self.next_loan += 1;
        self.named_loans.insert(loan);
        loan
    }
    /// What the cells have at the end of each block.
    fn follow(
        &self,
        order: &[usize],
        before: &[Vec<usize>],
        needed: &[BTreeSet<u32>],
        starts: &HashMap<(usize, usize), u32>,
        joins: &Joins,
    ) -> Vec<Option<Held>> {
        let mut ends = vec![None; self.blocks.len()];
        for &id in order {
            let held = Self::held_at(id, before, needed, &ends, joins);
            ends[id] = Some(self.rewrite(id, held, starts, None).1);
        }
        ends
    }
    /// What the cells that are needed have at the start of a block.
    fn held_at(
        id: usize,
        before: &[Vec<usize>],
        needed: &[BTreeSet<u32>],
        ends: &[Option<Held>],
        joins: &Joins,
    ) -> Held {
        let mut held = Held::new();
        for &cell in &needed[id] {
            let loans = match joins.get(&(id, cell)) {
                Some(loans) => Some(loans.iter().map(|(from, loan)| (*from, *loan)).collect()),
                // All of them have the same, or `add_joins` adds a join.
                None => before[id]
                    .iter()
                    .find_map(|from| ends[*from].as_ref())
                    .and_then(|end| end.get(&cell).cloned()),
            };
            held.extend(loans.map(|loans| (cell, loans)));
        }
        held
    }
    /// Whether some paths meet with different loans and had no join for it yet.
    fn add_joins(
        &mut self,
        order: &[usize],
        before: &[Vec<usize>],
        needed: &[BTreeSet<u32>],
        ends: &[Option<Held>],
        joins: &mut Joins,
    ) -> bool {
        let none = BTreeSet::new();
        let mut added = false;
        for &id in order {
            for &cell in &needed[id] {
                let mut left = before[id]
                    .iter()
                    .filter_map(|from| ends[*from].as_ref())
                    .map(|end| end.get(&cell).unwrap_or(&none));
                let Some(first) = left.next() else {
                    continue;
                };
                let others = left.collect::<Vec<_>>();
                let same = others.iter().all(|other| *other == first);
                if same && !joins.contains_key(&(id, cell)) {
                    continue;
                }
                let lenders = others.into_iter().chain([first]).flatten();
                for (lender, _) in lenders {
                    let join = joins.entry((id, cell)).or_default();
                    if !join.contains_key(lender) {
                        join.insert(*lender, self.new_named_loan());
                        added = true;
                    }
                }
            }
            // What follows was worked out without these joins.
            if added {
                return true;
            }
        }
        false
    }
    /// The block with real loans in place of cells, and what the cells have at
    /// its end. With `joins`, the loans that start here come first.
    fn rewrite(
        &self,
        id: usize,
        mut held: Held,
        starts: &HashMap<(usize, usize), u32>,
        joins: Option<&Joins>,
    ) -> (Vec<Node>, Held) {
        let block = &self.blocks[id];
        let source = block.nodes.first().map_or(self.node, |node| node.source);
        let mut nodes = joins
            .into_iter()
            .flat_map(|joins| joins.range((id, 0)..=(id, u32::MAX)))
            .flat_map(|(_, loans)| loans)
            .map(|(lender, loan)| Node {
                source,
                op: Op::Borrow(*lender, *loan, false),
            })
            .collect::<Vec<_>>();
        for (at, node) in block.nodes.iter().enumerate() {
            let mut push = |op| {
                nodes.push(Node {
                    source: node.source,
                    op,
                });
            };
            match &node.op {
                Op::Borrow(lender, cell, _) if self.cells.contains_key(cell) => {
                    let loan = starts[&(id, at)];
                    held.insert(*cell, BTreeSet::from([(*lender, loan)]));
                    push(Op::Borrow(*lender, loan, false));
                }
                Op::Release(cell) => {
                    held.remove(cell);
                }
                Op::ReadThrough(_, cell) if self.cells.contains_key(cell) => {
                    for (lender, loan) in self.loans_of(*cell, &held) {
                        push(Op::ReadThrough(lender, loan));
                    }
                }
                Op::Hold(loans) => {
                    let (cells, mut real): (Vec<_>, Vec<_>) =
                        loans.iter().partition(|loan| self.cells.contains_key(loan));
                    for cell in cells {
                        real.extend(self.loans_of(cell, &held).iter().map(|(_, loan)| loan));
                    }
                    real.sort_unstable();
                    real.dedup();
                    push(Op::Hold(real));
                }
                op => push(op.clone()),
            }
        }
        (nodes, held)
    }
    /// The loans that a use of `cell` needs, also those of cells that lend to it.
    fn loans_of(&self, cell: u32, held: &Held) -> BTreeSet<(u32, u32)> {
        let (mut result, mut seen) = (BTreeSet::new(), HashSet::from([cell]));
        let mut next = vec![cell];
        while let Some(cell) = next.pop() {
            for loan in held.get(&cell).into_iter().flatten() {
                result.insert(*loan);
                let lender = self.cells.iter().find(|(_, owner)| **owner == loan.0);
                next.extend(
                    lender
                        .map(|(cell, _)| *cell)
                        .filter(|cell| seen.insert(*cell)),
                );
            }
        }
        result
    }
    /// A join lends each possible lender on every path. That can only be shown if
    /// no path has moved it, although a path where nothing borrows it may do so.
    fn lenders_are_there(&self, order: &[usize], before: &[Vec<usize>], joins: &Joins) -> bool {
        if joins.is_empty() {
            return true;
        }
        let mut ends = vec![None::<BTreeSet<u32>>; self.blocks.len()];
        let start = |id: usize, ends: &[Option<BTreeSet<u32>>]| {
            before[id]
                .iter()
                .filter_map(|from| ends[*from].clone())
                .reduce(|left, right| left.intersection(&right).copied().collect())
                .unwrap_or_default()
        };
        loop {
            let mut changed = false;
            for &id in order {
                let mut owned = start(id, &ends);
                for node in &self.blocks[id].nodes {
                    match node.op {
                        Op::Init(owner) => {
                            owned.insert(owner);
                        }
                        Op::Move(from, into) => {
                            owned.remove(&from);
                            owned.insert(into);
                        }
                        Op::Drop(owner) => {
                            owned.remove(&owner);
                        }
                        _ => {}
                    }
                }
                if ends[id].as_ref() != Some(&owned) {
                    ends[id] = Some(owned);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        joins.iter().all(|((id, _), loans)| {
            let owned = start(*id, &ends);
            loans.keys().all(|lender| owned.contains(lender))
        })
    }
    /// On each edge to a join, the loans that the path had last that long.
    fn hold_to_joins(&mut self, order: &[usize], ends: &[Option<Held>], joins: &Joins) {
        for &id in order {
            for at in 0..self.blocks[id].successors.len() {
                let next = self.blocks[id].successors[at];
                let held = ends[id].as_ref().expect("followed block");
                let loans = joins
                    .range((next, 0)..=(next, u32::MAX))
                    .filter_map(|((_, cell), _)| held.get(cell))
                    .flatten()
                    .map(|(_, loan)| *loan)
                    .collect::<BTreeSet<_>>();
                if loans.is_empty() {
                    continue;
                }
                let source = self.blocks[id]
                    .nodes
                    .last()
                    .map_or(self.node, |node| node.source);
                let edge = self.blocks.len();
                self.blocks.push(Block {
                    nodes: vec![Node {
                        source,
                        op: Op::Hold(loans.into_iter().collect()),
                    }],
                    successors: vec![next],
                    visited: true,
                });
                self.blocks[id].successors[at] = edge;
            }
        }
    }
}
