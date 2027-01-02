//! Runs every small program of a grammar under every answer of the runtime.
//!
//! The source of each program is compiled by the real front end and lowering.
//! `Run` executes the finished CLIF and plays the runtime: a request that may
//! suspend is answered "ready" or "parked", and after "parked" the step is
//! entered again with new registers and a new stack full of garbage. What the
//! program prints must be what its source means, which `meaning` computes from
//! the syntax alone.
use super::*;
use crate::nominal_frontend;
use cranelift_codegen::ir::{ExternalName, FuncRef, types};
use std::cell::RefCell;

#[derive(Clone)]
pub(super) struct Emitted {
    func: Function,
    machine: Machine,
    names: BTreeMap<FuncRef, String>,
}
thread_local! {
    static EMITTED: RefCell<Vec<Emitted>> = const { RefCell::new(Vec::new()) };
}
pub(super) fn emitted(declarations: &ModuleDeclarations, func: &Function, machine: &Machine) {
    let names = func
        .dfg
        .ext_funcs
        .iter()
        .filter_map(|(at, target)| {
            let ExternalName::User(name) = target.name else {
                return None;
            };
            let id = FuncId::from_u32(func.params.user_named_funcs()[name].index);
            let name = declarations.get_function_decl(id).linkage_name(id);
            Some((at, name.into_owned()))
        })
        .collect();
    EMITTED.with_borrow_mut(|all| {
        all.push(Emitted {
            func: func.clone(),
            machine: machine.clone(),
            names,
        });
    });
}
fn compile(source: &str) -> Result<Vec<Emitted>, String> {
    EMITTED.with_borrow_mut(Vec::clear);
    let program = nominal_frontend::parse(source, &[])?;
    super::super::emit(&program)?;
    Ok(EMITTED.with_borrow_mut(std::mem::take))
}

// ---- The executor ---------------------------------------------------------

const STACK: i64 = 1 << 40;
const SLOT: i64 = 1 << 20;
const FRAME: i64 = 1 << 50;
const GARBAGE: i64 = 0x5bad_5bad_5bad_5bad;
const READY: i64 = 1;
/// The text of a number is this much more than the number, and not null.
const TEXT: i64 = 1 << 30;
const STEPS: usize = 20_000;

/// The answers of the runtime, one for each request that it may refuse to
/// complete at once. Later requests are ready.
struct Run<'e> {
    code: &'e Emitted,
    parks: u32,
    asked: u32,
    /// Enter the step that parked at this request to cancel it.
    cancel: Option<u32>,
    frame: BTreeMap<i64, u8>,
    saved: BTreeMap<i64, i64>,
    pending: Option<i64>,
    printed: Vec<i64>,
    depth: Vec<Vec<u8>>,
}

#[derive(Debug, PartialEq)]
struct Outcome {
    printed: Vec<i64>,
    /// How many requests the runtime got.
    asked: u32,
    failed: bool,
}

