//! Tuples such as `(int, string)` and `(Order, Option<Error>)`.
//!
//! A tuple is a record that never changes. Without a part that has an owner it is a
//! plain value and is copied like an int. Otherwise it is the owner of its parts: it
//! moves, and taking it apart gives each part to its name.
use super::*;

impl Declarations {
    pub(super) fn tuple_type(&self, parts: Vec<Ty>) -> Result<Ty, String> {
        if parts.is_empty() || parts.len() > MAX_FIELDS {
            return Err(error("E_TYPE: a tuple has 1 to 16 parts"));
        }
        if let Some(at) = parts.iter().position(|ty| !self.captured(*ty)) {
            return Err(error(format!(
                "E_TYPE: part {} of a tuple cannot have this type, because it has to be finished by its owner",
                at + 1
            )));
        }
        Ok(self.product_type(parts))
    }
    /// One part of `tuple`.
    pub(super) fn tuple_part(&self, product: usize, tuple: Value, at: usize) -> Value {
        Value::ProductIndex(
            Self::product_schema(product),
            self.product_types.borrow()[product].len(),
            Box::new(tuple),
            Box::new(Value::Int(at as i64)),
        )
    }
}

impl Checker<'_> {
    /// `(a, b)`, where `known` is the tuple type that is wanted, if any.
    pub(super) fn tuple(
        &mut self,
        scope: &mut Scope,
        values: &[Expr],
        known: Option<usize>,
    ) -> Result<TypedValue, String> {
        let known = known.map(|at| self.declarations.product_types.borrow()[at].clone());
        if let Some(known) = &known
            && known.len() != values.len()
        {
            return Err(error(format!(
                "E_TYPE: expected a tuple of {} parts, found {}",
                known.len(),
                values.len()
            )));
        }
        let (mut types, mut parts) = (Vec::new(), Vec::new());
        for (at, value) in values.iter().enumerate() {
            let wanted = known.as_ref().map(|known| known[at]);
            let value = self.expression_expected(scope, value, wanted)?;
            let value = self.share_copy_sum(value);
            let ty = wanted.unwrap_or(value.ty);
            types.push(ty);
            parts.push(self.expect_value(value, ty, ty.owner())?);
        }
        let ty = self.declarations.tuple_type(types)?;
        let (Ty::Product(product) | Ty::OwningProduct(product)) = ty else {
            unreachable!("tuple type");
        };
        let value = Value::Product(Declarations::product_schema(product), parts);
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    /// `pair[1]`. Parts of different types need an index that is known here.
    pub(super) fn tuple_index(
        &mut self,
        scope: &mut Scope,
        tuple: TypedValue,
        product: usize,
        index: &Expr,
    ) -> Result<TypedValue, String> {
        let parts = self.declarations.product_types.borrow()[product].clone();
        let (ty, index) = if let Expr::Int(at) = index {
            let part = usize::try_from(*at).ok().and_then(|at| parts.get(at));
            let ty = part.ok_or_else(|| {
                error(format!(
                    "E_TYPE: a tuple of {} parts has no part {at}",
                    parts.len()
                ))
            })?;
            (*ty, Value::Int(*at))
        } else {
            if parts.iter().any(|ty| *ty != parts[0]) {
                return Err(error(
                    "E_TYPE: the parts of this tuple have different types, so its index has to be a number",
                ));
            }
            let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
            (parts[0], index)
        };
        if ty.owner() && tuple.root.is_none() && !self.declarations.copy_sum(ty) {
            return Err(error(
                "E_BORROW_AMBIGUOUS: a part of a tuple without a name; bind the tuple first",
            ));
        }
        let schema = Declarations::product_schema(product);
        let value =
            Value::ProductIndex(schema, parts.len(), Box::new(tuple.value), Box::new(index));
        let mut part = TypedValue::borrowed(ty, value);
        if ty.owner() {
            part.root = tuple.root;
            part.place = tuple.place;
        }
        Ok(part)
    }
    /// `val (a, b) = pair;`
    pub(super) fn take_tuple_apart(
        &mut self,
        scope: &mut Scope,
        names: &[String],
        tuple: TypedValue,
        product: usize,
        flavor: BindingFlavor,
    ) -> Result<Vec<Instruction>, String> {
        let parts = self.declarations.product_types.borrow()[product].clone();
        if names.len() != parts.len() {
            return Err(error(format!(
                "E_TYPE: the tuple has {} elements, but {} names",
                parts.len(),
                names.len()
            )));
        }
        let tuple = self.share_copy_sum(tuple);
        let (owned, root) = (tuple.access == Access::Own, tuple.root);
        let mut code = Vec::new();
        let value = self.hoist_numeric_continuations(tuple.value, &mut code)?;
        let whole = self.hidden_local(tuple.ty)?;
        code.push(Instruction::Let(whole, value));
        for (at, (name, ty)) in names.iter().zip(parts).enumerate() {
            let (access, root) = if !ty.owner() {
                (Access::Copy, None)
            } else if owned || self.declarations.copy_sum(ty) {
                (Access::Own, None)
            } else if root.is_some() {
                (Access::Read, root)
            } else {
                return Err(error("E_BORROW: this tuple has no named lender"));
            };
            let local = self.bind(scope, name.clone(), ty, access, flavor, root)?;
            let value = self
                .declarations
                .tuple_part(product, Value::Local(whole), at);
            code.push(Instruction::Let(local, value));
        }
        Ok(code)
    }
}
