//! `nb readch ch` and `nb writech ch, v`: the operation starts now and a `Future`
//! gives its end (atto-spec decisions/2027-01-02-channel-words.md). `nb!` is the same
//! word.
//!
//! The Future is a task handle to the rest of the compiler, so it stays with the
//! function that started it, like every task. No code of the program runs in it.
use super::*;

const ONE_WORD: &str =
    "E_CHANNEL_WORD: only one of do, nb and try can stand before a channel operation";

fn channel_word(word: &str) -> bool {
    matches!(word, "readch" | "writech")
}
fn started_word(word: &str) -> bool {
    matches!(word, "nb" | "nb!")
}
/// Whether this value is the Future of a channel operation that starts here.
pub(super) fn starts(value: &Value) -> bool {
    matches!(
        value,
        Value::Cli(CliOp::ChannelStartRead | CliOp::ChannelStartWrite, _)
    )
}

impl Parser {
    fn word_after(&self, distance: usize) -> &str {
        self.tokens
            .get(self.at + distance)
            .map_or("<eof>", String::as_str)
    }
    /// Whether `nb` and a channel word are `distance` tokens ahead.
    fn started_ahead(&self, distance: usize) -> bool {
        started_word(self.word_after(distance)) && channel_word(self.word_after(distance + 1))
    }
    /// Refuses `do nb readch`, `try nb readch` and the same for `writech`, at the
    /// first of the two words.
    pub(super) fn one_channel_word(&self) -> Result<(), String> {
        if self.started_ahead(1) {
            return Err(error(ONE_WORD));
        }
        Ok(())
    }
    /// An operation that starts with `nb`, or nothing if this is no such word.
    pub(super) fn started_operation(&mut self, depth: usize) -> Result<Option<Expr>, String> {
        if !started_word(self.peek()) {
            return Ok(None);
        }
        if matches!(self.word_after(1), "do" | "try") && channel_word(self.word_after(2)) {
            return Err(error(ONE_WORD));
        }
        if !self.started_ahead(0) {
            return Ok(None);
        }
        self.at += 1;
        if self.eat("readch") {
            let channel = self.expr(8, depth + 1)?;
            return Ok(Some(Expr::Prefix("nb readch".into(), Box::new(channel))));
        }
        self.need("writech")?;
        let start = self.at;
        let channel = self.expr(0, depth + 1)?;
        self.need(",")?;
        let middle = self.at;
        let value = self.expr(0, depth + 1)?;
        self.names_written(start, middle);
        Ok(Some(Expr::StartChannelWrite(
            Box::new(channel),
            Box::new(value),
        )))
    }
}

impl Checker<'_> {
    fn started_channel(
        &mut self,
        scope: &mut Scope,
        channel: &Expr,
        form: &str,
    ) -> Result<(Value, Ty), String> {
        if !self.can_start() {
            return Err(error(format!(
                "{form} cannot start here; it needs a function, outside critical code"
            )));
        }
        let channel = self.expression(scope, channel)?;
        let Ty::Channel(id) = channel.ty else {
            return Err(error(format!("{form} requires Channel")));
        };
        let payload = self.declarations.channel_types.borrow()[id];
        Ok((channel.value, payload))
    }
    fn started(&mut self, result: Ty, op: CliOp, args: Vec<Value>) -> Result<TypedValue, String> {
        let future = self.declarations.future_type(result);
        self.starts_channels = true;
        Ok(self.cli_value(future, op, args))
    }
    pub(super) fn start_channel_read(
        &mut self,
        scope: &mut Scope,
        channel: &Expr,
    ) -> Result<TypedValue, String> {
        let (channel, payload) = self.started_channel(scope, channel, "nb readch")?;
        self.channel_reads += 1;
        self.started(payload, CliOp::ChannelStartRead, vec![channel])
    }
    pub(super) fn start_channel_write(
        &mut self,
        scope: &mut Scope,
        channel: &Expr,
        value: &Expr,
    ) -> Result<TypedValue, String> {
        let (channel, payload) = self.started_channel(scope, channel, "nb writech")?;
        let value = self
            .expression_expected(scope, value, Some(payload))?
            .expect(payload, payload.owner())?;
        self.started(Ty::Void, CliOp::ChannelStartWrite, vec![channel, value])
    }
}
