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

impl Declarations {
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
