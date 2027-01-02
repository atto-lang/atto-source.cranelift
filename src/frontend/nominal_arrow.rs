//! `let a <- b;` and `set a <- b;`: a plain name lends, `take!` moves.
//!
//! A value (a string, a number, a bool, an enum) is never lent: `a` gets its
//! own. Anything else is borrowed read-only, so a `let` local can own a value
//! at one point and borrow one at another. The checker follows that on every
//! path, and where paths join it allows only what is legal on all of them.
//!
//! Setting a local frees the array it owned. An object needs no such step: it
//! belongs to the region of the call, which ends with the call.
use super::*;

/// Marks the right side of `let a <- b;`.
const LEND: &str = "lend";

pub(super) fn source(value: Expr) -> Expr {
    Expr::Prefix(LEND.into(), Box::new(value))
}
/// The right side without the mark, and whether it may lend.
pub(super) fn lent(value: &Expr) -> (&Expr, bool) {
    match value {
        Expr::Prefix(op, inner) if op == LEND => (inner, true),
        other => (other, false),
    }
}
/// An expression that names something, so that `<-` would lend it.
fn names_a_place(value: &Expr) -> bool {
    match value {
        Expr::Name(name) => name != "None",
        Expr::Member(..) | Expr::Index(..) => true,
        Expr::Prefix(op, _) => op == "borrow!",
        _ => false,
    }
}
/// The local that `set name <- value;` borrows from, if the value is a place.
pub(super) fn lender(value: &Expr) -> Option<&str> {
    match value {
        Expr::Name(name) => Some(name),
        Expr::Member(inner, _) | Expr::Index(inner, _) => lender(inner),
        Expr::Prefix(op, inner) if op == "borrow!" => lender(inner),
        _ => None,
    }
}
pub(super) fn refuse_self_move(name: &str, value: &Expr) -> Result<(), String> {
    let mut source = value;
    while let Expr::Prefix(op, inner) = source
        && matches!(op.as_str(), "take!" | "borrow!")
    {
        source = inner;
    }
    if matches!(source, Expr::Name(other) if other == name) {
        return Err(error(format!("E_SELF_MOVE: {name} is set from itself")));
    }
    Ok(())
}
fn field_transfer(field: &str) -> String {
    error(format!(
        "E_FIELD_TRANSFER: a field never borrows; write take! to move the value into {field}, or copy! to copy it"
    ))
}
/// `set self.field <- b;` where the field has the type `T`. A copy for `int`
/// would accept it, but nothing says that `T` is a value.
pub(super) fn check_generic_stores(class: &mut RawClass) -> Result<(), String> {
    let unknown = class
        .fields
        .iter()
        .filter(|field| {
            matches!(field.ty.name.as_slice(), [name]
                if class.type_parameters.iter().any(|parameter| &parameter.name == name))
        })
        .map(|field| field.name.clone())
        .collect::<Vec<_>>();
    generics::walk_class(class, &mut |node| match node {
        generics::Node::Store(Expr::Member(receiver, field), value)
            if matches!(receiver.as_ref(), Expr::Name(name) if name == "self")
                && unknown.contains(field)
                && names_a_place(value) =>
        {
            Err(field_transfer(field))
        }
        _ => Ok(()),
    })
}
pub(super) fn locals(scope: &Scope) -> HashSet<usize> {
    scope.values().map(|binding| binding.index).collect()
}
/// A round may not leave a local owning what it borrowed before, or the other
/// way round: the body was checked for the state at the loop's start.
pub(super) fn check_round(
    name: &str,
    original: &Binding,
    next: &Binding,
    before: &Scope,
) -> Result<(), String> {
    if !original.ty.owner() {
        if next.moved && !original.moved {
            return Err(error(format!(
                "E_MOVED: {name} is moved by a round of the loop and needed by the next"
            )));
        }
        return Ok(());
    }
    if next.loan_ended && !original.loan_ended {
        return Err(error(format!(
            "E_BORROW: the loan {name} ended in a round of the loop and is needed by the next"
        )));
    }
    // A widened local may hold a loan of each of its lenders, or a value.
    let covered = original.widened
        && !next.lender_gone
        && next.lent_by().all(|root| original.lenders.contains(&root));
    if covered {
        return Ok(());
    }
    if next.access == original.access
        && next.loan_root == original.loan_root
        && next.lenders == original.lenders
        && next.lender_gone == original.lender_gone
    {
        return Ok(());
    }
    let outside = locals(before);
    if next.lender_gone || next.lent_by().any(|root| ends(root, &outside)) {
        return Err(error(format!(
            "E_LIFETIME: {name} borrows a local that ends with the round of the loop; move the value with take!"
        )));
    }
    Err(error(format!(
        "E_BORROW: {name} must own its value, or borrow the same one, at the start of every round of the loop"
    )))
}
/// Is `root` a local that is not among `outside`? Actor state is not a local.
fn ends(root: usize, outside: &HashSet<usize>) -> bool {
    root < MAX_LOCALS && !outside.contains(&root)
}

