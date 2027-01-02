//! Typed source admission for compiler-emitted hosted HTTP receive turns.
//! All exchange operations must authenticate the same claimed mailbox token.
use super::{Parser, Token, quoted_source};
use std::collections::{HashMap, HashSet};

const PROFILE: &str = "E_HTTP_ACTOR_PROFILE";

pub(crate) enum Text {
    Literal(String),
    Body,
    Method,
    Target,
}

pub(crate) enum Action {
    Body,
    Header(Text, Text),
    AddField(usize, i64),
}

pub(crate) struct SourceModule<'a> {
    pub(crate) exported_name: &'a str,
    pub(crate) local_name: &'a str,
    pub(crate) expected_namespace: Option<&'a str>,
    pub(crate) source: &'a str,
}

pub(crate) struct Actor {
    pub(crate) name: String,
    pub(crate) isolated: bool,
    pub(crate) unary: bool,
    pub(crate) serial: bool,
    pub(crate) terminal: bool,
    pub(crate) fields: Vec<i64>,
    pub(crate) actions: Vec<Action>,
    pub(crate) status: i64,
    pub(crate) content_type: String,
    pub(crate) body: Text,
}

struct HttpParser<'a>(Parser<'a>);
impl<'a> HttpParser<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        let mut parser = Parser::before_first_token(source, false)?;
        parser.hosted_http_actor = true;
        parser.next()?;
        Ok(Self(parser))
    }
    fn word(&mut self, value: &str) -> Result<(), String> {
        match self.0.current {
            Token::Word(word) if word == value => self.0.next(),
            other => Err(format!("{PROFILE}: expected {value}, found {other:?}")),
        }
    }
    fn take_word(&mut self, value: &str) -> Result<bool, String> {
        if matches!(self.0.current, Token::Word(word) if word == value) {
            self.0.next()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn punct(&mut self, value: u8) -> Result<(), String> {
        self.0.expect(Token::Punct(value))
    }
    fn take_punct(&mut self, value: u8) -> Result<bool, String> {
        self.0.take(Token::Punct(value))
    }
    fn name(&mut self) -> Result<String, String> {
        let name = self.0.name()?;
        const RESERVED: &[&str] = &[
            "define",
            "shared",
            "isolated",
            "untrusted",
            "serial",
            "unary",
            "actor",
            "as",
            "state",
            "receives",
            "sends",
            "self",
            "receive",
            "val",
            "let",
            "const",
            "final",
            "mut",
            "return",
            "await",
            "suspends",
            "async",
            "borrow!",
            "spawn",
            "end",
            "pub",
            "fnc",
            "module",
            "namespace",
            "import",
            "int",
            "void",
            "String",
            "Future",
            "ActorMail",
            "HttpExchange",
            "HttpRequest",
            "HttpResponse",
            "http",
        ];
        if RESERVED.contains(&name.as_str())
            || name.is_empty()
            || !name.as_bytes()[0].is_ascii_alphabetic() && name.as_bytes()[0] != b'_'
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(format!("{PROFILE}: invalid identifier {name}"));
        }
        Ok(name)
    }
    fn binding(&mut self, expected: &str) -> Result<(), String> {
        if self.name()? != expected {
            return Err(format!("{PROFILE}: exchange or mailbox binding mismatch"));
        }
        Ok(())
    }
    fn number(&mut self) -> Result<i64, String> {
        let Token::Number(text) = self.0.current else {
            return Err(format!("{PROFILE}: expected integer"));
        };
        self.0.next()?;
        text.parse::<i64>()
            .map_err(|_| format!("{PROFILE}: integer out of range"))
    }
    fn literal(&mut self) -> Result<String, String> {
        let Token::Quoted(token) = self.0.current else {
            return Err(format!("{PROFILE}: expected String"));
        };
        self.0.next()?;
        quoted_source::decode_ordinary(token)
    }
    fn end(&self) -> Result<(), String> {
        if self.0.current != Token::End {
            return Err(format!("{PROFILE}: trailing declarations or statements"));
        }
        Ok(())
    }
    fn zero_args(&mut self) -> Result<(), String> {
        self.punct(b'(')?;
        self.punct(b')')
    }
    fn response_future(&mut self) -> Result<(), String> {
        self.word("Future")?;
        self.punct(b'<')?;
        self.word("void")?;
        self.punct(b'>')
    }
    fn text(&mut self, exchange: &str, body: Option<&str>) -> Result<Text, String> {
        if matches!(self.0.current, Token::Quoted(_)) {
            return Ok(Text::Literal(self.literal()?));
        }
        let name = self.name()?;
        if Some(name.as_str()) == body {
            return Ok(Text::Body);
        }
        if name == exchange {
            self.punct(b'.')?;
            return match self.name()?.as_str() {
                "method" => Ok(Text::Method),
                "target" => Ok(Text::Target),
                _ => Err(format!("{PROFILE}: unsupported exchange text property")),
            };
        }
        Err(format!("{PROFILE}: unknown String binding {name}"))
    }
    fn unary_text(&mut self, mail: &str, body: Option<&str>) -> Result<Text, String> {
        if matches!(self.0.current, Token::Quoted(_)) {
            return Ok(Text::Literal(self.literal()?));
        }
        let name = self.name()?;
        if Some(name.as_str()) == body {
            return Ok(Text::Body);
        }
        if name != mail {
            return Err(format!("{PROFILE}: unknown typed request binding"));
        }
        self.punct(b'.')?;
        self.word("value")?;
        self.punct(b'.')?;
        match self.name()?.as_str() {
            "method" => Ok(Text::Method),
            "target" => Ok(Text::Target),
            _ => Err(format!(
                "{PROFILE}: unsupported unary request text property"
            )),
        }
    }
}

