//! Affine byte strings and scheduler-owned TCP capabilities from chapter 26.
//! The provider admits readiness and moves capabilities, while all byte framing
//! and protocol decisions remain in typed guest functions.
use super::*;

/// Operations of the host that only one file of the library may call: the
/// name, the operation and that file. Everybody else calls the file.
const HOST_OPERATIONS: [(&str, &str, &str); 6] = [
    ("host_fs", "read_text", "atto.std/fs"),
    ("host_fs", "write_text", "atto.std/fs"),
    ("host_http", "get", "atto.std/http"),
    ("host_env", "state", "compiler/env"),
    ("host_env", "text", "compiler/env"),
    ("host_actors", "call", "atto.std/distributed/transaction"),
];

pub(crate) const NIO_PAIR_SCHEMA: i64 = (1 << 25) + 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum BytesOp {
    Empty,
    FromString,
    FromList,
    Join,
    Take,
    Size,
    At,
    IndexOf,
    Slice,
    Concat,
    Equals,
    Copy,
    Close,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum NioOp {
    Listen,
    LocalPort,
    Accept,
    Split,
    Read,
    Write,
    Close,
    Sleep,
    ReadText,
    WriteText,
    /// One call of a web server. The answer is a list of texts: the status,
    /// the body, and then the name and the value of each header.
    HttpGet,
    /// Commands for event-sourced actors, and the answer, both as text.
    DurableCall,
    /// The result type of the joined thread.
    ThreadJoin(usize),
}
impl Ty {
    pub(super) fn nio_capability(self) -> bool {
        matches!(
            self,
            Self::NioConnection | Self::NioReader | Self::NioWriter
        )
    }
    pub(super) fn nio_receiver(self) -> bool {
        self.nio_capability() || matches!(self, Self::NioListener | Self::Bytes)
    }
}
impl Checker<'_> {
    fn nio_value(&mut self, ty: Ty, op: CliOp, args: Vec<Value>) -> TypedValue {
        self.uses_nio = true;
        self.cli_value(ty, op, args)
    }
    pub(super) fn nio_global(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        let Expr::Name(alias) = receiver.as_ref() else {
            return Ok(None);
        };
        if scope.contains_key(alias)
            || self.declarations.units[self.signature.unit]
                .imports
                .contains_key(alias)
        {
            return Ok(None);
        }
        if alias == "Bytes" && matches!(name.as_str(), "from_list" | "join") {
            let [Expr::List(items)] = args else {
                return Err(error(
                    "Bytes list operation needs a statically typed List literal",
                ));
            };
            if self.state_guard.is_some() {
                return Err(error("byte conversion conflicts with a state guard"));
            }
            let item_ty = if name == "from_list" {
                Ty::Int
            } else {
                Ty::Bytes
            };
            let mut values = Vec::new();
            for item in items {
                values.push(
                    self.expression_expected(scope, item, Some(item_ty))?
                        .expect(item_ty, item_ty.owner())?,
                );
            }
            let op = if name == "from_list" {
                BytesOp::FromList
            } else {
                BytesOp::Join
            };
            return Ok(Some(self.nio_value(Ty::Bytes, CliOp::Bytes(op, 0), values)));
        }
        let host = HOST_OPERATIONS
            .iter()
            .find(|(module, operation, _)| alias == module && name == operation);
        if let Some((_, _, file)) = host {
            let unit = &self.declarations.units[self.signature.unit];
            if unit.library.as_deref() != Some(file) {
                return Err(error(format!(
                    "E_HOST_OPERATION: only {file} can call {alias}.{name}, so import that file"
                )));
            }
            self.uses_files |= alias == "host_fs";
            self.uses_http_get |= alias == "host_http";
            self.uses_arrays |= alias == "host_http";
            self.uses_durable_calls |= alias == "host_actors";
        }
        // No program can spell the second module: a constant stands for it.
        let env = match (alias.as_str(), name.as_str()) {
            ("host_env", "state") => Some((Ty::Int, CliOp::EnvState)),
            ("host_env" | constant::ENVIRONMENT, "text") | ("os", "read_env") => {
                Some((Ty::Text, CliOp::EnvText))
            }
            _ => None,
        };
        if let Some((ty, op)) = env {
            self.uses_env = true;
            let args = self.cli_args(scope, args, &[Ty::Text])?;
            return Ok(Some(self.cli_value(ty, op, args)));
        }
        let (ty, op, params): (_, _, &[_]) = match (alias.as_str(), name.as_str()) {
            ("host_fs", "read_text") => (
                Ty::NioFuture(NioOp::ReadText),
                CliOp::Nio(NioOp::ReadText),
                &[Ty::Text],
            ),
            ("host_fs", "write_text") => (
                Ty::NioFuture(NioOp::WriteText),
                CliOp::Nio(NioOp::WriteText),
                &[Ty::Text, Ty::Text],
            ),
            ("host_http", "get") => (
                Ty::NioFuture(NioOp::HttpGet),
                CliOp::Nio(NioOp::HttpGet),
                &[Ty::Text],
            ),
            ("host_actors", "call") => (
                Ty::NioFuture(NioOp::DurableCall),
                CliOp::Nio(NioOp::DurableCall),
                &[Ty::Text],
            ),
            ("Bytes", "empty") => (Ty::Bytes, CliOp::Bytes(BytesOp::Empty, 0), &[]),
            ("Bytes", "from_string") => {
                (Ty::Bytes, CliOp::Bytes(BytesOp::FromString, 0), &[Ty::Text])
            }
            ("process", "sleep_async") => (
                Ty::NioFuture(NioOp::Sleep),
                CliOp::Nio(NioOp::Sleep),
                &[Ty::Int],
            ),
            ("network", "listen_async") => (
                Ty::NioFuture(NioOp::Listen),
                CliOp::Nio(NioOp::Listen),
                &[Ty::Text, Ty::Int],
            ),
            ("Bytes" | "network", _) => return Err(error("unknown byte or TCP prelude operation")),
            _ => return Ok(None),
        };
        if self.state_guard.is_some() || (matches!(ty, Ty::NioFuture(_)) && !self.can_suspend()) {
            return Err(error("byte/TCP operation outside admitted effect scope"));
        }
        let args = self.cli_args(scope, args, params)?;
        Ok(Some(self.nio_value(ty, op, args)))
    }
    pub(super) fn nio_method(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("byte/TCP operation conflicts with a state guard"));
        }
        let (ty, op, params, consume): (_, _, &[_], _) = match (receiver.ty, name) {
            (Ty::Bytes, "size") => (Ty::Int, CliOp::Bytes(BytesOp::Size, 0), &[], false),
            (Ty::Bytes, "byte_at") => (Ty::Int, CliOp::Bytes(BytesOp::At, 0), &[Ty::Int], false),
            (Ty::Bytes, "index_of") => (
                Ty::Int,
                CliOp::Bytes(BytesOp::IndexOf, 0),
                &[Ty::Int, Ty::Int],
                false,
            ),
            (Ty::Bytes, "slice") => (
                Ty::Bytes,
                CliOp::Bytes(BytesOp::Slice, 0),
                &[Ty::Int, Ty::Int],
                false,
            ),
            (Ty::Bytes, "concat") => (
                Ty::Bytes,
                CliOp::Bytes(BytesOp::Concat, 0),
                &[Ty::Bytes],
                false,
            ),
            (Ty::Bytes, "equals") => (
                Ty::Bool,
                CliOp::Bytes(BytesOp::Equals, 0),
                &[Ty::Bytes],
                false,
            ),
            (Ty::Bytes, "copy") => (Ty::Bytes, CliOp::Bytes(BytesOp::Copy, 0), &[], false),
            (Ty::Bytes, "close") => (Ty::Void, CliOp::Bytes(BytesOp::Close, 0), &[], true),
            (Ty::Bytes, "take") => (Ty::Bytes, CliOp::Bytes(BytesOp::Take, 0), &[], true),
            (Ty::NioConnection, "split") => (Ty::NioPair, CliOp::Nio(NioOp::Split), &[], true),
            (Ty::NioListener, "local_port_async") => (
                Ty::NioFuture(NioOp::LocalPort),
                CliOp::Nio(NioOp::LocalPort),
                &[],
                false,
            ),
            (Ty::NioListener, "accept_async") => (
                Ty::NioFuture(NioOp::Accept),
                CliOp::Nio(NioOp::Accept),
                &[],
                false,
            ),
            (Ty::NioReader | Ty::NioConnection, "read_owned_bytes_async") => (
                Ty::NioFuture(NioOp::Read),
                CliOp::Nio(NioOp::Read),
                &[Ty::Int],
                false,
            ),
            (Ty::NioWriter | Ty::NioConnection, "write_owned_bytes_async") => (
                Ty::NioFuture(NioOp::Write),
                CliOp::Nio(NioOp::Write),
                &[Ty::Bytes],
                false,
            ),
            (
                Ty::NioListener | Ty::NioConnection | Ty::NioReader | Ty::NioWriter,
                "close_async",
            ) => (
                Ty::NioFuture(NioOp::Close),
                CliOp::Nio(NioOp::Close),
                &[],
                true,
            ),
            _ => return Err(error("unknown byte or TCP capability method")),
        };
        if consume && receiver.access != Access::Own {
            return Err(error("close or split requires a live owned capability"));
        }
        if matches!(op, CliOp::Nio(NioOp::Read | NioOp::Write)) && !receiver.writable {
            return Err(error(
                "E_MUTABILITY: reading from or writing to a socket parameter requires `mut`",
            ));
        }
        if matches!(ty, Ty::NioFuture(_)) && !self.can_suspend() {
            return Err(error("TCP operation requires a suspendable callable"));
        }
        if args.len() != params.len() {
            return Err(error("byte/TCP operation arity"));
        }
        let mut release =
            u64::from(receiver.ty == Ty::Bytes && receiver.access == Access::Own && !consume);
        let mut operands = vec![receiver.value];
        for (index, (arg, param)) in args.iter().zip(params).enumerate() {
            let arg = self.expression_expected(scope, arg, Some(*param))?;
            if *param == Ty::Bytes
                && arg.access == Access::Own
                && !matches!(op, CliOp::Nio(NioOp::Write))
            {
                release |= 1 << (index + 1);
            }
            operands.push(arg.expect(
                *param,
                matches!(op, CliOp::Nio(NioOp::Write)) && *param == Ty::Bytes,
            )?);
        }
        let op = if let CliOp::Bytes(op, _) = op {
            CliOp::Bytes(op, release)
        } else {
            op
        };
        Ok(self.nio_value(ty, op, operands))
    }
    pub(super) fn nio_await(&mut self, value: TypedValue) -> Result<TypedValue, String> {
        let Ty::NioFuture(op) = value.ty else {
            return Err(error("TCP future type"));
        };
        if value.access != Access::Own
            || !matches!(&value.value, Value::Cli(CliOp::Nio(actual), _) if *actual == op)
        {
            return Err(error("E_AWAIT: this operation is awaited where it is made"));
        }
        if matches!(op, NioOp::Read | NioOp::Accept) {
            self.channel_reads += 1;
        }
        let ty = match op {
            NioOp::Listen => Ty::NioListener,
            NioOp::LocalPort => Ty::Int,
            NioOp::Accept => Ty::NioConnection,
            NioOp::Read => Ty::Bytes,
            NioOp::ReadText | NioOp::DurableCall => Ty::Text,
            NioOp::HttpGet => self.declarations.array_type(Ty::Text),
            NioOp::Write | NioOp::Close | NioOp::Sleep | NioOp::WriteText => Ty::Void,
            NioOp::ThreadJoin(payload) => self.declarations.future_types.borrow()[payload],
            NioOp::Split => return Err(error("split is synchronous")),
        };
        let value = Value::Await(ty, Box::new(value.value));
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    /// `val (a, b) = value;` of a tuple of scalars or of a split socket.
    pub(super) fn destructure(
        &mut self,
        scope: &mut Scope,
        names: &[String],
        value: &Expr,
        flavor: BindingFlavor,
    ) -> Result<Vec<Instruction>, String> {
        let pair = self.expression(scope, value)?;
        if self.declarations.unfinished(pair.ty).is_some() {
            return self.bind_step(scope, names, pair, flavor);
        }
        if let Ty::Product(product) | Ty::OwningProduct(product) = pair.ty {
            return self.take_tuple_apart(scope, names, pair, product, flavor);
        }
        if names.len() != 2 || names[0] == names[1] || flavor == BindingFlavor::Read {
            return Err(error(
                "owned split tuple requires two distinct owned bindings",
            ));
        }
        if pair.ty != Ty::NioPair || pair.access != Access::Own {
            return Err(error("owned Nio split tuple required"));
        }
        if self.locals >= MAX_LOCALS {
            return Err(error("split tuple local limit"));
        }
        let pair_index = self.locals;
        self.locals += 1;
        self.local_types.push(Ty::NioPair);
        let mut code = vec![Instruction::Let(pair_index, pair.value)];
        for (field, (name, ty)) in names.iter().zip([Ty::NioReader, Ty::NioWriter]).enumerate() {
            let local = self.bind(scope, name.clone(), ty, Access::Own, flavor, None)?;
            code.push(Instruction::Let(
                local,
                Value::Field(
                    (NIO_PAIR_SCHEMA - 1) as usize,
                    field,
                    Box::new(Value::Local(pair_index)),
                ),
            ));
        }
        Ok(code)
    }
}