impl Binding {
    pub(super) fn borrows(&self, root: usize) -> bool {
        self.loan_root == Some(root) || self.lenders.contains(&root)
    }
    pub(super) fn lent_by(&self) -> impl Iterator<Item = usize> + '_ {
        let single = self.loan_root.filter(|root| *root != self.index);
        single.into_iter().chain(self.lenders.iter().copied())
    }
    pub(super) fn end_loans(&mut self) {
        self.loan_root = None;
        self.loan_field = None;
        self.lenders.clear();
    }
    /// This local holds what it holds on either of two paths. A loan that is
    /// over on one of them cannot be used, but its lender stays lent as long as
    /// the loan is open on the other.
    pub(super) fn join_loans(&mut self, other: &Binding) {
        self.lender_gone |= other.lender_gone;
        self.loan_expired |= other.loan_expired;
        self.loan_ended |= other.loan_ended;
        self.named_loan |= other.named_loan;
        if self.access != other.access
            || self.loan_root != other.loan_root
            || self.lenders != other.lenders
        {
            self.loan_field = None;
            self.lenders = self.lent_by().chain(other.lent_by()).collect();
            self.loan_root = (!self.lenders.is_empty()).then_some(self.index);
            self.access = Access::Read;
        }
    }
    /// Before a loop: this may also borrow from `lenders` at the start of a round.
    pub(super) fn widen(&mut self, lenders: impl Iterator<Item = usize>) {
        self.loan_field = None;
        self.lenders = self.lent_by().chain(lenders).collect();
        self.loan_root = (!self.lenders.is_empty()).then_some(self.index);
        self.access = Access::Read;
        self.named_loan = true;
        self.widened = true;
    }
    /// Whether this keeps a local lent, on some path at least.
    pub(super) fn lends(&self) -> bool {
        self.loan_root.is_some() || !self.lenders.is_empty()
    }
    /// The same for code that may turn `before` into `after` on the way.
    pub(super) fn join_change(&mut self, before: &Binding, after: &Binding) {
        if self.index == after.index && before.loan_state() != after.loan_state() {
            self.join_loans(after);
        }
    }
    fn loan_state(&self) -> (Access, Option<usize>, &BTreeSet<usize>, bool) {
        let gone = self.lender_gone || self.loan_expired || self.loan_ended;
        (self.access, self.loan_root, &self.lenders, gone)
    }
    /// Whether code that started with this left `after`.
    pub(super) fn differs(&self, after: &Binding) -> bool {
        self.loan_state() != after.loan_state()
            || self.moved != after.moved
            || self.moved_fields != after.moved_fields
            || self.task_result_consumed != after.task_result_consumed
    }
    /// End the loans of locals that are not among `outside`.
    pub(super) fn end_lost_loans(&mut self, outside: &HashSet<usize>) {
        if self.lent_by().any(|root| ends(root, outside)) {
            self.lender_gone = true;
            self.end_loans();
        }
    }
    fn join(&mut self, other: &Binding) {
        self.moved |= other.moved;
        self.moved_fields.extend(other.moved_fields.iter().copied());
        self.task_result_consumed |= other.task_result_consumed;
        self.join_loans(other);
    }
}

