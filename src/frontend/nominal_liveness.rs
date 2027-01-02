//! A named loan (`val v = borrow! c;` or `let v <- c;`) ends after its last
//! use, not at the end of its block.
//!
//! Before each statement the checker ends every named loan that no path from
//! there still needs. A path follows `break`, `continue`, `return` and failures
//! to where they lead. Naming a variable counts as a use, so a loan can only
//! last too long, never too short; a name cannot be declared twice in a scope.
use super::*;

/// The loans needed at each place that control can go to from a block.
#[derive(Clone, Default)]
pub(super) struct Needs {
    /// The code after the block.
    after: BTreeSet<String>,
    breaks: BTreeSet<String>,
    continues: BTreeSet<String>,
    /// Cleanups that run when the function returns.
    returns: BTreeSet<String>,
    /// The handler of a failure, and cleanups that run on the way to it.
    fails: BTreeSet<String>,
    /// For the body of a loop: names that no round uses before it sets them,
    /// and that the code after the loop does not use either.
    set_first: BTreeSet<String>,
}
impl Needs {
    /// All of these are needed wherever control goes.
    fn everywhere(names: BTreeSet<String>) -> Self {
        Self {
            after: names.clone(),
            breaks: names.clone(),
            continues: names.clone(),
            returns: names.clone(),
            fails: names,
            set_first: BTreeSet::new(),
        }
    }
    fn of(&self, name: &str) -> Ways {
        Ways {
            after: self.after.contains(name),
            breaks: self.breaks.contains(name),
            continues: self.continues.contains(name),
            returns: self.returns.contains(name),
            fails: self.fails.contains(name),
        }
    }
    fn set(&mut self, name: &str, ways: Ways) {
        for (names, needed) in [
            (&mut self.after, ways.after),
            (&mut self.breaks, ways.breaks),
            (&mut self.continues, ways.continues),
            (&mut self.returns, ways.returns),
            (&mut self.fails, ways.fails),
        ] {
            if needed {
                names.insert(name.to_owned());
            }
        }
    }
}
/// The same for one name.
#[derive(Clone, Copy)]
struct Ways {
    after: bool,
    breaks: bool,
    continues: bool,
    returns: bool,
    fails: bool,
}
impl Ways {
    fn any(self) -> bool {
        self.after || self.breaks || self.continues || self.returns || self.fails
    }
    /// The ways out of code that `cleanup` follows on every exit.
    fn through(self, cleanup: bool) -> Self {
        Self {
            after: self.after || cleanup,
            breaks: self.breaks || cleanup,
            continues: self.continues || cleanup,
            returns: self.returns || cleanup,
            fails: self.fails || cleanup,
        }
    }
}

