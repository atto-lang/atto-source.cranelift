//! atto.tool-hooks.v1 coverage sites of one nominal source. Keys and positions
//! are those of atto-source.rs:
//!   function entry  `<name>/<arity>` or `<Class>.<name>/<arity>`
//!   statement       `<fn>/site/<n>`
//!   if / else arm   `<fn>/g<n>`
//!   missing else, `catch`, `finally` and `defer`   `<fn>/coverage/<event>`
//! The parser numbers the sites and puts a `Stmt::Cover` where each one counts.
//! Without a plan it inserts nothing, so ordinary builds are unchanged.
use super::*;
use std::path::{Path, PathBuf};

pub(crate) struct CoverSite {
    /// 0 for the source, or the number of the imported file, from 1.
    pub(crate) file: usize,
    pub(crate) kind: &'static str,
    pub(crate) function: String,
    pub(crate) key: String,
    pub(crate) line: usize,
    pub(crate) column: usize,
    /// The line that the statement begins on. `line` may be a later one.
    pub(crate) begins: usize,
    /// The innermost guard around the site, by its number in the function.
    pub(crate) guard: Option<usize>,
}

impl CoverSite {
    /// Whether it counts a statement, and not an entry, an arm or a block.
    pub(crate) fn is_statement(&self) -> bool {
        self.key[self.function.len()..].starts_with("/site/")
    }
    /// Whether it counts how often a `catch` is entered.
    pub(crate) fn is_catch(&self) -> bool {
        self.kind == "error" && !self.is_statement()
    }
}

/// A variable, or a field of the object in one, that a debugger can read at a site.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Readable {
    /// `order`, or `order.total`.
    pub(crate) name: String,
    pub(crate) local: usize,
    /// The class of the object and the number of its field.
    pub(crate) field: Option<(usize, usize)>,
    pub(crate) kind: ReadableKind,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ReadableKind {
    Int,
    Bool,
    Text,
}
impl ReadableKind {
    fn of(ty: Ty) -> Option<Self> {
        match ty {
            Ty::Int => Some(Self::Int),
            Ty::Bool => Some(Self::Bool),
            Ty::Text => Some(Self::Text),
            _ => None,
        }
    }
    /// Its name in the table of sites.
    #[allow(dead_code)] // used by the CLI, not the library build
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Text => "str",
        }
    }
}

/// The condition of an arm, a loop or a match: `<fn>/g<number>`.
pub(crate) struct CoverGuard {
    pub(crate) function: String,
    pub(crate) number: usize,
    pub(crate) parent: Option<usize>,
    pub(crate) form: &'static str,
    pub(crate) arm: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) text: String,
    /// The earlier arms of the same `if`, which must have failed.
    pub(crate) negates: Vec<usize>,
    /// The tokens of the condition.
    pub(crate) tokens: names::Range,
}

/// A function as it was declared.
pub(crate) struct Signature {
    /// As `CoverSite::file`.
    pub(crate) file: usize,
    pub(crate) function: String,
    /// `class` or `actor`, and its name.
    pub(crate) owner: Option<(&'static str, String)>,
    pub(crate) receiver: Option<String>,
    /// Name and type of each parameter.
    pub(crate) params: Vec<(String, String)>,
    pub(crate) result: String,
    /// The line of the last token.
    pub(crate) end: usize,
    pub(crate) suspends: bool,
    /// It or its class has type parameters. The program has one copy for each
    /// type that is used, and none if it is not used.
    pub(crate) generic: bool,
}

impl Signature {
    /// Whether this is the `receive` handler of an actor.
    pub(crate) fn receives(&self) -> bool {
        matches!(&self.owner, Some(("actor", name)) if self.function == format!("{name}.receive/1"))
    }
}

/// A call as it is written. What it reaches is only known after checking.
pub(crate) struct CoverCall {
    pub(crate) function: String,
    /// `<name>/<arity>`, `<Class>.constructor/<arity>` or `spawn <Actor>`.
    pub(crate) written: String,
    /// The statement that it belongs to, as an index of the sites.
    site: Option<usize>,
    pub(crate) arity: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) guard: Option<usize>,
    pub(crate) tokens: names::Range,
    /// An `await` is right before them.
    pub(crate) awaited: bool,
    /// The tokens before the dot of a method call.
    pub(crate) receiver: names::Range,
    /// The tokens of each argument, and the name of a named one.
    pub(crate) args: Vec<(names::Range, Option<String>)>,
    /// The values of the arguments, and how each is passed on if it is only a name.
    pub(crate) values: Vec<(names::Range, names::How)>,
    /// The module that it is in.
    pub(crate) module: Option<String>,
}

/// What a source can do besides failing, so that an object for debugging only
/// needs the runtime calls for that.
#[derive(Clone, Copy)]
pub(crate) struct Says {
    /// It goes on after some failures: it has a `catch` or a `trap!`.
    pub(crate) catches: bool,
    /// It has an `await`.
    pub(crate) waits: bool,
}

/// What the plan of one source knows. A function's entry site comes before its
/// other sites.
pub(crate) struct Inventory {
    /// It has functions and calls, but no statements and guards.
    pub(crate) declarations: bool,
    pub(crate) says: Says,
    /// The sites of the source come first, then the function entries of files
    /// that it imports.
    pub(crate) own: usize,
    /// The first site of each imported file.
    pub(crate) files: Vec<(usize, PathBuf)>,
    pub(crate) sites: Vec<CoverSite>,
    pub(crate) guards: Vec<CoverGuard>,
    pub(crate) signatures: Vec<Signature>,
    pub(crate) calls: Vec<CoverCall>,
    pub(crate) names: names::Names,
}

/// Words with no facts and no counters yet. A source that uses one is refused.
const REFUSED: &[&str] = &["recover", "module", "import", "namespace"];

