//! `rows.sort_by_key(|row| -> row.field);` puts the rows of an `InvertedArray`
//! in ascending order of a key. Rows with the same key keep their order.
//!
//! The call becomes a loop that lends each row to the key function, an order
//! of row numbers made from the keys alone, and one pass over each column.
//! Nothing moves before every key is known, so a failing key changes nothing.
use super::*;

const WORD: &str = "sort_by_key";
const KEYS: &str = "E_SORT_KEY: the key of sort_by_key is an int, double, bool or String";

/// The order of `NAME` keys: a merge sort of row numbers. `BEFORE` tells if key `a` comes before key `b`.
const ORDER: &str = "
  pub ordered_NAME(PARAMETERS, int size): Array<int> {
    const mut Array<int> order = new Array<int>();
    const mut Array<int> spare = new Array<int>();
    for (let int row = 0; row < size; row++) { order.add(row); spare.add(0); }
    let int width = 1;
    while width < size do
      let int low = 0;
      while low < size do
        const int middle = if low + width < size then low + width else size fi;
        const int high = if middle + width < size then middle + width else size fi;
        let int left = low;
        let int right = middle;
        for (let int at = low; at < high; at++) {
          let bool later = left == middle;
          if (left < middle && right < high) {
            const int a = order[right];
            const int b = order[left];
            BEFORE
          }
          if (later) { spare.set(at, order[right]); set right <- right + 1; }
          else { spare.set(at, order[left]); set left <- left + 1; }
        }
        set low <- high;
      done
      for (let int at = 0; at < size; at++) { order.set(at, spare[at]); }
      set width <- width * 2;
    done
    return order;
  }";
/// Text is compared by its code points. Key `n` has those from `starts[n]` to `starts[n + 1]`.
const TEXT: &str = "
            let int x = starts[a];
            let int y = starts[b];
            while x < starts[a + 1] && y < starts[b + 1] && points[x] == points[y] do
              set x <- x + 1;
              set y <- y + 1;
            done
            set later <- y < starts[b + 1] && (x == starts[a + 1] || points[x] < points[y]);";
/// -0.0 comes before 0.0, and everything that is not a number comes last.
const DOUBLES: &str = "set later <- keys[a] < keys[b] || (keys[a] == keys[a] && keys[b] != keys[b]) \
     || (keys[a] == 0.0 && keys[b] == 0.0 && 1.0 / keys[a] < 1.0 / keys[b]);";

/// Whether a file may sort rows; only then do its stores get the methods below.
pub(super) fn sorts(tokens: &[String]) -> bool {
    tokens.iter().any(|token| token == WORD)
}
fn call(receiver: &Expr, name: &str, args: Vec<Expr>) -> Expr {
    Expr::Call(
        Box::new(Expr::Member(Box::new(receiver.clone()), name.into())),
        args,
    )
}
fn named(name: &str) -> Expr {
    Expr::Name(name.into())
}

/// The methods that make an order from the keys.
pub(super) fn orders() -> Result<Vec<RawFunction>, String> {
    let order = |name: &str, parameters: &str, before: &str| {
        ORDER
            .replace("NAME", name)
            .replace("PARAMETERS", parameters)
            .replace("BEFORE", before)
    };
    let source = [
        "define class Orders as",
        &order("int", "Array<int> keys", "set later <- keys[a] < keys[b];"),
        &order(
            "bool",
            "Array<bool> keys",
            "set later <- !keys[a] && keys[b];",
        ),
        &order("double", "Array<double> keys", DOUBLES),
        &order("text", "Array<int> points, Array<int> starts", TEXT),
        "\nend\n",
    ]
    .concat();
    let parser = Parser::with_modules(&source, &[], std::iter::empty())?;
    let unit = parser.unit(false, true)?;
    let class = unit.classes.into_iter().next();
    let mut methods = class.ok_or_else(|| error("row orders"))?.methods;
    for method in &mut methods {
        method.name.insert(0, '$'); // no program can write this name
    }
    Ok(methods)
}

/// The body of the method that puts each column in the order `$order`.
pub(super) fn reorder(columns: &[Expr], values: &[(TypeSyntax, String)]) -> Vec<Stmt> {
    let each = |body| {
        let at = || named("$at");
        Stmt::For(
            Box::new(Stmt::Let(
                "$at".into(),
                None,
                Expr::Int(0),
                BindingFlavor::Rebind,
            )),
            Expr::Binary(
                "<".into(),
                Box::new(at()),
                Box::new(Expr::Member(Box::new(named("$order")), "size".into())),
            ),
            vec![Stmt::Set(
                at(),
                Expr::Binary("+".into(), Box::new(at()), Box::new(Expr::Int(1))),
            )],
            vec![Stmt::Eval(body)],
        )
    };
    let cell = |array: &Expr, at| Expr::Index(Box::new(array.clone()), Box::new(at));
    let mut code = Vec::new();
    for (position, (column, (ty, _))) in columns.iter().zip(values).enumerate() {
        let sorted = format!("$sorted{position}");
        let array = TypeSyntax {
            name: vec!["Array".into()],
            args: vec![ty.clone()],
            lifetime: None,
        };
        code.push(Stmt::Let(
            sorted.clone(),
            None,
            Expr::New(array, Vec::new()),
            BindingFlavor::MutableValue,
        ));
        let sorted = named(&sorted);
        let next = cell(column, cell(&named("$order"), named("$at")));
        code.push(each(call(&sorted, "add", vec![next])));
        let value = cell(&sorted, named("$at"));
        code.push(each(call(column, "set", vec![named("$at"), value])));
    }
    code
}

