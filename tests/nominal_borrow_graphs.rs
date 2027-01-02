//! `--emit-borrow-report` exports an ownership graph, which
//! atto-borrow-checker.rs checks on its own. A graph must show every ownership
//! event of its function; a function with one that the recorder does not know
//! has to say so instead of exporting a graph without it.
use std::process::Command;

const COMMON: &str = r#"
define class Box as
  pub let int value = 1;
  pub grow(): int { set self.value <- self.value + 1; return self.value; }
  pub add(int n): int { set self.value <- self.value + n; return self.value; }
end
define enum Shape { Empty, Count { n: int } }
fnc show(Box b): int { return b.value; }
fnc eat(rebind Box b): int { return b.value; }
fnc beside(Box b, int n): int { return b.value + n; }
fnc count(rebind Array<int> a): int { return a.size; }
fnc make(int n): Array<int> { return [1, n]; }
"#;

/// The record of `main` for each body.
fn records(bodies: &[&str]) -> Vec<String> {
    records_of("main", bodies)
}
/// The record of `function` in the program with each body of `main`.
fn records_of(function: &str, bodies: &[&str]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!(
        "atto-borrow-graphs-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let out = dir.join("report.jsonl");
    let mut command = Command::new(env!("CARGO_BIN_EXE_attoc-cranelift"));
    command.arg("--emit-borrow-report");
    for (index, body) in bodies.iter().enumerate() {
        let path = dir.join(format!("{index}.atto"));
        let kind = if body.contains("await") {
            "susp fnc"
        } else {
            "fnc"
        };
        let source = format!("{COMMON}pub {kind} main(): int {{ {body} }}");
        std::fs::write(&path, source).unwrap();
        command.arg(path);
    }
    let run = command
        .arg("--out")
        .arg(&out)
        .args(["--compiler-git-sha", &"0".repeat(40)])
        .output()
        .unwrap();
    let report = std::fs::read_to_string(&out)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&run.stderr)));
    std::fs::remove_dir_all(&dir).unwrap();
    (0..bodies.len())
        .map(|index| {
            let file = format!("/{index}.atto\"");
            let wanted = format!("\"function\":\"{function}\"");
            report
                .lines()
                .find(|line| line.contains(&file) && line.contains(&wanted))
                .unwrap_or_else(|| panic!("no record of {function}: {}\n{report}", bodies[index]))
                .to_owned()
        })
        .collect()
}
/// The text between `start` and the next `end`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let rest = text
        .split_once(start)
        .unwrap_or_else(|| panic!("no {start} in {text}"))
        .1;
    rest.split_once(end).unwrap().0
}
fn blocks(record: &str) -> impl Iterator<Item = &str> {
    assert!(record.contains("\"mir\":"), "no graph: {record}");
    record.split("\"instructions\":[").skip(1)
}
/// The blocks that each block leads to.
fn successors(record: &str) -> Vec<Vec<&str>> {
    blocks(record)
        .map(|block| {
            between(block, "\"successors\":[", "]")
                .split(", ")
                .collect()
        })
        .collect()
}
/// The operations of a graph, block by block, without reads and loan ends.
fn operations(record: &str) -> Vec<Vec<&str>> {
    blocks(record)
        .map(|block| {
            block
                .split("\"op\":{\"op\":\"")
                .skip(1)
                .map(|node| match node.split_once('"').unwrap().0 {
                    "Borrow" => between(node, "\"kind\":\"", "\""),
                    op => op,
                })
                .filter(|op| !matches!(*op, "Read" | "ReadThrough" | "EndBorrow"))
                .collect()
        })
        .collect()
}

#[test]
fn a_replaced_owner_is_dropped_and_filled_again() {
    let records = records(&[
        "let a = new Box(); set a <- new Box(); return a.value;",
        "let a = new Box(); let b = new Box(); set a <- take! b; return a.value;",
    ]);
    assert_eq!(
        operations(&records[0]),
        [["Init", "DropIfOwned", "Init", "Return"]]
    );
    assert_eq!(
        operations(&records[1]),
        [["Init", "Init", "Move", "DropIfOwned", "Move", "Return"]]
    );
}

#[test]
fn a_field_write_and_a_changing_method_need_a_write_loan() {
    let records = records(&[
        "let mut a = new Box(); set a.value <- 3; return a.value;",
        "let mut a = new Box(); let int n = a.grow(); return n;",
        "let int n = 1; set n <- 2; return n;",
    ]);
    for record in &records[..2] {
        assert_eq!(operations(record), [["Init", "Mutable", "Return"]]);
    }
    assert_eq!(operations(&records[2]), [["Return"]]);
}