impl Checker<'_> {
    /// Values that a plain store can replace.
    pub(super) fn replaceable(&self, ty: Ty) -> bool {
        ty.owner() && (matches!(ty, Ty::Interface(_)) || self.exchangeable(ty))
    }
    /// The state after a branch whose `arms` are the ones that continue.
    pub(super) fn join_arms(scope: &mut Scope, arms: impl Iterator<Item = Scope>) {
        let arms = arms.collect::<Vec<_>>();
        let outside = locals(scope);
        for (name, binding) in scope.iter_mut() {
            let index = binding.index;
            let states = arms
                .iter()
                .filter_map(|arm| arm.get(name).filter(|state| state.index == index))
                .collect::<Vec<_>>();
            if let Some((first, others)) = states.split_first() {
                let before = std::mem::replace(binding, (*first).clone());
                // An arm that hides the name says nothing about this local.
                if states.len() < arms.len() {
                    binding.join(&before);
                }
                for state in others {
                    binding.join(state);
                }
            }
            binding.end_lost_loans(&outside);
        }
    }
    fn lent_to(scope: &Scope, index: usize) -> Option<&str> {
        scope
            .iter()
            .filter(|(_, other)| other.index != index && other.borrows(index))
            // A loop over an array holds it under a name of its own.
            .map(|(name, _)| match name.starts_with('$') {
                true => "a loop",
                false => name.as_str(),
            })
            .min()
    }
    /// `set name <- value;` where `name` holds something other than a value.
    pub(super) fn set_owner(
        &mut self,
        scope: &mut Scope,
        name: &str,
        value: &Expr,
        code: &mut Vec<Instruction>,
    ) -> Result<(), String> {
        let (index, ty) = (scope[name].index, scope[name].ty);
        let value = self.expression_expected(scope, value, Some(ty))?;
        let value = self.coerce(value, ty)?;
        if let Some(audit) = &mut self.audit {
            let source = match &value.value {
                Value::Local(source) => Some(*source),
                _ => None,
            };
            audit.replace(
                &scope[name],
                source,
                value.access == Access::Own,
                value.root.filter(|_| value.access == Access::Read),
            );
        }
        if let Some(borrower) = Self::lent_to(scope, index) {
            return Err(error(format!(
                "E_BORROW: {name} cannot be set while {borrower} borrows it"
            )));
        }
        let kept = self.kept_variables.contains(&index);
        // `f(b, try set b <- c; 1 catch (e) 2 end)`: the call already holds the old
        // value, and setting an array frees it.
        let (reads, fields, writes) = &self.enclosing_loans;
        if reads.contains(&index)
            || writes.iter().any(|(root, _)| *root == index)
            || fields.iter().any(|(root, _)| *root == index)
        {
            return Err(error(format!(
                "E_BORROW: {name} cannot be set here, because the expression around this try still uses it; bind the value of the try to a local first"
            )));
        }
        let root = match value.access {
            Access::Own => None,
            Access::Read if kept => {
                return Err(error(format!(
                    "E_BORROW: {name} belongs to a function value, so it cannot keep a loan; use take! or copy!"
                )));
            }
            Access::Read if matches!(&value.value, Value::Call(..)) => {
                return Err(error(
                    "E_LIFETIME: returned field loan requires a fixed local binding",
                ));
            }
            Access::Read => match value.root {
                Some(root) if root == index => {
                    return Err(error(format!(
                        "E_BORROW: {name} cannot borrow from the value it replaces; move the part with take!"
                    )));
                }
                Some(root) if root < MAX_LOCALS => Some(root),
                Some(_) => {
                    return Err(error(format!(
                        "E_BORROW: {name} cannot keep a loan of actor state; use `let` for it"
                    )));
                }
                None => return Err(error("E_BORROW: this loan has no named lender")),
            },
            Access::Write | Access::Copy => {
                return Err(error("E_BORROW: `<-` takes a read-only loan, or take!"));
            }
        };
        let mut value = self.hoist_numeric_continuations(value.value, code)?;
        let old = &scope[name];
        if old.access == Access::Own
            && !old.moved
            && let Some(unused) = self.unfinished(ty)
        {
            return Err(error(format!("{unused} before {name} is set")));
        }
        // The store into the record of a function value retires the old array itself.
        if matches!(ty, Ty::Array(_)) && old.access == Access::Own && !old.moved && !kept {
            // The right side may still read the old array.
            let new = self.locals;
            if new >= MAX_LOCALS {
                return Err(error("excessive local"));
            }
            self.locals += 1;
            self.local_types.push(ty);
            code.push(Instruction::Let(new, value));
            code.push(Instruction::DropArray(Value::Local(index)));
            value = Value::Local(new);
        }
        code.push(Instruction::Set(index, value));
        let binding = scope.get_mut(name).expect("checked binding");
        binding.end_loans();
        binding.loan_root = root;
        binding.access = if root.is_some() {
            Access::Read
        } else {
            Access::Own
        };
        binding.moved = false;
        binding.moved_fields.clear();
        binding.task_result_consumed = false;
        binding.loan_expired = false;
        binding.named_loan = root.is_some();
        binding.loan_ended = false;
        binding.widened = false;
        binding.lender_gone = false;
        binding.returned_read_loan = false;
        // A later failure finds the local in this state.
        self.record_exceptional_ownership(scope);
        Ok(())
    }
    /// `local.field` after `take! local.field`: the local, and the field that
    /// is set again. An emptied array keeps its error, because replacing one
    /// needs a live old array.
    pub(super) fn emptied_field(
        &self,
        scope: &Scope,
        receiver: &Expr,
        field: &str,
    ) -> Option<(String, usize)> {
        let Expr::Name(name) = receiver else {
            return None;
        };
        let binding = scope.get(name)?;
        let Ty::Class(class) = binding.ty else {
            return None;
        };
        let fields = &self.declarations.classes[class].fields;
        let index = fields.iter().position(|other| other.name == field)?;
        (binding.access == Access::Own
            && !matches!(fields[index].ty, Ty::Array(_))
            && binding.moved_fields.contains(&index))
        .then(|| (name.clone(), index))
    }
    /// The right side of a field write. A field can outlive any local, so a
    /// write never borrows, and one that moves says so.
    pub(super) fn field_source(
        &mut self,
        scope: &mut Scope,
        field: &str,
        value: &Expr,
        ty: Ty,
    ) -> Result<Value, String> {
        let owner = ty.owner() && !self.declarations.copy_sum(ty);
        if owner && names_a_place(value) && !self.function_literal(scope, value) {
            return Err(field_transfer(field));
        }
        let value = self.expression_expected(scope, value, Some(ty))?;
        let value = self.coerce(value, ty)?;
        let value = if owner {
            value
        } else {
            self.share_copy_sum(value)
        };
        if owner && value.access != Access::Own {
            return Err(field_transfer(field));
        }
        value.expect(ty, ty.owner())
    }
}
