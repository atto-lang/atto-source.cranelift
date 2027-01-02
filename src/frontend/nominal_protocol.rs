//! Protocols: conversations of several steps with an actor
//! (atto-spec language/actor-protocol-typestate-v1.md).
//!
//! `spawn` of an actor that implements a protocol gives a handle instead of an
//! `ActorRef`. The handle has one owner, and its type names the state of the
//! conversation. So only the owner can send the next step, and the compiler
//! knows which steps are allowed.
//!
//! A protocol is expanded into ordinary declarations, whose names contain `$`
//! so that no program can write them. For an actor `A`:
//!
//! - `A$Opened` is the handle in the state `Opened`, a class that holds the
//!   reference to the actor;
//! - `A$start` spawns the actor and gives the first handle;
//! - `A$Opened$Read` takes the handle and a message and sends the message. It
//!   gives an `A$Opened$Read$sent`, the future of the step: the actor and its
//!   answer that is still to come;
//! - `A$Opened$Read$answer` awaits that answer, and gives an
//!   `A$Opened$Read$step`: the answer and the next handle. A step that fails
//!   gives no handle, so it stops the actor;
//! - `A$Closed$$complete` and `A$Opened$$abort` take the last handle and stop
//!   the actor.
use super::*;
use std::collections::BTreeMap;
use std::rc::Rc;

const MAX_STATES: usize = 64;
const MAX_STEPS: usize = 256;

fn refuse(code: &str, detail: impl std::fmt::Display) -> String {
    error(format!("E_PROTOCOL_{code}: {detail}"))
}

struct Step {
    from: String,
    message: String,
    to: String,
    reply: TypeSyntax,
}
pub(super) struct Protocol {
    name: String,
    initial: String,
    /// Every state, and whether it is a last one.
    states: BTreeMap<String, bool>,
    steps: Vec<Step>,
}
impl Protocol {
    /// What the actor receives and sends, in the order of the declaration.
    fn contract(&self) -> (TypeSyntax, TypeSyntax) {
        let mut messages: Vec<TypeSyntax> = Vec::new();
        let mut replies: Vec<TypeSyntax> = Vec::new();
        for step in &self.steps {
            if !messages.iter().any(|ty| ty.name[0] == step.message) {
                messages.push(plain(&step.message));
            }
            if !replies.iter().any(|ty| spelled(ty) == spelled(&step.reply)) {
                replies.push(step.reply.clone());
            }
        }
        (union(messages), union(replies))
    }
}
/// The protocols of a file and the actors that implement one, by name.
#[derive(Clone, Default)]
pub(super) struct Protocols {
    declared: HashMap<String, Rc<Protocol>>,
    actors: BTreeMap<String, Rc<Protocol>>,
}

fn plain(name: &str) -> TypeSyntax {
    TypeSyntax {
        name: vec![name.to_owned()],
        args: Vec::new(),
        lifetime: None,
    }
}
fn union(mut members: Vec<TypeSyntax>) -> TypeSyntax {
    if members.len() == 1 {
        return members.remove(0);
    }
    TypeSyntax {
        name: vec!["$union".into()],
        args: members,
        lifetime: None,
    }
}
fn spelled(ty: &TypeSyntax) -> String {
    let args: Vec<_> = ty.args.iter().map(spelled).collect();
    format!("{}<{}>", ty.name.join("."), args.join(","))
}