#[test]
fn every_match_arm_is_a_path_of_its_own() {
    let records = records(&["let a = new Box(); val s = 2; let int n = 0; \
         match s over on 1 -> { set n <- eat(take! a); } on 2 -> { set n <- show(a); } on _ -> { } end return n;"]);
    let moves = operations(&records[0]).concat();
    assert_eq!(moves.iter().filter(|op| **op == "Move").count(), 1);
    // All three arms lead to the block with the return.
    let edges = successors(&records[0]).concat();
    let into = |block: &&str| edges.iter().filter(|next| *next == block).count();
    assert_eq!(edges.iter().map(into).max(), Some(3), "{}", records[0]);
}

#[test]
fn a_refused_write_is_in_the_graph() {
    let records = records(&[
        "let mut a = new Box(); val v = borrow! a; set a.value <- 3; return show(v);",
        "let mut a = new Box(); val v = borrow! a; let int n = a.grow(); return n + show(v);",
        "let a = new Box(); val v = borrow! a; set a <- new Box(); return show(v);",
    ]);
    for (record, last) in records.iter().zip(["Mutable", "Mutable", "DropIfOwned"]) {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
        let operations = operations(record).concat();
        assert!(operations.contains(&"Shared"), "{record}");
        assert!(operations.contains(&last), "{record}");
    }
}

#[test]
fn what_the_recorder_does_not_know_has_no_graph() {
    let records = records(&[
        "let t = (1, 2); return t[0];",
        &format!(
            "let a = new Box(); let int n = 0; {} return n;",
            cleanups_in_cleanups(10)
        ),
    ]);
    // `b` is set while `w` borrows it, in a loop.
    let round = "let mut a = new Box(); let mut b = new Box(); val w = borrow! mut b; let int n = 0; \
                 while n < 2 do set n <- n + 1; if n > 4 do set n <- n + w.grow(); break; fi \
                 set b <- a; done return n;";
    for record in records_of("main", &[round]) {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
        assert!(record.contains("\"mir\":"), "{record}");
    }
    for record in &records {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(!record.contains("\"mir\":"), "{record}");
        assert!(record.contains("\"mirUnavailable\":"), "{record}");
    }
}

#[test]
fn a_local_that_borrows_may_borrow_something_else() {
    let start = "let mut a = new Box(); let mut b = new Box(); let int n = 0; let c <- a;";
    let body = |rest: &str| format!("{start} {rest}");
    let accepted = [
        // The first loan is over, so its lender may change.
        body("set c <- b; a.grow(); return show(c);"),
        body("if n > 4 do set c <- b; fi return show(c);"),
        body("set c <- new Box(); a.grow(); b.grow(); return show(c);"),
        body("if n > 4 do set c <- new Box(); fi return show(c);"),
        body("while n < 3 do set n <- n + show(c); set c <- b; done return show(c);"),
        body("try { set c <- b; } catch (e) { set n <- 1; } return show(c);"),
        // No round needs the loan any more when `b` changes.
        body("while n < 3 do set n <- n + show(c); b.grow(); set c <- b; done return n;"),
        // The second loan keeps the lender, not the local.
        body("let d <- c; set c <- b; b.grow(); return show(d);"),
    ];
    let refused = [
        body("set c <- b; b.grow(); return show(c);"),
        body("if n > 4 do set c <- b; fi a.grow(); return show(c);"),
        body("if n > 4 do set c <- b; fi b.grow(); return show(c);"),
        body("if n > 4 do set c <- b; fi let d <- c; set c <- a; return show(d);"),
    ];
    let bodies = accepted.iter().chain(&refused).map(String::as_str);
    let records = records(&bodies.collect::<Vec<_>>());
    for record in &records[..accepted.len()] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
    for record in &records[accepted.len()..] {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
    }
    let loans = |record: &str| {
        let operations = operations(record).concat();
        operations
            .iter()
            .filter(|op| matches!(**op, "Shared" | "Mutable"))
            .count()
    };
    // `c` borrows a, then b. `show` borrows once more.
    assert_eq!(loans(&records[0]), 4, "{}", records[0]);
    // After the branch it may be a loan of either one.
    assert_eq!(loans(&records[1]), 5, "{}", records[1]);
    for record in &records {
        assert!(record.contains("\"mir\":"), "{record}");
    }
    // On one path `a` is gone, and nothing borrows it there.
    let moved = body("if n > 4 do set c <- b; eat(take! a); fi return show(c);");
    for record in records_of("main", &[&moved]) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(!record.contains("\"mir\":"), "{record}");
    }
    // Refused for a later statement of the loop, which the graph does not reach.
    let round = body("while n < 3 do b.grow(); set n <- n + show(c); set c <- b; done return n;");
    for record in records_of("main", &[&round]) {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
        assert!(!record.contains("\"mir\":"), "{record}");
    }
}

