use super::*;

/// A general actor with `state` (its fields, or a whole state block with hooks
/// after it) and `blocks`, and a program that starts it.
fn program(state: &str, blocks: &str) -> String {
    let state = if state.starts_with("state {") {
        state.to_owned()
    } else {
        format!("state {{ {state} }}")
    };
    format!(
        r#"
        define enum Mode {{ Idle, Busy }}
        define enum Shape {{ Dot, Named {{ name: String, size: int }} }}
        define enum Link {{ Nobody, To {{ sink: ActorRef<Sink>, tries: int }} }}
        define class Spot as
          pub let int x; pub let String name;
          constructor(int x) {{ self.x = x; self.name = ""; }}
        end
        define inverted class Row as
          pub let int id; pub let String name;
          pub constructor(int id) {{ self.id = id; self.name = ""; }}
        end
        define actor Sink as
          receive(ActorMail<int> mail): void {{ return; }}
        end
        define actor Store as
          {state}
          {blocks}
          receive(ActorMail<String> mail): void using state.read, state.write {{ return; }}
        end
        susp fnc later(int value): int {{ await process.sleep_async(1); return value; }}
        susp fnc ready(): bool {{ return true; }}
        pub fnc main(): int {{ return 0; }}
        "#
    )
}
const STATE: &str = r#"let String label = "none"; let int total = 0; let bool open = true;"#;

fn accepted(state: &str, blocks: &str) -> Program {
    parse(&program(state, blocks), &[]).unwrap_or_else(|failure| panic!("{blocks}: {failure}"))
}
fn refused(state: &str, blocks: &str, expected: &str) {
    match check(&program(state, blocks), &[]) {
        Ok(()) => panic!("accepted: {blocks}"),
        Err(failure) => assert!(failure.contains(expected), "{blocks}: {failure}"),
    }
}
/// The cells the only block of `Store` writes, in order, each with the cell it
/// copies when it does nothing else.
fn cells(program: &Program) -> Vec<(usize, Option<usize>)> {
    fn write(value: &Value, cells: &mut Vec<(usize, Option<usize>)>) {
        match value {
            Value::Cli(CliOp::MailStateSet(to), values) => cells.push((
                *to,
                match values.as_slice() {
                    [Value::Cli(CliOp::MailStateGet(from), _)] => Some(*from),
                    _ => None,
                },
            )),
            Value::Block(code, last) => {
                statements(code, cells);
                write(last, cells);
            }
            _ => {}
        }
    }
    fn statements(code: &[Instruction], cells: &mut Vec<(usize, Option<usize>)>) {
        for statement in code {
            if let Instruction::Eval(value) = statement {
                write(value, cells);
            }
        }
    }
    let block = &program.mail_actors[1].migrations[0];
    let mut cells = Vec::new();
    statements(&program.tasks[block.task].function.body, &mut cells);
    cells
}

#[test]
fn a_block_reads_the_header_and_writes_every_field() {
    let program = accepted(
        STATE,
        r#"upgrade from (int count, String title, bool open) as |old, s| -> {
             s.label = old.title + "!";
             s.total = if old.open then Integer.div_trunc(old.count, 2) else -old.count fi;
           }"#,
    );
    let store = &program.mail_actors[1];
    let block = &store.migrations[0];
    assert!(!block.reverse);
    let texts: Vec<_> = block.fields.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(texts, ["count:int", "title:String", "open:bool"]);
    let texts: Vec<_> = store.fields.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(texts, ["label:String", "total:int", "open:bool"]);
    assert_eq!(cells(&program), [(0, None), (1, None), (2, Some(2))]);
    assert!(program.mail_actors[0].migrations.is_empty());
}

#[test]
fn a_downgrade_writes_the_header() {
    let program = accepted(
        STATE,
        r#"downgrade to (bool open, String title) as |cur, s| -> {
             s.title = cur.label;
             drop! cur.total;
           }"#,
    );
    assert!(program.mail_actors[1].migrations[0].reverse);
    // The title is cell 1 of the header, and `open` is carried to cell 0.
    assert_eq!(cells(&program), [(1, None), (0, Some(2))]);
}

