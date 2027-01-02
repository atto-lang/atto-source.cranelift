//! Ownership observation of the bounded synchronous/hosted nominal profile.
//!
//! These typed events are recorded by the real source checker, before
//! publication. A rejected function can contribute its checked counterexample
//! prefix, but unsupported operations must produce an unavailable report.
use super::{Access, Binding, BorrowReport, Declarations, Loan, Scope, Signature, Ty};
#[path = "nominal_borrow_cells.rs"]
mod cells;
#[path = "nominal_borrow_cleanup.rs"]
mod cleanups;
use cleanups::{Exit, Protected, Target};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;

#[derive(Clone)]
enum Op {
    Init(u32),
    Read(u32),
    Borrow(u32, u32, bool),
    ReadThrough(u32, u32),
    EndBorrow(u32),
    /// A cell stops borrowing. `cells` resolves it.
    Release(u32),
    Move(u32, u32),
    Drop(u32),
    /// Loans that are still open here, although no read below shows why.
    Hold(Vec<u32>),
    Suspend,
    Return,
}
#[derive(Clone)]
struct Node {
    source: u64,
    op: Op,
}
#[derive(Default)]
struct Block {
    nodes: Vec<Node>,
    successors: Vec<usize>,
    visited: bool,
}
struct LoopEdge {
    header: usize,
    /// Where `continue` and the end of the body go: the step of a `for`, or
    /// the header.
    next: usize,
    exit: usize,
    entry: Scope,
    /// How many of the calls around a statement of the loop are around the loop.
    calls: usize,
}
/// A local that holds a loan.
struct Alias {
    /// The owner that it borrows, or the `handle` of a changing loan.
    lender: u32,
    loan: u32,
    /// What loans that are made through a changing loan borrow. They exclude
    /// each other and a use of this local, but not this local's own loan.
    handle: Option<u32>,
    /// The local whose changing loan this one goes through.
    through: Option<usize>,
    /// `set` may change what this local holds. `loan` then stands for whichever
    /// loan it has, and the local also owns: its value, or the place for a loan.
    cell: bool,
}
struct CallLoan {
    lender: u32,
    loan: u32,
    /// An object without a name, which the call releases.
    temporary: bool,
    /// The local that is lent on, if it holds a loan itself.
    through: Option<usize>,
}
pub(super) struct Audit {
    blocks: Vec<Block>,
    current: Option<usize>,
    node: u64,
    next_owner: u32,
    next_loan: u32,
    aliases: HashMap<usize, Alias>,
    handles: HashSet<u32>,
    /// Locals that hold plain data, which `take!` can end all the same.
    plain: HashSet<u32>,
    /// The loan of each cell, and the owner that the cell is.
    cells: HashMap<u32, u32>,
    task_results: HashMap<usize, u32>,
    pending_moves: Vec<(usize, u32)>,
    call_loans: Vec<CallLoan>,
    receiver: Option<usize>,
    /// Loans of names. Each ends after its last use, which `end_loans` finds.
    named_loans: HashSet<u32>,
    stopped: bool,
    pub(super) next_bind_from: Option<usize>,
    loops: Vec<LoopEdge>,
    handlers: Vec<Target>,
    protected: Vec<Protected>,
    /// The local that holds the message of a receive, which no name owns.
    message: Option<usize>,
    unavailable: Option<String>,
}
impl Audit {
    pub(super) fn new() -> Self {
        Self {
            blocks: vec![Block {
                visited: true,
                ..Block::default()
            }],
            current: Some(0),
            node: 1,
            next_owner: 1024,
            next_loan: 1,
            aliases: HashMap::new(),
            handles: HashSet::new(),
            plain: HashSet::new(),
            cells: HashMap::new(),
            task_results: HashMap::new(),
            pending_moves: Vec::new(),
            call_loans: Vec::new(),
            receiver: None,
            named_loans: HashSet::new(),
            stopped: false,
            next_bind_from: None,
            loops: Vec::new(),
            handlers: Vec::new(),
            protected: Vec::new(),
            message: None,
            unavailable: None,
        }
    }
    pub(super) fn unsupported(&mut self, reason: &str) {
        if self.unavailable.is_none() {
            self.unavailable = Some(reason.to_owned());
        }
    }
    pub(super) fn source_node(&mut self) {
        self.node += 1;
    }
    fn push(&mut self, op: Op) {
        if let Some(block) = self.current {
            self.blocks[block].nodes.push(Node {
                source: self.node,
                op,
            });
        }
    }
    fn owner(index: usize) -> u32 {
        index as u32 + 1
    }
    fn fresh_owner(&mut self) -> u32 {
        let id = self.next_owner;
        self.next_owner += 1;
        id
    }
    fn new_loan(&mut self) -> u32 {
        let id = self.next_loan;
        self.next_loan += 1;
        id
    }
    fn borrow(&mut self, owner: u32, mutable: bool) -> u32 {
        let id = self.new_loan();
        self.push(Op::Borrow(owner, id, mutable));
        id
    }
    /// `rebinds` says whether `set` may give the local another value.
    pub(super) fn bind(
        &mut self,
        index: usize,
        ty: Ty,
        access: Access,
        root: Option<usize>,
        rebinds: bool,
    ) {
        let source = self.next_bind_from.take();
        if ty == Ty::MailToken {
            // The message in it has an owner of its own.
            return;
        }
        if !ty.owner() {
            self.plain.insert(Self::owner(index));
            self.push(Op::Init(Self::owner(index)));
            return;
        }
        self.source_node();
        if !matches!(
            ty,
            Ty::Class(_)
                | Ty::TaskFuture(_)
                | Ty::Error
                | Ty::ErrorClass(_)
                | Ty::Array(_)
                | Ty::Option(_)
                | Ty::Result(_)
                | Ty::Owning(_)
                | Ty::OwningProduct(_)
        ) {
            self.unsupported("owner type outside nominal borrow observation profile");
        }
        let owner = Self::owner(index);
        let rebinds = rebinds && matches!(ty, Ty::Class(_));
        if access == Access::Own {
            if rebinds {
                self.new_cell(index, owner);
            }
            if let Some(from) = source.and_then(|source| {
                self.pending_moves
                    .iter()
                    .position(|(index, _)| *index == source)
            }) {
                let (_, incoming) = self.pending_moves.remove(from);
                self.push(Op::Move(incoming, owner));
            } else {
                self.push(Op::Init(owner));
            }
            if matches!(ty, Ty::TaskFuture(_)) {
                let result = self.fresh_owner();
                self.push(Op::Init(result));
                self.task_results.insert(index, result);
            }
        } else if matches!(access, Access::Read | Access::Write) {
            let (lender, through) = if let Some(root) = root {
                self.lender(source, root)
            } else {
                // Formal's logical external owner is separate from its loan.
                self.push(Op::Init(owner));
                (owner, None)
            };
            if rebinds && access == Access::Read && root.is_some() {
                self.push(Op::Init(owner));
                let loan = self.new_cell(index, lender);
                self.push(Op::Borrow(lender, loan, false));
                return;
            }
            let loan = self.borrow(lender, access == Access::Write);
            let handle = (access == Access::Write).then(|| self.fresh_owner());
            if let Some(handle) = handle {
                self.handles.insert(handle);
                self.push(Op::Init(handle));
            }
            self.named_loans.insert(loan);
            let alias = Alias {
                lender,
                loan,
                handle,
                through,
                cell: false,
            };
            self.aliases.insert(index, alias);
        }
    }
    /// `lender` is what the local borrows at first, or the local itself.
    fn new_cell(&mut self, index: usize, lender: u32) -> u32 {
        let loan = self.new_named_loan();
        self.cells.insert(loan, Self::owner(index));
        let alias = Alias {
            lender,
            loan,
            handle: None,
            through: None,
            cell: true,
        };
        self.aliases.insert(index, alias);
        if self.handles.contains(&lender) {
            self.unsupported("changing loan lent to a local that set may change");
        }
        loan
    }
    fn is_cell(&self, local: usize) -> bool {
        self.aliases.get(&local).is_some_and(|alias| alias.cell)
    }
    /// What a loan of `local` borrows, and the local that it goes through if
    /// that one holds a loan. A loan of something else is a loan of `root`.
    fn lender(&mut self, local: Option<usize>, root: usize) -> (u32, Option<usize>) {
        if local.is_none()
            && self.aliases.iter().any(|(index, alias)| {
                let mut lenders = self.chain(*index).map(|alias| alias.lender);
                alias.handle.is_some() && lenders.any(|lender| lender == Self::owner(root))
            })
        {
            self.unsupported("part of a changing loan outside ownership graph profile");
        }
        // A cell lends what it has borrowed from one lender, which `root` names.
        // If it has several, or a value, `root` is the cell.
        let local = local.filter(|local| !self.is_cell(*local)).unwrap_or(root);
        match self.aliases.get(&local) {
            Some(alias) if alias.cell => (Self::owner(local), Some(local)),
            Some(alias) => (alias.handle.unwrap_or(alias.lender), Some(local)),
            None => (Self::owner(local), None),
        }
    }
    /// The loan that `local` holds and those that it goes through.
    fn chain(&self, local: usize) -> impl Iterator<Item = &Alias> {
        std::iter::successors(self.aliases.get(&local), |alias| {
            self.aliases.get(&alias.through?)
        })
    }
    /// A use through `local` needs every loan on the way to the owner.
    pub(super) fn read_through(&mut self, local: usize) {
        let loans: Vec<_> = self
            .chain(local)
            .map(|alias| Op::ReadThrough(alias.lender, alias.loan))
            .collect();
        for loan in loans {
            self.push(loan);
        }
    }
    fn open_loans(&self, scope: &Scope) -> Vec<u32> {
        let open = |binding: &&Binding| !binding.loan_expired && !binding.loan_ended;
        self.held_by(scope.values().filter(open))
    }
    fn held_by<'a>(&self, bindings: impl Iterator<Item = &'a Binding>) -> Vec<u32> {
        let mut loans = bindings
            .flat_map(|binding| self.chain(binding.index).map(|alias| alias.loan))
            .collect::<Vec<_>>();
        loans.sort_unstable();
        loans.dedup();
        loans
    }
    /// The checker stops in this scope. A later statement, which the graph will
    /// not show, needs the loans that are open.
    pub(super) fn stopped(&mut self, scope: &Scope) {
        if !std::mem::replace(&mut self.stopped, true) {
            if scope.values().any(|binding| binding.widened) {
                // The reason may be a later statement of the loop.
                self.unsupported(
                    "local that borrows after a round outside ownership graph profile",
                );
            }
            // Here a loan that is over on one of the paths is open as well: the
            // checker refuses a change of its lender for the other path.
            let open = self.held_by(scope.values().filter(|binding| {
                !binding.loan_expired && (!binding.loan_ended || binding.lent_by().next().is_some())
            }));
            self.push(Op::Hold(open));
            // The call that they belong to does not get done.
            for lent in std::mem::take(&mut self.call_loans).iter().rev() {
                self.push(Op::EndBorrow(lent.loan));
            }
        }
    }
    /// The next round, or a statement after the loop, which the graph will not
    /// show, uses `binding` as the round left it.
    pub(super) fn needed_later(&mut self, binding: &Binding) {
        if binding.moved {
            self.read(binding);
        } else if binding.ty == Ty::MailToken {
            self.read_message();
        } else {
            self.unsupported("part of an owner moved by a round outside ownership graph profile");
        }
    }
    pub(super) fn read(&mut self, binding: &Binding) {
        if !binding.ty.owner() {
            if binding.moved {
                self.push(Op::Read(Self::owner(binding.index)));
            }
            return;
        }
        if let Some(alias) = self.aliases.get(&binding.index) {
            let handle = match alias.cell {
                true => Some(Self::owner(binding.index)),
                false => alias.handle,
            };
            self.read_through(binding.index);
            if let Some(handle) = handle {
                self.push(Op::Read(handle));
            }
        } else {
            self.push(Op::Read(Self::owner(binding.index)));
        }
    }
    /// `set` gives a local that holds plain data a value, also after `take!`.
    pub(super) fn set_plain(&mut self, binding: &Binding) {
        let owner = Self::owner(binding.index);
        self.push(Op::Drop(owner));
        self.push(Op::Init(owner));
    }
    pub(super) fn take(&mut self, binding: &Binding) {
        let owner = if self.is_cell(binding.index) {
            Self::owner(binding.lent_by().next().unwrap_or(binding.index))
        } else {
            self.chain(binding.index)
                .last()
                .map_or(Self::owner(binding.index), |alias| alias.lender)
        };
        let into = self.fresh_owner();
        self.push(Op::Move(owner, into));
        self.pending_moves.push((binding.index, into));
    }
    /// Move the value that is in `local` to what the statement does with it.
    pub(super) fn hand_over(&mut self, local: usize) {
        let into = self.fresh_owner();
        self.push(Op::Move(Self::owner(local), into));
        self.pending_moves.push((local, into));
    }
    /// A receive owns its message of type `ty`, which is in `local`.
    pub(super) fn message(&mut self, local: usize, ty: Ty) {
        if ty.owner() {
            self.bind(local, ty, Access::Own, None, false);
            self.message = Some(local);
        }
    }
    pub(super) fn read_message(&mut self) {
        if let Some(local) = self.message {
            self.push(Op::Read(Self::owner(local)));
        }
    }
    pub(super) fn take_message(&mut self) {
        if let Some(local) = self.message {
            self.hand_over(local);
        }
    }
    pub(super) fn take_task_result(&mut self, binding: &Binding) {
        if let Some(&result) = self.task_results.get(&binding.index) {
            let into = self.fresh_owner();
            self.push(Op::Move(result, into));
            self.pending_moves.push((usize::MAX, into));
        } else {
            self.unsupported("missing task result right");
        }
    }
    pub(super) fn call_begin(&self) -> usize {
        self.call_loans.len()
    }
    /// Lend `local`, or something else that belongs to `root`, during a call.
    pub(super) fn call_borrow(&mut self, local: Option<usize>, root: usize, mutable: bool) {
        let (lender, through) = self.lender(local, root);
        let loan = self.borrow(lender, mutable);
        self.call_loans.push(CallLoan {
            lender,
            loan,
            temporary: false,
            through,
        });
    }
    /// Lend the object that a method is called on, until the arguments are there.
    pub(super) fn lend_receiver(&mut self, local: Option<usize>, root: usize, mutable: bool) {
        self.receiver = Some(self.call_begin());
        self.call_borrow(local, root, mutable);
    }
    /// Where the loans of the call that `lend_receiver` began start.
    pub(super) fn receiver_lent(&mut self) -> Option<usize> {
        self.receiver.take()
    }
    /// `name.field = value`, `borrow! mut name` or a changing method on
    /// `name`: nothing else may use it at this moment.
    pub(super) fn write(&mut self, binding: &Binding) {
        if binding.ty.owner() {
            let root = match self.is_cell(binding.index) {
                true => binding.loan_root.unwrap_or(binding.index),
                false => binding.index,
            };
            if binding.access != Access::Own && root == binding.index && self.is_cell(root) {
                self.unsupported("write through one of several loans");
            }
            let mark = self.call_begin();
            self.call_borrow(Some(binding.index), root, true);
            self.call_end(mark, None, true);
        }
    }
    /// `set name <- value;` for an owner. `source` is the local that the value
    /// is in, if it is one. `root` is what the value borrows, unless it is owned.
    pub(super) fn replace(
        &mut self,
        binding: &Binding,
        source: Option<usize>,
        owned: bool,
        root: Option<usize>,
    ) {
        let owner = Self::owner(binding.index);
        let cell = self
            .aliases
            .get(&binding.index)
            .filter(|alias| alias.cell)
            .map(|alias| alias.loan);
        if !owned {
            let root = root.filter(|root| *root < super::MAX_LOCALS && *root != binding.index);
            let (Some(cell), Some(root)) = (cell, root) else {
                self.unsupported("set to a loan outside bounded ownership observation");
                return;
            };
            let (lender, _) = self.lender(source, root);
            if self.handles.contains(&lender) {
                self.unsupported("changing loan lent to a local that set may change");
            }
            self.push(Op::Drop(owner));
            self.push(Op::Init(owner));
            self.push(Op::Borrow(lender, cell, false));
            return;
        }
        if let Some(cell) = cell {
            self.push(Op::Release(cell));
        } else if binding.access != Access::Own || self.aliases.contains_key(&binding.index) {
            self.unsupported("set of a local that borrows outside bounded ownership observation");
            return;
        }
        self.push(Op::Drop(owner));
        let moved = source.and_then(|source| {
            self.pending_moves
                .iter()
                .position(|(index, _)| *index == source)
        });
        if let Some(at) = moved {
            let (_, incoming) = self.pending_moves.remove(at);
            self.push(Op::Move(incoming, owner));
        } else {
            self.push(Op::Init(owner));
        }
    }
    pub(super) fn call_temporary_borrow(&mut self, mutable: bool) {
        // The source checker has proved a fresh owned nominal temporary
        // with storage in the current region. Its call-local logical
        // owner is distinct from any caller binding.
        let lender = self.fresh_owner();
        self.push(Op::Init(lender));
        let loan = self.borrow(lender, mutable);
        self.call_loans.push(CallLoan {
            lender,
            loan,
            temporary: true,
            through: None,
        });
    }
    pub(super) fn call_end(&mut self, mark: usize, projection: Option<&[bool]>, synchronous: bool) {
        let loans = self.call_loans.split_off(mark);
        if !synchronous && !loans.is_empty() {
            // The callee keeps these loans while it is suspended. Ending them
            // here would hide a live loan from the independent verifier.
            self.unsupported(
                "loan retained by a suspending callee outside ownership graph profile",
            );
        }
        if let Some(projected) = projection {
            if projected.len() != loans.len() {
                self.unsupported("named result loan inventory does not match typed input origins");
            } else {
                for (lent, &possible_origin) in loans.iter().zip(projected) {
                    if possible_origin {
                        self.push(Op::ReadThrough(lent.lender, lent.loan));
                    }
                }
            }
        }
        for lent in loans.into_iter().rev() {
            if let Some(local) = lent.through {
                self.read_through(local);
            }
            self.end_call_loan(lent.lender, lent.loan, lent.temporary);
        }
    }
    fn end_call_loan(&mut self, lender: u32, loan: u32, temporary: bool) {
        self.push(Op::EndBorrow(loan));
        if temporary {
            self.push(Op::Drop(lender));
        }
    }
    pub(super) fn statement_end(&mut self) {
        // Each remaining take-result has been consumed by a checked call or
        // join. It is no longer a live caller-owned temporary.
        for (_, owner) in std::mem::take(&mut self.pending_moves) {
            self.push(Op::Drop(owner));
        }
    }
    pub(super) fn park(&mut self, scope: &Scope, forced: bool) {
        if forced {
            let open = self.open_loans(scope);
            self.push(Op::Suspend);
            self.push(Op::Hold(open));
        } else {
            self.push(Op::Suspend);
        }
    }
    fn cleanup(&mut self, scope: &Scope, retained: &Scope, drop: bool) {
        let mut locals = scope
            .values()
            .filter(|binding| {
                !retained
                    .values()
                    .any(|earlier| earlier.index == binding.index)
            })
            .collect::<Vec<_>>();
        locals.sort_by_key(|binding| std::cmp::Reverse(binding.index));
        for binding in locals.into_iter().filter(|_| drop) {
            if !binding.ty.owner() {
                self.push(Op::Drop(Self::owner(binding.index)));
            } else if let Some(alias) = self.aliases.get(&binding.index).filter(|alias| !alias.cell)
            {
                let (handle, lender) = (alias.handle, alias.lender);
                if let Some(handle) = handle {
                    self.push(Op::Drop(handle));
                }
                if lender == Self::owner(binding.index) {
                    // The array of a loop that has no other name.
                    self.push(Op::Drop(lender));
                }
            } else if binding.ty.owner()
                && (binding.access == Access::Own || self.is_cell(binding.index))
            {
                if let Some(&result) = self.task_results.get(&binding.index) {
                    self.push(Op::Drop(result));
                }
                self.push(Op::Drop(Self::owner(binding.index)));
            }
        }
    }
    /// The calls that are around this path, but not around where it goes, do not
    /// get done. Other paths still have them.
    fn end_calls_after(&mut self, calls: usize) {
        for at in (calls..self.call_loans.len()).rev() {
            let lent = &self.call_loans[at];
            self.end_call_loan(lent.lender, lent.loan, lent.temporary);
        }
    }
    pub(super) fn return_scope(&mut self, scope: &Scope) {
        if let Some(target) = self.cleanup_before(Exit::Return) {
            self.leave_to(&target, scope);
            return;
        }
        self.statement_end();
        // An argument can leave the function, so the call around it is not done.
        self.end_calls_after(0);
        self.cleanup(scope, &Scope::new(), false);
        if let Some(local) = self.message {
            self.push(Op::Drop(Self::owner(local)));
        }
        self.push(Op::Return);
        self.current = None;
    }
    fn block(&mut self) -> usize {
        let id = self.blocks.len();
        self.blocks.push(Block::default());
        id
    }
    pub(super) fn enter(&mut self, block: usize) {
        self.blocks[block].visited = true;
        self.current = Some(block);
    }
    fn connect(&mut self, from: usize, to: usize) {
        if !self.blocks[from].successors.contains(&to) {
            self.blocks[from].successors.push(to);
        }
    }
    fn jump(&mut self, to: usize) {
        if let Some(from) = self.current.take() {
            self.connect(from, to);
        }
    }
    pub(super) fn split(&mut self) -> (usize, usize) {
        let (yes, no) = (self.block(), self.block());
        if let Some(from) = self.current.take() {
            self.connect(from, yes);
            self.connect(from, no);
        }
        (yes, no)
    }
    pub(super) fn leave_branch(&mut self, scope: &Scope, before: &Scope) -> Option<usize> {
        if self.current.is_some() {
            self.cleanup(scope, before, true);
        }
        self.current.take()
    }
    /// The locals of `scope` that `retained` does not have end here.
    pub(super) fn leave_scope(&mut self, scope: &Scope, retained: &Scope) {
        self.cleanup(scope, retained, true);
    }
    /// How many moves the statement still has to put somewhere.
    pub(super) fn pending(&self) -> usize {
        self.pending_moves.len()
    }
    /// End a path that gives a value. An owner that it moved, after the first
    /// `moves` ones of the statement, becomes the value. What follows sees one
    /// new owner, whichever path ran.
    pub(super) fn leave_value(&mut self, moves: usize) -> Option<usize> {
        for (_, owner) in self
            .pending_moves
            .split_off(moves.min(self.pending_moves.len()))
        {
            self.push(Op::Drop(owner));
        }
        self.current.take()
    }
    pub(super) fn join(&mut self, left: Option<usize>, right: Option<usize>) {
        self.join_all(&[left, right]);
    }
    /// Continue after branches that ended in `ends`; `None` for one that left.
    pub(super) fn join_all(&mut self, ends: &[Option<usize>]) {
        if ends.iter().all(Option::is_none) {
            self.current = None;
            return;
        }
        let join = self.block();
        for from in ends.iter().copied().flatten() {
            self.connect(from, join);
        }
        self.enter(join);
    }
    pub(super) fn loop_enter(&mut self, scope: &Scope) {
        let (header, exit) = (self.block(), self.block());
        self.jump(header);
        self.enter(header);
        self.loops.push(LoopEdge {
            header,
            next: header,
            exit,
            entry: scope.clone(),
            calls: self.call_loans.len(),
        });
    }
    pub(super) fn loop_edge(&mut self, scope: &Scope, continuing: bool) {
        let Some(edge) = self.loops.last() else {
            self.unsupported("loop edge outside audited loop");
            return;
        };
        let (exit, block) = match continuing {
            true => (Exit::Continue, edge.next),
            false => (Exit::Break, edge.exit),
        };
        let target = self.cleanup_before(exit).unwrap_or_else(|| Target {
            block,
            entry: edge.entry.clone(),
            calls: edge.calls,
        });
        self.leave_to(&target, scope);
    }
    /// The loop over an array has another element, or it ends.
    pub(super) fn loop_element(&mut self) {
        let (body, end) = self.split();
        let exit = self.loops.last().expect("audited loop").exit;
        self.enter(end);
        self.jump(exit);
        self.enter(body);
    }
    /// What the loop over an array kept for itself ends with it.
    pub(super) fn leave_array_loop(&mut self, around: &Scope, scope: &Scope, array: usize) {
        if self.current.is_some() {
            self.cleanup(around, scope, true);
        }
        // No name is left for what the loop and its body borrowed.
        self.aliases.retain(|local, _| *local < array);
    }
    /// The condition of a `for` is done. It leads to the end, or to the body.
    pub(super) fn loop_test(&mut self) {
        let (body, end) = self.split();
        let step = self.block();
        let edge = self.loops.last_mut().expect("audited loop");
        edge.next = step;
        let exit = edge.exit;
        self.enter(end);
        self.jump(exit);
        self.enter(body);
    }
    /// The body of a `for` is done, and its step follows.
    pub(super) fn loop_step(&mut self, scope: &Scope) {
        if self.current.is_some() {
            self.loop_edge(scope, true);
        }
        let edge = self.loops.last_mut().expect("audited loop");
        let step = std::mem::replace(&mut edge.next, edge.header);
        if self.has_way_to(step) {
            self.enter(step);
        }
    }
    fn has_way_to(&self, block: usize) -> bool {
        let mut blocks = self.blocks.iter();
        blocks.any(|from| from.successors.contains(&block))
    }
    pub(super) fn loop_exit(&mut self, scope: &Scope) {
        if self.current.is_some() {
            self.loop_edge(scope, true);
        }
        let edge = self.loops.pop().expect("audited loop");
        if self.has_way_to(edge.exit) {
            self.enter(edge.exit);
        } else {
            self.current = None;
        }
    }
    /// The checker assumes that any statement in a `try` can throw. So the
    /// handler can start with what was there before the body, and with what is
    /// there after it; `catch_enter` adds the second edge.
    pub(super) fn try_enter(&mut self, scope: &Scope) {
        self.statement_end();
        let block = self.block();
        self.handlers.push(Target {
            block,
            entry: scope.clone(),
            calls: self.call_loans.len(),
        });
        self.may_throw(scope);
    }
    /// Record that the operation just observed may throw. A checked call or
    /// await inside `try` can enter the handler without an explicit `throw!`,
    /// so its ownership effects must reach the handler on their own edge. An
    /// escaping failure outside `try` ends the frame and has no later use.
    pub(super) fn may_throw(&mut self, scope: &Scope) {
        if self.current.is_none() {
            return;
        }
        let Some(target) = self.thrown_to() else {
            return;
        };
        let (raised, resumed) = self.split();
        self.enter(raised);
        // These temporaries stay pending on the normal path. Unwinding ends
        // enclosing call loans and drops them on this edge only.
        self.end_calls_after(target.calls);
        for (_, owner) in self.pending_moves.clone() {
            self.push(Op::Drop(owner));
        }
        self.cleanup(scope, &target.entry, true);
        self.jump(target.block);
        self.enter(resumed);
    }
    /// Where a failure goes that no handler between has caught.
    fn thrown_to(&self) -> Option<Target> {
        self.cleanup_before(Exit::Throw)
            .or_else(|| self.handlers.last().cloned())
    }
    pub(super) fn throw_edge(&mut self, scope: &Scope) {
        if let Some(target) = self.thrown_to() {
            self.leave_to(&target, scope);
        } else {
            self.return_scope(scope);
        }
    }
    pub(super) fn catch_enter(&mut self, scope: &Scope) -> Option<usize> {
        self.statement_end();
        self.may_throw(scope);
        let handler = self.handlers.pop().expect("audited try");
        let normal = self.leave_branch(scope, &handler.entry);
        if !self.has_way_to(handler.block) {
            self.unsupported("handler has no observed exceptional edge");
        }
        self.enter(handler.block);
        // A statement of the handler can throw to an outer one.
        self.may_throw(&handler.entry);
        normal
    }
    /// The named loans that are needed at the start of `nodes`, given those
    /// needed at their end.
    fn needed_before(&self, nodes: &[Node], mut needed: BTreeSet<u32>) -> BTreeSet<u32> {
        for node in nodes.iter().rev() {
            self.step_back(&node.op, &mut needed);
        }
        needed
    }
    fn step_back(&self, op: &Op, needed: &mut BTreeSet<u32>) {
        match op {
            Op::Borrow(_, loan, _) | Op::Release(loan) => {
                needed.remove(loan);
            }
            op => needed.extend(self.named_uses(op)),
        }
    }
    fn named_uses<'a>(&'a self, op: &'a Op) -> impl Iterator<Item = u32> + 'a {
        let used = match op {
            Op::ReadThrough(_, loan) => std::slice::from_ref(loan),
            Op::Hold(loans) => loans,
            _ => &[],
        };
        used.iter()
            .copied()
            .filter(|loan| self.named_loans.contains(loan))
    }
    /// The reachable blocks, with an end for every named loan right after its
    /// last use. Where only one of two branches still needs a loan, the edge to
    /// the other gets a block of its own that ends it.
    fn lower(&self) -> Vec<(usize, Vec<Node>, Vec<usize>)> {
        // A changing loan that nothing else goes through needs no handle.
        let borrowed: HashSet<u32> = self
            .blocks
            .iter()
            .flat_map(|block| &block.nodes)
            .filter_map(|node| match node.op {
                Op::Borrow(lender, ..) => Some(lender),
                _ => None,
            })
            .collect();
        // Plain data is copied. It has a place in the graph only if `take!` ends
        // its use somewhere.
        let taken: HashSet<u32> = self
            .blocks
            .iter()
            .flat_map(|block| &block.nodes)
            .filter_map(|node| match node.op {
                Op::Move(owner, _) => Some(owner),
                _ => None,
            })
            .collect();
        let shown = |op: &Op| match op {
            Op::Init(owner) | Op::Read(owner) | Op::Drop(owner) => {
                (!self.handles.contains(owner) || borrowed.contains(owner))
                    && (!self.plain.contains(owner) || taken.contains(owner))
            }
            Op::Hold(_) => false,
            _ => true,
        };
        let mut reachable = HashSet::new();
        let mut stack = vec![0usize];
        while let Some(id) = stack.pop() {
            if self.blocks[id].visited && reachable.insert(id) {
                stack.extend(self.blocks[id].successors.iter().copied());
            }
        }
        let mut needed = vec![BTreeSet::new(); self.blocks.len()];
        loop {
            let mut changed = false;
            for (id, block) in self.blocks.iter().enumerate().rev() {
                if !reachable.contains(&id) {
                    continue;
                }
                let end = Self::needed_after(block, &needed);
                let start = self.needed_before(&block.nodes, end);
                if start != needed[id] {
                    needed[id] = start;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let calls = self.open_call_loans(&reachable);
        let (mut result, mut edges) = (Vec::new(), Vec::new());
        for (id, block) in self.blocks.iter().enumerate() {
            if !reachable.contains(&id) {
                continue;
            }
            let end = Self::needed_after(block, &needed);
            let mut open = end.clone();
            let mut nodes = Vec::new();
            for node in block.nodes.iter().rev() {
                let last_uses = match &node.op {
                    // Nothing uses it at all.
                    Op::Borrow(_, loan, _)
                        if self.named_loans.contains(loan) && !open.contains(loan) =>
                    {
                        vec![*loan]
                    }
                    op => self
                        .named_uses(op)
                        .filter(|loan| !open.contains(loan))
                        .collect(),
                };
                nodes.extend(last_uses.into_iter().map(|loan| Node {
                    source: node.source,
                    op: Op::EndBorrow(loan),
                }));
                self.step_back(&node.op, &mut open);
                if shown(&node.op) {
                    nodes.push(node.clone());
                }
            }
            nodes.reverse();
            // Complete the known rejected execution prefix, not an invented
            // source path. The failing typed operation precedes this marker.
            // An edge to a handler that was not checked ends here too.
            if !block.successors.iter().any(|next| reachable.contains(next))
                && !nodes
                    .last()
                    .is_some_and(|node| matches!(node.op, Op::Return))
            {
                // The call that an argument was for does not get done here.
                let ended = calls[id].iter().rev().map(|loan| Op::EndBorrow(*loan));
                nodes.extend(ended.chain([Op::Return]).map(|op| Node {
                    source: self.node,
                    op,
                }));
            }
            let mut successors = Vec::new();
            for &next in block.successors.iter().filter(|id| reachable.contains(id)) {
                let ended = end.difference(&needed[next]).copied().collect::<Vec<_>>();
                if ended.is_empty() {
                    successors.push(next);
                    continue;
                }
                let edge = self.blocks.len() + edges.len();
                let source = nodes.last().map_or(self.node, |node| node.source);
                let ends = ended.into_iter().map(|loan| Node {
                    source,
                    op: Op::EndBorrow(loan),
                });
                edges.push((edge, ends.collect(), vec![next]));
                successors.push(edge);
            }
            result.push((id, nodes, successors));
        }
        result.extend(edges);
        result
    }
    /// The loans of unfinished calls at the end of each block.
    fn open_call_loans(&self, reachable: &HashSet<usize>) -> Vec<BTreeSet<u32>> {
        let mut ends = vec![BTreeSet::new(); self.blocks.len()];
        let mut work = vec![(0, BTreeSet::new())];
        let mut seen = HashSet::new();
        while let Some((id, mut open)) = work.pop() {
            // Every path to a block has the same calls around it.
            if !reachable.contains(&id) || !seen.insert(id) {
                continue;
            }
            for node in &self.blocks[id].nodes {
                match node.op {
                    Op::Borrow(_, loan, _) if !self.named_loans.contains(&loan) => {
                        open.insert(loan);
                    }
                    Op::EndBorrow(loan) => {
                        open.remove(&loan);
                    }
                    _ => {}
                }
            }
            let next = self.blocks[id].successors.iter();
            work.extend(next.map(|next| (*next, open.clone())));
            ends[id] = open;
        }
        ends
    }
    fn needed_after(block: &Block, needed: &[BTreeSet<u32>]) -> BTreeSet<u32> {
        block
            .successors
            .iter()
            .flat_map(|next| needed[*next].iter().copied())
            .collect()
    }
    pub(super) fn report(
        mut self,
        name: &str,
        function_id: usize,
        identity: &BorrowReport<'_>,
        result: &Result<(), String>,
    ) -> String {
        let (backend, commit, source, digest) = (
            identity.backend,
            identity.compiler_git_sha,
            identity.source_path,
            identity.source_sha256,
        );
        let message = result.as_ref().err().map(String::as_str).unwrap_or("");
        let code = if message.contains("E_BORROW_ACROSS_SUSPENSION") {
            "E_LOAN_SUSPEND"
        } else if message.contains("E_MOVED:")
            || message.contains("use after move")
            || message.contains("loop-carried owner move")
        {
            "E_MOVED"
        } else if message.contains("E_BORROW:")
            || message.contains("conflicting")
            || message.contains("E_BORROW_SUSP_CALL_REQUIRES_IMMEDIATE_AWAIT")
        {
            "E_BORROW"
        } else if message.contains("E_LIFETIME") {
            "E_LIFETIME"
        } else {
            "E_SYNTAX"
        };
        let local = if result.is_ok() {
            "{\"verdict\":\"accept\"}".to_owned()
        } else {
            format!(
                "{{\"verdict\":\"reject\",\"code\":{},\"message\":{}}}",
                quoted(code),
                quoted(message)
            )
        };
        let mut output = format!(
            "{{\"schema\":\"atto-borrow-backend-report-v1\",\"backend\":{},\"compilerGitSha\":{},\"sourcePath\":{},\"function\":{},\"local\":{}",
            quoted(backend),
            quoted(commit),
            quoted(source),
            quoted(name),
            local
        );
        self.resolve_cells();
        // Refused for the kind of access that a value has or a parameter takes,
        // before the operation could have an effect on an owner.
        let kind_of_access = message.contains("result requires an owned value")
            || message.contains("take! requires a consuming formal");
        if let Some(reason) = self.unavailable.as_deref().or_else(|| {
            (kind_of_access || matches!(code, "E_SYNTAX" | "E_LIFETIME") && result.is_err())
                .then_some("local admission stopped outside ownership graph profile")
        }) {
            write!(output, ",\"mirUnavailable\":{}}}", quoted(reason)).unwrap();
            return output;
        }
        let blocks = self.lower();
        // Census the typed ownership IR before rendering its wire instructions.
        let count: usize = blocks.iter().map(|(_, nodes, _)| nodes.len()).sum();
        write!(output, ",\"mir\":{{\"version\":\"atto-borrow-mir-v1\",\"producer\":{{\"compilerGitSha\":{},\"sourceSha256\":{},\"sourceUnitId\":1,\"functionId\":{}}},\"entry\":0,\"expectedInstructionIds\":{:?},\"blocks\":[",
            quoted(commit), quoted(digest), function_id, (1..=count).collect::<Vec<_>>()).unwrap();
        let mut instruction = 0;
        for (position, (id, nodes, successors)) in blocks.iter().enumerate() {
            if position > 0 {
                output.push(',');
            }
            write!(output, "{{\"id\":{id},\"instructions\":[").unwrap();
            for (position, node) in nodes.iter().enumerate() {
                if position > 0 {
                    output.push(',');
                }
                instruction += 1;
                let (effect, op) = node.op.wire();
                write!(output, "{{\"instructionId\":{instruction},\"sourceNodeId\":{},\"effect\":{},\"op\":{op}}}",
                    node.source, quoted(effect)).unwrap();
            }
            write!(output, "],\"successors\":{successors:?}}}").unwrap();
        }
        output.push_str("]}");
        if result.is_err() {
            output.push_str(",\"note\":\"observed typed rejection prefix; local admission stops at the first error\"");
        }
        output.push('}');
        output
    }
}
impl Declarations {
    /// Why no graph can show what this function does, if its signature says so.
    pub(super) fn without_graph(&self, signature: &Signature) -> Option<&'static str> {
        if signature.routine {
            return Some("routine outside bounded ownership observation");
        }
        let actor = signature.actor;
        if actor.is_some_and(|actor| !self.records_actor(actor)) {
            return Some("actor outside bounded ownership observation");
        }
        let mut lent = signature.params.iter().filter(|p| p.loan != Loan::Take);
        if signature.suspends && lent.any(|formal| formal.ty.owner()) {
            return Some("pinned formal suspend proof unavailable");
        }
        None
    }
}
/// The record of a source that failed before any function was checked.
pub(super) fn not_analysed(identity: &BorrowReport<'_>, message: &str) -> String {
    format!(
        "{{\"schema\":\"atto-borrow-backend-report-v1\",\"backend\":{},\"compilerGitSha\":{},\"sourcePath\":{},\"function\":\"<module>\",\"local\":{{\"verdict\":\"reject\",\"code\":\"E_SYNTAX\",\"message\":{}}},\"mirUnavailable\":\"rejected before ownership analysis\"}}",
        quoted(identity.backend),
        quoted(identity.compiler_git_sha),
        quoted(identity.source_path),
        quoted(message)
    )
}
impl Op {
    fn wire(&self) -> (&'static str, String) {
        let (effect, op) = match self {
            Self::Init(owner) => (
                "Ownership",
                format!("{{\"op\":\"Init\",\"owner\":{owner},\"copy\":false,\"send\":false}}"),
            ),
            Self::Read(owner) => (
                "Ownership",
                format!("{{\"op\":\"Read\",\"owner\":{owner}}}"),
            ),
            Self::Borrow(owner, loan, mutable) => (
                "Ownership",
                format!(
                    "{{\"op\":\"Borrow\",\"owner\":{owner},\"loan\":{loan},\"kind\":\"{}\"}}",
                    if *mutable { "Mutable" } else { "Shared" }
                ),
            ),
            Self::ReadThrough(owner, loan) => (
                "Ownership",
                format!("{{\"op\":\"ReadThrough\",\"owner\":{owner},\"loan\":{loan}}}"),
            ),
            Self::EndBorrow(loan) => (
                "Ownership",
                format!("{{\"op\":\"EndBorrow\",\"loan\":{loan}}}"),
            ),
            Self::Move(from, into) => (
                "Ownership",
                format!("{{\"op\":\"Move\",\"from\":{from},\"into\":{into}}}"),
            ),
            Self::Drop(owner) => (
                "Ownership",
                format!("{{\"op\":\"DropIfOwned\",\"owner\":{owner}}}"),
            ),
            Self::Suspend => ("Suspension", "{\"op\":\"Suspend\"}".to_owned()),
            Self::Return => ("Control", "{\"op\":\"Return\"}".to_owned()),
            Self::Hold(_) | Self::Release(_) => unreachable!("lowered"),
        };
        (effect, op)
    }
}
fn quoted(value: &str) -> String {
    let mut result = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if (c as u32) < 32 => {
                write!(result, "\\u{:04x}", c as u32).unwrap();
            }
            c => result.push(c),
        }
    }
    result.push('"');
    result
}