#[test]
fn a_sent_object_is_moved() {
    let sink = "define actor Sink as receive(ActorMail<Box> mail): void { return; } end ";
    let body = |rest: &str| format!("{rest} return 0; }} {sink} fnc unused(): int {{ return 0;");
    let (moved, used, loan) = (
        body("val sink = await spawn Sink(); let a = new Box(); sink.send(take! a);"),
        body("val sink = await spawn Sink(); let a = new Box(); sink.send(take! a); show(a);"),
        body("val sink = await spawn Sink(); let a = new Box(); sink.send(a);"),
    );
    let records = records(&[&moved, &used, &loan]);
    for record in &records[..2] {
        let operations = operations(record).concat();
        assert!(operations.contains(&"Move"), "{record}");
    }
    assert!(records[0].contains("\"verdict\":\"accept\""));
    assert!(records[1].contains("\"code\":\"E_MOVED\""));
    // The compiler wants `take!` here, which a graph cannot say.
    assert!(!records[2].contains("\"mir\":"), "{}", records[2]);
}

/// The records of a receive of `Box` with each body.
fn receives(bodies: &[&str]) -> Vec<String> {
    let sources: Vec<_> = bodies
        .iter()
        .map(|body| {
            format!(
                "return 0; }} define actor Sink as receive(ActorMail<Box> mail): void {{ return; }} end \
                 define actor Worker as state {{ let int total = 0; let ActorRef<Sink> sink; }} \
                 init(ActorRef<Sink> to): void using state.write {{ \
                 self.handle_state(critical-write |s| -> {{ s.sink = to; }}); }} \
                 receive(ActorMail<Box> mail): void using state.read, state.write {{ \
                 val sink = self.handle_state(critical-read |s| -> s.sink); {body} }} end \
                 fnc unused(): int {{ return 0;"
            )
        })
        .collect();
    let sources: Vec<_> = sources.iter().map(String::as_str).collect();
    records_of("$actor_1", &sources)
}

#[test]
fn a_receive_owns_its_message() {
    let records = receives(&[
        "show(mail.value);",
        "sink.send(take! mail.value);",
        "val lent = borrow! mail.value; show(lent); sink.send(take! mail.value);",
        "if mail.value.value > 3 { sink.send(take! mail.value); } else { eat(take! mail.value); }",
        "self.handle_state(critical-write |s| -> { s.total = mail.value.value; }); eat(take! mail.value);",
    ]);
    for (record, moves) in records.iter().zip([0, 1, 1, 2, 1]) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        let operations = operations(record).concat();
        let found = operations.iter().filter(|op| **op == "Move").count();
        assert_eq!(found, moves, "{record}");
        // The message is there when the receive starts.
        assert_eq!(operations.first(), Some(&"Init"), "{record}");
    }
}

#[test]
fn a_refused_use_of_a_message_is_in_the_graph() {
    let records = receives(&[
        "sink.send(take! mail.value); show(mail.value);",
        "sink.send(take! mail.value); sink.send(take! mail.value);",
        "if mail.value.value > 3 { sink.send(take! mail.value); } show(mail.value);",
        "let int n = 0; while n < 2 do set n <- n + 1; sink.send(take! mail.value); done",
        "val lent = borrow! mail.value; sink.send(take! mail.value); show(lent);",
    ]);
    let codes = ["E_MOVED", "E_MOVED", "E_MOVED", "E_MOVED", "E_BORROW"];
    for (record, code) in records.iter().zip(codes) {
        assert!(record.contains(&format!("\"code\":\"{code}\"")), "{record}");
        assert!(
            operations(record).concat().contains(&"Move"),
            "the graph lacks the move: {record}"
        );
    }
}

#[test]
fn state_that_owns_objects_has_no_graph() {
    let source = "return 0; } define actor Keeper as state { let Array<int> kept = [1, 2]; } \
                  receive(ActorMail<Box> mail): void { show(mail.value); } end \
                  fnc unused(): int { return 0;";
    for record in records_of("$actor_0", &[source]) {
        assert!(!record.contains("\"mir\":"), "{record}");
    }
}

