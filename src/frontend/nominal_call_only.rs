//! `@CallOnly define class C`: a name that holds a `C` can only receive a
//! direct method call, as in `b.before(...)`. So there is never a second way to
//! reach the object, also not from a nested block. That matters where a block
//! gets a context, and a block inside it gets its own under the same name.
//!
//! Every read of a local passes `Checker::local`, which refuses a sealed one.
//! `call_only_receiver` opens it for the one read that is allowed.
use super::{
    Checker, Declarations, Expr, Parser, RawClass, Scope, Ty, TypedValue, Visibility, error,
    generics,
};

pub(super) fn refused(name: &str) -> String {
    error(format!(
        "E_CALL_ONLY: {name} can only receive a direct method call in its own block, as in {name}.method(); it cannot be stored, passed on, captured or read from"
    ))
}

impl Parser {
    /// Reads the annotations of a declaration. Returns whether `@CallOnly` is there.
    pub(super) fn call_only(&mut self) -> Result<bool, String> {
        let mut found = false;
        while let Some(name) = self.peek().strip_prefix('@') {
            if name != "CallOnly" {
                return Err(error(format!("E_ANNOTATION: unknown annotation @{name}")));
            }
            if found {
                return Err(error("E_ANNOTATION: @CallOnly is given twice"));
            }
            found = true;
            self.at += 1;
        }
        if found && !matches!(self.peek(), "internal" | "pub" | "define" | "class") {
            return Err(only_classes());
        }
        Ok(found)
    }
}

pub(super) fn only_classes() -> String {
    error("E_CALL_ONLY: only a class can be @CallOnly")
}

impl RawClass {
    /// Marks the class, and refuses what would let its object out again.
    pub(super) fn seal(&mut self) -> Result<(), String> {
        if self.value_type || self.inverted {
            return Err(only_classes());
        }
        if self.extends.is_some() || !self.implements.is_empty() {
            return Err(error(format!(
                "E_CALL_ONLY: {} cannot extend or implement a type, because that type could be stored",
                self.name
            )));
        }
        if let Some(field) = self.fields.iter().find(|f| f.public != Visibility::Private) {
            return Err(error(format!(
                "E_CALL_ONLY: field {} of {} must be private; offer a method instead",
                field.name, self.name
            )));
        }
        self.call_only = true;
        Ok(())
    }
    /// Refuses a method that gives `self` away. Runs on the whole class, because an `impl`
    /// block or an outside `mtd` adds methods after the class has been read.
    pub(super) fn keep_self(&self) -> Result<(), String> {
        if !self.call_only {
            return Ok(());
        }
        let bodies = self.methods.iter().map(|method| &method.body);
        for body in bodies.chain(self.constructor.iter().map(|made| &made.body)) {
            generics::walk_body(&mut body.clone(), &mut |node| match node {
                // `self.member` is how a method works. This copy forgets it.
                generics::Node::Expr(Expr::Member(receiver, _)) if matches!(receiver.as_ref(), Expr::Name(name) if name == "self") =>
                {
                    **receiver = Expr::Int(0);
                    Ok(())
                }
                generics::Node::Expr(Expr::Name(name)) if name == "self" => Err(error(format!(
                    "E_CALL_ONLY: a method of {} cannot return, store or pass on self",
                    self.name
                ))),
                _ => Ok(()),
            })?;
        }
        Ok(())
    }
}

impl Declarations {
    pub(super) fn call_only(&self, ty: Ty) -> bool {
        matches!(ty, Ty::Class(class) | Ty::Shared(class) if self.classes[class].call_only)
    }
    /// A field would be a second way to the object.
    pub(super) fn refuse_call_only_fields(&self) -> Result<(), String> {
        for class in &self.classes {
            if let Some(field) = class.fields.iter().find(|field| self.call_only(field.ty)) {
                return Err(error(format!(
                    "E_CALL_ONLY: field {} of {} cannot keep a @CallOnly object",
                    field.name, class.name
                )));
            }
        }
        if (0..self.enums.len()).any(|id| self.enum_fields(id).any(|ty| self.call_only(ty))) {
            return Err(error("E_CALL_ONLY: an enum cannot keep a @CallOnly object"));
        }
        Ok(())
    }
    /// So would a place in a collection. These types are known only once every
    /// body has been checked.
    pub(super) fn refuse_call_only_parts(&self) -> Result<(), String> {
        let single = [
            &self.array_types,
            &self.option_types,
            &self.future_types,
            &self.channel_types,
        ];
        let kept = single
            .iter()
            .any(|types| types.borrow().iter().any(|ty| self.call_only(*ty)))
            || self
                .product_types
                .borrow()
                .iter()
                .any(|(ty, _)| self.call_only(*ty))
            || self
                .result_types
                .borrow()
                .iter()
                .any(|(success, failure)| self.call_only(*success) || self.call_only(*failure))
            || self
                .union_types
                .borrow()
                .iter()
                .flatten()
                .any(|ty| self.call_only(*ty));
        if kept {
            return Err(error(
                "E_CALL_ONLY: a collection, Option, Result, Future or channel cannot keep a @CallOnly object",
            ));
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// The receiver of `name.method(...)` when `name` is sealed.
    pub(super) fn call_only_receiver(
        &mut self,
        scope: &mut Scope,
        receiver: &Expr,
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Name(name) = receiver else {
            return Ok(None);
        };
        let Some(binding) = scope.get_mut(name).filter(|binding| binding.call_only) else {
            return Ok(None);
        };
        // A task is a block of its own.
        if self
            .capture_limit
            .is_some_and(|limit| binding.index < limit)
        {
            return Err(refused(name));
        }
        binding.call_only = false;
        let value = self.expression(scope, receiver);
        if let Some(binding) = scope.get_mut(name) {
            binding.call_only = true;
        }
        value.map(Some)
    }
}