/// Whether some path from the start of `body` needs the value of `name`.
fn needed(body: &[Stmt], name: &str, ways: Ways) -> bool {
    match scan(body, name, ways) {
        Scan::Needed => true,
        Scan::Ends(falls) => falls && ways.after,
    }
}
enum Scan {
    Needed,
    /// Not needed in the code itself. True if its end can be reached with the
    /// value still in place.
    Ends(bool),
}
fn scan(body: &[Stmt], name: &str, ways: Ways) -> Scan {
    for statement in body {
        match scan_statement(statement, name, ways) {
            Scan::Ends(true) => {}
            other => return other,
        }
    }
    Scan::Ends(true)
}
fn scan_arms<'a>(arms: impl Iterator<Item = &'a [Stmt]>, name: &str, ways: Ways) -> Scan {
    let mut falls = false;
    for arm in arms {
        match scan(arm, name, ways) {
            Scan::Needed => return Scan::Needed,
            Scan::Ends(ends) => falls |= ends,
        }
    }
    Scan::Ends(falls)
}
fn scan_statement(statement: &Stmt, name: &str, ways: Ways) -> Scan {
    let uses = |value: &Expr| names(value, name);
    let when = |needed: bool, falls: bool| match needed {
        true => Scan::Needed,
        false => Scan::Ends(falls),
    };
    // Any statement may fail.
    if ways.fails {
        return Scan::Needed;
    }
    match statement {
        // A new value or loan replaces the old one, once the right side is done.
        Stmt::Set(Expr::Name(target), value) if target == name => when(uses(value), false),
        Stmt::Let(_, _, value, _)
        | Stmt::TupleLet(_, value, _)
        | Stmt::InitField(_, value)
        | Stmt::Give(value)
        | Stmt::Eval(value) => when(uses(value), true),
        Stmt::Set(place, value) | Stmt::WriteChannel(place, value) => {
            when(uses(place) || uses(value), true)
        }
        Stmt::Cooperate | Stmt::Cover(_) => Scan::Ends(true),
        Stmt::Break => when(ways.breaks, false),
        Stmt::Continue => when(ways.continues, false),
        Stmt::Return(value) => when(ways.returns || value.as_ref().is_some_and(uses), false),
        // `ways.fails` is false here, so nothing catches these.
        Stmt::Panic(value) | Stmt::Throw(value) | Stmt::Raise(value) => {
            when(uses(value) || ways.returns, false)
        }
        Stmt::If(condition, yes, no) => {
            if uses(condition) {
                return Scan::Needed;
            }
            scan_arms([yes.as_slice(), no].into_iter(), name, ways)
        }
        Stmt::ActorMatch(subject, arms) => {
            if uses(subject) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.2.as_slice()), name, ways)
        }
        Stmt::TryWriteMatch(subject, arms) => {
            if uses(subject) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.2.as_slice()), name, ways)
        }
        Stmt::EnumMatch(subject, arms) => {
            if uses(subject) || arms.iter().filter_map(|arm| arm.0.guard()).any(uses) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.1.as_slice()), name, ways)
        }
        // A later round needs nothing that the first one did not need already.
        Stmt::Loop(body) => round(body, name, ways),
        Stmt::For(init, condition, step, body) => {
            let fixed = scan_statement(init, name, ways);
            if matches!(fixed, Scan::Needed) || uses(condition) || body_names(step, name) {
                return Scan::Needed;
            }
            round(body, name, ways)
        }
        Stmt::ForEach(_, _, values, body) => {
            if uses(values) {
                return Scan::Needed;
            }
            round(body, name, ways)
        }
        Stmt::Try(body, _, catch) => {
            // The body may fail at its start, with the value still in place.
            scan_arms([catch.as_slice(), body].into_iter(), name, ways)
        }
        Stmt::Protect(body, cleanup) => {
            if cleanup_needs(cleanup, name, ways) {
                return Scan::Needed;
            }
            // What follows the cleanup follows the exits of the body.
            scan(body, name, ways)
        }
        Stmt::Callback(_, body) => scan(body, name, ways),
        // Its tasks run until the end of the scope.
        Stmt::TaskScope(body) => when(body_names(body, name), true),
    }
}
/// A loop whose body is `body`. The code after it can be reached.
fn round(body: &[Stmt], name: &str, ways: Ways) -> Scan {
    let inner = Ways {
        after: false,
        breaks: false,
        continues: false,
        ..ways
    };
    match scan(body, name, inner) {
        Scan::Needed => Scan::Needed,
        Scan::Ends(_) => Scan::Ends(true),
    }
}
/// Whether the cleanup itself uses the value. It runs on every exit.
fn cleanup_needs(cleanup: &Cleanup, name: &str, ways: Ways) -> bool {
    cleanup
        .captures
        .iter()
        .any(|(_, _, value)| names(value, name))
        || matches!(scan(&cleanup.body, name, ways), Scan::Needed)
}