#[test]
fn a_throw_can_leave_a_try_between_any_two_statements() {
    let records = records(&[
        "let a = new Box(); try { eat(take! a); } catch (Error e) { } return 0;",
        "let a = new Box(); try { set a <- new Box(); let b = take! a; } catch (Error e) { show(a); } return 0;",
        // The name is empty for a moment, and filled again at the end.
        "let a = new Box(); try { let b = take! a; set a <- new Box(); } catch (Error e) { show(a); } return 0;",
        // The inner handler can throw too.
        "let a = new Box(); try { try { let b = take! a; set a <- new Box(); } catch (Error e) { set a <- new Box(); } } \
         catch (Error e) { show(a); } return 0;",
    ]);
    assert!(
        records[0].contains("\"verdict\":\"accept\""),
        "{}",
        records[0]
    );
    for record in &records[1..] {
        assert!(record.contains("\"code\":\"E_MOVED\""), "{record}");
    }
    for record in &records {
        // The block that ends with the move leads on, and to the handler.
        let edges = blocks(record)
            .zip(successors(record))
            .find(|(block, _)| block.contains("\"op\":\"Move\""))
            .unwrap_or_else(|| panic!("no move: {record}"))
            .1;
        assert_eq!(edges.len(), 2, "{record}");
    }
}

/// A `finally` in a `finally`, and so on. Each doubles the copies, or more.
fn cleanups_in_cleanups(depth: usize) -> String {
    (0..depth).fold("set n <- show(a);".to_owned(), |inner, _| {
        format!("try {{ set n <- n + 1; }} finally {{ {inner} }}")
    })
}

#[test]
fn each_way_out_has_a_cleanup_of_its_own() {
    let start = "let mut a = new Box(); let int n = 0; while n < 9 do set n <- n + 1; try { set n <- show(a);";
    let end =
        "} finally { val w = borrow! mut a; set n <- w.grow(); } set n <- show(a); done return n;";
    // A failure and the end of the body are ways out of every one.
    let bodies = [
        ("", 2),
        ("if n > 4 { return n; }", 3),
        ("if n > 4 { break; }", 3),
        ("if n > 4 { continue; }", 3),
        (
            "if n > 4 { return n; } if n > 3 { continue; } if n > 2 { break; }",
            5,
        ),
    ];
    let sources = bodies.map(|(leave, _)| format!("{start} {leave} {end}"));
    let records = records(&sources.each_ref().map(String::as_str));
    for (record, (leave, ways)) in records.iter().zip(bodies) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        let operations = operations(record).concat();
        let writes = operations.iter().filter(|op| **op == "Mutable").count();
        // The loan that `w` gets, `w`, and the call through it.
        assert_eq!(writes, 3 * ways, "{leave}: {record}");
        let loans = record
            .split("\"op\":{\"op\":\"Borrow\"")
            .skip(1)
            .map(|node| between(node, "\"loan\":", ","))
            .collect::<Vec<_>>();
        let different = loans.iter().collect::<std::collections::HashSet<_>>();
        assert_eq!(loans.len(), different.len(), "{leave}: {record}");
    }
}

#[test]
fn a_cleanup_sees_what_every_way_out_did() {
    let body = |leave: &str, cleanup: &str, after: &str| {
        format!(
            "let a = new Box(); let int n = 0; while n < 3 do set n <- n + 1; \
             try {{ if n > 1 {{ {leave} }} }} finally {{ {cleanup} }} {after} done return n;"
        )
    };
    let count = "set n <- n + 1;";
    let sources = [
        // Only the way that leaves the loop moves, so the code after it still has `a`.
        body("eat(take! a); break;", count, "set n <- show(a);"),
        body("eat(take! a); return n;", count, "set n <- show(a);"),
        body("eat(take! a); break;", "set n <- show(a);", ""),
        body("eat(take! a); return n;", "set n <- show(a);", ""),
        body("eat(take! a); continue;", count, ""),
        "let a = new Box(); let int n = 0; defer { set n <- show(a); }; set n <- eat(take! a); return n;".to_owned(),
    ];
    let records = records(&sources.each_ref().map(String::as_str));
    for (at, record) in records.iter().enumerate() {
        let expected = match at < 2 {
            true => "\"verdict\":\"accept\"",
            false => "\"code\":\"E_MOVED\"",
        };
        assert!(record.contains(expected), "{record}");
        assert!(operations(record).concat().contains(&"Move"), "{record}");
    }
}