impl<'e> Run<'e> {
    fn new(code: &'e Emitted, parks: u32, cancel: Option<u32>) -> Self {
        Run {
            code,
            parks,
            asked: 0,
            cancel,
            frame: BTreeMap::new(),
            saved: BTreeMap::new(),
            pending: None,
            printed: Vec::new(),
            depth: Vec::new(),
        }
    }
    fn finish(mut self) -> Outcome {
        let (mut pc, mut cancelled) = (0, false);
        loop {
            assert!(self.asked < 500, "it suspends forever");
            self.pending = None;
            let status = self.step(pc, cancelled);
            let Some(next) = self.pending else {
                let failed = match self.code.machine.suspended {
                    Some(_) => status != 2,
                    None => status != 1 && status != 0,
                };
                return Outcome {
                    printed: self.printed,
                    asked: self.asked,
                    failed,
                };
            };
            cancelled = self.cancel == Some(self.asked - 1);
            pc = next;
        }
    }
    fn answer(&mut self, pc: i64) -> i64 {
        let parked = self.asked < 32 && self.parks >> self.asked & 1 == 1;
        self.asked += 1;
        if parked {
            assert_eq!(self.pending.replace(pc), None, "two suspensions at once");
            PARKED
        } else {
            READY
        }
    }
    /// One entry of the step function.
    fn step(&mut self, pc: i64, cancelled: bool) -> i64 {
        let func = &self.code.func;
        let dfg = &func.dfg;
        let mut values: BTreeMap<Value, i64> = BTreeMap::new();
        let mut stack: BTreeMap<i64, u8> = BTreeMap::new();
        let entry = func.layout.entry_block().unwrap();
        for (at, param) in dfg.block_params(entry).iter().enumerate() {
            values.insert(*param, 7000 + at as i64);
        }
        values.insert(self.code.machine.pc, pc);
        let mut block = entry;
        let mut steps = 0;
        'block: loop {
            for inst in func.layout.block_insts(block) {
                steps += 1;
                assert!(steps < STEPS, "the step does not end");
                let get = |v: Value| {
                    *values
                        .get(&dfg.resolve_aliases(v))
                        .unwrap_or_else(|| panic!("{v} has no value in this entry"))
                };
                let args: Vec<i64> = dfg.inst_args(inst).iter().map(|v| get(*v)).collect();
                let data = &dfg.insts[inst];
                let mut out = Vec::new();
                match *data {
                    InstructionData::UnaryImm { imm, .. } => out.push(imm.bits()),
                    InstructionData::IntCompare { cond, .. } => {
                        out.push(i64::from(compare(cond, args[0], args[1])));
                    }
                    InstructionData::StackAddr {
                        stack_slot, offset, ..
                    } => {
                        out.push(STACK + i64::from(stack_slot.as_u32()) * SLOT + i64::from(offset))
                    }
                    InstructionData::Load { offset, .. } => {
                        let bytes = dfg.value_type(dfg.inst_results(inst)[0]).bytes();
                        let from = args[0] + i64::from(offset);
                        out.push(self.read(&stack, from, bytes));
                    }
                    InstructionData::Store { offset, .. } => {
                        let bytes = dfg.value_type(dfg.inst_args(inst)[0]).bytes();
                        self.write(&mut stack, args[1] + i64::from(offset), bytes, args[0]);
                    }
                    InstructionData::Call { func_ref, .. } => {
                        let name = &self.code.names[&func_ref];
                        out.push(self.runtime(name, &args, cancelled, &mut stack));
                    }
                    InstructionData::Jump { .. } | InstructionData::Brif { .. } => {
                        let targets =
                            data.branch_destination(&dfg.jump_tables, &dfg.exception_tables);
                        let taken = targets.len() - 1;
                        let taken = if taken == 1 && args[0] & 0xff != 0 {
                            0
                        } else {
                            taken
                        };
                        let target = &targets[taken];
                        let next = target.block(&dfg.value_lists);
                        let passed: Vec<i64> = target
                            .args(&dfg.value_lists)
                            .map(|arg| get(arg.as_value().unwrap()))
                            .collect();
                        for (param, value) in dfg.block_params(next).iter().zip(passed) {
                            values.insert(*param, value);
                        }
                        block = next;
                        continue 'block;
                    }
                    _ => match data.opcode() {
                        Opcode::Return => return args.first().copied().unwrap_or(0),
                        opcode => out.extend(arithmetic(opcode, &args)),
                    },
                }
                for (result, value) in dfg.inst_results(inst).iter().zip(out) {
                    let value = match dfg.value_type(*result) {
                        types::I8 => value & 0xff,
                        types::I32 => i64::from(value as u32),
                        _ => value,
                    };
                    values.insert(*result, value);
                }
            }
            panic!("{block} has no end");
        }
    }
    fn read(&self, stack: &BTreeMap<i64, u8>, from: i64, bytes: u32) -> i64 {
        let garbage = GARBAGE.to_le_bytes();
        let mut word = [0; 8];
        for at in 0..bytes as usize {
            let address = from + at as i64;
            word[at] = if address >= FRAME {
                self.frame.get(&address).copied().unwrap_or(0)
            } else {
                stack.get(&address).copied().unwrap_or(garbage[at])
            };
        }
        i64::from_le_bytes(word)
    }
    fn write(&mut self, stack: &mut BTreeMap<i64, u8>, to: i64, bytes: u32, value: i64) {
        assert!(to >= STACK, "a store to {to:#x}");
        assert!(
            to < FRAME || self.pending.is_none(),
            "the frame is written after it parked"
        );
        for (at, byte) in value.to_le_bytes()[..bytes as usize].iter().enumerate() {
            if to >= FRAME {
                self.frame.insert(to + at as i64, *byte);
            } else {
                stack.insert(to + at as i64, *byte);
            }
        }
    }
    /// The part of the runtime that these programs use.
    fn runtime(
        &mut self,
        name: &str,
        args: &[i64],
        cancelled: bool,
        stack: &mut BTreeMap<i64, u8>,
    ) -> i64 {
        let last = args.last().copied().unwrap_or(0);
        match name {
            "ores_source_root_storage" | "ores_source_http_root_storage" => {
                self.write(stack, last, 8, FRAME);
                1
            }
            // A cancelled entry, for a program with cleanup.
            "ores_source_cli_cleanup_state" => i64::from(cancelled) * 2,
            "ores_source_cli_write" => {
                self.printed.push(args[1] - TEXT);
                self.answer(last)
            }
            "ores_source_cli_sleep" | "ores_source_http_future_await" => self.answer(last),
            "ores_source_http_actor_println" | "oreslang_source_actor_frame_http_println" => {
                self.printed.push(args[0] - TEXT);
                self.answer(last)
            }
            "oreslang_source_actor_frame_http_store_local" => {
                self.saved.insert(args[0], args[1]);
                1
            }
            "oreslang_source_actor_frame_http_load_local" => {
                let value = self.saved.get(&args[0]).copied();
                let value = value.unwrap_or_else(|| panic!("slot {} was not saved", args[0]));
                self.write(stack, args[1], 8, value);
                1
            }
            "oreslang_source_actor_frame_http_suspend_cooperate"
            | "oreslang_source_actor_frame_http_suspend_timer" => {
                // These always suspend.
                self.asked += 1;
                assert_eq!(self.pending.replace(last), None, "two suspensions at once");
                1
            }
            "ores_source_cli_frame_push" => {
                self.depth.push(vec![0; args[0] as usize]);
                let at = FRAME + (self.depth.len() as i64) * SLOT;
                self.write(stack, args[1], 8, at);
                1
            }
            "ores_source_cli_frame_pop" => {
                let at = FRAME + (self.depth.len() as i64) * SLOT;
                self.depth.pop().expect("a frame to return to");
                self.write(stack, args[1], 8, at);
                1
            }
            "ores_string_from_i64" => args[0] + TEXT,
            _ if name.ends_with("record_region_begin") || name.ends_with("record_region_end") => 0,
            _ if args.last().is_some_and(|at| (STACK..FRAME).contains(at))
                && !name.contains("error")
                && !name.contains("result") =>
            {
                self.write(stack, last, 8, 4321);
                1
            }
            _ => 1,
        }
    }
}
fn compare(cond: IntCC, left: i64, right: i64) -> bool {
    let (l, r) = (left as u64, right as u64);
    match cond {
        IntCC::Equal => left == right,
        IntCC::NotEqual => left != right,
        IntCC::SignedLessThan => left < right,
        IntCC::SignedGreaterThanOrEqual => left >= right,
        IntCC::SignedGreaterThan => left > right,
        IntCC::SignedLessThanOrEqual => left <= right,
        IntCC::UnsignedLessThan => l < r,
        IntCC::UnsignedGreaterThanOrEqual => l >= r,
        IntCC::UnsignedGreaterThan => l > r,
        IntCC::UnsignedLessThanOrEqual => l <= r,
    }
}
fn arithmetic(opcode: Opcode, args: &[i64]) -> Vec<i64> {
    let overflow = |(value, over): (i64, bool)| vec![value, i64::from(over)];
    match opcode {
        Opcode::Iadd => vec![args[0].wrapping_add(args[1])],
        Opcode::Isub => vec![args[0].wrapping_sub(args[1])],
        Opcode::Imul => vec![args[0].wrapping_mul(args[1])],
        Opcode::SaddOverflow => overflow(args[0].overflowing_add(args[1])),
        Opcode::SsubOverflow => overflow(args[0].overflowing_sub(args[1])),
        Opcode::SmulOverflow => overflow(args[0].overflowing_mul(args[1])),
        Opcode::Band => vec![args[0] & args[1]],
        Opcode::Bor => vec![args[0] | args[1]],
        Opcode::Bxor => vec![args[0] ^ args[1]],
        Opcode::Ishl => vec![args[0].wrapping_shl(args[1] as u32)],
        Opcode::Ushr => vec![((args[0] as u64).wrapping_shr(args[1] as u32)) as i64],
        Opcode::Uextend | Opcode::Ireduce => vec![args[0]],
        Opcode::Select => vec![if args[0] & 0xff != 0 {
            args[1]
        } else {
            args[2]
        }],
        // Far above the limit of the thread, which is a small number here.
        Opcode::GetStackPointer => vec![STACK],
        // Addresses of data and code are only passed on.
        Opcode::SymbolValue | Opcode::FuncAddr => vec![5000],
        other => panic!("the executor does not know {other}"),
    }
}