/// The linked helper must be a real public, call-scoped mutable response
/// forwarding function. Its constant content type comes from its source.
fn forwarder(unit: &SourceModule<'_>) -> Result<(String, String), String> {
    let mut p = HttpParser::new(unit.source)?;
    if p.take_word("namespace")? {
        let name = p.name()?;
        if unit.expected_namespace.is_some_and(|expected| {
            expected != name || expected == crate::frontend::DEFAULT_NAMESPACE
        }) {
            return Err(format!("{PROFILE}: package namespace mismatch"));
        }
        p.punct(b';')?;
    } else if unit
        .expected_namespace
        .is_some_and(|expected| expected != crate::frontend::DEFAULT_NAMESPACE)
    {
        return Err(format!("{PROFILE}: package namespace missing"));
    }
    p.word("define")?;
    let public = p.take_word("pub")?;
    if unit.expected_namespace.is_some() && !public {
        return Err(format!("{PROFILE}: package module must be public"));
    }
    p.word("module")?;
    let mut parts = unit.exported_name.split('.');
    p.binding(parts.next().unwrap_or_default())?;
    for part in parts {
        p.punct(b'.')?;
        p.binding(part)?;
    }
    let braced = p.take_punct(b'{')?;
    if !braced {
        p.word("as")?;
    }
    p.word("pub")?;
    p.word("fnc")?;
    let name = p.name()?;
    p.punct(b'(')?;
    p.word("mut")?;
    p.word("HttpExchange")?;
    let exchange = p.name()?;
    p.punct(b',')?;
    p.word("int")?;
    let status = p.name()?;
    p.punct(b',')?;
    p.word("String")?;
    let body = p.name()?;
    if exchange == status || exchange == body || status == body {
        return Err(format!("{PROFILE}: response formals must be distinct"));
    }
    p.punct(b')')?;
    p.word("->")?;
    p.response_future()?;
    p.punct(b'{')?;
    p.word("return")?;
    p.binding(&exchange)?;
    p.punct(b'.')?;
    p.word("respond")?;
    p.punct(b'(')?;
    p.binding(&status)?;
    p.punct(b',')?;
    let content_type = p.literal()?;
    p.punct(b',')?;
    p.binding(&body)?;
    p.punct(b')')?;
    p.punct(b';')?;
    p.punct(b'}')?;
    if braced {
        p.punct(b'}')?;
    } else {
        p.word("end")?;
    }
    p.end()?;
    Ok((name, content_type))
}