/// Those that the index reads in a source with imports.
const LINKED: &[&str] = &["module", "import", "namespace"];

/// Words of code that goes on after a failure.
const CATCHING: &[&str] = &["catch", "trap", "trap!", "trap!?"];

/// What a plan accepts and numbers.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    /// Everything in a source without imports and modules.
    Source,
    /// Everything in a source that may have both.
    Linked,
    /// Only the functions and calls of any source.
    Declarations,
}

#[derive(Clone, Copy, Default)]
struct Ordinals {
    statement: usize,
    guard: usize,
    // Counted in check order: entry, a statement before its parts, an arm after
    // its body, a missing else after every arm.
    event: usize,
}

pub(super) struct Plan {
    /// The first site of each imported file.
    pub(super) files: Vec<(usize, PathBuf)>,
    /// For counters, the imported files whose sites all count, as they are
    /// written. Without it only the functions of every imported file count.
    written: Option<HashMap<PathBuf, String>>,
    /// Only functions and calls are wanted, so nothing is refused.
    pub(super) declarations: bool,
    /// The kind of each class and actor, by its file and name.
    kinds: HashMap<(usize, String), &'static str>,
    /// The module that the functions are in.
    pub(super) module: Option<String>,
    /// Line and column of every token, counted from 1.
    pub(super) positions: Vec<(usize, usize)>,
    source: String,
    /// Where every token starts in the source.
    starts: Vec<usize>,
    pub(super) sites: Vec<CoverSite>,
    pub(super) guards: Vec<CoverGuard>,
    signatures: Vec<Signature>,
    calls: Vec<CoverCall>,
    pub(super) names: names::Names,
    /// The arguments that were read last, until `cover_call`.
    pub(super) arguments: Vec<(names::Range, Option<String>)>,
    /// The statement that is being parsed, as an index of `sites`.
    pub(super) current: Option<usize>,
    /// The guards around the current token, as indexes of `guards`.
    pub(super) open: Vec<usize>,
    pub(super) owner: Option<(&'static str, String)>,
    /// The owner has type parameters.
    generic_owner: bool,
    pub(super) function: String,
    next: Ordinals,
    /// The declaration of a local that is being read, until its value begins.
    binds: Option<usize>,
    /// The counter of a `match` that is the value of that local.
    bound: Option<Stmt>,
}

/// What to put back when the parser tries a second reading of the same tokens.
pub(super) struct Mark {
    sites: usize,
    guards: usize,
    calls: usize,
    current: Option<usize>,
    open: usize,
    next: Ordinals,
    names: names::NamesMark,
}

/// A type as the index names it: `Result<int,string>`.
pub(super) fn type_name(ty: &TypeSyntax) -> String {
    let args: Vec<_> = ty.args.iter().map(type_name).collect();
    if let Ok(Some((_, name))) = generics::placed_name(&ty.name) {
        return name;
    }
    let name = ty.name.join(".");
    if let Some(function) = function::shown(&name, &args, ",", "=>") {
        return function;
    }
    match name.as_str() {
        "$product" => format!("({})", args.join(",")),
        "$union" => args.join("|"),
        // Two spellings of one type have one name.
        "String" => "string".into(),
        "boolean" => "bool".into(),
        "f64" => "double".into(),
        name if args.is_empty() => name.into(),
        name => format!("{name}<{}>", args.join(",")),
    }
}

fn unsupported(what: &str) -> String {
    format!("E_COVERAGE_UNSUPPORTED: {what}")
}

/// Refuses a source with a word that the plan has nothing for.
fn admitted(tokens: &[String], scope: Scope) -> Result<(), String> {
    let refused = |word: &&String| match scope {
        Scope::Source => REFUSED.contains(&word.as_str()),
        Scope::Linked => REFUSED.contains(&word.as_str()) && !LINKED.contains(&word.as_str()),
        Scope::Declarations => false,
    };
    match tokens.iter().find(refused) {
        Some(word) => Err(unsupported(&format!("'{word}' has no coverage lowering"))),
        None => Ok(()),
    }
}

/// Line and column of every token, as in `Plan::new`.
fn positions(source: &str, written: &str, starts: &[usize]) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = written.split('\n').collect();
    let (mut line, mut begin, mut from) = (1, 0, 0);
    let places = starts.iter().map(|&start| {
        for (at, _) in source[from..start].match_indices('\n') {
            (line, begin) = (line + 1, from + at + 1);
        }
        from = start;
        let before = lines
            .get(line - 1)
            .and_then(|text| text.get(..start - begin));
        let before = before.unwrap_or(&source[begin..start]);
        (line, before.chars().count() + 1)
    });
    places.collect()
}

impl Plan {
    /// `source` is `written` without its imports and block comments, line by line
    /// and byte by byte at the same places.
    fn new(
        source: &str,
        written: &str,
        tokens: &[String],
        starts: &[usize],
        scope: Scope,
    ) -> Result<Self, String> {
        admitted(tokens, scope)?;
        Ok(Self {
            files: Vec::new(),
            written: None,
            declarations: scope == Scope::Declarations,
            kinds: HashMap::new(),
            module: None,
            positions: positions(source, written, starts),
            source: source.into(),
            starts: starts.to_vec(),
            sites: Vec::new(),
            guards: Vec::new(),
            signatures: Vec::new(),
            calls: Vec::new(),
            names: names::Names::default(),
            arguments: Vec::new(),
            current: None,
            open: Vec::new(),
            owner: None,
            generic_owner: false,
            function: String::new(),
            next: Ordinals::default(),
            binds: None,
            bound: None,
        })
    }
    fn hit(&mut self, kind: &'static str, key: String, token: usize) -> Stmt {
        self.next.event += 1;
        let (line, column) = self.positions.get(token).copied().unwrap_or((0, 0));
        self.sites.push(CoverSite {
            file: self.files.len(),
            kind,
            function: self.function.clone(),
            key: format!("{}{key}", self.function),
            line,
            column,
            begins: line,
            guard: self.open.last().map(|&open| self.guards[open].number),
        });
        // MAX_TOKENS bounds the number of sites.
        Stmt::Cover((self.sites.len() - 1) as u32)
    }
    /// The source from one token up to another, without the space between.
    fn text(&self, from: usize, to: usize) -> String {
        let start = self.starts.get(from).copied().unwrap_or(0);
        let end = self.starts.get(to).copied().unwrap_or(self.source.len());
        self.source.get(start..end).unwrap_or("").trim_end().into()
    }
}