impl Checker<'_> {
    /// `rows.sort_by_key(key);` in the steps above, and `None` for any other statement.
    pub(super) fn sort_statement(
        &mut self,
        scope: &mut Scope,
        statement: &Stmt,
    ) -> Result<Option<Stmt>, String> {
        let Stmt::Eval(Expr::Call(callee, args)) = statement else {
            return Ok(None);
        };
        let Expr::Member(rows, name) = callee.as_ref() else {
            return Ok(None);
        };
        if name != WORD || !Self::named_place(rows) {
            return Ok(None);
        }
        let class = match self.receiver_type(scope, rows)? {
            Some(ty) => self.declarations.stored_rows(ty),
            None => None,
        };
        let (Some(class), [key]) = (class, args.as_slice()) else {
            return Ok(None);
        };
        let lent = Some(vec![Ty::Class(class)]);
        let Some(Ty::Function(index)) = self.literal_type(scope, key, 1, lent, None, None)? else {
            return Err(error(
                "E_SORT_KEY: sort_by_key takes a function of one row, such as |row| -> row.id",
            ));
        };
        let (suspends, result) = {
            let ty = &self.declarations.function_types.borrow()[index];
            (ty.suspends, ty.result)
        };
        if suspends {
            return Err(error("E_SORT_KEY: the key of sort_by_key cannot wait"));
        }
        let (row, mut body, value) = match key {
            Expr::Lambda(row, _, value) => (row.clone(), Vec::new(), value.as_ref().clone()),
            Expr::Function(syntax) => {
                let mut body = syntax.body.clone();
                let (Some(Stmt::Return(Some(value))), false) = (body.pop(), returns_value(&body))
                else {
                    return Err(error(
                        "E_SORT_KEY: a key function with a block returns once, at its end",
                    ));
                };
                (syntax.params[0].1.clone(), body, value)
            }
            function => {
                let value = Expr::Call(Box::new(function.clone()), vec![named("$row")]);
                ("$row".to_owned(), Vec::new(), value)
            }
        };
        let array = |name: &str| TypeSyntax {
            name: vec!["Array".into()],
            args: vec![TypeSyntax {
                name: vec![name.into()],
                args: Vec::new(),
                lifetime: None,
            }],
            lifetime: None,
        };
        let list = |name: &str, element: &str| {
            let value = Expr::New(array(element), Vec::new());
            Stmt::Let(name.into(), None, value, BindingFlavor::MutableValue)
        };
        let add = |name: &str, value| Stmt::Eval(call(&named(name), "add", vec![value]));
        let size = |of: Expr| Expr::Member(Box::new(of), "size".into());
        let mut code = Vec::new();
        let mut keys = vec![named("$keys")];
        let order = match result {
            Ty::Int => "int",
            Ty::Bool => "bool",
            Ty::Double => "double",
            Ty::Text => "text",
            _ => return Err(error(KEYS)),
        };
        if result == Ty::Text {
            code.extend([list("$keys", "int"), list("$starts", "int")]);
            keys.push(named("$starts"));
            body.extend([
                add("$starts", size(named("$keys"))),
                Stmt::Let(
                    "$points".into(),
                    None,
                    call(&value, "codepoints", Vec::new()),
                    BindingFlavor::Read,
                ),
                Stmt::ForEach(
                    "$point".into(),
                    false,
                    named("$points"),
                    vec![add("$keys", named("$point"))],
                ),
            ]);
        } else {
            code.push(list("$keys", order));
            body.push(add("$keys", value));
        }
        code.push(Stmt::ForEach(row, false, rows.as_ref().clone(), body));
        if result == Ty::Text {
            code.push(add("$starts", size(named("$keys"))));
        }
        keys.push(size(rows.as_ref().clone()));
        code.push(Stmt::Let(
            "$order".into(),
            None,
            call(rows, &format!("$ordered_{order}"), keys),
            BindingFlavor::Read,
        ));
        code.push(Stmt::Eval(call(rows, "$reorder", vec![named("$order")])));
        Ok(Some(Stmt::If(Expr::Bool(true), code, Vec::new())))
    }
    /// A variable or a field of one, which can be named twice.
    fn named_place(expr: &Expr) -> bool {
        match expr {
            Expr::Name(_) => true,
            Expr::Member(owner, _) => Self::named_place(owner),
            _ => false,
        }
    }
}