fn parse_unary(mut p: HttpParser<'_>) -> Result<Actor, String> {
    p.word("http")?;
    p.word("actor")?;
    let name = p.name()?;
    p.word("receives")?;
    p.word("HttpRequest")?;
    p.word("sends")?;
    p.word("HttpResponse")?;
    p.word("as")?;
    if !p.take_word("susp")? {
        p.word("suspends")?;
    }
    p.word("receive")?;
    p.punct(b'(')?;
    p.word("ActorMail")?;
    p.punct(b'<')?;
    p.word("HttpRequest")?;
    p.punct(b'>')?;
    let mail = p.name()?;
    p.punct(b')')?;
    if !p.take_punct(b':')? {
        p.word("->")?;
    }
    p.word("HttpResponse")?;
    p.punct(b'{')?;
    let mut actions = Vec::new();
    let body_binding = if p.take_word("val")? {
        let body = p.name()?;
        if body == mail {
            return Err(format!("{PROFILE}: unary body binding shadows the request"));
        }
        p.punct(b'=')?;
        p.word("await")?;
        p.binding(&mail)?;
        p.punct(b'.')?;
        p.word("value")?;
        p.punct(b'.')?;
        p.word("body_text")?;
        p.zero_args()?;
        p.punct(b';')?;
        actions.push(Action::Body);
        Some(body)
    } else {
        None
    };
    p.word("return")?;
    p.word("http")?;
    p.punct(b'.')?;
    p.word("response")?;
    p.punct(b'(')?;
    let status = p.number()?;
    if !(200..=599).contains(&status) {
        return Err(format!("{PROFILE}: invalid HTTP status"));
    }
    p.punct(b',')?;
    let content_type = p.literal()?;
    p.punct(b',')?;
    let body = p.unary_text(&mail, body_binding.as_deref())?;
    p.punct(b')')?;
    p.punct(b';')?;
    p.punct(b'}')?;
    p.word("end")?;
    p.end()?;
    Ok(Actor {
        name,
        isolated: false,
        unary: true,
        serial: false,
        terminal: false,
        fields: Vec::new(),
        actions,
        status,
        content_type,
        body,
    })
}

