//! Host boundary. Handles are private indices into a frame. Only the one
//! checked immutable handle crosses a task boundary, through a cloned Arc.
use super::{Host, Op, Program, R, Type, require};
use std::fmt::Write;
use std::sync::{Arc, mpsc};

pub trait Cells: Send + Sync {
    fn add(&self, slot: usize, bits: i64);
    fn load(&self, index: usize) -> Option<i64>;
    fn retained(&self) -> usize;
    fn resize(&self, width: i64) -> bool;
}
pub type Create = fn(bool) -> R<Arc<dyn Cells>>;
pub trait Execute: Sync {
    fn call(&self, frame: &mut Frame<'_>, function: usize, args: &[i64]) -> R<i64>;
}
struct Task {
    function: usize,
    capture: Arc<dyn Cells>,
    complete: mpsc::Sender<R<()>>,
}

// The JIT tests the first byte after every fallible call. No other fields
// are exposed to generated code.
#[repr(C)]
pub struct Frame<'a> {
    pub failed: u8,
    pub error: Option<String>,
    pub program: &'a Program,
    pub runner: &'a dyn Execute,
    create: Create,
    width: usize,
    slot: usize,
    cells: Vec<Arc<dyn Cells>>,
    workers: &'a [mpsc::Sender<Task>],
    pending: Vec<Option<mpsc::Receiver<R<()>>>>,
    output: String,
}
impl<'a> Frame<'a> {
    fn new(
        program: &'a Program,
        runner: &'a dyn Execute,
        create: Create,
        width: usize,
        slot: usize,
    ) -> Self {
        Self {
            failed: 0,
            error: None,
            program,
            runner,
            create,
            width,
            slot,
            cells: vec![],
            workers: &[],
            pending: vec![],
            output: String::new(),
        }
    }
    pub fn host(&mut self, op: &Host, a: i64, b: i64) -> R<i64> {
        let cell = || self.cells.get(a as usize).ok_or("invalid counter handle");
        match op {
            Host::New { float, automatic } => {
                let width = if *automatic { self.width as i64 + 1 } else { a };
                require(
                    self.slot == 0 && self.cells.len() < 32,
                    "counter limit exceeded",
                )?;
                let c = (self.create)(*float)?;
                require(
                    c.resize(width),
                    "invalid counter parallelism or allocation failure",
                )?;
                self.cells.push(c);
                return Ok(self.cells.len() as i64 - 1);
            }
            Host::Invalid => return Err("invalid counter parallelism".into()),
            Host::Add => cell()?.add(self.slot, b),
            Host::Load => {
                let index = usize::try_from(b).map_err(|_| "shard index out of bounds")?;
                return cell()?
                    .load(index)
                    .ok_or_else(|| "shard index out of bounds".into());
            }
            Host::Width => return Ok(cell()?.retained() as i64),
            Host::Resize => require(
                cell()?.resize(b),
                "invalid counter parallelism or allocation failure",
            )?,
            Host::Print(ty) => {
                match ty {
                    Type::Int => write!(self.output, "{a}"),
                    Type::U64 => write!(self.output, "{}", a as u64),
                    Type::Float => write!(self.output, "{:?}", f64::from_bits(a as u64)),
                    _ => return Err("invalid print type".into()),
                }
                .map_err(|_| "output error")?;
            }
            Host::Text(text) => self.output.push_str(text),
            Host::Spawn(function) => {
                let worker = self
                    .workers
                    .get(self.pending.len() % self.width)
                    .ok_or("missing worker")?;
                let (tx, rx) = mpsc::channel();
                worker
                    .send(Task {
                        function: *function,
                        capture: Arc::clone(cell()?),
                        complete: tx,
                    })
                    .map_err(|_| "worker stopped")?;
                self.pending.push(Some(rx));
            }
            Host::Join(slot) => {
                let rx = self
                    .pending
                    .get_mut(*slot)
                    .and_then(Option::take)
                    .ok_or("invalid task")?;
                rx.recv().map_err(|_| "task stopped")??;
            }
            Host::FloatPlus => {
                return Ok((f64::from_bits(a as u64) + f64::from_bits(b as u64)).to_bits() as i64);
            }
            Host::Plus | Host::Minus | Host::Mul | Host::Div => {
                return match op {
                    Host::Plus => a.checked_add(b),
                    Host::Minus => a.checked_sub(b),
                    Host::Mul => a.checked_mul(b),
                    _ => a.checked_div(b),
                }
                .ok_or_else(|| "checked integer arithmetic failed".into());
            }
        }
        require(self.output.len() <= 1_048_576, "output limit exceeded")?;
        Ok(0)
    }
}

pub fn execute(program: &Program, runner: &dyn Execute, create: Create) -> R<String> {
    let width = match std::env::var("ATTO_COUNTER_WORKERS") {
        Ok(s) if s.bytes().all(|b| b.is_ascii_digit()) => s.parse::<usize>().unwrap_or(0),
        Err(std::env::VarError::NotPresent) => std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(32),
        _ => 0,
    };
    require((1..=32).contains(&width), "invalid ATTO_COUNTER_WORKERS")?;
    let main = &program.functions[program.entry];
    let count = main
        .code
        .iter()
        .filter(|op| matches!(op, Op::Host(_, Host::Spawn(_), _, _)))
        .count();
    // Closing the senders also drains outstanding work after any guest error.
    // The scope joins every thread before the code or program can be released.
    std::thread::scope(|scope| {
        let mut workers = vec![];
        for slot in 1..=width.min(count) {
            let (tx, rx) = mpsc::channel::<Task>();
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    for task in rx {
                        let mut child = Frame::new(program, runner, create, width, slot);
                        child.cells.push(task.capture);
                        let result = runner.call(&mut child, task.function, &[0]).map(|_| ());
                        let _ = task.complete.send(result);
                    }
                })
                .map_err(|_| "worker admission failed")?;
            workers.push(tx);
        }
        let mut root = Frame::new(program, runner, create, width, 0);
        root.workers = &workers;
        let result = runner.call(&mut root, program.entry, &[])?;
        if main.result == Type::Int {
            writeln!(root.output, "{result}").map_err(|_| "output error")?;
        }
        Ok(root.output)
    })
}