#[test]
fn enum_state_moves_with_all_its_cells() {
    let program = accepted(
        "state { let Mode mode = Mode.Idle; let Shape shape = Shape.Dot; let ActorRef<Sink> sink; }
         init(ActorRef<Sink> to): void using state.write {
           self.handle_state(critical-write |s| -> { s.sink = to; }); return;
         }",
        r#"upgrade from (int size, Shape shape, bool busy, ActorRef<Sink> sink) as |old, s| -> {
             s.mode = if old.busy then Mode.Busy else Mode.Idle fi;
             drop! old.size;
           }
           upgrade from (Mode mode, String name, ActorRef<Sink> sink) as |old, s| -> {
             s.shape = Shape.Named { name: old.name, size: match old.mode over on Mode.Idle -> 0, on Mode.Busy -> 1 end };
           }"#,
    );
    // `shape` starts at cell 1 in both versions; it holds a tag and two parts.
    let carried = [(1, Some(1)), (2, Some(2)), (3, Some(3)), (4, Some(5))];
    assert_eq!(cells(&program), [&[(0, None)], carried.as_slice()].concat());
    assert_eq!(program.mail_actors[1].migrations.len(), 2);
}

/// The enum is a tag, an actor number and a count.
#[test]
fn an_actor_ref_moves_into_an_enum_and_between_enums() {
    let program = accepted(
        "let Link link = Link.Nobody;",
        r#"upgrade from (ActorRef<Sink> sink, int tries) as |old, s| -> {
             s.link = Link.To { sink: old.sink, tries: old.tries };
           }"#,
    );
    let written: Vec<_> = cells(&program).iter().map(|cell| cell.0).collect();
    assert_eq!(written, [0, 1, 2]);
    let program = accepted(
        "let Link link = Link.Nobody; let int tries = 0;",
        r#"upgrade from (Link link) as |old, s| -> {
             s.tries = match old.link over on Link.Nobody -> 0, on Link.To { sink, tries } -> tries end;
           }"#,
    );
    // The tag, the actor and the count are carried as they are.
    let carried = [(0, Some(0)), (1, Some(1)), (2, Some(2))];
    assert_eq!(cells(&program), [&[(3, None)], carried.as_slice()].concat());
}

/// An `Option` is carried as it is, made from a value, and taken apart.
#[test]
fn an_option_moves_with_the_cells_of_its_value() {
    let held =
        "let Option<int> held = None; let Option<ActorRef<Sink>> sink = None; let int total = 0;";
    let program = accepted(
        held,
        r#"upgrade from (int total, Option<ActorRef<Sink>> sink, int count) as |old, s| -> { s.held = Some(old.count); }"#,
    );
    let all = cells(&program);
    // `held` is written in cells 0 and 1; the other fields are carried.
    assert_eq!(
        &all[all.len() - 3..],
        &[(2, Some(1)), (3, Some(2)), (4, Some(0))]
    );
    accepted(
        held,
        r#"upgrade from (Option<int> held, ActorRef<Sink> sink) as |old, s| -> {
             s.held = None;
             s.sink = Some(old.sink);
             s.total = match old.held over on Some(v) -> v, on None -> 0 end;
           }"#,
    );
    refused(
        held,
        "upgrade from (int count) as |old, s| -> { s.held = Some(later(old.count)); s.sink = None; }",
        "E_UPGRADE_MIGRATE_IMPURE",
    );
}