#[test]
fn probe() {
    let path = std::env::var("ATTO_PROBE").unwrap_or_default();
    for file in path.split(',').filter(|file| !file.is_empty()) {
        let source = std::fs::read_to_string(file).unwrap();
        match compile(&source) {
            Err(error) => {
                println!("{file}: refused: {error}");
                if std::env::var("ATTO_SHOW").is_ok() {
                    EMITTED.with_borrow(|all| {
                        let last = all.last().unwrap();
                        println!("{}\n{:?}", last.func, last.names);
                    });
                }
            }
            Ok(all) => {
                for code in &all {
                    if std::env::var("ATTO_SHOW").is_ok() {
                        println!("{}\n{:?}", code.func, code.names);
                    }
                    println!("{file}: {} sites", code.machine.sites.len());
                    for parks in [0, u32::MAX, 0x5555_5555] {
                        println!("  {parks:#x}: {:?}", Run::new(code, parks, None).finish());
                    }
                }
            }
        }
    }
}

// ---- The programs ---------------------------------------------------------

/// A statement over the two variables `a` and `b`.
#[derive(Clone, Debug)]
enum Code {
    /// Prints a variable. Output can suspend.
    Print(char),
    /// `a <- a + 1`
    Bump,
    /// `b <- a + b`
    Mix,
    /// An `await` that is no output.
    Wait,
    If(Vec<Code>, Vec<Code>),
    /// Runs while `a < 3`, and adds one to `a` in every round.
    While(Vec<Code>),
    /// Two rounds of a counter that lives across the body.
    For(Vec<Code>),
    Break,
    Return,
    Throw,
    Try(Vec<Code>, Vec<Code>),
    Finally(Vec<Code>, Vec<Code>),
    /// Prints the value of a `try` with a `finally`: `a` behind the first body,
    /// `b` behind the second. The third body is the cleanup.
    TryValue(Vec<Code>, Vec<Code>, Vec<Code>),
    /// `a <- await helper(a)`: the helper waits, and defers a print of its own.
    Call,
}
use Code::*;