impl Parser {
    /// Numbers the functions of an imported file after those of the files before.
    /// For counters, every site of a file of the project, and nothing of a library.
    pub(super) fn cover_file(
        &mut self,
        cover: &mut Option<Plan>,
        path: &Path,
        source: &str,
    ) -> Result<(), String> {
        let written = cover.as_ref().and_then(|plan| plan.written.as_ref());
        let places = match written {
            Some(files) => {
                let Some(written) = files.get(path) else {
                    return Ok(());
                };
                let (tokens, starts) = lex_at(source)?;
                let starts = starts_of(&self.tokens, &tokens, &starts)
                    .ok_or_else(|| unsupported("a module name has no place in the source"))?;
                admitted(&self.tokens, Scope::Linked)?;
                (positions(source, written, &starts), starts, source.into())
            }
            None => Default::default(),
        };
        self.cover = cover.take().map(|mut plan| {
            plan.files.push((plan.sites.len(), path.to_path_buf()));
            (plan.positions, plan.starts, plan.source) = places;
            plan.open.clear();
            (plan.owner, plan.module, plan.current) = (None, None, None);
            plan
        });
        Ok(())
    }
    /// The plan, if it wants every site and not only functions.
    pub(super) fn cover_all(&mut self) -> Option<&mut Plan> {
        let plan = self.cover.as_mut();
        plan.filter(|plan| !plan.declarations && (plan.files.is_empty() || plan.written.is_some()))
    }
    /// As `cover_entry`, for a method that is declared outside its owner and
    /// whose parameters have just been read. Ends with `cover_type(None)`.
    pub(super) fn cover_outside(&mut self, owner: &str, name: &str, arity: usize) -> Option<Stmt> {
        self.cover.as_ref()?;
        let mut depth = 0;
        let open = self.tokens[..self.at].iter().rposition(|token| {
            depth += usize::from(token == ")");
            depth -= usize::from(token == "(");
            depth == 0
        })?;
        let named = self.tokens[..open]
            .iter()
            .rposition(|token| token == name)?;
        self.cover_type(Some(("", owner)));
        self.cover_entry(name, arity, named)
    }
    /// Whether the function that ended last is `susp`.
    pub(super) fn cover_suspends(&mut self, suspends: bool) {
        if let Some(signature) = self
            .cover
            .as_mut()
            .and_then(|plan| plan.signatures.last_mut())
        {
            signature.suspends = suspends;
        }
    }
    /// The body of a function has ended.
    pub(super) fn cover_end(&mut self) {
        let last = self.at.saturating_sub(1);
        if let Some(plan) = self.cover.as_mut() {
            plan.current = None;
            plan.names.leave();
            let line = plan.positions.get(last).map(|(line, _)| *line);
            if let (Some(line), Some(signature)) = (line, plan.signatures.last_mut()) {
                signature.end = line;
            }
        }
    }
    /// The functions that follow are in this module, or in none.
    pub(super) fn cover_module(&mut self, name: Option<&str>) {
        if let Some(plan) = self.cover.as_mut() {
            plan.module = name.map(str::to_owned);
        }
    }
    /// The functions that follow belong to this class or actor, or to none.
    pub(super) fn cover_type(&mut self, owner: Option<(&'static str, &str)>) {
        if let Some(plan) = self.cover.as_mut() {
            plan.owner = owner.map(|(kind, name)| (kind, name.to_owned()));
            plan.generic_owner = false;
            if let Some((kind, name)) = owner.filter(|(kind, _)| !kind.is_empty()) {
                plan.kinds.insert((plan.files.len(), name.to_owned()), kind);
            }
        }
    }
    /// The owner that has just begun has type parameters.
    pub(super) fn cover_generic_owner(&mut self) {
        if let Some(plan) = self.cover.as_mut() {
            plan.generic_owner = true;
        }
    }
    /// The function that ended last has type parameters.
    pub(super) fn cover_generic(&mut self) {
        let plan = self.cover.as_mut();
        if let Some(signature) = plan.and_then(|plan| plan.signatures.last_mut()) {
            signature.generic = true;
        }
    }
    /// Starts a function whose name is at `token`, and counts its entry.
    pub(super) fn cover_entry(&mut self, name: &str, arity: usize, token: usize) -> Option<Stmt> {
        let plan = self.cover.as_mut()?;
        plan.function = match &plan.owner {
            Some((_, owner)) => format!("{owner}.{name}/{arity}"),
            None => format!("{name}/{arity}"),
        };
        if let Some(module) = &plan.module {
            plan.function = format!("{module}.{}", plan.function);
        }
        plan.next = Ordinals::default();
        let entry = plan.hit("function", String::new(), token);
        // Without statements, the calls of a function belong to its entry.
        if plan.declarations && plan.files.is_empty() {
            plan.current = Some(plan.sites.len() - 1);
        }
        Some(entry)
    }
    /// Where the next statement is reported: `do if` and `do match` after `do`.
    pub(super) fn cover_head(&self) -> usize {
        let conditional = matches!(
            self.peek_at(self.at + 1),
            "if" | "ifnot" | "unless" | "match"
        );
        self.at + usize::from(self.peek() == "do" && conditional)
    }
    pub(super) fn cover_statement(&mut self, token: usize) -> Option<Stmt> {
        let throws = matches!(self.peek_at(token), "throw" | "throw!" | "raise" | "raise!");
        let plan = self.cover_all()?;
        let key = format!("/site/{}", plan.next.statement);
        plan.next.statement += 1;
        let hit = plan.hit(if throws { "error" } else { "region" }, key, token);
        plan.current = Some(plan.sites.len() - 1);
        Some(hit)
    }
    pub(super) fn cover_current(&self) -> Option<usize> {
        self.cover.as_ref().and_then(|plan| plan.current)
    }
    /// The statements of a block have ended.
    pub(super) fn cover_resume(&mut self, enclosing: Option<usize>) {
        if let Some(plan) = self.cover.as_mut() {
            plan.current = enclosing;
        }
    }
    /// The arguments of a call were read. `cover_call` comes next.
    pub(super) fn cover_arguments(&mut self, arguments: Vec<(names::Range, Option<String>)>) {
        if let Some(plan) = self.cover.as_mut() {
            plan.arguments = arguments;
        }
    }
    /// A call that begins at `start` and ends here, and is reported at `token`.
    pub(super) fn cover_call(&mut self, start: usize, token: usize, written: String, arity: usize) {
        let end = self.at;
        let awaited = start > 0 && self.peek_at(start - 1) == "await";
        let arguments = self.cover.as_ref().map_or(&[][..], |plan| &plan.arguments);
        let values = arguments.iter();
        let values = values.map(|(one, _)| self.handed(*one, names::How::Move));
        let values: Vec<_> = values.collect();
        // A field initializer is in no function.
        if let Some(plan) = self.cover.as_mut()
            && plan.current.is_some()
        {
            let (line, column) = plan.positions.get(token).copied().unwrap_or((0, 0));
            plan.calls.push(CoverCall {
                function: plan.function.clone(),
                written,
                site: plan.current,
                arity,
                line,
                column,
                guard: plan.open.last().map(|&open| plan.guards[open].number),
                tokens: (start, end),
                awaited,
                receiver: (start, token),
                args: std::mem::take(&mut plan.arguments),
                values,
                module: plan.module.clone(),
            });
        }
    }
    /// An expression statement is reported where its value is, but output at
    /// its `stdio`.
    pub(super) fn cover_expression(&mut self, start: usize) {
        if self.peek_at(start) == "stdio" {
            return;
        }
        let at = self.cover_condition(start);
        if let Some(plan) = self.cover_all()
            && let (Some(site), Some(&position)) = (plan.current, plan.positions.get(at))
        {
            // Not the last one, which may be a statement of a closure in the expression.
            (plan.sites[site].line, plan.sites[site].column) = position;
        }
    }
    /// The `let`, `val` or `const` statement at `head` begins.
    pub(super) fn cover_binds(&mut self, head: usize) {
        if let Some(plan) = self.cover.as_mut() {
            (plan.binds, plan.bound) = (Some(head), None);
        }
    }
    /// A `match` begins at `head`. As in atto-source.rs, one that
    /// is the whole value of a local counts as a statement after the declaration,
    /// and giving its value to the local is another one. Gives the place at which
    /// the match is reported.
    pub(super) fn cover_binding(&mut self, head: usize) -> usize {
        let previous = head.saturating_sub(1);
        if matches!(self.peek_at(previous), "return" | "^") {
            return previous;
        }
        let whole = self.peek_at(previous) == "=";
        let plan = self.cover.as_mut();
        let Some(binds) = plan.and_then(|plan| plan.binds.take()).filter(|_| whole) else {
            return head;
        };
        let counter = self.cover_statement(binds);
        if let Some(plan) = self.cover.as_mut() {
            plan.bound = counter;
        }
        binds
    }
    /// The counters before and after the statement at `head`, if it gives a local
    /// the value of a `match`.
    pub(super) fn cover_bound(&mut self, head: usize) -> Option<(Stmt, Stmt)> {
        let plan = self.cover.as_mut()?;
        plan.binds = None;
        let before = plan.bound.take()?;
        Some((before, self.cover_statement(head)?))
    }
    /// Opens the guard of a `match`, which has one number, whatever its arms.
    /// The arms of a match that is used as a value count as statements.
    pub(super) fn cover_match(&mut self, reported: usize, subject: usize) {
        self.cover_guard("match", reported, subject);
    }
    /// Reads a value that counts as a statement at `token`. With `returned` it is
    /// what the function or the lambda around it gives.
    pub(super) fn cover_value(
        &mut self,
        token: usize,
        returned: bool,
        parse: impl FnOnce(&mut Self) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let enclosing = self.cover_current();
        let site = self.cover_statement(token);
        let start = self.at;
        let value = parse(self)?;
        if returned {
            self.names_return(token, start);
        }
        self.cover_resume(enclosing);
        Ok(match site {
            Some(Stmt::Cover(site)) => Expr::Cover(site, Box::new(value)),
            _ => value,
        })
    }
    /// Reserves an arm's number before its body is parsed, and opens the guard.
    /// Loops and matches use one too, but count no arms. The guard is reported
    /// at `token`; its text runs from `text` to the next token.
    pub(super) fn cover_guard(&mut self, form: &'static str, token: usize, text: usize) -> usize {
        let to = self.at;
        self.cover.as_mut().map_or(0, |plan| {
            let (line, column) = plan.positions.get(token).copied().unwrap_or((0, 0));
            plan.guards.push(CoverGuard {
                function: plan.function.clone(),
                number: plan.next.guard,
                parent: plan.open.last().map(|&open| plan.guards[open].number),
                form,
                arm: 0,
                line,
                column,
                text: plan.text(text, to),
                negates: Vec::new(),
                tokens: (text, to),
            });
            plan.next.guard += 1;
            plan.open.push(plan.guards.len() - 1);
            plan.guards.len() - 1
        })
    }
    /// As `cover_guard`, for an arm that runs when `previous` did not.
    pub(super) fn cover_next_arm(
        &mut self,
        previous: usize,
        form: &'static str,
        token: usize,
        text: usize,
    ) -> usize {
        let guard = self.cover_guard(form, token, text);
        if let Some(plan) = self.cover.as_mut() {
            let before = &plan.guards[previous];
            let negates = [before.negates.as_slice(), &[before.number]].concat();
            plan.guards[guard].arm = negates.len();
            plan.guards[guard].negates = negates;
            if form == "else" {
                plan.guards[guard].tokens = (0, 0);
                plan.guards[guard].text = form.into();
            }
        }
        guard
    }
    /// Ends the guard that was opened last.
    pub(super) fn cover_close(&mut self) {
        if let Some(plan) = self.cover.as_mut() {
            plan.open.pop();
        }
    }
    /// Counts an arm and closes its guard. Its event comes after the events of
    /// its body.
    pub(super) fn cover_arm(&mut self, guard: usize, token: usize, body: &mut Vec<Stmt>) {
        self.cover_close();
        if let Some(plan) = self.cover_all() {
            let key = format!("/g{}", plan.guards[guard].number);
            let hit = plan.hit("branch", key, token);
            body.insert(0, hit);
        }
    }
    /// Counts a `catch` (`error`), or what a `finally` or `defer` runs
    /// (`cleanup`). Its event comes after the events of its body.
    pub(super) fn cover_block(&mut self, kind: &'static str, token: usize, body: &mut Vec<Stmt>) {
        if let Some(plan) = self.cover_all() {
            let key = format!("/coverage/{}", plan.next.event);
            let hit = plan.hit(kind, key, token);
            body.insert(0, hit);
        }
    }
    /// Notes the declaration of the function that was entered last.
    pub(super) fn cover_signature(
        &mut self,
        receiver: Option<&Receiver>,
        params: &[Parameter],
        result: Option<&TypeSyntax>,
    ) {
        if let Some(plan) = self.cover.as_mut() {
            let params: Vec<_> = params
                .iter()
                .map(|param| (param.name.clone(), type_name(&param.ty)))
                .collect();
            let mail = params.len() == 1 && params[0].1.starts_with("ActorMail<");
            plan.enter(receiver.map(|one| one.name.as_str()), &params, mail);
            plan.signatures.push(Signature {
                file: plan.files.len(),
                function: plan.function.clone(),
                owner: plan.owner.clone(),
                receiver: receiver.map(|receiver| receiver.name.clone()),
                params,
                result: result.map_or_else(|| "void".into(), type_name),
                end: 0,
                suspends: false,
                generic: plan.generic_owner,
            });
        }
    }
    pub(super) fn cover_missing_else(&mut self, token: usize) -> Vec<Stmt> {
        let plan = self.cover_all();
        plan.map_or_else(Vec::new, |plan| {
            vec![plan.hit("branch", format!("/coverage/{}", plan.next.event), token)]
        })
    }
    /// Where an `if` arm is reported: at its condition's outermost operator, or
    /// at the parenthesis around the whole condition. A negated arm is reported
    /// at its `ifnot` or `unless` instead.
    pub(super) fn cover_condition(&self, start: usize) -> usize {
        if self.peek_at(start) != "(" {
            return self.root;
        }
        let mut depth = 0;
        for at in start..self.at {
            match self.peek_at(at) {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return if at + 1 == self.at { start } else { self.root };
            }
        }
        self.root
    }
    pub(super) fn peek_at(&self, at: usize) -> &str {
        self.tokens.get(at).map_or("", String::as_str)
    }
    pub(super) fn cover_mark(&self) -> Option<Mark> {
        let plan = self.cover.as_ref()?;
        Some(Mark {
            sites: plan.sites.len(),
            guards: plan.guards.len(),
            calls: plan.calls.len(),
            current: plan.current,
            open: plan.open.len(),
            next: plan.next,
            names: plan.names.mark(),
        })
    }
    pub(super) fn cover_rewind(&mut self, mark: Option<Mark>) {
        if let (Some(plan), Some(mark)) = (self.cover.as_mut(), mark) {
            plan.sites.truncate(mark.sites);
            plan.guards.truncate(mark.guards);
            plan.calls.truncate(mark.calls);
            plan.names.rewind(&mark.names);
            plan.current = mark.current;
            plan.open.truncate(mark.open);
            plan.next = mark.next;
        }
    }
}

impl Checker<'_> {
    /// The `int`, `bool` and text variables in scope, in the order of their declarations,
    /// then such fields of the objects in scope. Those that a function value keeps are in
    /// its record and not in a local.
    pub(super) fn readable(&self, scope: &super::Scope) -> Vec<Readable> {
        let mut found = Vec::new();
        for (name, binding) in scope {
            if binding.moved
                || name.contains(['$', '\0'])
                || self.kept_variables.contains(&binding.index)
            {
                continue;
            }
            let local = binding.index;
            if let Some(kind) = ReadableKind::of(binding.ty) {
                found.push(Readable {
                    name: name.clone(),
                    local,
                    field: None,
                    kind,
                });
                continue;
            }
            // A loan that has ended may name an object that is gone.
            let ended = binding.loan_expired || binding.loan_ended || binding.lender_gone;
            let Ty::Class(class) = binding.ty else {
                continue;
            };
            let Some(declared) = self.declarations.classes.get(class).filter(|_| !ended) else {
                continue;
            };
            // The rows of an `InvertedArray` are no objects.
            if declared.rows.is_some() {
                continue;
            }
            for (at, field) in declared.fields.iter().enumerate() {
                let shown = ReadableKind::of(field.ty);
                let hidden = field.name.contains(['$', '\0']) || binding.moved_fields.contains(&at);
                if let (Some(kind), false) = (shown, hidden) {
                    found.push(Readable {
                        name: format!("{name}.{}", field.name),
                        local,
                        field: Some((class, at)),
                        kind,
                    });
                }
            }
        }
        found.sort_unstable_by_key(|one| (one.field.is_some(), one.local, one.field));
        found
    }
}