/// An object is carried with the cells of its fields, and a block can read them.
#[test]
fn an_object_moves_with_the_cells_of_its_fields() {
    let held = "let Spot at = new Spot(1); let int total = 0;";
    let program = accepted(
        held,
        "upgrade from (int count, Spot at) as |old, s| -> { s.total = old.count; }",
    );
    let all = cells(&program);
    // The block writes `total`, cell 2; `at` was in cells 1 and 2 and goes to 0 and 1.
    assert_eq!(all, [(2, None), (0, Some(1)), (1, Some(2))]);
    // Next to an array, which is one cell here: `kept` 2 to 0, `at` 0 and 1 to 1 and 2.
    let program = accepted(
        "let Array<int> kept = new Array<int>(); let Spot at = new Spot(1); let int total = 0;",
        "upgrade from (Spot at, Array<int> kept) as |old, s| -> { s.total = old.at.x; }",
    );
    let all = cells(&program);
    assert_eq!(all, [(3, None), (0, None), (1, Some(0)), (2, Some(1))]);
    accepted(
        held,
        "upgrade from (Spot place) as |old, s| -> { s.at = old.place; }",
    );
    accepted(
        "let int total = 0;",
        "upgrade from (Spot at) as |old, s| -> { s.total = old.at.x + old.at.x; }",
    );
    refused(
        "let int total = 0;",
        "upgrade from (Spot at) as |old, s| -> { s.total = 1; }",
        "E_UPGRADE_FIELD_UNDISPOSED",
    );
}

