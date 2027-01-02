use super::{actor_messages, lists, types};

fn lines(source: &str) -> Vec<String> {
    let program = super::super::parse(source, &[]).unwrap_or_else(|error| panic!("{error}"));
    let text = actor_messages(&program);
    text.lines().map(|line| line.replace('\t', " ")).collect()
}

#[test]
fn every_way_to_a_send_is_followed() {
    let found = lines(
        r#"define enum Order { Pay { amount: int }, Refund { amount: int } }
define actor Payment as
  receive(ActorMail<Order> mail): void { stdio.println("order"); }
end
define actor Log as
  receive(ActorMail<int> mail): void { stdio.println(mail.value); }
end
fnc note(ActorRef<Log> log, int n): void { log.send(n); }
fnc twice(ActorRef<Log> log, int n): void { note(log, n); note(log, n); }
define actor Cart as
  receive(ActorMail<int> mail): void {
    val payment = spawn Payment();
    payment.send(Order.Pay { amount: mail.value });
    val log = spawn Log();
    twice(log, mail.value);
  }
end
pub susp fnc main(): int {
  val cart = spawn Cart();
  cart.send(2);
  return 0;
}
"#,
    );
    let order = "enum Order{Pay{amount:int;},Refund{amount:int;}}";
    assert_eq!(
        found,
        [
            format!("takes Payment {order}"),
            "takes Log int".into(),
            "takes Cart int".into(),
            "sends - Cart int".into(),
            "sends Cart Log int".into(),
            format!("sends Cart Payment {order}"),
            "starts - Cart".into(),
            "starts Cart Log".into(),
            "starts Cart Payment".into(),
            "outside Payment -".into(),
            "outside Log -".into(),
            "outside Cart starting an actor".into(),
        ]
    );
}

/// The targets of a broadcast are only known when it runs.
#[test]
fn a_broadcast_can_reach_every_type_that_takes_the_message() {
    let found = lines(include_str!("../../tests/fixtures/actor-sites/slots.atto"));
    for line in [
        "sends Fan Sink int",
        "sends Fan Fan int",
        "sends - Fan int",
        "starts - Fan",
        "starts - Sink",
    ] {
        assert!(found.iter().any(|l| l == line), "{line}: {found:?}");
    }
    assert!(
        !found.iter().any(|l| l.starts_with("sends - Sink")),
        "{found:?}"
    );
}

/// What `receive` of an actor with this body does outside the actor.
fn outside(helpers: &str, kind: &str, body: &str) -> String {
    let found = lines(&format!(
        r#"define actor Log as
  receive(ActorMail<int> mail): void {{ stdio.println(mail.value); }}
end
{helpers}
define actor Cart as
  state {{
    let int total = 0;
    val ActorRef<Log> log;
  }}
  init(ActorRef<Log> log): void using state.write {{
    self.handle_state(critical-write |s| -> {{ set s.log <- log; }});
  }}
  {kind} receive(ActorMail<int> mail): void using state.read, state.write {{
    {body}
  }}
end
pub susp fnc main(): int {{
  val log = await spawn Log();
  val cart = await spawn Cart(log);
  cart.send(2);
  return 0;
}}
"#
    ));
    let line = found.iter().find_map(|l| l.strip_prefix("outside Cart "));
    line.unwrap_or_else(|| panic!("{found:?}")).to_string()
}

#[test]
fn a_receive_that_only_changes_its_state_sends_and_prints_stays_inside() {
    let add = "self.handle_state(critical-write |s| -> { set s.total <- s.total + mail.value; });";
    let send = "val log = self.handle_state(critical-read |s| -> s.log);\n log.send(mail.value);";
    let all = format!(
        "{add}\n{send}\nstdio.println(mail.value);\nif mail.value > 9 do panic! new Error(\"much\"); fi"
    );
    for body in [add, send, &all] {
        assert_eq!(outside("", "", body), "-", "{body}");
        assert_eq!(outside("", "susp", body), "-", "{body}");
    }
    let helper = "fnc twice(int n): int { let int all = 0; set all <- n + n; return all; }";
    assert_eq!(
        outside(helper, "", "stdio.println(twice(mail.value));"),
        "-"
    );
}

#[test]
fn whatever_else_a_receive_can_reach_is_named() {
    let sleep = "await process.sleep_async(5);";
    assert_eq!(outside("", "susp", sleep), "await");
    assert_eq!(
        outside("", "susp", &format!("if mail.value > 9 do {sleep} fi")),
        "await"
    );
    let helper = format!("susp fnc rest(): void {{ {sleep} }}");
    assert_eq!(outside(&helper, "susp", "await rest();"), "await");
    assert_eq!(
        outside("", "", "val other = spawn Log();\n other.send(1);"),
        "starting an actor"
    );
}

#[test]
fn types_are_told_apart() {
    let pair = "enum a.M{X{},Y{v:enum N{P{},Q{}};}}";
    assert_eq!(types(&format!("int,{pair},[int]")), ["int", pair, "[int]"]);
    assert!(types("").is_empty());
    let state = format!(
        "val n:int;val t:enum ActorTargets<{pair}>{{ActorTargets{{entries:String;}}}};let u:enum ActorTargets<int>{{}};"
    );
    assert_eq!(lists(&state), [pair, "int"]);
    assert!(lists("val n:int;").is_empty());
}