/// How a body ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    Next,
    Left,
    Returned,
    Threw,
    Cancelled,
}
struct Meaning {
    a: i64,
    b: i64,
    printed: Vec<i64>,
    asked: u32,
    cancel: Option<u32>,
}
impl Meaning {
    /// A request to the runtime, where a cancellation may arrive.
    fn ask(&mut self) -> End {
        self.asked += 1;
        if self.cancel == Some(self.asked - 1) {
            End::Cancelled
        } else {
            End::Next
        }
    }
    fn print(&mut self, value: i64) -> End {
        self.printed.push(value);
        self.ask()
    }
    fn body(&mut self, code: &[Code]) -> End {
        for one in code {
            let end = self.one(one);
            if end != End::Next {
                return end;
            }
        }
        End::Next
    }
    fn one(&mut self, code: &Code) -> End {
        match code {
            Print('a') => self.print(self.a),
            Print(_) => self.print(self.b),
            Bump => {
                self.a += 1;
                End::Next
            }
            Mix => {
                self.b += self.a;
                End::Next
            }
            Wait => self.ask(),
            If(yes, no) => self.body(if self.a > 1 { yes } else { no }),
            While(body) => {
                while self.a < 3 {
                    match self.body(body) {
                        End::Next => self.a += 1,
                        End::Left => break,
                        end => return end,
                    }
                }
                End::Next
            }
            For(body) => {
                for round in 0..2 {
                    match self.body(body) {
                        End::Next => {
                            let end = self.print(100 + round);
                            if end != End::Next {
                                return end;
                            }
                        }
                        End::Left => break,
                        end => return end,
                    }
                }
                End::Next
            }
            Break => End::Left,
            Return => End::Returned,
            Throw => End::Threw,
            Try(body, catch) => match self.body(body) {
                End::Threw => self.body(catch),
                end => end,
            },
            Finally(body, cleanup) => {
                let end = self.body(body);
                match self.body(cleanup) {
                    End::Next => end,
                    other => other,
                }
            }
            TryValue(body, catch, cleanup) => {
                let (mut end, mut value) = (self.body(body), self.a);
                if end == End::Threw {
                    (end, value) = (self.body(catch), self.b);
                }
                match (end, self.body(cleanup)) {
                    (End::Next, End::Next) => self.print(value),
                    (end, End::Next) => end,
                    (_, other) => other,
                }
            }
            Call => {
                let given = self.a;
                let mut end = self.print(50 + given);
                if end == End::Next {
                    end = self.ask();
                }
                let cleanup = self.print(90);
                match (end, cleanup) {
                    (End::Next, End::Next) => {
                        self.a = given + 1;
                        End::Next
                    }
                    (End::Next, cleanup) => cleanup,
                    (end, _) => end,
                }
            }
        }
    }
}
/// What the program must print, with a cancellation at one request or none.
/// Both variables are printed at the end, or nothing needs them any more.
fn meaning(code: &[Code], ends: bool, cancel: Option<u32>) -> Outcome {
    let mut state = Meaning {
        a: 1,
        b: 10,
        printed: Vec::new(),
        asked: 0,
        cancel,
    };
    let mut end = state.body(code);
    for name in ['a', 'b'] {
        if ends && end == End::Next {
            end = state.one(&Print(name));
        }
    }
    Outcome {
        printed: state.printed,
        asked: state.asked,
        failed: matches!(end, End::Threw | End::Cancelled),
    }
}

/// The source text of a body. `wait` and `print` are how the profile
/// spells an `await` and an output.
struct Spelling {
    wait: &'static str,
    print: &'static str,
    /// Requests behind the body.
    after: u32,
}
impl Spelling {
    fn whole(&self, code: &[Code], ends: bool) -> String {
        let end: &[Code] = if ends { &[Print('a'), Print('b')] } else { &[] };
        self.body(code, 0) + &self.body(end, 0)
    }
    fn body(&self, code: &[Code], depth: usize) -> String {
        code.iter().map(|one| self.one(one, depth)).collect()
    }
    fn one(&self, code: &Code, depth: usize) -> String {
        let body = |code: &[Code]| self.body(code, depth + 1);
        match code {
            Print(name) => format!("{}({name}); ", self.print),
            Bump => "set a <- a + 1; ".into(),
            Mix => "set b <- a + b; ".into(),
            Wait => format!("{} ", self.wait),
            If(yes, no) => format!("if a > 1 do {}else {}fi ", body(yes), body(no)),
            While(code) => format!("while a < 3 do {}set a <- a + 1; done ", body(code)),
            For(code) => format!(
                "for (let int i{depth} = 0; i{depth} < 2; set i{depth} <- i{depth} + 1) do {}{}(100 + i{depth}); done ",
                body(code),
                self.print
            ),
            Break => "break; ".into(),
            // Always taken, which the compiler does not see: it refuses code
            // that nothing reaches.
            Return => "if a > 0 do return; fi ".into(),
            Throw => "if a > 0 do throw! new Error(\"x\"); fi ".into(),
            Try(code, catch) => format!(
                "try {{ {}}} catch (Error e{depth}) {{ {}}} ",
                body(code),
                body(catch)
            ),
            Finally(code, cleanup) => {
                format!("try {{ {}}} finally {{ {}}} ", body(code), body(cleanup))
            }
            TryValue(code, catch, cleanup) => format!(
                "{}(try {}a catch (Error e{depth}) {}b finally {}end); ",
                self.print,
                body(code),
                body(catch),
                body(cleanup)
            ),
            Call => "set a <- await helper(a); ".into(),
        }
    }
}

