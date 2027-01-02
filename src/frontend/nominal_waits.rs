//! Moves what waits or prints out of larger expressions.
//!
//! A function of the scheduler leaves its frame when it waits, and when a
//! function it calls prints, so nothing may be in a register then. This binds
//! such a call, and what runs before it, to locals in the order of the source.

use super::*;
use held::{parts, walk};

/// Which functions print, themselves or through a call.
pub(super) fn printing(functions: &mut [Function]) -> Result<Vec<bool>, String> {
    let mut prints = vec![false; functions.len()];
    let mut callers = vec![Vec::new(); functions.len()];
    for (index, function) in functions.iter_mut().enumerate() {
        walk(&mut function.body, &mut |_, value| {
            match value {
                Value::Print(..) => prints[index] = true,
                Value::Call(target, _)
                | Value::CallOrdered(target, _, _)
                | Value::SuspCall(target, _) => callers[*target].push(index),
                Value::InterfaceCall(targets, _, _) => {
                    for (_, target) in targets.list() {
                        callers[target].push(index);
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
    }
    let mut pending: Vec<usize> = (0..prints.len()).filter(|index| prints[*index]).collect();
    while let Some(index) = pending.pop() {
        for caller in &callers[index] {
            if !std::mem::replace(&mut prints[*caller], true) {
                pending.push(*caller);
            }
        }
    }
    Ok(prints)
}

/// Rewrites every function and task of a program that has a scheduler.
pub(super) fn bind(
    declarations: &Declarations,
    functions: &mut [Function],
    tasks: &mut [TaskSignature],
) -> Result<(), String> {
    let prints = printing(functions)?;
    let signatures: Vec<(Vec<Ty>, Ty)> = functions
        .iter()
        .map(|function| {
            let parameters = function.local_types[..function.parameters].to_vec();
            (parameters, function.result)
        })
        .collect();
    let tasks = tasks.iter_mut().map(|task| &mut task.function);
    for function in functions.iter_mut().chain(tasks) {
        let mut binder = Binder {
            declarations,
            prints: &prints,
            signatures: &signatures,
            local_types: std::mem::take(&mut function.local_types),
        };
        binder.code(&mut function.body);
        function.locals = binder.local_types.len();
        function.local_types = binder.local_types;
    }
    Ok(())
}

struct Binder<'a> {
    declarations: &'a Declarations,
    prints: &'a [bool],
    /// The parameters and the result of each function.
    signatures: &'a [(Vec<Ty>, Ty)],
    local_types: Vec<Ty>,
}

impl Binder<'_> {
    fn code(&mut self, code: &mut Vec<Instruction>) {
        if !code.iter_mut().any(|instruction| self.leaves(instruction)) {
            return;
        }
        for mut instruction in std::mem::take(code) {
            self.instruction(&mut instruction, code);
            code.push(instruction);
        }
    }
    fn instruction(&mut self, instruction: &mut Instruction, before: &mut Vec<Instruction>) {
        match instruction {
            Instruction::Eval(Value::Print(_, _, _, value)) => self.root(value, before),
            Instruction::Let(_, value)
            | Instruction::Set(_, value)
            | Instruction::Eval(value)
            | Instruction::Return(Some(value)) => self.root(value, before),
            Instruction::Panic(value) | Instruction::Throw(value) | Instruction::Raise(value) => {
                self.all(vec![(value, Some(Ty::Error))], before);
            }
            Instruction::SetField(class, _, ty, receiver, value, _) => {
                let operands = vec![(receiver, Some(Ty::Class(*class))), (value, Some(*ty))];
                self.all(operands, before);
            }
            Instruction::If(condition, yes, no) => {
                self.root(condition, before);
                self.code(yes);
                self.code(no);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                self.root(array, before);
                self.code(body);
            }
            Instruction::For(init, condition, step, body, _) => {
                self.code(init);
                self.code(step);
                self.code(body);
                // The condition runs again in each round, so what it needs does too.
                let mut first = Vec::new();
                self.root(condition, &mut first);
                if !first.is_empty() {
                    let condition = std::mem::replace(condition, Value::Int(1));
                    first.push(Instruction::If(condition, vec![], vec![Instruction::Break]));
                    first.append(body);
                    *body = first;
                }
            }
            Instruction::Loop(body, _) => self.code(body),
            Instruction::Try(body, _, other) | Instruction::Protect(body, _, _, other, _) => {
                self.code(body);
                self.code(other);
            }
            Instruction::DropArray(_)
            | Instruction::Break
            | Instruction::Continue
            | Instruction::Cover(..)
            | Instruction::Return(None) => {}
        }
    }
    /// Rewrites a value that stands where the scheduler can leave, or nothing
    /// if a part of it has to keep its place.
    fn root(&mut self, value: &mut Value, before: &mut Vec<Instruction>) {
        self.attempt(before, value, |binder, value, before| {
            binder.value(value, before)
        });
    }
    /// Rewrites operands where the scheduler cannot leave.
    fn all(&mut self, operands: Vec<(&mut Value, Option<Ty>)>, before: &mut Vec<Instruction>) {
        let locals = self.local_types.len();
        let (mut values, types): (Vec<_>, Vec<_>) = operands.into_iter().unzip();
        let mut copies: Vec<Value> = values.iter().map(|value| (**value).clone()).collect();
        let operands = copies.iter_mut().zip(types).collect();
        let mut code = Vec::new();
        if self.operands(operands, &mut code).is_some() {
            before.append(&mut code);
            for (value, copy) in values.iter_mut().zip(copies) {
                **value = copy;
            }
        } else {
            self.local_types.truncate(locals);
        }
    }
    fn attempt(
        &mut self,
        before: &mut Vec<Instruction>,
        value: &mut Value,
        rewrite: impl FnOnce(&mut Self, &mut Value, &mut Vec<Instruction>) -> Option<()>,
    ) {
        if !self.inside(value) {
            return;
        }
        let locals = self.local_types.len();
        let mut copy = value.clone();
        let mut code = Vec::new();
        if rewrite(self, &mut copy, &mut code).is_some() {
            before.append(&mut code);
            *value = copy;
        } else {
            self.local_types.truncate(locals);
        }
    }

    fn value(&mut self, value: &mut Value, before: &mut Vec<Instruction>) -> Option<()> {
        if !self.inside(value) {
            return Some(());
        }
        match value {
            Value::Block(code, result) | Value::ActorInline(code, result) => {
                self.code(code);
                before.append(code);
                let result = std::mem::replace(&mut **result, Value::Int(0));
                *value = result;
                self.value(value, before)
            }
            // What is thrown inside has to stay inside.
            Value::TrapCall(_, _, operand) => {
                let mut code = Vec::new();
                self.value(operand, &mut code)?;
                if !code.is_empty() {
                    let result = std::mem::replace(&mut **operand, Value::Int(0));
                    **operand = Value::Block(code, Box::new(result));
                }
                Some(())
            }
            Value::TrapFlat(_, operand) | Value::HeldAwait(operand, _, _) => {
                self.value(operand, before)
            }
            Value::TrapAwait(schema, operand) => {
                let Value::Await(_, pending) = &mut **operand else {
                    return None;
                };
                if self.only_outside(pending) {
                    return Some(());
                }
                // Another wait reports its error by itself, as one step.
                if !matches!(**pending, Value::SuspCall(..)) {
                    return None;
                }
                let schema = *schema;
                let call = std::mem::replace(&mut **operand, Value::Int(0));
                *value = Value::TrapCall(schema, false, Box::new(call));
                self.value(value, before)
            }
            Value::Await(_, pending) => match &mut **pending {
                Value::HeldAwait(future, _, _) => self.value(future, before),
                Value::StreamSink(..) | Value::PipeOpen(..) => None,
                pending => self.own(pending, before),
            },
            Value::Binary(op @ (Binary::And | Binary::Or), left, right) => {
                if !self.inside(right) {
                    return self.value(left, before);
                }
                let and = *op == Binary::And;
                let mut first = std::mem::replace(&mut **left, Value::Int(0));
                let mut second = std::mem::replace(&mut **right, Value::Int(0));
                self.value(&mut first, before)?;
                let local = self.fresh(Ty::Bool)?;
                before.push(Instruction::Let(local, first));
                let mut code = Vec::new();
                self.value(&mut second, &mut code)?;
                code.push(Instruction::Set(local, second));
                let (yes, no) = if and { (code, vec![]) } else { (vec![], code) };
                before.push(Instruction::If(Value::Local(local), yes, no));
                *value = Value::Local(local);
                Some(())
            }
            Value::Choose(condition, yes, no) => {
                if self.inside(yes) || self.inside(no) {
                    return None;
                }
                self.operands(vec![(&mut **condition, Some(Ty::Bool))], before)
            }
            Value::StateGuard(..)
            | Value::CliStaticSelect(..)
            | Value::CliMixedSelect(..)
            | Value::StreamSink(..)
            | Value::PipeOpen(..)
            | Value::HttpServe(..) => {
                // These are steps of their own; only what they hold can be wrong.
                self.only_outside(value).then_some(())
            }
            _ => self.own(value, before),
        }
    }
    /// Rewrites the operands of `value`.
    fn own(&mut self, value: &mut Value, before: &mut Vec<Instruction>) -> Option<()> {
        let types = self.operand_types(value);
        let (None, operands) = parts(value) else {
            return None;
        };
        let types = types.into_iter().chain(std::iter::repeat(None));
        self.operands(operands.into_iter().zip(types).collect(), before)
    }
    /// Binds each operand that waits or prints, and what runs before the last of
    /// them. What only reads a local or is written in the source stays.
    fn operands(
        &mut self,
        mut operands: Vec<(&mut Value, Option<Ty>)>,
        before: &mut Vec<Instruction>,
    ) -> Option<()> {
        let Some(last) = operands
            .iter_mut()
            .rposition(|(value, _)| self.inside(value))
        else {
            return Some(());
        };
        for at in 0..=last {
            let ty = operands[at].1;
            if self.steady(&mut operands[at..=last]) {
                continue;
            }
            let value = &mut *operands[at].0;
            self.value(value, before)?;
            if at == last && !self.inside(value) {
                continue;
            }
            let ty = ty.or_else(|| self.type_of(value))?;
            let local = self.fresh(ty)?;
            let value = std::mem::replace(value, Value::Local(local));
            before.push(Instruction::Let(local, value));
        }
        Some(())
    }
    /// Whether the first operand is the same after the others have run.
    fn steady(&self, operands: &mut [(&mut Value, Option<Ty>)]) -> bool {
        let Some(((first, _), rest)) = operands.split_first_mut() else {
            return true;
        };
        match first {
            Value::Int(_) | Value::Text(_) => true,
            Value::Local(local) => !rest.iter_mut().any(|(value, _)| sets(value, *local)),
            _ => false,
        }
    }
    fn fresh(&mut self, ty: Ty) -> Option<usize> {
        if self.local_types.len() >= MAX_LOCALS || ty == Ty::Void {
            return None;
        }
        self.local_types.push(ty);
        Some(self.local_types.len() - 1)
    }

    /// Whether the scheduler leaves the frame at `value` itself.
    fn at(&self, value: &Value) -> bool {
        match value {
            Value::Await(..)
            | Value::TrapAwait(..)
            | Value::HeldAwait(..)
            | Value::CliStaticSelect(..)
            | Value::CliMixedSelect(..) => true,
            Value::Call(target, _) | Value::CallOrdered(target, _, _) => self.prints[*target],
            Value::InterfaceCall(targets, _, _) => targets
                .list()
                .iter()
                .any(|(_, target)| self.prints[*target]),
            _ => false,
        }
    }
    fn inside(&self, value: &mut Value) -> bool {
        self.at(value) || !self.only_outside(value)
    }
    /// Whether nothing in `value` leaves the frame, except perhaps `value`.
    fn only_outside(&self, value: &mut Value) -> bool {
        let (code, operands) = parts(value);
        !code.is_some_and(|code| code.iter_mut().any(|instruction| self.leaves(instruction)))
            && !operands.into_iter().any(|operand| self.inside(operand))
    }
    fn leaves(&self, instruction: &mut Instruction) -> bool {
        let (values, blocks) = held::contents(instruction);
        values.into_iter().any(|value| self.inside(value))
            || blocks
                .into_iter()
                .any(|block| block.iter_mut().any(|inner| self.leaves(inner)))
    }

    fn operand_types(&self, value: &Value) -> Vec<Option<Ty>> {
        let some = |types: &[Ty]| types.iter().copied().map(Some).collect();
        match value {
            Value::Call(target, _) | Value::SuspCall(target, _) => {
                some(&self.signatures[*target].0)
            }
            Value::CallOrdered(target, _, slots) => {
                let parameters = &self.signatures[*target].0;
                slots
                    .iter()
                    .map(|slot| parameters.get(*slot).copied())
                    .collect()
            }
            Value::InterfaceCall(targets, _, _) => match targets.list().first() {
                // The receiver is known by its interface, not by one class.
                Some((_, target)) => {
                    let mut types: Vec<_> = some(&self.signatures[*target].0);
                    if let Some(receiver) = types.first_mut() {
                        *receiver = receiver.filter(|_| targets.list().len() == 1);
                    }
                    types
                }
                None => vec![],
            },
            Value::New(class, _, _) => match self.declarations.classes.get(*class) {
                Some(class) if class.rows.is_none() => {
                    class.fields.iter().map(|field| Some(field.ty)).collect()
                }
                _ => vec![],
            },
            Value::Print(ty, _, _, _) | Value::ToText(ty, _) => vec![Some(*ty)],
            Value::Binary(op, _, _) => vec![
                Some(match op {
                    Binary::Double(_) => Ty::Double,
                    Binary::And | Binary::Or => Ty::Bool,
                    Binary::Concat | Binary::TextEq | Binary::TextNe => Ty::Text,
                    _ => Ty::Int,
                });
                2
            ],
            Value::Unary(op, _) => vec![Some(match op {
                Unary::Not => Ty::Bool,
                Unary::Negate | Unary::ToDouble => Ty::Int,
                Unary::NegateDouble => Ty::Double,
            })],
            Value::StartsWith(..) | Value::TextContains(..) | Value::TextSplit(..) => {
                vec![Some(Ty::Text); 2]
            }
            Value::TextLength(_) | Value::TextCodepoints(_) => vec![Some(Ty::Text)],
            Value::Replace(..) => vec![Some(Ty::Text); 3],
            Value::ArrayGet(..) | Value::ArrayGetCopy(..) => vec![None, Some(Ty::Int)],
            _ => vec![],
        }
    }
    /// The type of a value, if it says it.
    fn type_of(&self, value: &Value) -> Option<Ty> {
        match value {
            Value::Int(_) | Value::TextLength(_) | Value::ArraySize(_) => Some(Ty::Int),
            Value::Text(_)
            | Value::TextField(..)
            | Value::Replace(..)
            | Value::ToText(..)
            | Value::TextFromCodepoints(..)
            | Value::Binary(Binary::Concat, _, _) => Some(Ty::Text),
            Value::StartsWith(..) | Value::TextContains(..) | Value::SumTest(..) => Some(Ty::Bool),
            Value::Unary(op, _) => Some(match op {
                Unary::Not => Ty::Bool,
                Unary::Negate => Ty::Int,
                Unary::ToDouble | Unary::NegateDouble => Ty::Double,
            }),
            Value::Binary(op, _, _) => Some(match op {
                Binary::Double(DoubleOp::Add | DoubleOp::Sub | DoubleOp::Mul | DoubleOp::Div) => {
                    Ty::Double
                }
                Binary::Double(_)
                | Binary::Eq
                | Binary::Ne
                | Binary::Lt
                | Binary::Le
                | Binary::Gt
                | Binary::Ge
                | Binary::And
                | Binary::Or
                | Binary::TextEq
                | Binary::TextNe => Ty::Bool,
                _ => Ty::Int,
            }),
            Value::Local(local) => self.local_types.get(*local).copied(),
            Value::Choose(_, yes, no) => self.type_of(yes).or_else(|| self.type_of(no)),
            Value::Block(_, result) | Value::ActorInline(_, result) => self.type_of(result),
            Value::Field(class, field, _) => {
                let class = self.declarations.classes.get(*class)?;
                let fields = class.rows.is_none().then_some(&class.fields)?;
                Some(fields.get(*field)?.ty)
            }
            Value::New(class, _, _) => {
                self.declarations.classes.get(*class)?;
                Some(Ty::Class(*class))
            }
            Value::Call(target, _) | Value::CallOrdered(target, _, _) => {
                Some(self.signatures[*target].1)
            }
            Value::InterfaceCall(targets, _, _) => {
                let (_, target) = *targets.list().first()?;
                Some(self.signatures[target].1)
            }
            Value::Await(ty, _) => Some(*ty),
            Value::TrapCall(schema, _, _)
            | Value::TrapAwait(schema, _)
            | Value::TrapFlat(TrapLayers { target: schema, .. }, _) => {
                let index = usize::try_from(schema.checked_sub(RESULT_SCHEMAS)?).ok()?;
                (*schema < ERROR_SCHEMA).then_some(Ty::Result(index))
            }
            _ => None,
        }
    }
}

/// Whether code inside `value` sets `local`.
fn sets(value: &mut Value, local: usize) -> bool {
    fn code(body: &mut [Instruction], local: usize) -> bool {
        body.iter_mut().any(|instruction| {
            if matches!(instruction, Instruction::Set(at, _) if *at == local) {
                return true;
            }
            let (values, blocks) = held::contents(instruction);
            values.into_iter().any(|value| sets(value, local))
                || blocks.into_iter().any(|block| code(block, local))
        })
    }
    let (inner, operands) = parts(value);
    inner.is_some_and(|inner| code(inner, local))
        || operands.into_iter().any(|operand| sets(operand, local))
}