/// Whether `value` names `name`, also inside code nested in it.
fn names(value: &Expr, name: &str) -> bool {
    let inside = |value: &Expr| names(value, name);
    match value {
        Expr::Name(other) | Expr::IsError(other, _) | Expr::Caught(other, _) => other == name,
        Expr::Int(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::Text(_)
        | Expr::Sleep(_)
        | Expr::Symbol(_)
        | Expr::Type(_) => false,
        Expr::Member(value, _)
        | Expr::Generic(value, _)
        | Expr::Prefix(_, value)
        | Expr::Lambda(_, _, value)
        | Expr::NamedArg(_, value)
        | Expr::SelectPlan(value)
        | Expr::ChannelNew(_, value)
        | Expr::PipeBuffer(_, value)
        | Expr::Early(value)
        | Expr::Cover(_, value) => inside(value),
        Expr::Index(left, right)
        | Expr::Binary(_, left, right)
        | Expr::TryChannelWrite(left, right)
        | Expr::StartChannelWrite(left, right) => inside(left) || inside(right),
        Expr::Call(callee, values) => inside(callee) || values.iter().any(inside),
        Expr::New(_, values) | Expr::Spawn(_, values, _, _) | Expr::List(values) => {
            values.iter().any(inside)
        }
        Expr::Choose(condition, yes, no) => inside(condition) || inside(yes) || inside(no),
        Expr::StateGuard(_, _, body, value) => {
            body_names(body, name) || value.as_deref().is_some_and(inside)
        }
        Expr::Task(_, body) => body_names(body, name),
        Expr::Arm(before, value) => body_names(before, name) || inside(value),
        Expr::Try(attempt) => body_names(attempt, name),
        Expr::Function(lambda) => body_names(&lambda.body, name),
        Expr::SelectStatic(_, arms) => arms
            .iter()
            .any(|arm| inside(&arm.endpoint) || inside(&arm.arm)),
        Expr::Variant(value, fields) => {
            inside(value) || fields.iter().any(|(_, value)| inside(value))
        }
        Expr::Match(_, subject, arms) => {
            inside(subject)
                || arms
                    .iter()
                    .any(|(pattern, value)| pattern.guard().is_some_and(inside) || inside(value))
        }
    }
}
/// Whether any statement of `body` names `name`.
fn body_names(body: &[Stmt], name: &str) -> bool {
    body.iter()
        .any(|statement| statement_names(statement, name))
}
fn statement_names(statement: &Stmt, name: &str) -> bool {
    let inside = |value: &Expr| names(value, name);
    let body_inside = |body: &[Stmt]| body_names(body, name);
    match statement {
        Stmt::Let(_, _, value, _)
        | Stmt::TupleLet(_, value, _)
        | Stmt::InitField(_, value)
        | Stmt::Panic(value)
        | Stmt::Throw(value)
        | Stmt::Raise(value)
        | Stmt::Give(value)
        | Stmt::Eval(value) => inside(value),
        Stmt::Set(place, value) | Stmt::WriteChannel(place, value) => {
            inside(place) || inside(value)
        }
        Stmt::For(init, condition, step, body) => {
            statement_names(init, name)
                || inside(condition)
                || body_inside(step)
                || body_inside(body)
        }
        Stmt::ForEach(_, _, values, body) => inside(values) || body_inside(body),
        Stmt::Loop(body) | Stmt::TaskScope(body) | Stmt::Callback(_, body) => body_inside(body),
        Stmt::Break | Stmt::Continue | Stmt::Cooperate | Stmt::Cover(_) => false,
        Stmt::Protect(body, cleanup) => {
            body_inside(body)
                || body_inside(&cleanup.body)
                || cleanup.captures.iter().any(|(_, _, value)| inside(value))
        }
        Stmt::ActorMatch(subject, arms) => {
            inside(subject) || arms.iter().any(|arm| body_inside(&arm.2))
        }
        Stmt::TryWriteMatch(subject, arms) => {
            inside(subject) || arms.iter().any(|arm| body_inside(&arm.2))
        }
        Stmt::EnumMatch(subject, arms) => {
            inside(subject)
                || arms
                    .iter()
                    .any(|(pattern, body)| pattern.guard().is_some_and(inside) || body_inside(body))
        }
        Stmt::Try(body, _, catch) => body_inside(body) || body_inside(catch),
        Stmt::Return(value) => value.as_ref().is_some_and(inside),
        Stmt::If(condition, yes, no) => inside(condition) || body_inside(yes) || body_inside(no),
    }
}

/// The stores whose value a local may hold at some point. `None` is the value
/// from before the loop.
#[derive(Clone, Default)]
struct Held<'s>(Vec<Option<&'s Expr>>);
impl<'s> Held<'s> {
    fn join(&mut self, other: Held<'s>) {
        for value in other.0 {
            let same = |old: &Option<&Expr>| match (old, value) {
                (Some(old), Some(value)) => std::ptr::eq(*old, value),
                (None, None) => true,
                _ => false,
            };
            if !self.0.iter().any(same) {
                self.0.push(value);
            }
        }
    }
}
/// Follows what `name` holds through the statements of a loop.
struct Stores<'n, 's> {
    name: &'n str,
    breaks: Held<'s>,
    continues: Held<'s>,
}
impl<'s> Stores<'_, 's> {
    /// What `body` leaves in `name`; nothing if it never ends normally.
    fn block(&mut self, body: &'s [Stmt], mut held: Held<'s>) -> Held<'s> {
        for statement in body {
            held = self.statement(statement, held);
        }
        held
    }
    fn arms(&mut self, arms: impl Iterator<Item = &'s [Stmt]>, held: &Held<'s>) -> Held<'s> {
        let mut end = Held::default();
        for arm in arms {
            let left = self.block(arm, held.clone());
            end.join(left);
        }
        end
    }
    fn rounds(&mut self, bodies: [&'s [Stmt]; 2], held: Held<'s>, always: bool) -> Held<'s> {
        let outer = (
            std::mem::take(&mut self.breaks),
            std::mem::take(&mut self.continues),
        );
        let mut start = held;
        // Another pass only if the last one left something new, so that nested
        // loops do not multiply the work.
        let mut known = 0;
        while known != start.0.len() {
            known = start.0.len();
            let mut end = self.block(bodies[0], start.clone());
            end.join(std::mem::take(&mut self.continues));
            start.join(self.block(bodies[1], end));
        }
        let mut exit = std::mem::replace(&mut self.breaks, outer.0);
        self.continues = outer.1;
        if !always {
            exit.join(start);
        }
        exit
    }
    fn statement(&mut self, statement: &'s Stmt, held: Held<'s>) -> Held<'s> {
        // Code that cannot run stores nothing.
        if held.0.is_empty() {
            return held;
        }
        // A `try` value runs before the statement does anything with it.
        let held = match statement {
            Stmt::Let(_, _, value, _)
            | Stmt::Set(_, value)
            | Stmt::Eval(value)
            | Stmt::Give(value)
            | Stmt::Return(Some(value)) => match only_choice(value) {
                Some(Expr::Try(attempt)) => self.block(attempt, held),
                _ => held,
            },
            _ => held,
        };
        match statement {
            Stmt::Set(Expr::Name(target), value) if target == self.name => Held(vec![Some(value)]),
            Stmt::Break => {
                self.breaks.join(held);
                Held::default()
            }
            Stmt::Continue => {
                self.continues.join(held);
                Held::default()
            }
            Stmt::Return(_) | Stmt::Throw(_) | Stmt::Raise(_) | Stmt::Panic(_) => Held::default(),
            Stmt::If(_, yes, no) => self.arms([yes.as_slice(), no].into_iter(), &held),
            Stmt::EnumMatch(_, arms) => self.arms(arms.iter().map(|arm| arm.1.as_slice()), &held),
            Stmt::ActorMatch(_, arms) => self.arms(arms.iter().map(|arm| arm.2.as_slice()), &held),
            Stmt::TryWriteMatch(_, arms) => {
                self.arms(arms.iter().map(|arm| arm.2.as_slice()), &held)
            }
            Stmt::Try(body, _, catch) => {
                // The body may fail after any of its statements.
                let (mut end, mut failed) = (held.clone(), held);
                for statement in body {
                    end = self.statement(statement, end);
                    failed.join(end.clone());
                }
                end.join(self.block(catch, failed));
                end
            }
            Stmt::Protect(body, cleanup) => {
                let end = self.block(body, held);
                self.block(&cleanup.body, end)
            }
            Stmt::TaskScope(body) | Stmt::Callback(_, body) => self.block(body, held),
            Stmt::Loop(body) => self.rounds([body, &[]], held, true),
            Stmt::ForEach(_, _, _, body) => self.rounds([body, &[]], held, false),
            Stmt::For(_, _, step, body) => self.rounds([body, step], held, false),
            _ => held,
        }
    }
}
/// The values that one round of a loop may leave in `name` for the next.
fn stored_for_next_round<'s>(body: &'s [Stmt], step: &'s [Stmt], name: &str) -> Vec<&'s Expr> {
    let mut stores = Stores {
        name,
        breaks: Held::default(),
        continues: Held::default(),
    };
    let mut end = stores.block(body, Held(vec![None]));
    end.join(std::mem::take(&mut stores.continues));
    stores.block(step, end).0.into_iter().flatten().collect()
}