// ---- Every program, every answer -------------------------------------------

/// Requests whose answers are all tried. Longer runs try each single
/// suspension, all of them, and the two alternations.
const EVERY: u32 = 6;

/// Compares a compiled body with its meaning. Returns the number of runs.
/// `after` is how many requests the profile makes behind the body.
fn compare_runs(code: &[Code], ends: bool, emitted: &Emitted, after: u32, source: &str) -> usize {
    let mut expected = meaning(code, ends, None);
    expected.asked += after;
    let asked = expected.asked;
    let schedules: Vec<u32> = if asked <= EVERY {
        (0..1 << asked).collect()
    } else {
        let single = (0..asked.min(32)).map(|at| 1 << at);
        single
            .chain([0, u32::MAX, 0x5555_5555, 0xaaaa_aaaa])
            .collect()
    };
    for parks in &schedules {
        let run = Run::new(emitted, *parks, None).finish();
        assert_eq!(run, expected, "answers {parks:b} in\n{source}");
    }
    let mut runs = schedules.len();
    if emitted.machine.cancelled.is_some() {
        for at in 0..asked.min(32) {
            let expected = meaning(code, ends, Some(at));
            // The cleanup may be answered at once, or suspend as well.
            for parks in [1 << at, u32::MAX << at] {
                let run = Run::new(emitted, parks, Some(at)).finish();
                assert_eq!(run, expected, "cancelled at {at} in\n{source}");
                runs += 1;
            }
        }
    }
    runs
}

fn simple() -> Vec<Code> {
    vec![Print('a'), Print('b'), Bump, Mix, Wait]
}
/// All bodies of at most `length` of these statements.
fn bodies(of: &[Code], length: usize) -> Vec<Vec<Code>> {
    let mut all = vec![vec![]];
    let mut last = all.clone();
    for _ in 0..length {
        last = last
            .iter()
            .flat_map(|body| {
                of.iter()
                    .map(move |one| body.iter().chain([one]).cloned().collect())
            })
            .collect();
        all.extend(last.iter().cloned());
    }
    all
}
/// A `try` value that nowhere waits writes its output at once. Only one that
/// waits asks the runtime for it, which is what these tests count.
fn asks_for_all_output(bodies: &[Vec<Code>]) -> bool {
    let has = |which: fn(&Code) -> bool| bodies.iter().flatten().any(which);
    has(|one| matches!(one, Wait | Call)) || !has(|one| matches!(one, Print(_) | If(..)))
}
/// Statements that leave a loop in the middle of a body.
fn leaves() -> Vec<Code> {
    vec![
        If(vec![Break], vec![]),
        If(vec![Wait, Break], vec![Bump]),
        If(vec![], vec![Print('b'), Break]),
    ]
}
fn loops(rounds: &[Vec<Code>]) -> Vec<Code> {
    let mut all = Vec::new();
    for body in rounds {
        all.push(While(body.clone()));
        all.push(For(body.clone()));
    }
    all
}
fn branches() -> Vec<Code> {
    let one = bodies(&simple(), 1);
    one.iter()
        .flat_map(|yes| one.iter().map(|no| If(yes.clone(), no.clone())))
        .collect()
}

/// A receive that keeps its variables in registers and saves the live ones.
fn receive(body: &str) -> String {
    format!(
        "define actor Probe as
           susp receive(ActorMail<String> mail): void {{
             val request = http.claim(mail.value);
             let int a = 1; let int b = 10;
             {body}
             await request.respond(200, \"text/plain\", \"ok\");
             return;
           }}
         end
         pub susp fnc main(): void {{ return; }}"
    )
}
/// A command-line program, whose variables live in its frame.
fn command(body: &str) -> String {
    format!(
        "susp fnc helper(int n): int {{
           defer {{ stdio.println(90); }};
           stdio.println(50 + n); await process.sleep_async(1); return n + 1;
         }}
         pub susp fnc main(): void {{
           let int a = 1; let int b = 10;
           {body}return;
         }}"
    )
}
const RECEIVE: Spelling = Spelling {
    wait: "rt cooperate;",
    print: "stdio.println",
    after: 1,
};
const COMMAND: Spelling = Spelling {
    wait: "await process.sleep_async(1);",
    print: "stdio.println",
    after: 0,
};