/// The same program as `parse`, with an `Instruction::Cover` at every site.
pub(crate) fn parse_covered(source: &str) -> Result<(Program, Inventory), String> {
    let (tokens, starts) = lex_at(source)?;
    let parser = Parser::new(source, &[])?;
    if parser.tokens != tokens {
        return Err(unsupported("module declarations"));
    }
    let plan = Plan::new(source, source, &tokens, &starts, Scope::Source)?;
    covered(parser, plan, &[], true)
}

/// As `parse_covered`, for a source that imports files or holds modules.
/// `written` is the file as it is and `source` what is left without its imports.
/// A `library` has no `main`. The program is only for `resolved_calls`.
pub(crate) fn parse_linked(
    source: &str,
    written: &str,
    imports: &[LinkedUnit],
    library: bool,
) -> Result<(Program, Inventory), String> {
    let entry = if library {
        "\npub fnc main(): int { return 0; }\n"
    } else {
        ""
    };
    let source = format!("{source}{entry}");
    let dotted = namespace::DottedModules::of(imports)?;
    let scope = imports
        .iter()
        .find_map(|unit| unit.importer_scope.as_deref());
    let attempt = |declarations: bool, files: bool| {
        let (tokens, starts) = lex_at(&source)?;
        let parser = Parser::with_modules(&source, imports, dotted.seen_from(scope))?;
        let starts = starts_of(&parser.tokens, &tokens, &starts)
            .ok_or_else(|| unsupported("a module name has no place in the source"))?;
        let scope = match declarations {
            true => Scope::Declarations,
            false => Scope::Linked,
        };
        let plan = Plan::new(&source, written, &parser.tokens, &starts, scope)?;
        covered(parser, plan, imports, files)
    };
    // An imported function may have no place for a counter. Without counters
    // there, calls into other files stay unresolved. A source with statements
    // that have no counter yet still has functions and calls.
    let found = attempt(false, true)
        .or_else(|_| attempt(false, false))
        .or_else(|_| attempt(true, true))
        .or_else(|_| attempt(true, false));
    found.map(|(program, mut inventory)| {
        if library {
            inventory.signatures.pop();
            let sites = inventory.sites[..inventory.own].iter();
            let added = sites.rev().take_while(|site| site.function == "main/0");
            inventory.own -= added.count();
        }
        (program, inventory)
    })
}

