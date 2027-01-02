//! What a host that runs an actor by itself has to know: every type that goes
//! in or out of the actor, or that it keeps, by full name and by shape.
use super::*;

/// A type and how its values are laid out. `name` is written out as in an
/// actor's upgrade contract, so equal names mean equal types in any build.
pub(crate) struct ActorType {
    pub(crate) name: String,
    pub(crate) layout: ActorValueLayout,
}
pub(crate) enum ActorKind {
    /// `receive(ActorMail<T>): void`. Its position among the general actors.
    Mail(usize),
    /// An actor that `receives` requests and `sends` replies.
    Request,
}
pub(crate) struct ActorInterface {
    /// Position in `Program::actors`.
    pub(crate) actor: usize,
    pub(crate) name: String,
    pub(crate) kind: ActorKind,
    pub(crate) init: Vec<ActorType>,
    pub(crate) messages: Vec<ActorType>,
    /// One for each message of a request actor, none for a general actor.
    pub(crate) replies: Vec<ActorType>,
    /// One for each state field, in order. `None` if its values cannot leave the actor.
    pub(crate) state: Vec<Option<ActorType>>,
}

/// For a compiler that keeps no record in memory: how many words hold a value.
/// An `Option` or `Result` takes one for its case and then those of its content,
/// an enum with fields one for each cell, and everything else one.
#[derive(Default)]
pub(crate) struct Widths(BTreeMap<i64, usize>);
#[allow(dead_code)]
impl Widths {
    pub(crate) fn of(&self, ty: Ty) -> usize {
        match ty {
            Ty::Data(id) | Ty::EnumCase(id, _) => self.of_schema(Declarations::enum_schema(id)),
            ty => Declarations::sum_schema(ty).map_or(1, |schema| self.of_schema(schema)),
        }
    }
    /// The same for the record of a `Value`.
    pub(crate) fn of_schema(&self, schema: i64) -> usize {
        self.0.get(&schema).copied().unwrap_or(1)
    }
}

impl Declarations {
    fn width(&self, ty: Ty) -> usize {
        match ty {
            Ty::Option(index) => 1 + self.width(self.option_types.borrow()[index]),
            Ty::Result(index) => {
                let (ok, err) = self.result_types.borrow()[index];
                1 + self.width(ok).max(self.width(err))
            }
            Ty::Data(_) => self.enum_cells(ty).map_or(1, <[Ty]>::len),
            _ => 1,
        }
    }
    pub(super) fn widths(&self) -> Widths {
        let options = (0..self.option_types.borrow().len()).map(Ty::Option);
        let results = (0..self.result_types.borrow().len()).map(Ty::Result);
        let sums = options
            .chain(results)
            .filter_map(|ty| Some((Self::sum_schema(ty)?, self.width(ty))));
        let enums =
            (0..self.enums.len()).map(|id| (Self::enum_schema(id), self.width(Ty::Data(id))));
        Widths(sums.chain(enums).collect())
    }
    fn actor_type(&self, ty: Ty) -> Result<ActorType, String> {
        Ok(ActorType {
            name: self.contract_type(ty),
            layout: self.actor_value_layout(ty)?,
        })
    }
    fn actor_types(&self, types: &[Ty]) -> Result<Vec<ActorType>, String> {
        types.iter().map(|ty| self.actor_type(*ty)).collect()
    }
    /// Actors that stream or serve HTTP are left out.
    pub(super) fn actor_interfaces(&self) -> Result<Vec<ActorInterface>, String> {
        let mut interfaces = Vec::new();
        for (index, actor) in self.actors.iter().enumerate() {
            let (kind, init, messages, replies) = if let Some(mail) = &actor.mail {
                let kind = ActorKind::Mail(self.mail_index(index));
                (kind, &mail.init_types, mail.messages.clone(), vec![])
            } else if let Some(request) = &actor.generic {
                let messages = request.protocols.iter().map(|p| Ty::Class(p.message));
                let replies = request.protocols.iter().map(|p| p.reply).collect();
                let messages = messages.collect();
                (ActorKind::Request, &request.init_types, messages, replies)
            } else {
                continue;
            };
            interfaces.push(ActorInterface {
                actor: index,
                name: actor.name.clone(),
                kind,
                init: self.actor_types(init)?,
                messages: self.actor_types(&messages)?,
                replies: self.actor_types(&replies)?,
                state: (actor.fields.iter())
                    .map(|field| self.actor_type(field.ty).ok())
                    .collect(),
            });
        }
        Ok(interfaces)
    }
    pub(super) fn local_layouts(
        &self,
        functions: &[Function],
        tasks: &[TaskSignature],
    ) -> Vec<Vec<Option<ActorValueLayout>>> {
        let layouts = |function: &Function| {
            let locals = function.local_types.iter();
            locals.map(|ty| self.value_layout(*ty, true).ok()).collect()
        };
        (functions.iter())
            .map(|function| {
                if function.suspends {
                    layouts(function)
                } else {
                    vec![]
                }
            })
            .chain(tasks.iter().map(|task| layouts(&task.function)))
            .collect()
    }
}