/// Compiles and runs each program. Returns how many were compiled and run.
fn every(
    programs: &[Vec<Code>],
    spelling: &Spelling,
    source: fn(&str) -> String,
    step: usize,
) -> (usize, usize) {
    let mut counts = (0, 0);
    for (code, ends) in programs
        .iter()
        .flat_map(|code| [(code, true), (code, false)])
    {
        let source = source(&spelling.whole(code, ends));
        let all = compile(&source).unwrap_or_else(|error| panic!("{error} in\n{source}"));
        counts.0 += 1;
        counts.1 += compare_runs(code, ends, &all[step], spelling.after, &source);
    }
    counts
}
/// Runs the parts of a long list side by side.
fn parts(
    programs: Vec<Vec<Code>>,
    spelling: &'static Spelling,
    source: fn(&str) -> String,
    step: usize,
) -> (usize, usize) {
    let size = programs.len().div_ceil(4);
    std::thread::scope(|scope| {
        let parts: Vec<_> = programs
            .chunks(size)
            .map(|part| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || every(part, spelling, source, step))
                    .unwrap()
            })
            .collect();
        parts.into_iter().fold((0, 0), |sum, part| {
            let more = part
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (sum.0 + more.0, sum.1 + more.1)
        })
    })
}
fn in_context(inner: &[Code]) -> Vec<Vec<Code>> {
    // Before and after: something changed, and something read, around a wait.
    inner
        .iter()
        .flat_map(|one| {
            [
                vec![one.clone()],
                vec![Mix, one.clone(), Wait],
                vec![Wait, one.clone(), Mix],
            ]
        })
        .collect()
}
fn shared_programs() -> Vec<Vec<Code>> {
    let mut all = bodies(&simple(), 3);
    all.extend(in_context(&branches()));
    let mut rounds = bodies(&simple(), 2);
    for leave in leaves() {
        rounds.push(vec![leave.clone()]);
        for one in simple() {
            rounds.push(vec![one.clone(), leave.clone()]);
            rounds.push(vec![leave.clone(), one]);
        }
    }
    all.extend(in_context(&loops(&rounds)));
    // A loop in a loop, and a loop in a branch.
    let inner = loops(&bodies(&[Print('a'), Wait, Mix], 1));
    for one in &inner {
        all.push(vec![For(vec![one.clone(), Wait]), Print('b')]);
        all.push(vec![For(vec![Wait, one.clone()])]);
        all.push(vec![Wait, If(vec![], vec![one.clone()]), Wait]);
        all.push(vec![While(vec![one.clone()]), Wait]);
    }
    all
}

#[test]
fn a_receive_means_the_same_under_every_answer() {
    let (programs, runs) = parts(shared_programs(), &RECEIVE, receive, 1);
    println!("{programs} receives, {runs} runs");
    assert!(programs > 1200, "{programs}");
}
#[test]
fn a_command_means_the_same_under_every_answer() {
    let (programs, runs) = parts(shared_programs(), &COMMAND, command, 0);
    println!("{programs} commands, {runs} runs");
    assert!(programs > 1200, "{programs}");
}
#[test]
fn cleanup_and_handlers_mean_the_same_under_every_answer_and_cancellation() {
    let mut inner = bodies(&simple(), 1);
    inner.extend([
        vec![Throw],
        vec![Return],
        vec![Call],
        vec![Wait, Throw],
        vec![Wait, Return],
        vec![Print('a'), Call],
        vec![Call, Call],
        vec![If(vec![], vec![Wait, Throw]), Print('b')],
    ]);
    let after = [vec![Print('b')], vec![Wait, Bump], vec![Bump, Print('a')]];
    let mut blocks = Vec::new();
    for body in &inner {
        for other in &after {
            blocks.push(Try(body.clone(), other.clone()));
            blocks.push(Finally(body.clone(), other.clone()));
            // A `try` value cannot return from the function.
            if !body.iter().any(|one| matches!(one, Return)) {
                blocks.extend(
                    [
                        [body.clone(), other.clone(), vec![Bump]],
                        [body.clone(), vec![Mix], other.clone()],
                    ]
                    .into_iter()
                    .filter(|all| asks_for_all_output(all))
                    .map(|[body, catch, cleanup]| TryValue(body, catch, cleanup)),
                );
            }
        }
    }
    let mut programs: Vec<Vec<Code>> = in_context(&blocks);
    for block in &blocks {
        programs.push(vec![Try(vec![block.clone(), Wait], vec![Print('a')])]);
        programs.push(vec![Finally(vec![block.clone()], vec![Wait, Print('a')])]);
        programs.push(vec![For(vec![block.clone()])]);
        programs.push(vec![While(vec![block.clone(), If(vec![Break], vec![])])]);
    }
    for leave in leaves() {
        for other in &after {
            programs.push(vec![For(vec![Finally(vec![leave.clone()], other.clone())])]);
            programs.push(vec![While(vec![Finally(
                vec![leave.clone()],
                other.clone(),
            )])]);
        }
    }
    let (programs, runs) = parts(programs, &COMMAND, command, 0);
    println!("{programs} commands with cleanup, {runs} runs");
    assert!(programs > 1000, "{programs}");
}