/// As `parse_covered`, for a program of several files or with modules. `files`
/// has the imported files of the project as they are written. Libraries have no sites.
pub(crate) fn parse_covered_files(
    source: &str,
    written: &str,
    imports: &[LinkedUnit],
    files: HashMap<PathBuf, String>,
) -> Result<(Program, Inventory), String> {
    let dotted = namespace::DottedModules::of(imports)?;
    let scope = imports
        .iter()
        .find_map(|unit| unit.importer_scope.as_deref());
    let (tokens, starts) = lex_at(source)?;
    let parser = Parser::with_modules(source, imports, dotted.seen_from(scope))?;
    let starts = starts_of(&parser.tokens, &tokens, &starts)
        .ok_or_else(|| unsupported("a module name has no place in the source"))?;
    let mut plan = Plan::new(source, written, &parser.tokens, &starts, Scope::Linked)?;
    plan.written = Some(files);
    covered(parser, plan, imports, true)
}

/// Where each token of the parser starts: it joins dotted module names, and
/// reads the braces of a module as `as` and `end`.
fn starts_of(joined: &[String], tokens: &[String], starts: &[usize]) -> Option<Vec<usize>> {
    let mut at = 0;
    let places = joined.iter().map(|word| {
        let start = *starts.get(at)?;
        let mut whole = tokens.get(at)?.clone();
        at += 1;
        while whole != *word && !matches!((&*whole, &**word), ("{", "as") | ("}", "end")) {
            if !word.starts_with(&whole) {
                return None;
            }
            whole += tokens.get(at)?;
            at += 1;
        }
        Some(start)
    });
    let places = places.collect::<Option<Vec<_>>>()?;
    (at == tokens.len()).then_some(places)
}

