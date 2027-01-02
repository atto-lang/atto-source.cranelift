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

/// For a compiler that keeps no record in memory: the words that hold a value.
/// An `Option` or `Result` takes one for its case and then those of its content.
/// An enum has those of its cells, a class those of its fields, or one that says
/// nothing if it has none, and everything else is one word.
#[derive(Default)]
pub(crate) struct Widths {
    records: BTreeMap<i64, Record>,
    /// The words of one element of each array type.
    elements: Vec<Vec<Ty>>,
    /// The word of each field of each error class.
    error_fields: Vec<Vec<usize>>,
}
/// A word that holds a reference to an actor if each of these words has this
/// value, which is the number of a case.
pub(crate) type Reference = (usize, Vec<(usize, i64)>);
struct Record {
    words: Vec<Ty>,
    /// For each word that holds something else in other cases.
    references: Vec<Reference>,
    /// First word and number of words of each field or cell. For an `Option` or a
    /// `Result` those of the content in each case: first `None` or `Err`.
    parts: Vec<(usize, usize)>,
}
/// A class that needs more is left as it is, and so is one that holds itself.
const MAX_WORDS: usize = 64;
#[allow(dead_code)]
impl Widths {
    fn schema(ty: Ty) -> Option<i64> {
        match ty {
            Ty::Data(id) | Ty::EnumCase(id, _) => Some(Declarations::enum_schema(id)),
            Ty::Class(id) => Some(id as i64 + 1),
            Ty::Error | Ty::ErrorClass(_) => Some(ERROR_SCHEMA),
            ty => Declarations::sum_schema(ty),
        }
    }
    pub(crate) fn of(&self, ty: Ty) -> usize {
        Self::schema(ty).map_or(1, |schema| self.of_schema(schema))
    }
    /// The same for the record of a `Value`.
    pub(crate) fn of_schema(&self, schema: i64) -> usize {
        self.records
            .get(&schema)
            .map_or(1, |record| record.words.len())
    }
    /// What this word of the record is. Nothing if the record is one word itself.
    pub(crate) fn word_of_schema(&self, schema: i64, word: usize) -> Option<Ty> {
        self.records.get(&schema)?.words.get(word).copied()
    }
    /// The words of one element of an array.
    pub(crate) fn element(&self, array: Ty) -> Option<&[Ty]> {
        match array {
            Ty::Array(index) => self.elements.get(index).map(Vec::as_slice),
            _ => None,
        }
    }
    /// What each word is. `Void` stands for one that is a reference in some cases
    /// and something else in others.
    pub(crate) fn words(&self, ty: Ty) -> Vec<Ty> {
        let record = Self::schema(ty).and_then(|schema| self.records.get(&schema));
        record.map_or_else(|| vec![ty], |record| record.words.clone())
    }
    /// When such a word is a reference. It says nothing about those of a `Result`.
    pub(crate) fn references(&self, ty: Ty) -> &[Reference] {
        let record = Self::schema(ty).and_then(|schema| self.records.get(&schema));
        record.map_or(&[], |record| &record.references)
    }
    /// The first word of this field, cell or case, and how many it has.
    pub(crate) fn part(&self, schema: i64, at: usize) -> (usize, usize) {
        let part = self
            .records
            .get(&schema)
            .and_then(|record| record.parts.get(at));
        part.copied().unwrap_or((0, 1))
    }
    /// The word of a field that this error class declares or inherits.
    pub(crate) fn error_field(&self, class: usize, field: usize) -> Option<usize> {
        self.error_fields.get(class)?.get(field).copied()
    }
}