#[test]
fn a_typed_handler_has_a_graph() {
    let types = "define class Missing extends Error as end define class Late extends Error as end";
    let body = format!(
        "let a = new Box(); try {{ if a.value > 3 {{ throw! new Missing(\"m\"); }} eat(take! a); }} \
         catch (Missing e) {{ }} catch (Late e) {{ }} return 0; }} {types} fnc unused(): int {{ return 0;"
    );
    for record in records(&[&body]) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(operations(&record).concat().contains(&"Move"), "{record}");
    }
}

#[test]
fn a_function_that_returns_an_object_has_a_graph() {
    let of = |function: &str| {
        let source = format!("return 0; }} {function} fnc unused(): int {{ return 0;");
        records_of("give", &[&source]).remove(0)
    };
    let made = of("fnc give(): Box { let a = new Box(); return a; }");
    let kept = of("fnc give(rebind Box b): Box { return b; }");
    let twice = of("fnc give(rebind Box b): Box { eat(take! b); return b; }");
    for record in [&made, &kept] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(record.contains("\"mir\":"), "{record}");
    }
    assert!(twice.contains("\"code\":\"E_MOVED\""), "{twice}");
    assert!(operations(&twice).concat().contains(&"Move"), "{twice}");
    // The value is only lent, so nothing happens to an owner.
    let lent = of("fnc give(Box b): Box { return b; }");
    assert!(lent.contains("\"code\":\"E_BORROW\""), "{lent}");
    assert!(!lent.contains("\"mir\":"), "{lent}");
}

#[test]
fn a_parameter_that_is_used_after_a_move_says_so() {
    for (body, code) in [
        ("eat(take! b); return show(b);", "E_MOVED"),
        ("eat(take! b); return eat(take! b);", "E_MOVED"),
        // A move that a loan forbids is about the loan.
        (
            "val lent = borrow! b; eat(take! b); return show(lent);",
            "E_BORROW",
        ),
    ] {
        let source = format!(
            "return 0; }} fnc give(rebind Box b, rebind Box other): int {{ {body} }} \
             fnc call(): int {{ let a = new Box(); return give(new Box(), a); }} \
             fnc unused(): int {{ return 0;"
        );
        for record in records_of("give", &[&source]) {
            assert!(record.contains(&format!("\"code\":\"{code}\"")), "{record}");
        }
    }
}

#[test]
fn each_arm_of_a_value_is_a_path_of_its_own() {
    let accepted = [
        "let a = new Box(); let int n = 0; set n <- n < 2 ? eat(take! a) : show(a); return n;",
        "let a = new Box(); val s = 2; \
         let int n = match s over on 1 -> eat(take! a) on 2 -> show(a) on _ -> 3 end; return n;",
        "let a = new Box(); let int n = 0; let c = n < 2 ? take! a : new Box(); return show(c);",
        "let a = new Box(); val s = 2; \
         let c = match s over on 1 -> take! a on _ -> new Box() end; return show(c);",
    ];
    for record in records(&accepted) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(record.contains("\"mir\":"), "{record}");
        // The arms split, and every path leads to the one return.
        assert!(
            successors(&record).iter().any(|next| next.len() == 2),
            "{record}"
        );
        let all = operations(&record).concat();
        let returns = all.iter().filter(|op| **op == "Return").count();
        assert_eq!(returns, 1, "{record}");
    }
    let refused = [
        "let a = new Box(); let int n = 0; set n <- n < 2 ? eat(take! a) : 1; return show(a);",
        "let a = new Box(); val s = 2; \
         let int n = match s over on 1 -> eat(take! a) on _ -> 3 end; return n + show(a);",
    ];
    for record in records(&refused) {
        assert!(record.contains("\"code\":\"E_MOVED\""), "{record}");
        assert!(operations(&record).concat().contains(&"Move"), "{record}");
    }
}

#[test]
fn a_binding_of_an_if_arm_ends_with_the_arm() {
    let body = "let int n = 0; while n < 3 do \
                set n <- if n < 2 then val b = new Box(); n + show(b) else n + 1 fi; done return n;";
    for record in records(&[body]) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        let all = operations(&record).concat();
        let count = |wanted: &str| all.iter().filter(|op| **op == wanted).count();
        assert_eq!((count("Init"), count("DropIfOwned")), (1, 1), "{record}");
    }
}