/// Whether the value is an `if`, `match` or `try`, of which one arm gives it.
fn chooses(value: &Expr) -> bool {
    matches!(value, Expr::Choose(..) | Expr::Match(..) | Expr::Try(..))
}
/// The parts of a value that are all worked out, whatever the others give.
fn operands(value: &Expr) -> Option<Vec<&Expr>> {
    Some(match value {
        Expr::Member(value, _) | Expr::Prefix(_, value) | Expr::NamedArg(_, value) => vec![value],
        Expr::Call(callee, values) => std::iter::once(callee.as_ref()).chain(values).collect(),
        Expr::New(_, values) => values.iter().collect(),
        Expr::Binary(op, left, right) if op != "&&" && op != "||" => vec![left, right],
        _ => return None,
    })
}
/// The one `if` or `match` of a value, or nothing if it may have several.
fn only_choice(value: &Expr) -> Option<&Expr> {
    if chooses(value) {
        return Some(value);
    }
    let mut found = None;
    for part in operands(value)? {
        if matches!(
            part,
            Expr::Name(_) | Expr::Int(_) | Expr::Double(_) | Expr::Bool(_) | Expr::Text(_)
        ) {
            continue;
        }
        match (only_choice(part), may_choose(part)) {
            (Some(choice), _) if found.is_none() => found = Some(choice),
            (None, false) => {}
            _ => return None,
        }
    }
    found
}
/// Whether there may be an `if` or `match` somewhere in the value.
fn may_choose(value: &Expr) -> bool {
    match value {
        Expr::Name(_)
        | Expr::Int(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::Text(_)
        | Expr::Symbol(_)
        | Expr::Type(_) => false,
        value => operands(value).is_none_or(|parts| parts.into_iter().any(may_choose)),
    }
}
/// Whether `value` names `name` outside `choice`, which is a part of it.
fn names_beside(value: &Expr, choice: &Expr, name: &str) -> bool {
    !std::ptr::eq(value, choice)
        && match operands(value) {
            Some(parts) => parts
                .into_iter()
                .any(|part| names_beside(part, choice, name)),
            None => names(value, name),
        }
}
impl Binding {
    fn open_loan(&self) -> bool {
        self.named_loan && self.lends()
    }
    fn borrows_from(&self, index: usize) -> bool {
        self.index != index && self.borrows(index)
    }
}
impl Checker<'_> {
    /// End the named loans that nothing in `rest`, the code from here to the end
    /// of the block, or after it still needs.
    pub(super) fn end_unused_loans(&self, scope: &mut Scope, rest: &[Stmt]) {
        Self::end_loans_unless(scope, |name, _| needed(rest, name, self.needs.of(name)));
    }
    /// At the end of a block. A name declared in the block may outlive it: the
    /// first part of a `for` is a block of one statement.
    pub(super) fn end_unused_loans_after(&self, scope: &mut Scope, block_start: usize) {
        Self::end_loans_unless(scope, |name, binding| {
            // The handler of a `try` starts from the state at the end of its
            // body as well, so a loan that it needs stays open there.
            binding.index >= block_start
                || self.needs.after.contains(name)
                || self.needs.fails.contains(name)
        });
    }
    fn end_loans_unless(scope: &mut Scope, needed: impl Fn(&str, &Binding) -> bool) {
        let mut unused = scope
            .iter()
            .filter(|(name, binding)| binding.open_loan() && !needed(name, binding))
            .map(|(name, binding)| (name.clone(), binding.index))
            .collect::<Vec<_>>();
        // A local with several lenders lends under its own number. It keeps its
        // loans while another local borrows from it.
        while let Some(at) = unused
            .iter()
            .position(|(_, index)| !scope.values().any(|other| other.borrows_from(*index)))
        {
            let (name, _) = unused.swap_remove(at);
            let binding = scope.get_mut(&name).expect("named loan");
            binding.end_loans();
            binding.loan_ended = true;
        }
    }
    /// Before the first statement of `from` is checked.
    pub(super) fn enter_statement(&mut self, scope: &Scope, from: &[Stmt]) {
        let (statement, rest) = from.split_first().expect("a statement");
        let (arms, nested) = self.needs_inside(scope, statement, rest);
        self.handler_needs = self.needs_of_handler(scope, statement, rest);
        self.value_needs = match statement {
            Stmt::Let(_, _, value, _)
            | Stmt::Set(Expr::Name(_), value)
            | Stmt::Eval(value)
            | Stmt::Give(value)
            | Stmt::Return(Some(value)) => only_choice(value).map(|choice| {
                let needed = Self::may_lend(scope, statement).filter(|name| {
                    let outer = self.needs.of(name);
                    outer.any() || needed(rest, name, outer) || names_beside(value, choice, name)
                });
                needed.cloned().collect()
            }),
            _ => None,
        };
        self.arm_needs = arms;
        self.around_value = std::mem::replace(&mut self.needs, nested);
    }
    /// Check an arm of an `if` or `match` that gives a value. If that is the only
    /// one in the statement, `after` is what the rest of the statement and the
    /// code after it need, and a loan ends here unless this arm uses it.
    pub(super) fn value_arm(
        &mut self,
        scope: &mut Scope,
        arm: &Expr,
        expected: Option<Ty>,
        after: &Option<BTreeSet<String>>,
    ) -> Result<TypedValue, String> {
        if let Some(after) = after {
            Self::end_loans_unless(scope, |name, _| after.contains(name) || names(arm, name));
        }
        self.value_needs = after.clone().filter(|_| chooses(arm));
        let value = self.expression_expected(scope, arm, expected);
        if value.is_err()
            && let Some(audit) = &mut self.audit
        {
            // Other loans are open here than around the statement.
            audit.stopped(scope);
        }
        value
    }
    /// The names that hold a loan, or that a block of `statement` may set to one.
    /// A `try` value is such a block too.
    fn may_lend<'s>(scope: &'s Scope, statement: &'s Stmt) -> impl Iterator<Item = &'s String> {
        scope
            .iter()
            .filter(move |(name, binding)| {
                binding.open_loan()
                    || binding.flavor.rebinds()
                        && binding.ty.owner()
                        && statement_names(statement, name)
            })
            .map(|(name, _)| name)
    }
    /// A `let` object may own its value in one round and borrow one in the next.
    /// The body is checked once, so before it starts such a local gets the loans
    /// that any round may leave in it. This only has to guess well:
    /// `check_loop_backedge` refuses a round that leaves anything else.
    pub(super) fn widen_for_rounds(&self, scope: &mut Scope, statement: &Stmt) {
        let (body, step) = match statement {
            Stmt::Loop(body) | Stmt::ForEach(_, _, _, body) => (body, &[][..]),
            Stmt::For(_, _, step, body) => (body, step.as_slice()),
            _ => return,
        };
        loop {
            let mut changed = None;
            for (name, binding) in scope.iter() {
                let fits = matches!(binding.ty, Ty::Class(_))
                    && binding.flavor.rebinds()
                    && !binding.moved
                    && !binding.loan_ended
                    && !binding.loan_expired
                    && !binding.lender_gone
                    && !self.set_in_each_round(name);
                if !fits {
                    continue;
                }
                // What each store leaves in the local: a loan, or a value of its own.
                let roots = stored_for_next_round(body, step, name)
                    .into_iter()
                    .map(|value| {
                        let from = scope.get(arrow::lender(value)?)?;
                        Some(from.loan_root.unwrap_or(from.index))
                    })
                    .collect::<BTreeSet<_>>();
                let holds = BTreeSet::from([binding.loan_root]);
                let known = |root: &usize| *root == binding.index || binding.borrows(*root);
                let new = roots.iter().flatten().any(|root| !known(root));
                if new || !binding.widened && !roots.is_subset(&holds) {
                    changed = Some((name.clone(), roots));
                    break;
                }
            }
            let Some((name, roots)) = changed else {
                return;
            };
            let binding = scope.get_mut(&name).expect("widened local");
            let index = binding.index;
            binding.widen(roots.into_iter().flatten().filter(|root| *root != index));
        }
    }
    /// At the end of a loop: whether each round sets `name` before it uses it.
    pub(super) fn set_in_each_round(&self, name: &str) -> bool {
        self.arm_needs.set_first.contains(name)
    }
    /// What is needed around `statement`: first for the blocks that are its
    /// arms or body, then for code nested in its expressions.
    fn needs_inside(&self, scope: &Scope, statement: &Stmt, rest: &[Stmt]) -> (Needs, Needs) {
        let (mut arms, mut held) = (Needs::default(), BTreeSet::new());
        for name in Self::may_lend(scope, statement) {
            let outer = self.needs.of(name);
            let after = needed(rest, name, outer);
            let named = statement_names(statement, name);
            if named || after || outer.any() {
                held.insert(name.clone());
            }
            let ways = Ways { after, ..outer };
            // A name that the loop itself needs is needed in every round.
            let in_loop = |again: bool| {
                let again = again || matches!(scan_statement(statement, name, ways), Scan::Needed);
                Ways {
                    after: again || after,
                    breaks: after,
                    continues: again || after,
                    ..ways
                }
            };
            let inner = match statement {
                Stmt::Loop(_) | Stmt::ForEach(..) => in_loop(false),
                Stmt::For(_, condition, step, _) => {
                    in_loop(names(condition, name) || body_names(step, name))
                }
                Stmt::Try(_, _, catch) => Ways {
                    fails: needed(catch, name, ways) || ways.fails,
                    ..ways
                },
                Stmt::Protect(_, cleanup) => ways.through(cleanup_needs(cleanup, name, ways)),
                Stmt::TaskScope(_) => ways.through(named || after),
                _ => ways,
            };
            arms.set(name, inner);
            let repeats = matches!(statement, Stmt::Loop(_) | Stmt::ForEach(..) | Stmt::For(..));
            if repeats && !inner.continues {
                arms.set_first.insert(name.clone());
            }
        }
        (arms, Needs::everywhere(held))
    }
    /// The handler of a `try`, or a cleanup: what its own exits lead to.
    fn needs_of_handler(&self, scope: &Scope, statement: &Stmt, rest: &[Stmt]) -> Needs {
        let mut result = Needs::default();
        for name in Self::may_lend(scope, statement) {
            let outer = self.needs.of(name);
            let ways = Ways {
                after: needed(rest, name, outer),
                ..outer
            };
            result.set(
                name,
                match statement {
                    // Control goes on to wherever the exit led.
                    Stmt::Protect(..) => Ways {
                        after: ways.any(),
                        ..ways
                    },
                    _ => ways,
                },
            );
        }
        result
    }
    /// Check a block that is an arm or the body of the current statement.
    pub(super) fn arm(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let needs = self.arm_needs.clone();
        self.block(scope, body, needs)
    }
    /// The same for a handler or cleanup.
    pub(super) fn handler(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let needs = self.handler_needs.clone();
        self.block(scope, body, needs)
    }
    /// The bindings before the value of an arm of a value `if`. The value comes
    /// after them and may use what they lend.
    pub(super) fn arm_bindings(
        &mut self,
        scope: &mut Scope,
        before: &[Stmt],
        value: &Expr,
    ) -> Result<Vec<Instruction>, String> {
        let mut needs = self.needs.clone();
        let bound = before.iter().filter_map(|statement| match statement {
            Stmt::Let(name, ..) => Some(name),
            _ => None,
        });
        let used = scope.keys().chain(bound).filter(|name| names(value, name));
        needs.after.extend(used.cloned());
        Ok(self.argument_block(scope, before, needs)?.0)
    }
    /// The statement of a `try` value. If that value is all that the statement
    /// around it has left to do, only the code after it needs loans.
    pub(super) fn nested_statements(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let needs = match self.value_needs.take() {
            Some(after) => Needs {
                after,
                ..self.around_value.clone()
            },
            None => self.needs.clone(),
        };
        self.argument_block(scope, body, needs)
    }
    /// Statements inside an expression. The loans of the calls around them stay.
    pub(super) fn argument_block(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
        needs: Needs,
    ) -> Result<(Vec<Instruction>, bool), String> {
        let loans = (
            self.temporary_loans.clone(),
            self.temporary_field_loans.clone(),
            self.temporary_exclusive.clone(),
        );
        let outer = std::mem::replace(&mut self.enclosing_loans, loans);
        let checked = self.block(scope, body, needs);
        self.end_call_loans();
        self.enclosing_loans = outer;
        checked
    }
    /// Ends the loans of the calls in one statement.
    pub(super) fn end_call_loans(&mut self) {
        let (reads, fields, writes) = &self.enclosing_loans;
        self.temporary_loans.clone_from(reads);
        self.temporary_field_loans.clone_from(fields);
        self.temporary_exclusive.clone_from(writes);
    }
    fn block(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
        needs: Needs,
    ) -> Result<(Vec<Instruction>, bool), String> {
        let outer = std::mem::replace(&mut self.needs, needs);
        let checked = self.statements(scope, body);
        self.needs = outer;
        checked
    }
    /// Keep every loan that `body` names until the next call. For code that is
    /// checked one statement at a time.
    pub(super) fn keep_loans_of(&mut self, scope: &Scope, body: &[Stmt]) {
        let kept = scope
            .keys()
            .filter(|name| body_names(body, name))
            .cloned()
            .collect();
        self.needs = Needs::everywhere(kept);
    }
}