impl Protocols {
    /// The type that `ProtocolHandle<Actor, Protocol, State>` names, or with a
    /// message `ProtocolFuture<Actor, Protocol, State, Message>`.
    fn handle(&self, name: &str, args: &[TypeSyntax]) -> Result<TypeSyntax, String> {
        let (actor, protocol, state, message) = match (name, args) {
            ("ProtocolHandle", [actor, protocol, state]) => (actor, protocol, state, None),
            ("ProtocolFuture", [actor, protocol, state, message]) => {
                (actor, protocol, state, Some(message))
            }
            _ => return Err(error(written(name))),
        };
        let simple = |ty: &TypeSyntax| match ty.name.as_slice() {
            [name] if ty.args.is_empty() => Some(name.clone()),
            _ => None,
        };
        let named = (simple(actor), simple(protocol), simple(state));
        let (Some(actor), Some(protocol), Some(state)) = named else {
            return Err(error(written(name)));
        };
        let Some(known) = self.actors.get(&actor) else {
            return Err(error(format!(
                "E_TYPE: no actor {actor} of this file implements a protocol"
            )));
        };
        if known.name != protocol {
            return Err(error(format!(
                "E_TYPE: actor {actor} implements {}, not {protocol}",
                known.name
            )));
        }
        if !known.states.contains_key(&state) {
            return Err(refuse(
                "STATE",
                format!("protocol {protocol} has no state {state}"),
            ));
        }
        let Some(message) = message else {
            return Ok(plain(&format!("{actor}${state}")));
        };
        let step = simple(message).filter(|message| {
            let mut steps = known.steps.iter();
            steps.any(|step| step.from == state && step.message == *message)
        });
        match step {
            Some(message) => Ok(plain(&format!("{actor}${state}${message}$sent"))),
            None => Err(refuse(
                "ILLEGAL_MESSAGE_STATE",
                format!(
                    "{} is not allowed in state {state} of {actor}",
                    message.name.join(".")
                ),
            )),
        }
    }
}