#[test]
fn an_arm_is_not_in_the_way_of_another() {
    let accepted = [
        "let mut a = new Box(); val s = 2; \
         let int n = match s over on 1 -> a.value on 2 -> show(a) on _ -> a.grow() end; return n;",
        "let mut a = new Box(); val w = borrow! mut a; val s = 2; \
         let int n = match s over on 1 -> w.grow() on _ -> a.value end; return n;",
        "let mut a = new Box(); val w = borrow! mut a; let int n = 0; \
         set n <- if n > 6 then a.value elif n > 3 then w.value else show(a) fi; return n + show(a);",
        "let a = new Box(); val v = borrow! a; let int n = 0; \
         set n <- n > 6 ? show(v) : eat(take! a); return n;",
    ];
    for record in records(&accepted) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
    let refused = [
        // The loan is used after the value, or next to it.
        "let mut a = new Box(); val w = borrow! mut a; let int n = 0; \
         set n <- if n > 6 then a.value else 1 fi; return n + w.value;",
        "let mut a = new Box(); val w = borrow! mut a; let int n = 0; \
         set n <- (n > 6 ? a.value : 1) + w.value; return n;",
        "let a = new Box(); val v = borrow! a; let int n = 0; \
         while n < 2 do set n <- n > 6 ? show(v) : eat(take! a) + n; done return n;",
    ];
    for record in records(&refused) {
        assert!(record.contains("\"verdict\":\"reject\""), "{record}");
    }
}

#[test]
fn an_arm_with_bindings_respects_the_loans_of_the_call() {
    let helpers = "fnc two(Box b, int n): int { return b.value + n; } \
                   fnc mixed(mut Box b, int n): int { return b.grow() + n; }";
    let body = |call: &str| {
        format!(
            "let mut c = new Box(); let int n = 2; return {call}; }} {helpers} \
             fnc unused(): int {{ return 0;"
        )
    };
    let refused = [
        body("two(c, if n > 1 then eat(take! c) else 3 fi)"),
        body("two(c, if n > 1 then val k = 1; eat(take! c) + k else 3 fi)"),
        body("two(c, if n > 1 then val k = eat(take! c); k else 3 fi)"),
        body("mixed(borrow! mut c, if n > 1 then val k = 1; c.value + k else 3 fi)"),
        body(
            "two(c, if n > 1 then val k = 1; if k > 0 then val j = 2; eat(take! c) + j else 1 fi else 3 fi)",
        ),
    ];
    let accepted = [
        body("two(c, if n > 1 then val k = 1; show(c) + k else 3 fi)"),
        body("show(c) + if n > 1 then val k = 1; eat(take! c) + k else 3 fi"),
    ];
    // `v` is over where `c` is given away, unless the call needs it as well.
    let named = |call: &str| {
        let end = body("0");
        let end = end.split_once("return 0;").unwrap().1.to_owned();
        format!(
            "let c = new Box(); let d = new Box(); let int n = 2; val v = borrow! c; \
             return {call}; {end}"
        )
    };
    let over = named("two(d, if n > 1 then show(v) else eat(take! c) fi)");
    let used = named("two(v, if n > 1 then show(v) else eat(take! c) fi)");
    let ends = records_of("main", &[&over, &used]);
    assert!(ends[0].contains("\"verdict\":\"accept\""), "{}", ends[0]);
    assert!(ends[1].contains("\"code\":\"E_BORROW\""), "{}", ends[1]);
    let bodies = refused.iter().chain(&accepted).map(String::as_str);
    let records = records(&bodies.collect::<Vec<_>>());
    for record in &records[..refused.len()] {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
    }
    for record in &records[refused.len()..] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
}

#[test]
fn a_refused_arm_shows_the_loans_of_that_arm() {
    let records = records(&[
        // The loan ended before this arm, so the graph may not hold it.
        "let a = new Box(); val v = borrow! a; val s = 2; \
         let int n = match s over on 1 -> show(v) on _ -> eat(take! a) + show(a) end; return n;",
        // This loan is one of the arm itself, and the refusal is about it.
        "let a = new Box(); let int n = 0; \
         set n <- if n < 2 then val v = borrow! a; eat(take! a) + show(v) else 1 fi; return n;",
    ]);
    for (record, code) in records.iter().zip(["E_MOVED", "E_BORROW"]) {
        assert!(record.contains(&format!("\"code\":\"{code}\"")), "{record}");
    }
    // Where the loan ends, before the move in the first graph and after it in the second.
    for (record, before) in records.iter().zip([true, false]) {
        let arm = blocks(record)
            .find(|block| block.contains("\"op\":\"Move\""))
            .unwrap_or_else(|| panic!("no move: {record}"));
        let (moved, ended) = (arm.find("\"Move\""), arm.find("\"EndBorrow\""));
        assert_eq!(ended < moved, before, "{record}");
    }
}