/// An array is carried whole, one cell for each column. Cells: `kept` is 0, `rows`
/// 1 and 2, `total` 3. A new array needs no write.
#[test]
fn an_array_moves_whole() {
    let state = "let Array<int> kept = new Array<int>(); let InvertedArray<Row> rows = new InvertedArray<Row>(); let int total = 0;";
    let moved = |program: &Program| -> Vec<(usize, i64)> {
        let block = &program.mail_actors[1].migrations[0];
        let code = &program.tasks[block.task].function.body;
        code.iter()
            .filter_map(|step| match step {
                Instruction::Eval(Value::Cli(CliOp::MailStateSet(to), values)) => {
                    match values.as_slice() {
                        [Value::Int(from)] => Some((*to, *from)),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect()
    };
    for (block, expected) in [
        // Carried, as it has the same name and type.
        (
            "upgrade from (int count, InvertedArray<Row> rows) as |old, s| -> { s.total = old.count; }",
            vec![(1, 1), (2, 2)],
        ),
        (
            "upgrade from (InvertedArray<Row> list, Array<int> kept) as |old, s| -> { s.rows = take! old.list; }",
            vec![(1, 0), (2, 1), (0, 2), (3, 0)],
        ),
        (
            "upgrade from (Array<int> a, int total) as |old, s| -> { s.kept = copy! old.a; drop! old.a; }",
            vec![(0, 0)],
        ),
        (
            "upgrade from (InvertedArray<Row> rows, Array<int> gone) as |old, s| -> { drop! old.gone; s.kept = new Array<int>(); s.total = 7; }",
            vec![(3, 7), (1, 0), (2, 1)],
        ),
        (
            "downgrade to (Array<int> log, int total) as |cur, s| -> { s.log = take! cur.kept; drop! cur.rows; }",
            vec![(0, 0)],
        ),
    ] {
        assert_eq!(moved(&accepted(state, block)), expected, "{block}");
    }
    for (header, body, expected) in [
        ("Array<int> a", "", "E_UPGRADE_FIELD_UNDISPOSED"),
        ("Array<int> a", "s.kept = old.a;", "write take! old.a"),
        (
            "Array<int> a",
            "s.kept = take! old.a; drop! old.a;",
            "after take!",
        ),
        (
            "Array<int> kept",
            "s.total = old.kept.size;",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            "Array<int> kept",
            "s.total = old.kept;",
            "only carry it whole",
        ),
        (
            "Array<int> a, Array<bool> b",
            "s.kept = take! old.b; drop! old.a;",
            "another type",
        ),
        (
            "Array<int> a",
            "s.kept = new Array<bool>(); drop! old.a;",
            "another type",
        ),
        (
            "Array<int> a",
            "s.kept = take! s.kept;",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            "Array<int> kept",
            "s.total = 1; s.kept = [1];",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
    ] {
        let block = format!("upgrade from ({header}) as |old, s| -> {{ {body} }}");
        refused(state, &block, expected);
    }
    // Two arrays must not become one.
    let two = "let Array<int> x = new Array<int>(); let Array<int> y = new Array<int>();";
    refused(
        two,
        "upgrade from (Array<int> a) as |old, s| -> { s.x = take! old.a; s.y = take! old.a; }",
        "E_UPGRADE_STATE_DUPLICATED",
    );
    // A start hook that uses a new array can give it elements.
    let filled = "state { let Array<int> x = new Array<int>(); let int total = 0; }
         on_start(): void using state.write { self.handle_state(critical-write |s| -> { s.x.add(1); }); return; }";
    let block = "upgrade from (int count) as |old, s| -> { s.total = old.count; }";
    refused(filled, block, "E_UPGRADE_FIELD_UNSOURCED");
    accepted(
        two,
        "upgrade from (int count) as |old, s| -> { drop! old.count; }",
    );
}

#[test]
fn a_literal_counts_only_while_no_start_hook_replaces_it() {
    let started = |body: &str| {
        format!(
            "state {{ let int total = 0; let int origin = -7; let bool open = true; let String label = \"a\"; }}
             on_start(): void using state.read, state.write {{ {body} return; }}
             private reset(): void using state.write {{
               self.handle_state(critical-write |s| -> {{ s.origin = 3; }}); return;
             }}"
        )
    };
    let defaults = |body: &str| -> Vec<_> {
        let program = accepted(&started(body), "");
        program.mail_actors[1]
            .fields
            .iter()
            .map(|field| field.default.clone())
            .collect()
    };
    let (word, text) = (
        |n| Some(MailDefault::Word(n)),
        MailDefault::Text("a".into()),
    );
    assert_eq!(defaults(""), [word(0), word(-7), word(1), Some(text)]);
    let guard = |body: &str| format!("self.handle_state(critical-write |s| -> {{ {body} }});");
    let conditional = guard("if s.open do s.origin = 1; fi");
    for body in [guard("s.origin = 1;"), conditional, "self.reset();".into()] {
        assert_eq!(defaults(&body)[1], None, "{body}");
        assert_eq!(defaults(&body)[0], word(0), "{body}");
        let block = "upgrade from (int total, bool open, String label) as |old, s| -> { }";
        refused(&started(&body), block, "E_UPGRADE_FIELD_UNSOURCED");
    }
}

#[test]
fn blocks_that_lose_invent_or_reuse_state_are_refused() {
    let full = "int count, String label, bool open";
    for (header, body, expected) in [
        (full, "", "E_UPGRADE_FIELD_UNDISPOSED"),
        (full, "s.total = 1;", "E_UPGRADE_FIELD_UNDISPOSED"),
        (
            full,
            "s.total = old.count; s.total = 1;",
            "E_UPGRADE_STATE_DUPLICATED",
        ),
        (
            full,
            "drop! old.count; s.total = old.count;",
            "E_UPGRADE_STATE_DUPLICATED",
        ),
        (full, "drop! old.count; drop! old.count;", "dropped twice"),
        (full, "s.total = old.missing;", "unknown actor field"),
        (full, "s.missing = old.count;", "unknown actor field"),
        (
            full,
            "s.total = s.total + old.count;",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = helper(old.count);",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = process.unix_ms();",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = old.label.length();",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (full, "s.total = self.total;", "E_UPGRADE_MIGRATE_IMPURE"),
        (full, "s.total = old;", "E_UPGRADE_MIGRATE_IMPURE"),
        // A block runs between two turns, so nothing in it may wait.
        (
            full,
            "s.total = await later(old.count);",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = if await ready() then old.count else 0 fi;",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "await process.sleep_async(1);",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "drop! old.count; await process.sleep_async(1);",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "process.stdout.write(\"x\");",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = old.count; return;",
            "E_UPGRADE_MIGRATE_IMPURE",
        ),
        (
            full,
            "s.total = old.label; drop! old.count;",
            "type mismatch",
        ),
        (full, "s.total = count;", "unbound name"),
        // Same name, other type: not carried.
        (
            "String total, String label, bool open",
            "drop! old.total;",
            "",
        ),
        (
            "String total, String label, bool open",
            "",
            "E_UPGRADE_FIELD_UNDISPOSED",
        ),
        ("int count, int count", "", "duplicate field"),
        ("bool open, int total, String label", "", "own fields"),
        (
            "int total, String label, Array<int> open",
            "",
            "E_UPGRADE_FIELD_UNDISPOSED",
        ),
    ] {
        let block = format!("upgrade from ({header}) as |old, s| -> {{ {body} }}");
        if expected.is_empty() {
            accepted(STATE, &block);
        } else {
            refused(STATE, &block, expected);
        }
    }
    let unsourced =
        "downgrade to (String label, int total, bool open, int extra) as |cur, s| -> { }";
    refused(STATE, unsourced, "E_UPGRADE_FIELD_UNSOURCED");
    let twice = "upgrade from (int a) as |old, s| -> { s.total = old.a; }
                 upgrade from (int a) as |old, s| -> { drop! old.a; }";
    refused(STATE, twice, "name the same fields");
    for binders in [
        "s, s",
        "total, s",
        "a, s",
        "old, Mode",
        "self, s",
        "old, Integer",
    ] {
        let block = format!("upgrade from (int a) as |{binders}| -> {{ }}");
        refused(STATE, &block, "need names of their own");
    }
}

#[test]
fn only_general_actors_take_blocks() {
    let source = r#"
        define actor Echo as
          state { let int count = 0; }
          upgrade from (int old_count) as |old, s| -> { s.count = old.old_count; }
          susp receive(ActorMail<String> mail): void {
            val request = http.claim(mail.value);
            await request.respond(200, "text/plain", "echo");
            return;
          }
        end"#;
    let failure = check(source, &[]).unwrap_err();
    assert!(failure.contains("only a general actor"), "{failure}");
}

#[test]
fn a_conditional_value_takes_every_head_and_needs_an_else() {
    let main = |body: &str| format!("pub fnc main(): int {{ {body} }}");
    for body in [
        "return if 1 < 2 then 3 else 4 fi;",
        "val x = ifnot 1 < 2 then 3 elif 2 < 1 then 5 else 4 fi; return x + 1;",
        "return 1 + unless true then 3 else (if false then 1 else 2 fi) fi;",
    ] {
        assert_eq!(check(&main(body), &[]), Ok(()), "{body}");
    }
    for body in [
        "return if 1 < 2 then 3 fi;",
        "return if 1 < 2 then 3 else true fi;",
        "return if 1 then 3 else 4 fi;",
        "if 1 < 2 then return 3; else return 4; fi",
    ] {
        assert!(check(&main(body), &[]).is_err(), "{body}");
    }
}

/// The runtime refuses an image whose fields do not add up to its cells.
#[test]
fn arrays_have_one_cell_per_column_and_start_empty() {
    let state = "let int total = 0;
        let Array<bool> open = new Array<bool>();
        let InvertedArray<Item> items = new InvertedArray<Item>();";
    let item = "define inverted class Item as
        pub let int n; pub let bool sold; pub let int price;
        pub constructor(int n) { self.n = n; self.sold = false; self.price = 0; }
        end\n";
    let source = item.to_string() + &program(state, "");
    let actor = &parse(&source, &[]).unwrap().mail_actors[1];
    let cells: Vec<_> = actor.fields.iter().map(|field| field.cells).collect();
    assert_eq!(cells, [1, 1, 3]);
    assert_eq!(actor.state_kinds, [1, 4, 4, 4, 4]);
    let defaults: Vec<_> = actor.fields.iter().map(|field| &field.default).collect();
    let empty = Some(MailDefault::Empty);
    assert_eq!(defaults, [&Some(MailDefault::Word(0)), &empty, &empty]);
}