impl Parser {
    /// Finds the protocols first, because an actor or a `spawn` may come before
    /// the protocol it uses.
    pub(super) fn find_protocols(&mut self) -> Result<(), String> {
        let word = |at: usize| self.tokens.get(at).map_or("", String::as_str);
        let (mut declared, mut implementing) = (Vec::new(), Vec::new());
        for at in 0..self.tokens.len() {
            if word(at) != "define" {
                continue;
            }
            let mut next = at + 1;
            while matches!(
                word(next),
                "pub" | "isolated" | "serial" | "unary" | "shared" | "untrusted"
            ) {
                next += 1;
            }
            if word(next) == "protocol" {
                declared.push(next + 1);
            } else if word(next) == "actor" && word(next + 2) == "implements" {
                implementing.push((word(next + 1).to_owned(), word(next + 3).to_owned()));
            }
        }
        let mut found = Protocols::default();
        for at in declared {
            self.at = at;
            let protocol = Rc::new(self.protocol_body()?);
            let name = protocol.name.clone();
            if found.declared.insert(name.clone(), protocol).is_some() {
                return Err(error(format!("E_DUPLICATE: duplicate protocol {name}")));
            }
        }
        for (actor, protocol) in implementing {
            if let Some(protocol) = found.declared.get(&protocol) {
                found.actors.insert(actor, protocol.clone());
            }
        }
        self.at = 0;
        self.protocols = found;
        Ok(())
    }
    /// Steps over a declaration that `find_protocols` has read.
    pub(super) fn skip_protocol(&mut self) -> Result<(), String> {
        self.protocol_body().map(drop)
    }
    fn protocol_names(&mut self) -> Result<Vec<String>, String> {
        let mut names = vec![self.name()?];
        while self.eat(",") {
            names.push(self.name()?);
        }
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        if sorted.len() != names.len() {
            return Err(refuse("HEADER_MISMATCH", "a type is listed twice"));
        }
        Ok(sorted)
    }
    fn protocol_body(&mut self) -> Result<Protocol, String> {
        let name = self.name()?;
        let header = if self.eat("sends") {
            let sends = self.protocol_names()?;
            self.need("receives")?;
            Some((sends, self.protocol_names()?))
        } else {
            None
        };
        self.need("as")?;
        self.need("initial")?;
        let initial = self.name()?;
        self.eat(";");
        let mut states = BTreeMap::new();
        let mut steps: Vec<Step> = Vec::new();
        while !self.eat("end") {
            let mut last = self.eat("terminal");
            self.need("state")?;
            let state = self.name()?;
            if last {
                self.eat(";");
            } else {
                self.need("as")?;
                last = self.eat("terminal");
                while !last && self.eat("on") {
                    let message = self.name()?;
                    self.need("->")?;
                    let to = self.name()?;
                    self.need("replies")?;
                    let reply = self.ty(0)?;
                    self.eat(";");
                    let again = |step: &Step| step.from == state && step.message == message;
                    if steps.iter().any(again) {
                        return Err(refuse(
                            "STATE",
                            format!("state {state} has two steps for {message}"),
                        ));
                    }
                    steps.push(Step {
                        from: state.clone(),
                        message,
                        to,
                        reply,
                    });
                }
                if !self.eat("end") {
                    return Err(refuse(
                        "STATE",
                        format!(
                            "state {state} is either terminal or has steps `on M -> S replies R`"
                        ),
                    ));
                }
            }
            if states.insert(state.clone(), last).is_some() {
                return Err(refuse("STATE", format!("state {state} is declared twice")));
            }
            if states.len() > MAX_STATES || steps.len() > MAX_STEPS {
                return Err(refuse(
                    "BUDGET",
                    "a protocol has at most 64 states and 256 steps",
                ));
            }
        }
        let protocol = Protocol {
            name,
            initial,
            states,
            steps,
        };
        protocol.check(header)?;
        Ok(protocol)
    }
    /// The contract of an actor that `implements` a protocol.
    pub(super) fn protocol_contract(
        &self,
        actor: &str,
    ) -> Result<(TypeSyntax, TypeSyntax), String> {
        let protocol = self.protocols.actors.get(actor).ok_or_else(|| {
            error(format!(
                "E_TYPE: actor {actor} implements a protocol that this file does not declare"
            ))
        })?;
        Ok(protocol.contract())
    }
    /// `spawn A(...)` of an actor with a protocol is a call of `A$start`.
    pub(super) fn protocol_start(&self, actor: &TypeSyntax) -> Option<Expr> {
        match actor.name.as_slice() {
            [name] if actor.args.is_empty() && self.protocols.actors.contains_key(name) => {
                Some(Expr::Name(format!("{name}$start")))
            }
            _ => None,
        }
    }
    pub(super) fn protocol_handle(&self, ty: TypeSyntax) -> Result<TypeSyntax, String> {
        match ty.name.as_slice() {
            [name] if matches!(name.as_str(), "ProtocolHandle" | "ProtocolFuture") => {
                self.protocols.handle(name, &ty.args)
            }
            _ => Ok(ty),
        }
    }
    /// The declarations that the protocols of the file stand for.
    pub(super) fn protocol_declarations(
        &self,
        actors: &[RawActor],
        written: &[RawClass],
    ) -> Result<(Vec<RawClass>, Vec<RawFunction>), String> {
        let (mut classes, mut functions) = (Vec::new(), Vec::new());
        for actor in actors {
            let Some(protocol) = self.protocols.actors.get(&actor.name) else {
                continue;
            };
            protocol.check_replies(written)?;
            let name = &actor.name;
            let mut parser = self.generated(&protocol.source(name));
            while parser.peek() != "<eof>" {
                if parser.eat("class") {
                    classes.push(parser.class(Visibility::Private)?);
                    continue;
                }
                let suspends = parser.eat("susp");
                parser.need("fnc")?;
                let mut function = {
                    let name = parser.name()?;
                    parser.function(name, Visibility::Private, false, false)?
                };
                function.suspends = suspends;
                functions.push(function);
            }
            for step in &protocol.steps {
                let class = format!("{name}${}${}$step", step.from, step.message);
                let class = classes
                    .iter_mut()
                    .find(|raw| raw.name == class)
                    .expect("generated step");
                class.fields[ANSWER].ty = step.reply.clone();
                let class = format!("{name}${}${}$sent", step.from, step.message);
                let class = classes
                    .iter_mut()
                    .find(|raw| raw.name == class)
                    .expect("generated future");
                class.fields[REQUEST].ty.args = vec![step.reply.clone()];
            }
            if let Some((init, _)) = actor.init.as_ref().filter(|_| actor.init_written) {
                let start = functions
                    .iter_mut()
                    .find(|raw| raw.name == format!("{name}$start"))
                    .expect("generated start");
                start.params = init.params.clone();
                for param in &mut start.params {
                    param.rebind = true;
                }
                let args = init.params.iter().map(|param| {
                    let value = Box::new(Expr::Name(param.name.clone()));
                    Expr::Prefix("take!".into(), value)
                });
                with_arguments(&mut start.body, &args.collect::<Vec<_>>());
            }
        }
        Ok((classes, functions))
    }
    fn generated(&self, source: &str) -> Self {
        let words = source.split_whitespace().map(str::to_owned);
        Self {
            tokens: words.chain(["<eof>".into()]).collect(),
            generated: true,
            ..Self::empty()
        }
    }
}
/// Gives the one `spawn` of a generated start function its arguments.
fn with_arguments(body: &mut [Stmt], written: &[Expr]) {
    let Some(Stmt::Let(_, _, Expr::Prefix(_, spawn), _)) = body.first_mut() else {
        unreachable!("generated start");
    };
    let Expr::Spawn(_, args, _, _) = spawn.as_mut() else {
        unreachable!("generated spawn");
    };
    *args = written.to_vec();
}