#[test]
fn a_try_value_has_a_graph() {
    let accepted = [
        "let a = new Box(); let int n = try eat(take! a) catch (e) 1 end; return n;",
        "let Box c = try let b = new Box(); eat(take! b); new Box() catch (e) new Box() end; return show(c);",
        // The loan is over when the value is there.
        "let mut a = new Box(); val v = borrow! a; let int n = try show(v) catch (e) 1 end; return n + a.grow();",
        "let a = new Box(); return try show(a) catch (e) eat(take! a) end;",
    ];
    for record in records(&accepted) {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
        assert!(record.contains("\"mir\":"), "no graph: {record}");
    }
    let refused = [
        // The body may fail after it gave up the owner.
        "let a = new Box(); let int n = try eat(take! a) catch (e) show(a) end; return n;",
        "let a = new Box(); let int n = try eat(take! a) catch (e) 1 end; return n + show(a);",
        "let a = new Box(); let int n = try show(a) catch (e) eat(take! a) end; return n + show(a);",
    ];
    for record in records(&refused) {
        assert!(record.contains("\"code\":\"E_MOVED\""), "{record}");
        assert!(operations(&record).concat().contains(&"Move"), "{record}");
    }
    for record in records(&[
        "let a = new Box(); val v = borrow! a; let int n = try eat(take! a) catch (e) 1 end; return n + show(v);",
        "let a = new Box(); val v = borrow! a; let int n = try eat(take! a) catch (e) show(v) end; return n;",
    ]) {
        assert!(record.contains("\"code\":\"E_BORROW\""), "{record}");
    }
}

#[test]
fn a_for_goes_from_its_body_to_its_step() {
    let body = |inside: &str| {
        format!(
            "let a = new Box(); let int n = 0; \
             for (let int i = 0; i < 3; set i <- i + show(a)) {{ {inside} }} return n;"
        )
    };
    let sources = [
        body("set n <- n + 1;"),
        body("if n > 1 { continue; } set n <- n + 1;"),
        body("if n > 1 { eat(take! a); break; } set n <- n + 1;"),
        body("if n > 1 { eat(take! a); continue; } set n <- n + 1;"),
    ];
    let records = records(&sources.each_ref().map(String::as_str));
    for record in &records[..3] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
    assert!(
        records[3].contains("\"code\":\"E_MOVED\""),
        "{}",
        records[3]
    );
    for record in &records[..3] {
        // One step, which every way through the body reaches.
        let operations = operations(record).concat();
        let steps = operations.iter().filter(|op| **op == "Shared").count();
        assert_eq!(steps, 1, "{record}");
    }
}

#[test]
fn taken_plain_data_is_in_the_graph() {
    let records = records(&[
        "let string s = \"a\"; let string t = s; return s.length + t.length;",
        "let string s = \"a\"; let string t = take! s; return t.length;",
        "let string s = \"a\"; let string t = take! s; set s <- \"b\"; return s.length + t.length;",
        "let string s = \"a\"; let string t = take! s; return s.length + t.length;",
        "let string s = \"a\"; let int n = 0; \
         while n < 2 do let string t = take! s; set n <- n + t.length; done return n;",
    ]);
    for record in &records[..3] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
    for record in &records[3..] {
        assert!(record.contains("\"code\":\"E_MOVED\""), "{record}");
    }
    // Plain data that nothing takes is copied, and is no owner.
    assert!(!operations(&records[0]).concat().contains(&"Init"));
    for record in &records[1..] {
        assert!(operations(record).concat().contains(&"Move"), "{record}");
    }
    // The refused use reads what was moved.
    for record in &records[3..] {
        assert!(record.contains("\"op\":\"Read\""), "{record}");
    }
}

#[test]
fn a_method_may_have_arguments() {
    let records = records(&[
        "let mut a = new Box(); let int n = a.add(2); return n;",
        // The receiver is lent while the argument is computed.
        "let mut a = new Box(); let b = new Box(); return a.add(show(b));",
        "let mut a = new Box(); return a.add(eat(take! a));",
        "let a = new Box(); stdio.println(\"n = \" + to_string(show(a))); return 1;",
    ]);
    for (record, accepted) in records.iter().zip([true, true, false, true]) {
        let verdict = if accepted { "accept" } else { "reject" };
        assert!(
            record.contains(&format!("\"verdict\":\"{verdict}\"")),
            "{record}"
        );
        assert!(record.contains("\"mir\":"), "{record}");
    }
}