/// The check runs in every compile, so it must stay a small part of one.
#[test]
#[ignore = "a measurement"]
fn cost() {
    for (name, body, source) in [
        ("receive", RECEIVE, receive as fn(&str) -> String),
        ("command", COMMAND, command),
    ] {
        for size in [20, 40, 80] {
            let code: Vec<Code> = (0..size)
                .flat_map(|_| [Mix, If(vec![Wait], vec![Bump]), Print('b')])
                .collect();
            let source = source(&body.whole(&code, true));
            let start = std::time::Instant::now();
            let all = compile(&source).unwrap();
            let whole = start.elapsed();
            let start = std::time::Instant::now();
            for one in &all {
                inspect(&one.func, &one.machine).unwrap();
            }
            println!("{name} {size}: {:?} of {whole:?}", start.elapsed());
        }
    }
}

// ---- Broken code ----------------------------------------------------------

fn number(value: i64) -> InstructionData {
    InstructionData::UnaryImm {
        opcode: Opcode::Iconst,
        imm: value.into(),
    }
}
/// One small change of a step function.
fn mutants(whole: &Emitted) -> Vec<(String, Emitted)> {
    let mut all = Vec::new();
    let func = &whole.func;
    let mut add = |at: &str, what: String, change: &dyn Fn(&mut Function)| {
        let what = format!("{at}: {what}");
        let mut broken = whole.clone();
        change(&mut broken.func);
        all.push((what, broken));
    };
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            let at = format!("{block}: {}", func.dfg.display_inst(inst));
            let args = func.dfg.inst_args(inst);
            match func.dfg.insts[inst] {
                InstructionData::Store { .. } => {
                    add(&at, format!("no {inst}"), &|func| {
                        func.layout.remove_inst(inst);
                    });
                }
                InstructionData::Call { .. } => {
                    // The call is not made, and reports success.
                    add(&at, format!("no {inst}"), &|func| {
                        func.dfg.insts[inst] = number(1);
                    });
                }
                InstructionData::UnaryImm {
                    opcode: Opcode::Iconst,
                    imm,
                } => {
                    for other in [imm.bits() + 1, imm.bits() - 1, imm.bits() + 8] {
                        add(&at, format!("{inst} is {other}"), &|func| {
                            func.dfg.insts[inst] = number(other);
                        });
                    }
                }
                InstructionData::Load { offset, .. } => {
                    add(&at, format!("{inst} reads the next word"), &|func| {
                        if let InstructionData::Load { offset: at, .. } = &mut func.dfg.insts[inst]
                        {
                            *at = (i32::from(offset) + 8).into();
                        }
                    });
                }
                InstructionData::Brif { .. } => {
                    add(&at, format!("{inst} is turned round"), &|func| {
                        if let InstructionData::Brif { blocks, .. } = &mut func.dfg.insts[inst] {
                            blocks.swap(0, 1);
                        }
                    });
                }
                _ => {}
            }
            // Each register an instruction uses, replaced by the one before.
            for (place, arg) in args.iter().enumerate() {
                let ty = func.dfg.value_type(*arg);
                let before = func.dfg.resolve_aliases(*arg);
                let other = func
                    .layout
                    .blocks()
                    .take_while(|from| *from != block)
                    .chain([block])
                    .flat_map(|from| func.layout.block_insts(from))
                    .take_while(|from| *from != inst)
                    .flat_map(|from| func.dfg.inst_results(from).iter().copied())
                    .filter(|value| func.dfg.value_type(*value) == ty && *value != before)
                    .last();
                if let Some(other) = other {
                    add(&at, format!("{inst} uses {other} for {arg}"), &|func| {
                        func.dfg.inst_args_mut(inst)[place] = other;
                    });
                }
            }
            // The same for each register passed to another block.
            let ways = func.dfg.insts[inst]
                .branch_destination(&func.dfg.jump_tables, &func.dfg.exception_tables);
            for (way, call) in ways.iter().enumerate() {
                let passed: Vec<_> = call.args(&func.dfg.value_lists).collect();
                for place in 0..passed.len() {
                    for other in (0..passed.len()).filter(|other| *other != place) {
                        let value = passed[other];
                        add(
                            &at,
                            format!("{inst} passes {value:?} at {place}"),
                            &|func| {
                                let dfg = &mut func.dfg;
                                let call = &mut dfg.insts[inst].branch_destination_mut(
                                    &mut dfg.jump_tables,
                                    &mut dfg.exception_tables,
                                )[way];
                                call.update_args(&mut dfg.value_lists, {
                                    let mut next = 0;
                                    move |old| {
                                        next += 1;
                                        if next == place + 1 { value } else { old }
                                    }
                                });
                            },
                        );
                    }
                }
            }
        }
    }
    all
}
/// Runs code that may be broken. None if it did something impossible.
fn attempt(code: &Emitted, parks: u32) -> Option<Outcome> {
    std::panic::catch_unwind(|| Run::new(code, parks, None).finish()).ok()
}