/// The fields of a step class: the answer and the next handle.
const ANSWER: usize = 0;
const NEXT: usize = 1;
/// The request in the future of a step, after the actor.
const REQUEST: usize = 1;
/// The type of a request that was sent. Only generated fields have it.
pub(super) const SENT_REQUEST: &str = "$Request";

fn written(name: &str) -> &'static str {
    match name {
        "ProtocolFuture" => "E_TYPE: write ProtocolFuture<Actor, Protocol, State, Message>",
        _ => "E_TYPE: write ProtocolHandle<Actor, Protocol, State>",
    }
}

impl Protocol {
    fn check(&self, header: Option<(Vec<String>, Vec<String>)>) -> Result<(), String> {
        let wrong = |detail: String| Err(refuse("STATE", detail));
        if self.states.get(&self.initial).is_none_or(|last| *last) {
            return wrong(format!(
                "{} must start in a declared state that has steps, not in {}",
                self.name, self.initial
            ));
        }
        for step in &self.steps {
            if !self.states.contains_key(&step.to) {
                return wrong(format!(
                    "{} leads to the unknown state {}",
                    step.message, step.to
                ));
            }
            let other = self.steps.iter().find(|other| {
                other.message == step.message && spelled(&other.reply) != spelled(&step.reply)
            });
            if other.is_some() {
                return Err(refuse(
                    "REPLY_MISMATCH",
                    format!("{} has one type of answer in every state", step.message),
                ));
            }
        }
        // Every state can be reached, and from every state the conversation can end.
        let grow = |mut found: HashSet<String>, back: bool| {
            loop {
                let size = found.len();
                for step in &self.steps {
                    let (near, far) = if back {
                        (&step.to, &step.from)
                    } else {
                        (&step.from, &step.to)
                    };
                    if found.contains(near) {
                        found.insert(far.clone());
                    }
                }
                if found.len() == size {
                    return found;
                }
            }
        };
        let reached = grow(HashSet::from([self.initial.clone()]), false);
        let last = self.states.iter().filter(|(_, last)| **last);
        let ending = grow(last.map(|(state, _)| state.clone()).collect(), true);
        for state in self.states.keys() {
            if !reached.contains(state) {
                return wrong(format!("state {state} cannot be reached"));
            }
            if !ending.contains(state) {
                return wrong(format!("a conversation in state {state} can never end"));
            }
        }
        if let Some((sends, receives)) = header {
            let sorted = |names: Vec<String>| {
                let mut names = names;
                names.sort();
                names.dedup();
                names
            };
            let messages = self.steps.iter().map(|step| step.message.clone());
            let replies = self.steps.iter().map(|step| step.reply.name.join("."));
            if sends != sorted(messages.collect()) || receives != sorted(replies.collect()) {
                return Err(refuse(
                    "HEADER_MISMATCH",
                    "`sends` and `receives` list exactly the messages and answers of the steps",
                ));
            }
        }
        Ok(())
    }
    /// A message of this file names the same answer in `UnaryRequest<R>`.
    fn check_replies(&self, written: &[RawClass]) -> Result<(), String> {
        for step in &self.steps {
            let message = written.iter().find(|class| class.name == step.message);
            let marker = message.and_then(|class| {
                class
                    .implements
                    .iter()
                    .find(|ty| ty.name == ["UnaryRequest"])
            });
            if let Some(marker) = marker
                && !matches!(marker.args.as_slice(), [reply] if spelled(reply) == spelled(&step.reply))
            {
                return Err(refuse(
                    "REPLY_MISMATCH",
                    format!("{} does not ask for the answer of its step", step.message),
                ));
            }
        }
        Ok(())
    }
    fn source(&self, a: &str) -> String {
        let initial = &self.initial;
        let mut out = format!(
            "susp fnc {a}$start ( ) : {a}${initial} {{
               val $actor = await spawn {a} ( ) ;
               return new {a}${initial} ( $actor ) ; }}\n"
        );
        for (state, last) in &self.states {
            let end = if *last { "$complete" } else { "$abort" };
            out += &format!(
                "class {a}${state} as pub val ActorRef < {a} > $actor ; end
                 fnc {a}${state}${end} ( rebind {a}${state} $from ) : void {{
                   stop! $from . $actor ; return ; }}\n"
            );
        }
        for Step {
            from, message, to, ..
        } in &self.steps
        {
            let step = format!("{a}${from}${message}");
            out += &format!(
                "class {step}$step as pub let int $answer ; pub let {a}${to} $next ; end
                 class {step}$sent as pub val ActorRef < {a} > $actor ;
                   pub let {SENT_REQUEST} < int > $request ; end
                 fnc {step} ( rebind {a}${from} $from , rebind {message} $message )
                   : {step}$sent {{
                   val $actor = $from . $actor ;
                   return new {step}$sent ( $actor , $actor . send ( take! $message ) ) ; }}
                 susp fnc {step}$answer ( rebind {step}$sent $sent )
                   : Result < {step}$step , RequestError > {{
                   val $actor = $sent . $actor ;
                   val $result = await ( take! $sent . $request ) ;
                   if $result . is_err ( ) do stop! $actor ; fi
                   val $answer = ( take! $result ) ? ;
                   return Ok ( new {step}$step ( take! $answer , new {a}${to} ( $actor ) ) ) ; }}\n"
            );
        }
        out
    }
}