#[test]
fn an_array_is_replaced_once_in_each_round() {
    let record = &records(&["let Array<int> xs = [1]; let int n = 0; \
         while n < 3 do set xs <- [1, n]; set n <- n + 1; done return xs.size;"])[0];
    assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    // The array has one owner. The one that the new array is built in is no
    // local of the program.
    let operations = operations(record).concat();
    let count = |wanted: &str| operations.iter().filter(|op| **op == wanted).count();
    assert_eq!(count("Init"), 2, "{record}");
    assert_eq!(count("DropIfOwned"), 1, "{record}");
}

#[test]
fn arrays_are_lent_changed_and_walked_over() {
    let array = "let mut Array<Box> xs = [new Box()]; let int n = 0;";
    let good = [
        "let a = new Box(); xs.add(take! a); set n <- show(xs[1]);",
        "val v = borrow! xs[0]; set n <- show(v); xs.add(new Box());",
        "for (const x of xs) { set n <- n + show(x); } xs.add(new Box());",
        "let a = new Box(); for (const x of xs) { set n <- eat(take! a); break; }",
        "for (borrow! mut x of xs) { set n <- n + x.grow(); } set n <- n + show(xs[0]);",
        // The array of the inner loop has no name, and there is one in each round.
        "while n < 9 do for (const x of make(n)) { set n <- n + x; if n > 4 { break; } } done",
        "while n < 9 do try { for (const x of make(n)) { set n <- n + x; \
         if n > 4 { throw! new Error(\"e\"); } } } catch (e) { set n <- n + 1; } done",
    ];
    let bad = [
        (
            "E_MOVED",
            "let a = new Box(); xs.add(take! a); set n <- show(a);",
        ),
        (
            "E_BORROW",
            "val v = borrow! xs[0]; xs.add(new Box()); set n <- show(v);",
        ),
        ("E_BORROW", "for (const x of xs) { xs.add(new Box()); }"),
        (
            "E_BORROW",
            "let mut Array<int> ys = [1]; ys.add(count(take! ys));",
        ),
        (
            "E_MOVED",
            "let a = new Box(); for (const x of xs) { set n <- n + eat(take! a); }",
        ),
    ];
    let sources = good
        .into_iter()
        .chain(bad.map(|(_, body)| body))
        .map(|body| format!("{array} {body} return n;"))
        .collect::<Vec<_>>();
    let records = records(&sources.iter().map(String::as_str).collect::<Vec<_>>());
    for record in &records {
        assert!(record.contains("\"mir\":"), "{record}");
    }
    for record in &records[..good.len()] {
        assert!(record.contains("\"verdict\":\"accept\""), "{record}");
    }
    for (record, (code, _)) in records[good.len()..].iter().zip(bad) {
        assert!(record.contains(&format!("\"code\":\"{code}\"")), "{record}");
    }
}

#[test]
fn a_loan_that_one_path_ended_is_still_shown_on_the_other() {
    // The handler throws again for other failures, and that path needs `w` no more.
    let records = records(&[
        "let mut a = new Box(); val w = borrow! mut a; let int n = 0; \
         try { set n <- 2; } catch (Error e) { } finally { set a <- new Box(); } \
         return n + w.grow();",
    ]);
    assert!(
        records[0].contains("\"code\":\"E_BORROW\""),
        "{}",
        records[0]
    );
    // The write at the end is a conflict only if the loan is still there.
    let last = blocks(&records[0]).last().unwrap();
    let (write, end) = (last.find("\"DropIfOwned\""), last.find("\"EndBorrow\""));
    assert!(write.is_some() && write < end, "{}", records[0]);
}

#[test]
fn a_failure_that_leaves_an_argument_ends_the_loans_of_the_call() {
    // The handler does not take every failure. Another one leaves the function
    // while the call still has `a`.
    let records = records(&["let mut a = new Box(); let int n = 2; \
         return beside(a, try let mut Box b <- a; n catch (Error e) 1 end);"]);
    assert!(
        records[0].contains("\"verdict\":\"accept\""),
        "{}",
        records[0]
    );
    let returns = blocks(&records[0])
        .filter(|block| block.contains("\"Return\""))
        .collect::<Vec<_>>();
    assert_eq!(returns.len(), 2, "{}", records[0]);
    for block in returns {
        assert!(block.contains("\"EndBorrow\""), "{}", records[0]);
    }
}