/// With `files`, the functions of imported files are numbered too.
fn covered(
    mut parser: Parser,
    plan: Plan,
    imports: &[LinkedUnit],
    files: bool,
) -> Result<(Program, Inventory), String> {
    parser.cover = Some(plan);
    let has = |words: &[&str]| parser.tokens.iter().any(|word| words.contains(&&**word));
    let says = Says {
        catches: has(CATCHING),
        waits: has(&["await"]),
    };
    let root = parser.unit_body(false, false)?;
    let mut plan = parser.cover.take().expect("the plan stays until here");
    let own = plan.sites.len();
    let declarations = plan.declarations;
    let mut guards = std::mem::take(&mut plan.guards);
    let mut signatures = std::mem::take(&mut plan.signatures);
    let mut calls = std::mem::take(&mut plan.calls);
    let mut found_names = std::mem::take(&mut plan.names);
    if declarations {
        guards.clear();
        calls.iter_mut().for_each(|call| call.guard = None);
    }
    let (mut kept, mut numbered) = (None, None);
    *(if files { &mut numbered } else { &mut kept }) = Some(plan);
    // The plain program has passed these checks, so a counter is in the way.
    let program = checked_root(root, imports, true, None, &mut numbered)
        .map_err(|e| unsupported(&format!("no place for a counter: {e}")))?
        .ok_or_else(|| error("main is missing"))?;
    let plan = numbered.or(kept).expect("the plan stays until here");
    let counted = if plan.written.is_some() {
        signatures.extend(plan.signatures);
        plan.sites.len()
    } else {
        own
    };
    for one in &mut signatures {
        if let Some((kind, name)) = one.owner.as_mut().filter(|(kind, _)| kind.is_empty()) {
            let found = plan.kinds.get(&(one.file, name.clone()));
            *kind = found.copied().unwrap_or("class");
        }
    }
    require_all(&program, &plan.sites, counted)?;
    found_names.resolve(&program);
    let inventory = Inventory {
        declarations,
        says,
        own,
        files: plan.files,
        sites: plan.sites,
        guards,
        signatures,
        calls,
        names: found_names,
    };
    Ok((program, inventory))
}