/// Whether one of the catch clauses, as `Parser::catches` writes them, takes
/// every `Error`.
pub(super) fn takes_every_error(handler: &[Stmt]) -> bool {
    match handler {
        [Stmt::If(Expr::IsError(_, ty), _, others)] => {
            ty.name.as_slice() == ["Error"] || takes_every_error(others)
        }
        [Stmt::Throw(Expr::Name(hidden))] => !hidden.starts_with("$failure"),
        _ => true,
    }
}

/// A handle is a local value, a parameter or a result. Nothing else may keep
/// it, because nothing else has to finish it.
pub(super) fn kept(place: &str, args: &[TypeSyntax]) -> Result<(), String> {
    if matches!(
        place,
        "Result" | "Option" | "Future" | "ProtocolHandle" | "ProtocolFuture"
    ) {
        return Ok(());
    }
    fn handle(ty: &TypeSyntax) -> bool {
        ty.name
            .iter()
            .any(|name| name.contains('$') && !name.starts_with('$'))
            || ty.args.iter().any(handle)
    }
    if args.iter().any(handle) {
        return Err(refuse(
            "HANDLE",
            format!("a protocol handle cannot be kept in {place}"),
        ));
    }
    Ok(())
}

/// The actor and the state of a handle class, and the message of a step class.
/// The names of other generated classes start with `$`, and a generic copy has
/// its type arguments in its name.
fn parts(class: &str) -> Option<(&str, &str, Option<&str>)> {
    let word = |part: &str| {
        !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    let mut parts = class.split('$');
    let (actor, state) = (parts.next()?, parts.next()?);
    (word(actor) && word(state)).then(|| (actor, state, parts.next()))
}

impl Declarations {
    fn protocol_class(&self, ty: Ty) -> Option<(&str, &str, Option<&str>)> {
        match ty {
            Ty::Class(id) => parts(&self.classes[id].name),
            _ => None,
        }
    }
    /// The simplest kind of actor has its own kind of request. Which kind an
    /// actor is depends on the whole program.
    pub(super) fn settle_step_futures(&mut self) {
        for id in 0..self.classes.len() {
            if self.step_future(Ty::Class(id)).is_none() {
                continue;
            }
            let [actor, request] = self.classes[id].fields.as_mut_slice() else {
                unreachable!("fields of a future")
            };
            let Ty::ActorRef(actor) = actor.ty else {
                unreachable!("actor of a future")
            };
            let simple = self.actors[actor].generic.as_ref();
            if simple.is_some_and(|contract| !contract.v2)
                && let Ty::RequestFutureV2(result) = request.ty
            {
                request.ty = Ty::RequestFuture(result);
            }
        }
    }
    /// No object keeps a handle, also not through a type parameter or a name
    /// for its type.
    pub(super) fn refuse_kept_handles(&self) -> Result<(), String> {
        let handle = |ty: Ty| {
            self.must_use(ty)
                .is_some_and(|unused| unused.starts_with("E_PROTOCOL"))
        };
        for (id, class) in self.classes.iter().enumerate() {
            if self.protocol_class(Ty::Class(id)).is_none()
                && let Some(field) = class.fields.iter().find(|field| handle(field.ty))
            {
                return Err(refuse(
                    "HANDLE",
                    format!(
                        "field {} of {} cannot keep a handle",
                        field.name, class.name
                    ),
                ));
            }
        }
        if (0..self.enums.len()).any(|id| self.enum_fields(id).any(handle)) {
            return Err(refuse("HANDLE", "an enum cannot keep a handle"));
        }
        Ok(())
    }
    /// Why a handle or the result of a step cannot be dropped.
    pub(super) fn unfinished(&self, ty: Ty) -> Option<&'static str> {
        Some(match self.protocol_class(ty)? {
            (_, _, None) => {
                "E_PROTOCOL_TERMINAL_INCOMPLETE: a conversation must be completed or aborted"
            }
            _ if self.step_future(ty).is_some() => {
                "E_PROTOCOL_REPLY_REQUIRED: the future of a step must be awaited"
            }
            (..) => "E_PROTOCOL_REPLY_REQUIRED: the answer and the next handle must be bound",
        })
    }
    /// The step whose future this is. It names the function that sends the
    /// message, and with `$answer` the one that awaits it.
    pub(super) fn step_future(&self, ty: Ty) -> Option<&str> {
        self.protocol_class(ty)?;
        match ty {
            Ty::Class(id) => self.classes[id].name.strip_suffix("$sent"),
            _ => None,
        }
    }
}

