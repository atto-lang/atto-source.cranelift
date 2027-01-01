//! atto.tool-hooks.v1 coverage sites of one nominal source. Keys and positions
//! are those of atto-source.rs:
//!   function entry  `<name>/<arity>` or `<Class>.<name>/<arity>`
//!   statement       `<fn>/site/<n>`
//!   if / else arm   `<fn>/g<n>`
//!   missing else    `<fn>/coverage/<event>`
//! The parser numbers the sites and puts a `Stmt::Cover` where each one counts.
//! Without a plan it inserts nothing, so ordinary builds are unchanged.
use super::*;

pub(crate) struct CoverSite {
    pub(crate) kind: &'static str,
    pub(crate) function: String,
    pub(crate) key: String,
    pub(crate) line: usize,
    pub(crate) column: usize,
    /// The innermost guard around the site, by its number in the function.
    pub(crate) guard: Option<usize>,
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
}

/// A function as it was declared.
pub(crate) struct Signature {
    pub(crate) function: String,
    /// `class` or `actor`, and its name.
    pub(crate) owner: Option<(&'static str, String)>,
    pub(crate) receiver: Option<String>,
    /// Name and type of each parameter.
    pub(crate) params: Vec<(String, String)>,
    pub(crate) result: String,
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
}

/// What the plan of one source knows. A function's entry site comes before its
/// other sites.
pub(crate) struct Inventory {
    pub(crate) sites: Vec<CoverSite>,
    pub(crate) guards: Vec<CoverGuard>,
    pub(crate) signatures: Vec<Signature>,
    pub(crate) calls: Vec<CoverCall>,
}

/// Words with no facts and no counters yet. A source that uses one is refused.
const REFUSED: &[&str] = &[
    "task",
    "select",
    "readch",
    "writech",
    "Channel",
    "Stream",
    "HttpServer",
    "try",
    "catch",
    "finally",
    "defer",
    "recover",
    "trap",
    "trap!",
    "module",
    "import",
    "namespace",
    "rt",
    "mtd",
];

#[derive(Clone, Copy, Default)]
struct Ordinals {
    statement: usize,
    guard: usize,
    // Counted in check order: entry, a statement before its parts, an arm after
    // its body, a missing else after every arm.
    event: usize,
}

pub(super) struct Plan {
    /// Line and column of every token, counted from 1.
    positions: Vec<(usize, usize)>,
    source: String,
    /// Where every token starts in the source.
    starts: Vec<usize>,
    sites: Vec<CoverSite>,
    guards: Vec<CoverGuard>,
    signatures: Vec<Signature>,
    calls: Vec<CoverCall>,
    /// The statement that is being parsed, as an index of `sites`.
    current: Option<usize>,
    /// The guards around the current token, as indexes of `guards`.
    open: Vec<usize>,
    owner: Option<(&'static str, String)>,
    function: String,
    next: Ordinals,
    refused: Option<String>,
    /// The next `match` is the whole value of a `return`.
    returned_match: bool,
}

/// What to put back when the parser tries a second reading of the same tokens.
pub(super) struct Mark {
    sites: usize,
    guards: usize,
    calls: usize,
    current: Option<usize>,
    open: usize,
    next: Ordinals,
    refused: bool,
}

/// A type as the index names it: `Result<int,string>`.
fn type_name(ty: &TypeSyntax) -> String {
    let args: Vec<_> = ty.args.iter().map(type_name).collect();
    match ty.name.join(".").as_str() {
        "$product" => format!("({})", args.join(",")),
        "$union" => args.join("|"),
        "$fnc" => format!("fnc({})=>{}", args[1..].join(","), args[0]),
        name if args.is_empty() => name.into(),
        name => format!("{name}<{}>", args.join(",")),
    }
}

fn unsupported(what: &str) -> String {
    format!("E_COVERAGE_UNSUPPORTED: {what}")
}

impl Plan {
    fn new(source: &str, tokens: &[String], starts: &[usize]) -> Result<Self, String> {
        if let Some(word) = tokens.iter().find(|word| REFUSED.contains(&word.as_str())) {
            return Err(unsupported(&format!("'{word}' has no coverage lowering")));
        }
        let (mut line, mut column, mut from) = (1, 1, 0);
        let positions = starts
            .iter()
            .map(|&start| {
                for c in source[from..start].chars() {
                    (line, column) = if c == '\n' {
                        (line + 1, 1)
                    } else {
                        (line, column + 1)
                    };
                }
                from = start;
                (line, column)
            })
            .collect();
        Ok(Self {
            positions,
            source: source.into(),
            starts: starts.to_vec(),
            sites: Vec::new(),
            guards: Vec::new(),
            signatures: Vec::new(),
            calls: Vec::new(),
            current: None,
            open: Vec::new(),
            owner: None,
            function: String::new(),
            next: Ordinals::default(),
            refused: None,
            returned_match: false,
        })
    }
    fn hit(&mut self, kind: &'static str, key: String, token: usize) -> Stmt {
        self.next.event += 1;
        let (line, column) = self.positions.get(token).copied().unwrap_or((0, 0));
        self.sites.push(CoverSite {
            kind,
            function: self.function.clone(),
            key: format!("{}{key}", self.function),
            line,
            column,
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
    /// The functions that follow belong to this class or actor, or to none.
    pub(super) fn cover_type(&mut self, owner: Option<(&'static str, &str)>) {
        if let Some(plan) = self.cover.as_mut() {
            plan.owner = owner.map(|(kind, name)| (kind, name.to_owned()));
        }
    }
    /// Starts a function whose name is at `token`, and counts its entry.
    pub(super) fn cover_entry(&mut self, name: &str, arity: usize, token: usize) -> Option<Stmt> {
        let plan = self.cover.as_mut()?;
        plan.function = match &plan.owner {
            Some((_, owner)) => format!("{owner}.{name}/{arity}"),
            None => format!("{name}/{arity}"),
        };
        plan.next = Ordinals::default();
        Some(plan.hit("function", String::new(), token))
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
        let plan = self.cover.as_mut()?;
        let key = format!("/site/{}", plan.next.statement);
        plan.next.statement += 1;
        let throws = self.tokens.get(token).is_some_and(|word| word == "throw!");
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
    pub(super) fn cover_call(&mut self, token: usize, written: String, arity: usize) {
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
        if let Some(plan) = self.cover.as_mut()
            && let (Some(site), Some(&position)) = (plan.sites.last_mut(), plan.positions.get(at))
        {
            (site.line, site.column) = position;
        }
    }
    /// Notes that a `return` begins at this token.
    pub(super) fn cover_return(&mut self) {
        let returned_match = self.peek() == "match";
        if let Some(plan) = self.cover.as_mut() {
            plan.returned_match = returned_match;
        }
    }
    /// A `match` uses one guard number, whatever its arms. The arms of a
    /// returned match count as statements; other value matches are refused.
    pub(super) fn cover_value_match(&mut self, head: usize, subject: usize) {
        self.cover_match(head, subject);
        if let Some(plan) = self.cover.as_mut()
            && !std::mem::take(&mut plan.returned_match)
        {
            self.cover_refuse("'match' used inside an expression");
        }
    }
    /// Opens the guard of a match. A returned match is reported at its
    /// `return`.
    pub(super) fn cover_match(&mut self, head: usize, subject: usize) {
        let returned = head > 0 && matches!(self.peek_at(head - 1), "return" | "^");
        self.cover_guard("match", head - usize::from(returned), subject);
    }
    pub(super) fn cover_value(
        &mut self,
        token: usize,
        parse: impl FnOnce(&mut Self) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let enclosing = self.cover_current();
        let site = self.cover_statement(token);
        let value = parse(self)?;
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
        if let Some(plan) = self.cover.as_mut() {
            let key = format!("/g{}", plan.guards[guard].number);
            let hit = plan.hit("branch", key, token);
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
            plan.signatures.push(Signature {
                function: plan.function.clone(),
                owner: plan.owner.clone(),
                receiver: receiver.map(|receiver| receiver.name.clone()),
                params: params
                    .iter()
                    .map(|param| (param.name.clone(), type_name(&param.ty)))
                    .collect(),
                result: result.map_or_else(|| "void".into(), type_name),
            });
        }
    }
    pub(super) fn cover_missing_else(&mut self, token: usize) -> Vec<Stmt> {
        self.cover.as_mut().map_or_else(Vec::new, |plan| {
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
    fn peek_at(&self, at: usize) -> &str {
        self.tokens.get(at).map_or("", String::as_str)
    }
    /// Remembers a construct the plan cannot count.
    pub(super) fn cover_refuse(&mut self, what: &str) {
        if let Some(plan) = self.cover.as_mut() {
            plan.refused.get_or_insert_with(|| what.into());
        }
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
            refused: plan.refused.is_some(),
        })
    }
    pub(super) fn cover_rewind(&mut self, mark: Option<Mark>) {
        if let (Some(plan), Some(mark)) = (self.cover.as_mut(), mark) {
            plan.sites.truncate(mark.sites);
            plan.guards.truncate(mark.guards);
            plan.calls.truncate(mark.calls);
            plan.current = mark.current;
            plan.open.truncate(mark.open);
            plan.next = mark.next;
            if !mark.refused {
                plan.refused = None;
            }
        }
    }
}

/// The same program as `parse`, with an `Instruction::Cover` at every site.
pub(crate) fn parse_covered(source: &str) -> Result<(Program, Inventory), String> {
    let (tokens, starts) = lex_at(source)?;
    let mut parser = Parser::new(source, &[])?;
    if parser.tokens != tokens {
        return Err(unsupported("module declarations"));
    }
    parser.cover = Some(Plan::new(source, &tokens, &starts)?);
    let root = parser.unit_body(false, false)?;
    let plan = parser.cover.take().expect("the plan stays until here");
    if let Some(what) = plan.refused {
        return Err(unsupported(&what));
    }
    // The plain program has passed these checks, so a counter is in the way.
    let program = checked_root(root, &[], true, None)
        .map_err(|e| unsupported(&format!("no place for a counter: {e}")))?
        .ok_or_else(|| error("main is missing"))?;
    require_all(&program, &plan.sites)?;
    let inventory = Inventory {
        sites: plan.sites,
        guards: plan.guards,
        signatures: plan.signatures,
        calls: plan.calls,
    };
    Ok((program, inventory))
}

/// Every checked body. The hooks of an actor are tasks.
fn bodies(program: &Program) -> impl Iterator<Item = &Function> {
    let tasks = program.tasks.iter().map(|task| &task.function);
    program.functions.iter().chain(tasks)
}

/// A function that counts its entry must count all of its sites. Otherwise a
/// lost site would read as "never ran".
fn require_all(program: &Program, sites: &[CoverSite]) -> Result<(), String> {
    let mut placed = vec![false; sites.len()];
    for function in bodies(program) {
        for site in purity::covers(&function.body) {
            placed[site as usize] = true;
        }
    }
    let entered: HashSet<&str> = sites
        .iter()
        .zip(&placed)
        .filter(|(site, placed)| site.kind == "function" && **placed)
        .map(|(site, _)| site.function.as_str())
        .collect();
    let lost = sites
        .iter()
        .zip(&placed)
        .find(|(site, placed)| !**placed && entered.contains(site.function.as_str()));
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
        let statement = |site: &u32| matches!(sites[*site as usize].kind, "region" | "error");
        let placed = bodies(program).flat_map(|function| purity::covers(&function.body));
        used.extend(placed.filter(statement));
    }
    Ok(used.into_iter().collect())
}
/// The function-entry site of each function. Bodies that the compiler made
/// itself have none.
pub(crate) fn entry_sites(program: &Program, sites: &[CoverSite]) -> Vec<Option<usize>> {
    let entry = |instruction: &Instruction| match instruction {
        Instruction::Cover(site) if sites[*site as usize].kind == "function" => {
            Some(*site as usize)
        }
        _ => None,
    };
    let functions = program.functions.iter();
    functions
        .map(|function| function.body.iter().find_map(entry))
        .collect()
}
/// What a call reaches, by function key, or the name of the actor it spawns.
#[derive(Clone, PartialEq)]
pub(crate) struct CallTarget {
    /// `call`, `spawn` or `send`.
    pub(crate) kind: &'static str,
    /// More than one for an interface method.
    pub(crate) reached: Vec<String>,
}

/// What each written call reaches; `None` for a builtin and for a call that cannot be told apart. The
/// checked program has the targets but no positions, so a written call is known
/// only when all calls of its name in the statement reach the same functions.
pub(crate) fn resolved_calls(program: &Program, inventory: &Inventory) -> Vec<Option<CallTarget>> {
    let names: Vec<Option<String>> = entry_sites(program, &inventory.sites)
        .into_iter()
        .map(|entry| entry.map(|site| inventory.sites[site].function.clone()))
        .collect();
    // How a call of this function is written.
    let written_as = |key: &String| match key.split_once('.') {
        Some((_, method)) if !method.starts_with("constructor/") => method.to_owned(),
        _ => key.clone(),
    };
    let target = |reach: purity::Reach| {
        let (kind, written, mut reached) = match reach {
            purity::Reach::Functions(targets) => {
                let keys: Option<Vec<String>> = targets
                    .iter()
                    .map(|&target| names.get(target).cloned().flatten())
                    .collect();
                let keys = keys?;
                ("call", written_as(keys.first()?), keys)
            }
            purity::Reach::Member(entry) => {
                let site = &inventory.sites[entry as usize];
                if site.kind != "function" {
                    return None;
                }
                ("call", written_as(&site.key), vec![site.key.clone()])
            }
            purity::Reach::Spawn(actor) => {
                let name = &program.mail_actors.get(actor)?.name;
                ("spawn", format!("spawn {name}"), vec![name.clone()])
            }
            purity::Reach::Send(actor) => {
                let name = &program.mail_actors.get(actor)?.name;
                ("send", "send/1".into(), vec![format!("{name}.receive/1")])
            }
        };
        reached.sort_unstable();
        Some((written, CallTarget { kind, reached }))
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
    let key = |call: &CoverCall| Some((call.site?, call.written.clone()));
    let mut written: HashMap<(usize, String), usize> = HashMap::new();
    for key in inventory.calls.iter().filter_map(key) {
        *written.entry(key).or_default() += 1;
    }
    let calls = inventory.calls.iter().map(|call| {
        let key = key(call)?;
        let targets = reached.get(&key)?;
        let same = targets.iter().all(|other| *other == targets[0]);
        let all = targets.len() == written[&key] * copies[key.0];
        (same && all).then(|| targets[0].clone())
    });
    calls.collect()
}