/// The programs above are small. These are the ones in the repository: whatever
/// else the compiler says about them, this check has nothing against them.
#[test]
fn no_fixture_is_refused() {
    fn collect(dir: &std::path::Path, all: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, all);
            } else if path.extension().is_some_and(|end| end == "atto") {
                all.extend(std::fs::read_to_string(path));
            }
        }
    }
    // The LLVM compiler keeps its manifest one directory further down.
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("tests/fixtures"))
        .find(|dir| dir.is_dir())
        .unwrap();
    let mut all = Vec::new();
    collect(&fixtures, &mut all);
    all.retain(|source| source.contains("await ") || source.contains("susp "));
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let (steps, refused) = std::thread::scope(|scope| {
        let parts: Vec<_> = all
            .chunks(all.len().div_ceil(workers).max(1))
            .map(|part| {
                scope.spawn(move || {
                    let (mut steps, mut refused) = (0, Vec::new());
                    for source in part {
                        match compile(source) {
                            Ok(made) => steps += made.len(),
                            Err(error) if error.contains("E_RESUME_CHECK") => {
                                let start: String = source.chars().take(200).collect();
                                refused.push(format!("{error}\n{start}\n"));
                            }
                            Err(_) => {}
                        }
                    }
                    (steps, refused)
                })
            })
            .collect();
        parts.into_iter().map(|part| part.join().unwrap()).fold(
            (0, Vec::new()),
            |(steps, mut all), (more, refused)| {
                all.extend(refused);
                (steps + more, all)
            },
        )
    });
    println!("{} fixtures, {steps} step functions", all.len());
    assert!(refused.is_empty(), "{}", refused.join("\n"));
    assert!(steps > 40, "only {steps} step functions were checked");
}

/// What the verifier promises: whatever it accepts behaves, under every
/// answer of the runtime, as if it had never been suspended.
#[test]
fn what_is_accepted_never_depends_on_the_answers() {
    let bodies: [&[Code]; 6] = [
        &[Mix, Wait, Mix],
        &[Wait, Bump, Print('a'), Mix],
        &[If(vec![Wait, Bump], vec![Mix]), Wait],
        &[For(vec![Mix, Wait])],
        &[While(vec![Print('b'), Mix])],
        &[While(vec![If(vec![Wait, Break], vec![Bump]), Mix])],
    ];
    let more: [&[Code]; 6] = [
        &[TryValue(vec![Throw], vec![Mix], vec![Bump]), Mix],
        &[
            Wait,
            TryValue(vec![Wait, Mix], vec![Bump], vec![Print('b')]),
        ],
        &[Call, Mix],
        &[Try(vec![Wait, Throw], vec![Wait, Mix])],
        &[Finally(vec![Mix, Wait], vec![Print('b')])],
        &[For(vec![Finally(
            vec![Wait, If(vec![Break], vec![])],
            vec![Wait, Bump],
        )])],
    ];
    let mut whole = Vec::new();
    for body in bodies {
        whole.push((
            body,
            compile(&receive(&RECEIVE.whole(body, true)))
                .unwrap()
                .remove(1),
        ));
    }
    for body in bodies.into_iter().chain(more) {
        whole.push((
            body,
            compile(&command(&COMMAND.whole(body, true)))
                .unwrap()
                .remove(0),
        ));
    }
    let totals = std::thread::scope(|scope| {
        let all: Vec<_> = whole
            .iter()
            .map(|(body, whole)| {
                scope.spawn(move || {
                    let (mut made, mut refused, mut wrong) = (0, 0, Vec::new());
                    for (what, broken) in mutants(whole) {
                        made += 1;
                        if inspect(&broken.func, &broken.machine).is_err() {
                            refused += 1;
                            continue;
                        }
                        let Some(expected) = attempt(&broken, 0) else {
                            continue;
                        };
                        let single = (0..expected.asked.min(12)).map(|at| 1 << at);
                        for parks in single.chain([u32::MAX, 0x5555_5555, 0xaaaa_aaaa]) {
                            let run = attempt(&broken, parks);
                            if run.as_ref() != Some(&expected) {
                                wrong.push(format!(
                                    "{body:?} {what}: {parks:b} {run:?} {expected:?}"
                                ));
                                break;
                            }
                        }
                    }
                    (made, refused, wrong)
                })
            })
            .collect();
        all.into_iter()
            .map(|one| one.join().unwrap())
            .collect::<Vec<_>>()
    });
    let made: usize = totals.iter().map(|one| one.0).sum();
    let refused: usize = totals.iter().map(|one| one.1).sum();
    let wrong: Vec<_> = totals.into_iter().flat_map(|one| one.2).collect();
    println!(
        "{made} changes, {refused} refused, {} accepted but wrong",
        wrong.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