impl Checker<'_> {
    /// Why a local value cannot be dropped here. The functions of a protocol
    /// are what finishes a handle, so they may drop the one they were given.
    pub(super) fn unfinished(&self, ty: Ty) -> Option<&'static str> {
        let unused = self.declarations.must_use(ty)?;
        let finishes = parts(&self.signature.name).is_some_and(|(actor, state, step)| {
            let handle = self.declarations.protocol_class(ty);
            step.is_some()
                && (handle == Some((actor, state, None)) || handle == Some((actor, state, step)))
        });
        (!finishes).then_some(unused)
    }
    /// `await` of the future of a step: the answer and the next handle.
    pub(super) fn await_step(
        &mut self,
        scope: &mut Scope,
        sent: TypedValue,
    ) -> Result<TypedValue, String> {
        let step = self.declarations.step_future(sent.ty).expect("step");
        let answer = format!("{step}$answer");
        let Ty::Class(class) = sent.ty else {
            unreachable!("class of a future")
        };
        let unit = self.declarations.classes[class].unit;
        let key = (unit, answer, 1);
        let index = self.declarations.function_names[&key];
        let given = vec![sent.expect(Ty::Class(class), true)?];
        let loans = (
            self.temporary_loans.clone(),
            self.temporary_field_loans.clone(),
            self.temporary_exclusive.clone(),
        );
        self.direct_call(scope, index, (given, &[]), loans, true)
    }
    /// An exception may leave a thread handle behind, but not a conversation.
    /// What the code after a catch can still see may be finished there. No
    /// catch stops a `raise!`.
    pub(super) fn require_finished(&self, scope: &Scope, leaves: &Stmt) -> Result<(), String> {
        let kept = match leaves {
            // No clause took the error, as if a called function had thrown it.
            Stmt::Throw(Expr::Name(hidden)) if hidden.starts_with("$failure") => return Ok(()),
            Stmt::Throw(_) => self.caught.last(),
            Stmt::Raise(_) => None,
            _ => return Ok(()),
        };
        let left = scope.iter().filter(|(name, binding)| {
            kept.is_none_or(|kept| !kept.contains(*name))
                && binding.access == Access::Own
                && !binding.moved
        });
        for (_, binding) in left {
            if let Some(unused) = self.unfinished(binding.ty)
                && unused.starts_with("E_PROTOCOL")
            {
                return Err(error(format!("{unused} before the exception")));
            }
        }
        Ok(())
    }
    /// A function that only looks at the value it is given would lose it.
    pub(super) fn require_kept(&self, formal: &Formal) -> Result<(), String> {
        match self.declarations.must_use(formal.ty) {
            Some(unused) if !self.inferring && !formal.name.starts_with('$') => {
                Err(error(format!(
                    "{unused}, and the body does not keep parameter {}",
                    formal.name
                )))
            }
            _ => Ok(()),
        }
    }
    /// Only its start function spawns an actor with a protocol. Another file
    /// would get an `ActorRef`, and could send without a handle.
    pub(super) fn only_started(&self, actor: usize) -> Result<(), String> {
        let name = &self.declarations.actors[actor].name;
        let start = format!("{name}$start");
        let starts = self
            .declarations
            .functions
            .iter()
            .filter(|known| known.name == start);
        let units: Vec<_> = starts.map(|known| known.unit).collect();
        let here = units
            .iter()
            .any(|unit| self.declarations.actor_names.get(&(*unit, name.clone())) == Some(&actor));
        if here && self.signature.name != start {
            return Err(refuse(
                "SPAWN",
                format!("only the file that declares {name} can spawn it"),
            ));
        }
        Ok(())
    }
    /// `h.send(M(...))`, `h.complete_protocol()` and `h.abort_protocol()` as
    /// calls of the generated functions.
    pub(super) fn protocol_call(
        &self,
        scope: &Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<(Expr, Vec<Expr>)>, String> {
        let Expr::Member(receiver, method) = callee else {
            return Ok(None);
        };
        let Expr::Name(name) = receiver.as_ref() else {
            return Ok(None);
        };
        let Some(binding) = scope.get(name) else {
            return Ok(None);
        };
        let Some((actor, state, None)) = self.declarations.protocol_class(binding.ty) else {
            return Ok(None);
        };
        let exists = |function: &str| {
            self.declarations
                .functions
                .iter()
                .any(|known| known.unit == self.signature.unit && known.name == function)
        };
        let handle = Expr::Prefix("take!".into(), receiver.clone());
        match (method.as_str(), args) {
            ("send", [message]) => {
                let Some(class) = self.message_class(scope, message) else {
                    return Err(error(
                        "E_TYPE: `send` takes a new message or a local one that it may move",
                    ));
                };
                let step = format!("{actor}${state}${class}");
                if !exists(&step) {
                    return Err(refuse(
                        "ILLEGAL_MESSAGE_STATE",
                        format!("{class} is not allowed in state {state} of {actor}"),
                    ));
                }
                Ok(Some((Expr::Name(step), vec![handle, message.clone()])))
            }
            ("complete_protocol", []) => {
                let complete = format!("{actor}${state}$$complete");
                if !exists(&complete) {
                    return Err(refuse(
                        "TERMINAL_INCOMPLETE",
                        format!("state {state} of {actor} is not terminal"),
                    ));
                }
                Ok(Some((Expr::Name(complete), vec![handle])))
            }
            ("abort_protocol", []) => {
                let abort = format!("{actor}${state}$$abort");
                if !exists(&abort) {
                    return Err(refuse(
                        "STATE",
                        format!(
                            "{actor} is in its terminal state {state}: use complete_protocol()"
                        ),
                    ));
                }
                Ok(Some((Expr::Name(abort), vec![handle])))
            }
            _ => Err(error(
                "E_TYPE: a protocol handle has send(message), complete_protocol() and abort_protocol()",
            )),
        }
    }
    fn message_class(&self, scope: &Scope, message: &Expr) -> Option<String> {
        match message {
            Expr::Prefix(op, value) if op == "take!" => self.message_class(scope, value),
            Expr::Name(name) => match scope.get(name)?.ty {
                Ty::Class(id) => Some(self.declarations.classes[id].name.clone()),
                _ => None,
            },
            Expr::New(ty, _) => ty.name.last().cloned(),
            Expr::Call(callee, _) => match callee.as_ref() {
                Expr::Name(name) => Some(name.clone()),
                _ => None,
            },
            _ => None,
        }
    }
    /// `val (answer, next) = step;`
    pub(super) fn bind_step(
        &mut self,
        scope: &mut Scope,
        names: &[String],
        step: TypedValue,
        flavor: BindingFlavor,
    ) -> Result<Vec<Instruction>, String> {
        if self.declarations.step_future(step.ty).is_some() {
            return Err(refuse(
                "REPLY_REQUIRED",
                "await the future of a step: `val (answer, next) = (await ...)?`",
            ));
        }
        let Ty::Class(class) = step.ty else {
            unreachable!("step class")
        };
        if names.len() != 2 || names[0] == names[1] || step.access != Access::Own {
            return Err(error(
                "E_TYPE: bind a step with `val (answer, next) = ...`, both names different",
            ));
        }
        let whole = self.hidden_local(step.ty)?;
        let mut code = vec![Instruction::Let(whole, step.value)];
        for (field, name) in [ANSWER, NEXT].into_iter().zip(names) {
            let ty = self.declarations.classes[class].fields[field].ty;
            let access = if ty.owner() {
                Access::Own
            } else {
                Access::Copy
            };
            let local = self.bind(scope, name.clone(), ty, access, flavor, None)?;
            let value = Value::Field(class, field, Box::new(Value::Local(whole)));
            code.push(Instruction::Let(local, value));
        }
        Ok(code)
    }
}
