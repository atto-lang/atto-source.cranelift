//! Which receives get a frame without array tables.
use super::{array_lifetime, collect_code, reached_functions};
use std::collections::BTreeMap;

const PROGRAM: &str = r#"
define class Point as
  pub let int x;
  pub let String name;
end
define class Bag as
  pub let Array<int> items;
end
fnc label(int n): String { return "n" + to_string(n); }
fnc count(int n): int {
  let mut Array<int> out = new Array<int>();
  out.add(n);
  return out.size;
}
fnc through(int n): int { return count(n) + 1; }
define actor Plain as
  state { let int total = 0; }
  receive(ActorMail<int> mail): void using state.write {
    val int sum = self.handle_state(critical-write |s| -> { s.total = s.total + mail.value; return s.total; });
    stdio.println(label(sum));
  }
end
define actor Sleeper as
  susp receive(ActorMail<String> mail): void {
    await process.sleep_async(1);
    stdio.println(mail.value + "!");
  }
end
define actor Reader as
  receive(ActorMail<Point> mail): void { stdio.println(mail.value.name + to_string(mail.value.x)); }
end
define actor Starter as
  receive(ActorMail<int> mail): void {
    val plain = spawn Plain();
    plain.send(mail.value);
  }
end
define actor Maker as
  receive(ActorMail<int> mail): void { stdio.println(to_string(through(mail.value))); }
end
define actor Splitter as
  receive(ActorMail<String> mail): void {
    val parts = mail.value.split_literal(",");
    stdio.println(to_string(parts.size));
  }
end
define actor Taker as
  receive(ActorMail<Bag> mail): void { stdio.println("taken"); }
end
define actor Keeper as
  state { let Array<int> log = new Array<int>(); }
  receive(ActorMail<int> mail): void using state.write {
    self.handle_state(critical-write |s| -> { s.log.add(mail.value); });
  }
end
pub susp fnc main(): int { return 0; }
"#;

/// Arrays in a message, in the state, in a helper of a helper and from a text
/// all need the tables, also where the code of the receive shows none.
#[test]
fn only_receives_that_never_have_an_array_go_without_tables() {
    let program = crate::nominal_frontend::parse(PROGRAM, &[]).unwrap();
    let edges: Vec<_> = program
        .functions
        .iter()
        .map(|function| {
            let mut calls = Vec::new();
            collect_code(&function.body, &mut BTreeMap::new(), &mut calls);
            calls
        })
        .collect();
    let without: Vec<_> = program
        .mail_actors
        .iter()
        .filter(|actor| {
            let receive = &program.tasks[actor.receive].function;
            let reached = reached_functions(&edges, receive);
            !array_lifetime::can_hold_arrays(&program, &reached, receive)
        })
        .map(|actor| actor.name.as_str())
        .collect();
    assert_eq!(without, ["Plain", "Sleeper", "Reader", "Starter"]);
}