pub(crate) fn parse(source: &str, units: &[SourceModule<'_>]) -> Result<Actor, String> {
    let mut helpers = HashMap::new();
    for unit in units {
        let (name, kind) = forwarder(unit)?;
        if helpers.insert(unit.local_name, (name, kind)).is_some() {
            return Err(format!("{PROFILE}: duplicate module binding"));
        }
    }
    let mut p = HttpParser::new(source)?;
    p.word("define")?;
    if p.take_word("unary")? {
        if !helpers.is_empty() {
            return Err(format!(
                "{PROFILE}: unary response must return one typed HttpResponse"
            ));
        }
        return parse_unary(p);
    }
    let isolated = p.take_word("isolated")?;
    let serial = if isolated {
        false
    } else {
        p.take_word("serial")?
    };
    if !isolated && !serial {
        p.take_word("shared")?;
    }
    p.word("actor")?;
    let name = p.name()?;
    if p.take_word("receives")? {
        p.word("String")?;
    }
    p.word("as")?;
    let mut field_names = HashMap::new();
    let mut fields = Vec::new();
    if matches!(p.0.current, Token::Word("let" | "val" | "var")) {
        return Err(format!(
            "E_ACTOR_FIELD: {PROFILE}: an actor keeps its fields in a state block: state {{ let int count = 0; }}"
        ));
    }
    let has_state = p.take_word("state")?;
    if has_state {
        p.punct(b'{')?;
    }
    while has_state && p.take_word("let")? {
        if fields.len() == 16 {
            return Err(format!("{PROFILE}: field budget"));
        }
        p.word("int")?;
        let field = p.name()?;
        if field_names.insert(field, fields.len()).is_some() {
            return Err(format!("{PROFILE}: duplicate state field"));
        }
        p.punct(b'=')?;
        let value = p.number()?;
        fields.push(value);
        p.punct(b';')?;
    }
    if has_state {
        p.punct(b'}')?;
    }
    if !p.take_word("susp")? {
        p.word("suspends")?;
    }
    p.word("receive")?;
    p.punct(b'(')?;
    p.word("ActorMail")?;
    p.punct(b'<')?;
    p.word("String")?;
    p.punct(b'>')?;
    let mail = p.name()?;
    p.punct(b')')?;
    if !p.take_punct(b':')? {
        p.word("->")?;
    }
    p.word("void")?;
    let mut state_write = false;
    let mut state_read = false;
    if p.take_word("using")? {
        if !has_state {
            return Err(format!("{PROFILE}: state effect requires sealed state"));
        }
        loop {
            p.word("state")?;
            p.punct(b'.')?;
            if p.take_word("write")? {
                if state_write {
                    return Err(format!("{PROFILE}: duplicate state effect"));
                }
                state_write = true;
            } else {
                p.word("read")?;
                if state_read {
                    return Err(format!("{PROFILE}: duplicate state effect"));
                }
                state_read = true;
            }
            if !p.take_punct(b',')? {
                break;
            }
        }
    }
    p.punct(b'{')?;
    p.word("val")?;
    let exchange = p.name()?;
    p.punct(b'=')?;
    p.word("http")?;
    p.punct(b'.')?;
    p.word("claim")?;
    p.punct(b'(')?;
    p.binding(&mail)?;
    p.punct(b'.')?;
    p.word("value")?;
    p.punct(b')')?;
    p.punct(b';')?;
    let mut bindings = HashSet::from([mail.clone(), exchange.clone()]);
    if bindings.len() != 2
        || bindings
            .iter()
            .any(|n| field_names.contains_key(n) || helpers.contains_key(n.as_str()))
    {
        return Err(format!("{PROFILE}: receive binding shadows another owner"));
    }
    let mut body_name = None;
    let mut actions = Vec::new();
    let future_binding = loop {
        if actions.len() >= 128 {
            return Err(format!("{PROFILE}: action budget"));
        }
        if p.take_word("val")? {
            if p.take_word("Future")? {
                p.punct(b'<')?;
                p.word("void")?;
                p.punct(b'>')?;
                let future = p.name()?;
                if !bindings.insert(future.clone())
                    || field_names.contains_key(&future)
                    || helpers.contains_key(future.as_str())
                {
                    return Err(format!("{PROFILE}: response Future shadows another owner"));
                }
                p.punct(b'=')?;
                break Some(future);
            }
            let body = p.name()?;
            if body_name.is_some()
                || !bindings.insert(body.clone())
                || field_names.contains_key(&body)
                || helpers.contains_key(body.as_str())
            {
                return Err(format!("{PROFILE}: duplicate body read or binding"));
            }
            p.punct(b'=')?;
            p.word("await")?;
            p.binding(&exchange)?;
            p.punct(b'.')?;
            p.word("body_text")?;
            p.zero_args()?;
            p.punct(b';')?;
            body_name = Some(body);
            actions.push(Action::Body);
        } else if matches!(p.0.current, Token::Word(word) if word == "self" || word == "handle_state")
        {
            // `self.handle_state(...)` and a bare `handle_state(...)` are one intrinsic.
            if p.take_word("self")? {
                p.punct(b'.')?;
            }
            if !has_state || !state_write {
                return Err(format!(
                    "{PROFILE}: critical write requires declared state.write"
                ));
            }
            p.word("handle_state")?;
            p.punct(b'(')?;
            p.word("critical")?;
            p.punct(b'-')?;
            p.word("write")?;
            p.punct(b'|')?;
            let guard = p.name()?;
            if bindings.contains(&guard) {
                return Err(format!("{PROFILE}: state loan shadows receive binding"));
            }
            p.punct(b'|')?;
            p.word("->")?;
            p.punct(b'{')?;
            while p.take_word("set")? {
                p.binding(&guard)?;
                p.punct(b'.')?;
                let field = p.name()?;
                let index = *field_names
                    .get(&field)
                    .ok_or_else(|| format!("{PROFILE}: unknown field"))?;
                p.word("<-")?;
                p.binding(&guard)?;
                p.punct(b'.')?;
                p.binding(&field)?;
                p.punct(b'+')?;
                let delta = p.number()?;
                p.punct(b';')?;
                if actions.len() >= 128 {
                    return Err(format!("{PROFILE}: action budget"));
                }
                actions.push(Action::AddField(index, delta));
            }
            p.punct(b'}')?;
            p.punct(b')')?;
            p.punct(b';')?;
        } else if p.take_word("set")? {
            return Err(format!("{PROFILE}: state field access requires a guard"));
        } else if p.take_word("await")? {
            break None;
        } else {
            p.binding(&exchange)?;
            p.punct(b'.')?;
            p.word("set_header")?;
            p.punct(b'(')?;
            let key = p.text(&exchange, body_name.as_deref())?;
            p.punct(b',')?;
            let value = p.text(&exchange, body_name.as_deref())?;
            p.punct(b')')?;
            p.punct(b';')?;
            actions.push(Action::Header(key, value));
        }
    };
    let root = p.name()?;
    p.punct(b'.')?;
    let mut receiver = root.clone();
    let mut member = p.name()?;
    // A module name may have dots, so the last name is the member.
    while p.take_punct(b'.')? {
        receiver = format!("{receiver}.{member}");
        member = p.name()?;
    }
    if receiver != root && (bindings.contains(&root) || field_names.contains_key(&root)) {
        return Err(format!(
            "E_MODULE_PATH_AMBIGUOUS: '{root}' starts a dotted module name and is also a name in this scope"
        ));
    }
    p.punct(b'(')?;
    let content_type = if receiver == exchange && member == "respond" {
        None
    } else {
        let (method, kind) = helpers
            .remove(receiver.as_str())
            .ok_or_else(|| format!("{PROFILE}: undeclared response helper"))?;
        if method != member {
            return Err(format!("{PROFILE}: private or missing response helper"));
        }
        p.word("mut")?;
        p.binding(&exchange)?;
        p.punct(b',')?;
        Some(kind)
    };
    let status = p.number()?;
    if !(200..=599).contains(&status) {
        return Err(format!("{PROFILE}: invalid HTTP status"));
    }
    p.punct(b',')?;
    let content_type = match content_type {
        Some(value) => value,
        None => {
            let value = p.literal()?;
            p.punct(b',')?;
            value
        }
    };
    let body = p.text(&exchange, body_name.as_deref())?;
    p.punct(b')')?;
    p.punct(b';')?;
    if let Some(future) = future_binding {
        p.word("await")?;
        p.binding(&future)?;
        p.punct(b';')?;
    }
    let terminal = if p.take_word("self")? {
        p.punct(b'.')?;
        p.word("end")?;
        p.zero_args()?;
        p.punct(b';')?;
        true
    } else {
        false
    };
    if p.take_word("return")? {
        p.punct(b';')?;
    }
    p.punct(b'}')?;
    p.word("end")?;
    p.end()?;
    if !helpers.is_empty() {
        return Err(format!("{PROFILE}: unused helper has no admitted call"));
    }
    Ok(Actor {
        name,
        isolated,
        unary: false,
        serial,
        terminal,
        fields,
        actions,
        status,
        content_type,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = r#"
        define isolated actor Echo receives String as
          state { let int count = 0; }
          susp receive(ActorMail<String> mail): void using state.write {
            val exchange = http.claim(mail.value);
            val body = await exchange.body_text();
            self.handle_state(critical-write |s| -> { set s.count <- s.count + 1; });
            exchange.set_header("X-Test", exchange.target);
            val Future<void> response = wire.text(mut exchange, 201, body);
            await response;
            self.end();
            return;
          }
        end
    "#;
    const HELPER: &str = r#"
        define module wire as
          pub fnc text(mut HttpExchange exchange, int status, String body) -> Future<void> {
            return exchange.respond(status, "text/plain; charset=utf-8", body);
          }
        end
    "#;
    fn unit(source: &str) -> SourceModule<'_> {
        SourceModule {
            exported_name: "wire",
            local_name: "wire",
            expected_namespace: None,
            source,
        }
    }
    const UNARY: &str = r#"
        define unary http actor UnaryEcho receives HttpRequest sends HttpResponse as
          susp receive(ActorMail<HttpRequest> mail): HttpResponse {
            val body = await mail.value.body_text();
            return http.response(200, "text/plain; charset=utf-8", body);
          }
        end
    "#;
    #[test]
    fn unary_receive_owns_one_typed_return() {
        let actor = parse(UNARY, &[]).unwrap();
        assert!(actor.unary && !actor.terminal && !actor.isolated);
        assert!(matches!(actor.body, Text::Body));
        assert!(matches!(actor.actions.as_slice(), [Action::Body]));
        for (before, after) in [
            (" sends HttpResponse", ""),
            ("ActorMail<HttpRequest>", "ActorMail<String>"),
            (": HttpResponse", ": void"),
            ("return http.response", "await http.response"),
            ("return http.response", "return http.respond"),
            ("mail.value.body_text()", "http.claim(mail.value)"),
            ("val body", "val mail"),
            ("return http.response", "self.end(); return http.response"),
            (
                "return http.response",
                "val other = http.claim(mail.value); return http.response",
            ),
        ] {
            assert!(
                parse(&UNARY.replace(before, after), &[]).is_err(),
                "admitted {after}"
            );
        }
    }
    #[test]
    fn source_actor_checks_typed_exchange_and_helper() {
        let actor = parse(SOURCE, &[unit(HELPER)]).unwrap();
        assert!(actor.isolated && actor.terminal);
        assert_eq!(actor.name, "Echo");
        assert_eq!(actor.fields, [0]);
        assert_eq!(actor.status, 201);
        assert_eq!(actor.content_type, "text/plain; charset=utf-8");
        assert!(matches!(actor.body, Text::Body));
        assert!(matches!(
            actor.actions.as_slice(),
            [
                Action::Body,
                Action::AddField(0, 1),
                Action::Header(_, Text::Target)
            ]
        ));
    }
    #[test]
    fn dotted_helper_module_accepts_both_body_forms() {
        let source = SOURCE.replace("wire.text", "http_kit.wire.text");
        let helper = HELPER.replace("module wire", "module http_kit.wire");
        let body = helper.trim_end().strip_suffix("end").unwrap();
        let braced = format!("{}}}", body.replace("wire as", "wire {"));
        for helper in [&helper, &braced] {
            let module = SourceModule {
                exported_name: "http_kit.wire",
                local_name: "http_kit.wire",
                ..unit(helper)
            };
            parse(&source, &[module]).unwrap();
        }
        assert!(parse(&source, &[unit(HELPER)]).is_err());
    }
    #[test]
    fn forged_or_escaped_authority_rejects_before_emission() {
        for (before, after) in [
            ("mail.value", "\"forged\""),
            ("exchange.body_text()", "other.body_text()"),
            ("s.count + 1", "s.other + 1"),
            ("mut exchange, 201", "mut other, 201"),
            ("await response;", "await wrong;"),
            ("await response;", "await response; await response;"),
            ("return;", "return body;"),
            ("define isolated actor", "define isoactor"),
            ("val body = await", "val wire = await"),
            ("ActorMail<String> mail", "ActorMail<String> wire"),
            ("Future<void> response", "Future<void> wire"),
        ] {
            assert!(
                parse(&SOURCE.replace(before, after), &[unit(HELPER)]).is_err(),
                "accepted {after}"
            );
        }
        for (before, after) in [
            ("pub fnc", "fnc"),
            ("mut HttpExchange", "HttpExchange"),
            ("mut HttpExchange", "borrow! mut HttpExchange"),
            ("exchange.respond", "other.respond"),
            (
                "status, \"text/plain; charset=utf-8\", body",
                "201, \"text/plain; charset=utf-8\", body",
            ),
        ] {
            assert!(
                parse(SOURCE, &[unit(&HELPER.replace(before, after))]).is_err(),
                "admitted helper {after}"
            );
        }
    }
    #[test]
    fn sealed_state_guard_with_canonical_suspend_effect() {
        let source = r#"define actor Echo as
          state { let int count = 0; }
          susp receive(ActorMail<String> mail): void using state.write {
            val request = http.claim(mail.value);
            self.handle_state(critical-write |s| -> {
              set s.count <- s.count + 1;
            });
            await request.respond(200, "text/plain", "ok");
          }
        end"#;
        let actor = parse(source, &[]).expect("canonical sealed state actor");
        let bare = parse(&source.replace("self.handle_state(", "handle_state("), &[])
            .expect("bare handle_state is self.handle_state");
        assert!(matches!(bare.actions.as_slice(), [Action::AddField(0, 1)]));
        for other in ["imports::handle_state(", "mail.handle_state("] {
            assert!(parse(&source.replace("self.handle_state(", other), &[]).is_err());
        }
        assert!(matches!(actor.actions.as_slice(), [Action::AddField(0, 1)]));
        assert!(parse(&source.replace(" using state.write", ""), &[]).is_err());
        assert!(parse(&source.replace("critical-write", "critical-read"), &[]).is_err());
    }
}