/// What finds the words. Either an error is one that says nothing, which is enough where nobody looks into it, or it has
/// those of its code, its message and the fields of every error class. Classes share the words of fields of the same kind.
struct Layout<'a> {
    declarations: &'a Declarations,
    errors: Option<errors::ErrorLayout>,
}
impl std::ops::Deref for Layout<'_> {
    type Target = Declarations;
    fn deref(&self) -> &Declarations {
        self.declarations
    }
}
impl Layout<'_> {
    fn words(&self, ty: Ty, inside: &mut Vec<Ty>) -> Vec<Ty> {
        if inside.contains(&ty) {
            return vec![ty; MAX_WORDS + 1];
        }
        inside.push(ty);
        let words: Vec<Ty> = match ty {
            Ty::Option(index) => {
                let content = self.option_types.borrow()[index];
                [vec![Ty::Int], self.words(content, inside)].concat()
            }
            Ty::Result(index) => {
                let (ok, err) = self.result_types.borrow()[index];
                let (ok, err) = (self.words(ok, inside), self.words(err, inside));
                if memory_apart(&ok, &err) {
                    return self.leave([vec![Ty::Int], ok, err].concat(), inside);
                }
                let shared = ok.iter().zip(&err).map(|(ok, err)| either(*ok, *err));
                let longer = if ok.len() > err.len() { &ok } else { &err };
                let rest = &longer[ok.len().min(err.len())..];
                [vec![Ty::Int], shared.collect(), rest.to_vec()].concat()
            }
            // Nothing to keep, but it has a place.
            Ty::Void if inside.len() > 1 && !matches!(inside[inside.len() - 2], Ty::Data(_)) => {
                vec![Ty::Int]
            }
            _ => match self.record_parts(ty) {
                Some(parts) if parts.is_empty() => vec![Ty::Int],
                Some(parts) => {
                    let words = parts.iter().flat_map(|part| self.words(*part, inside));
                    words.take(MAX_WORDS + 1).collect()
                }
                None => match (ty, &self.errors) {
                    (Ty::Error | Ty::ErrorClass(_), Some(errors)) => errors.words.clone(),
                    _ => vec![ty],
                },
            },
        };
        self.leave(words, inside)
    }
    fn leave(&self, words: Vec<Ty>, inside: &mut Vec<Ty>) -> Vec<Ty> {
        let ty = inside.pop().expect("a type");
        if inside.is_empty() && words.len() > MAX_WORDS {
            return vec![ty];
        }
        words
    }
    /// Where the content of each case is.
    fn cases(&self, ty: Ty, words: &[Ty]) -> Vec<(usize, usize)> {
        let all = (1, words.len() - 1);
        if let Ty::Result(index) = ty {
            let (ok, err) = self.result_types.borrow()[index];
            let (ok, err) = (
                self.words(ok, &mut vec![ty]),
                self.words(err, &mut vec![ty]),
            );
            if memory_apart(&ok, &err) {
                return vec![(1 + ok.len(), err.len()), (1, ok.len())];
            }
        }
        vec![all, all]
    }
}
impl Declarations {
    /// Every cell that a case uses, and whether as a reference.
    fn enum_uses(&self, id: usize) -> Vec<(Reference, bool)> {
        let mut uses = vec![((0, vec![]), false)];
        for (case, fields) in self.enum_places(id).enumerate() {
            let case = (0, case as i64);
            for (ty, places) in fields {
                let Ty::Data(nested) = ty else {
                    uses.push(((places[0], vec![case]), matches!(ty, Ty::ActorRef(_))));
                    continue;
                };
                for ((cell, when), reference) in self.enum_uses(nested) {
                    let when = when.iter().map(|(cell, case)| (places[*cell], *case));
                    uses.push((
                        (places[cell], [case].into_iter().chain(when).collect()),
                        reference,
                    ));
                }
            }
        }
        uses
    }
    /// The references in cells that hold something else in other cases.
    fn mixed_cells(&self, id: usize) -> Vec<Reference> {
        let uses = self.enum_uses(id);
        let other = |cell| {
            uses.iter()
                .any(|((used, _), reference)| *used == cell && !reference)
        };
        let mixed = uses
            .iter()
            .filter(|((cell, _), reference)| *reference && other(*cell));
        mixed.map(|(reference, _)| reference.clone()).collect()
    }
}
impl Layout<'_> {
    /// The same for a value of any type, by the number of its word.
    fn references(&self, ty: Ty) -> Vec<Reference> {
        let parts = match ty {
            Ty::Data(id) => return self.mixed_cells(id),
            Ty::Option(index) => vec![Ty::Int, self.option_types.borrow()[index]],
            ty => self.record_parts(ty).unwrap_or_default(),
        };
        let (mut first, mut all) = (0, Vec::new());
        for part in parts {
            for (word, when) in self.references(part) {
                let when = when
                    .iter()
                    .map(|(word, case)| (first + word, *case))
                    .collect();
                all.push((first + word, when));
            }
            first += self.words(part, &mut vec![]).len();
        }
        all
    }
}
impl Declarations {
    /// The fields of a class or the cells of an enum.
    fn record_parts(&self, ty: Ty) -> Option<Vec<Ty>> {
        match ty {
            // The checker says int for a reference.
            Ty::Data(id) => {
                let mut cells = self.enum_cells(ty)?.to_vec();
                let uses = self.enum_uses(id);
                for ((cell, _), _) in uses.iter().filter(|(_, reference)| *reference) {
                    let other = uses
                        .iter()
                        .any(|((used, _), reference)| used == cell && !reference);
                    cells[*cell] = if other { Ty::Void } else { Ty::ActorRef(0) };
                }
                Some(cells)
            }
            Ty::Class(id) => Some(
                self.classes[id]
                    .fields
                    .iter()
                    .map(|field| field.ty)
                    .collect(),
            ),
            _ => None,
        }
    }
    /// `errors` says whether someone looks into errors.
    pub(super) fn widths(&self, errors: bool) -> Widths {
        let errors = errors.then(|| self.error_layout());
        Layout {
            declarations: self,
            errors,
        }
        .widths()
    }
}
impl Layout<'_> {
    fn widths(&self) -> Widths {
        let options = (0..self.option_types.borrow().len()).map(Ty::Option);
        let results = (0..self.result_types.borrow().len()).map(Ty::Result);
        let enums = (0..self.enums.len()).map(Ty::Data);
        let classes = (0..self.classes.len()).map(Ty::Class);
        let record = |ty| {
            let words = self.words(ty, &mut vec![]);
            let parts = match self.record_parts(ty) {
                _ if words == [ty] => vec![],
                Some(parts) => {
                    let mut first = 0;
                    let place = |part: &Ty| {
                        let count = self.words(*part, &mut vec![]).len();
                        first += count;
                        (first - count, count)
                    };
                    parts.iter().map(place).collect()
                }
                None => self.cases(ty, &words),
            };
            let references = if words == [ty] {
                vec![]
            } else {
                self.references(ty)
            };
            Some((
                Widths::schema(ty)?,
                Record {
                    words,
                    references,
                    parts,
                },
            ))
        };
        let elements = self.array_types.borrow().clone();
        let records = options.chain(results).chain(enums).chain(classes);
        let mut records: BTreeMap<_, _> = records.filter_map(record).collect();
        if let Some(errors::ErrorLayout { words, .. }) = &self.errors {
            let parts = (0..words.len()).map(|word| (word, 1)).collect();
            let (words, references) = (words.clone(), vec![]);
            let record = Record {
                words,
                references,
                parts,
            };
            records.insert(ERROR_SCHEMA, record);
        }
        let fields = self.errors.as_ref().map(|errors| errors.fields.clone());
        Widths {
            records,
            elements: (elements.iter())
                .map(|ty| self.words(*ty, &mut vec![]))
                .collect(),
            error_fields: fields.unwrap_or_default(),
        }
    }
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
            locals
                .map(|ty| self.value_layout(*ty, generic_actor::Goes::Stays).ok())
                .collect()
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

/// Whether the cases of a `Result` have words of their own. Whoever copies text or an array
/// has to find it, so no word is one in one case and something else in the other.
fn memory_apart(ok: &[Ty], err: &[Ty]) -> bool {
    let error = |ty: &Ty| matches!(ty, Ty::Error | Ty::ErrorClass(_));
    let memory = |ty: &Ty| matches!(ty, Ty::Text | Ty::Array(_));
    (ok.iter().zip(err))
        .any(|(ok, err)| ok != err && (memory(ok) || memory(err)) && !error(ok) && !error(err))
}

/// A word that two cases of a `Result` share. Nobody can look into an error.
fn either(ok: Ty, err: Ty) -> Ty {
    let error = |ty| matches!(ty, Ty::Error | Ty::ErrorClass(_));
    let reference = |ty| matches!(ty, Ty::ActorRef(_));
    match (ok, err) {
        (ok, err) if ok == err || error(err) => ok,
        (ok, err) if error(ok) => err,
        (ok, err) if reference(ok) || reference(err) => Ty::Void,
        _ => Ty::Int,
    }
}