/// Every checked body. The hooks of an actor are tasks.
fn bodies(program: &Program) -> impl Iterator<Item = &Function> {
    let tasks = program.tasks.iter().map(|task| &task.function);
    program.functions.iter().chain(tasks)
}

/// The sites that some code of the program counts.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn placed_sites(program: &Program) -> BTreeSet<u32> {
    let placed = bodies(program).flat_map(|function| purity::covers(&function.body));
    placed.collect()
}

/// The placed sites with the variables that a debugger can read there, by name and
/// kind. Code that the program has several times, such as a generic
/// function, lists those that all of its copies have.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn readable_sites(program: &Program) -> BTreeMap<u32, Vec<(String, ReadableKind)>> {
    let mut sites = BTreeMap::new();
    let functions = program.functions.iter();
    let functions = functions.map(|function| (function, BTreeSet::new()));
    let tasks = program.tasks.iter().map(|task| {
        let captures = task.captures.iter().map(|(local, _)| *local);
        (&task.function, captures.collect())
    });
    for (function, mut given) in functions.chain(tasks) {
        given.extend(0..function.parameters);
        for (site, readable) in purity::readable(&function.body, given) {
            let here = || readable.iter().map(|one| (one.name.clone(), one.kind));
            sites
                .entry(site)
                .and_modify(|known: &mut Vec<_>| known.retain(|one| here().any(|it| it == *one)))
                .or_insert_with(|| here().collect());
        }
    }
    sites
}

/// A function that counts its entry must count all of its sites. Otherwise a
/// lost site would read as "never ran".
/// Only the first `own` sites must be there.
fn require_all(program: &Program, sites: &[CoverSite], own: usize) -> Result<(), String> {
    let mut placed = vec![false; sites.len()];
    for function in bodies(program) {
        for site in purity::covers(&function.body) {
            placed[site as usize] = true;
        }
    }
    let sites = &sites[..own];
    let entered: HashSet<(usize, &str)> = sites
        .iter()
        .zip(&placed)
        .filter(|(site, placed)| site.kind == "function" && **placed)
        .map(|(site, _)| (site.file, site.function.as_str()))
        .collect();
    let lost = sites
        .iter()
        .zip(&placed)
        .find(|(site, placed)| !**placed && entered.contains(&(site.file, site.function.as_str())));
    match lost {
        Some((site, _)) => Err(format!(
            "E_COVERAGE_INVENTORY: no counter for {} (compiler bug)",
            site.key
        )),
        None => Ok(()),
    }
}
/// The statements of a program that spawns or sends, in the order of their
/// sites: each of them can spawn, send or fail. Empty for other programs.
pub(crate) fn actor_sites(program: &Program, sites: &[CoverSite]) -> Result<Vec<u32>, String> {
    let mut used = std::collections::BTreeSet::new();
    for function in bodies(program) {
        for (walked, checked) in purity::mail(&function.body) {
            if walked != checked {
                return Err(
                    "E_COVERAGE_INVENTORY: a spawn or send has the wrong statement (compiler bug)"
                        .into(),
                );
            }
            used.extend(checked);
        }
    }
    if !used.is_empty() {
        let statement = |site: &u32| sites[*site as usize].is_statement();
        let placed = bodies(program).flat_map(|function| purity::covers(&function.body));
        used.extend(placed.filter(statement));
    }
    Ok(used.into_iter().collect())
}
/// The function-entry site of each function. Bodies that the compiler made
/// itself have none.
pub(crate) fn entry_sites(program: &Program, sites: &[CoverSite]) -> Vec<Option<usize>> {
    let entry = |instruction: &Instruction| match instruction {
        Instruction::Cover(site, _) if sites[*site as usize].kind == "function" => {
            Some(*site as usize)
        }
        _ => None,
    };
    let functions = program.functions.iter();
    functions
        .map(|function| function.body.iter().find_map(entry))
        .collect()
}
/// How a call names what it reaches, without the module, the class of a method,
/// or the other name that an import gave it in `renamed`.
fn call_name(name: &str, renamed: &HashMap<&str, &str>) -> String {
    let (path, arity) = name.rsplit_once('/').unwrap_or((name, ""));
    let (path, member) = match path.strip_suffix(".constructor") {
        Some(class) => (class, ".constructor"),
        None => (path, ""),
    };
    let last = path.rsplit('.').next().unwrap_or(path);
    let last = match renamed.get(path) {
        Some(original) => original,
        None => last,
    };
    format!("{last}{member}/{arity}")
}

/// What a call reaches, by function key, or the name of the actor it spawns,
/// each with the imported file that declares it.
#[derive(Clone, PartialEq)]
pub(crate) struct CallTarget {
    /// `call`, `spawn` or `send`.
    pub(crate) kind: &'static str,
    /// More than one for an interface method.
    pub(crate) reached: Vec<(Option<PathBuf>, String)>,
    /// It suspends, so that the call itself is a future of the result.
    pub(crate) waits: bool,
}

impl Inventory {
    /// The imported file that a site is in.
    fn file(&self, site: usize) -> Option<PathBuf> {
        let after = self.files.partition_point(|(first, _)| *first <= site);
        after.checked_sub(1).map(|at| self.files[at].1.clone())
    }
    /// The file of an actor, or `None` when that is not certain.
    fn actor_file(&self, name: &str) -> Option<Option<PathBuf>> {
        if self.files.is_empty() {
            return Some(None);
        }
        let key = format!("{name}.receive/1");
        let sites = self.sites.iter().enumerate();
        let mut found = sites.filter(|(_, site)| site.kind == "function" && site.key == key);
        let (site, _) = found.next()?;
        found.next().is_none().then(|| self.file(site))
    }
}

/// What is known about one written call.
#[derive(Default)]
pub(crate) struct Called {
    pub(crate) functions: Option<CallTarget>,
    /// It is this built-in, unless `functions` has a file of the project.
    pub(crate) builtin: Option<names::Builtin>,
}

/// The function that each function value is, by file and key.
pub(crate) fn named_values(
    program: &Program,
    inventory: &Inventory,
) -> Vec<Option<(Option<PathBuf>, String)>> {
    let entries = entry_sites(program, &inventory.sites);
    let values = inventory.names.values.iter().map(|value| {
        let site = (*entries.get(value.target)?)?;
        Some((inventory.file(site), inventory.sites[site].function.clone()))
    });
    values.collect()
}

/// What each written call reaches, or nothing for a call that cannot be told apart. The
/// checked program has the targets but no positions, so a written call is known
/// only when all calls of its name in the statement reach the same functions.
pub(crate) fn resolved_calls(
    program: &Program,
    inventory: &Inventory,
    imports: &[LinkedUnit],
) -> Vec<Called> {
    let single = |unit: &&LinkedUnit| {
        matches!(
            unit.kind,
            LinkedImportKind::Function | LinkedImportKind::Type(_)
        )
    };
    let renamed: HashMap<&str, &str> = imports
        .iter()
        .filter(single)
        .map(|unit| (unit.local_name.as_str(), unit.exported_name.as_str()))
        .collect();
    let place = |site: usize| (inventory.file(site), inventory.sites[site].function.clone());
    let names: Vec<Option<(Option<PathBuf>, String)>> = entry_sites(program, &inventory.sites)
        .into_iter()
        .map(|entry| entry.map(place))
        .collect();
    let own = HashMap::new();
    let written_as = |(_, key): &(Option<PathBuf>, String)| call_name(key, &own);
    let target = |reach: purity::Reach| {
        let waits = matches!(reach, purity::Reach::Suspending(_));
        let (kind, written, mut reached) = match reach {
            purity::Reach::Suspending(target) => {
                let key = names.get(target).cloned().flatten()?;
                ("call", written_as(&key), vec![key])
            }
            purity::Reach::Functions(targets) => {
                let keys: Option<Vec<_>> = targets
                    .iter()
                    .map(|&target| names.get(target).cloned().flatten())
                    .collect();
                let keys = keys?;
                ("call", written_as(keys.first()?), keys)
            }
            purity::Reach::Member(entry) => {
                if inventory.sites[entry as usize].kind != "function" {
                    return None;
                }
                let reached = place(entry as usize);
                ("call", written_as(&reached), vec![reached])
            }
            purity::Reach::Spawn(actor) => {
                let name = &program.mail_actors.get(actor)?.name;
                let reached = (inventory.actor_file(name)?, name.clone());
                let written = call_name(name, &own);
                ("spawn", format!("spawn {written}"), vec![reached])
            }
            purity::Reach::Send(actor) => {
                let name = &program.mail_actors.get(actor)?.name;
                let reached = (inventory.actor_file(name)?, format!("{name}.receive/1"));
                ("send", "send/1".into(), vec![reached])
            }
        };
        reached.sort_unstable();
        let target = CallTarget {
            kind,
            reached,
            waits,
        };
        Some((written, target))
    };
    let mut reached: HashMap<(usize, String), Vec<CallTarget>> = HashMap::new();
    // An actor member is in the program once for each call of it.
    let mut copies = vec![0; inventory.sites.len()];
    for function in bodies(program) {
        for site in purity::covers(&function.body) {
            copies[site as usize] += 1;
        }
        for (site, reach) in purity::calls(&function.body) {
            if let (Some(site), Some((written, target))) = (site, target(reach)) {
                let calls = reached.entry((site as usize, written)).or_default();
                calls.push(target);
            }
        }
    }
    let key = |call: &CoverCall| {
        let written = match call.written.strip_prefix("spawn ") {
            Some(actor) => format!("spawn {}", call_name(actor, &renamed)),
            None => call_name(&call.written, &renamed),
        };
        Some((call.site?, written))
    };
    let mut written: HashMap<(usize, String), usize> = HashMap::new();
    for key in inventory.calls.iter().filter_map(key) {
        *written.entry(key).or_default() += 1;
    }
    let calls = inventory.calls.iter().map(|call| {
        let Some(key) = key(call) else {
            return Called::default();
        };
        let targets = reached.get(&key);
        let functions = targets.and_then(|targets| {
            let same = targets.iter().all(|other| *other == targets[0]);
            let all = targets.len() == written[&key] * copies[key.0];
            (same && all).then(|| targets[0].clone())
        });
        // All calls of this name in the statement are known to be the same.
        let site = u32::try_from(key.0).ok();
        let builtin = site.and_then(|site| {
            let noted = program.builtin_calls.get(&(site, call.written.clone()))?;
            noted.clone()
        });
        let builtin = builtin.filter(|_| targets.is_none() || functions.is_some());
        Called { functions, builtin }
    });
    calls.collect()
}
