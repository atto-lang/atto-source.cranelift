//! What a program sees of a file with an event-sourced actor: a class that names one
//! actor, and makes commands for it and questions for its state (atto-spec architecture/actor-transactions-v1.md).
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const BANK: &str = r#"use namespace demo.bank;
define record Account as
  int balance;
end
define pub enum BankCommand { Open { owner: string, vip: bool }, Deposit { amount: int }, Close }
define enum BankEvent { Deposited { amount: int } }
define pub durable actor BankAccount implements EventSourced<Account, BankCommand, BankEvent> as
  state { let Account account = Account { balance: 0 }; }
  pure decide(Account account, BankCommand command): Result<Array<BankEvent>, string> {
    do match command over
      on BankCommand.Open { owner, vip } -> { return Ok([]); }
      on BankCommand.Deposit { amount } -> { return Ok([BankEvent.Deposited({ amount: amount })]); }
      on BankCommand.Close -> { return Err("no"); }
    end
  }
  pure apply_event(Account account, BankEvent event): Account {
    return match event over
      on BankEvent.Deposited { amount } -> Account { balance: account.balance + amount };
    end;
  }
end
"#;
const IMPORTS: &str = r#"import class BankAccount from "./bank.atto";
import enum BankCommand from "./bank.atto";
import module transaction from std.distributed.transaction;
"#;

/// Checks `main` with `bank` in the same package. Returns the errors.
fn check(bank: &str, imports: &str, main: &str) -> Result<(), String> {
    compile("check-nominal-source-v1", bank, imports, main).map(|_| ())
}

fn compile(mode: &str, bank: &str, imports: &str, main: &str) -> Result<Vec<u8>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder: PathBuf =
        std::env::temp_dir().join(format!("atto-actor-calls-{}-{id}", std::process::id()));
    std::fs::create_dir(&folder).expect("folder");
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).expect("write");
    write(
        ".ores.pkg.toml",
        "schema_version = \"1\"\n[package]\nname = \"bank\"\n",
    );
    write("bank.atto", bank);
    write(
        "main.atto",
        &format!("{imports}pub susp fnc main(): int {{ {main} }}\n"),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(folder.join("main.atto"))
        .output()
        .expect("run compiler");
    std::fs::remove_dir_all(&folder).expect("remove folder");
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    output
        .status
        .success()
        .then_some(output.stdout)
        .ok_or(errors)
}
fn refused(bank: &str, main: &str, message: &str) {
    let error = check(bank, IMPORTS, main).expect_err(main);
    assert!(error.contains(message), "{main}\n{error}");
}

#[test]
fn a_program_names_actors_and_sends_commands() {
    let sent = r#"
        const alice = BankAccount.ref_for("alice");
        const bob = BankAccount.ref_for("bob");
        const opened = await transaction.submit("open", alice.command(BankCommand.Open({ vip: true, owner: "Ann" })));
        const result = await transaction.commit("transfer-17", [
          alice.command(BankCommand.Close),
          bob.command(BankCommand.Deposit({ amount: 5 })),
        ]);
        return match result over
          on Committed -> 1,
          on Refused { refusals } -> refusals.get(0).index,
          on Conflict -> 2,
          on Fault { reason } -> reason.length,
          on Unavailable { reason } -> reason.length,
          on OutcomeUnknown -> 3
        end;"#;
    assert_eq!(check(BANK, IMPORTS, sent), Ok(()));
}

#[test]
fn commands_have_the_types_of_the_actor() {
    let send = |command: &str| {
        format!("const a = BankAccount.ref_for(\"a\").command({command}); return a.text.length;")
    };
    assert_eq!(check(BANK, IMPORTS, &send("BankCommand.Close")), Ok(()));
    refused(
        BANK,
        &send("BankCommand.Deposit({ amount: \"5\" })"),
        "expected Int, found Text",
    );
    refused(BANK, &send("BankCommand.Deposit"), "field count");
    refused(
        BANK,
        &send("BankCommand.Steal"),
        "unknown enum variant Steal",
    );
    refused(BANK, &send("5"), "");
}

/// The methods of the actor, its state and its events stay inside its file.
#[test]
fn only_the_actor_and_its_commands_are_visible() {
    refused(BANK, "return BankAccount.ref_for(\"a\").decide();", "");
    refused(
        BANK,
        "return BankAccount.ref_for(5).command(BankCommand.Close).text.length;",
        "",
    );
    let event = "import enum BankEvent from \"./bank.atto\";\n";
    assert!(check(BANK, event, "return 1;").is_err());
    for (from, to, message) in [
        ("define pub durable", "define durable", "BankAccount"),
        (
            "define pub enum BankCommand",
            "define enum BankCommand",
            "define pub enum BankCommand",
        ),
    ] {
        let hidden = BANK.replace(from, to);
        assert_ne!(hidden, BANK);
        refused(&hidden, "return 1;", message);
    }
}

#[test]
fn commands_that_are_plain_values() {
    for (stored, written) in [("int", "-5"), ("bool", "true"), ("string", "\"a:b\"")] {
        let bank = format!(
            "use namespace demo.plain;\ndefine pub durable actor Plain implements EventSourced<int, {stored}, int> as\n\
             state {{ let int total = 0; }}\n\
             pure decide(int total, {stored} command): Result<Array<int>, string> {{ return Ok([1]); }}\n\
             pure apply_event(int total, int event): int {{ return total + event; }}\nend\n"
        );
        let imports = "import class Plain from \"./bank.atto\";\n";
        let main = format!("return Plain.ref_for(\"a\").command({written}).text.length;");
        assert_eq!(check(&bank, imports, &main), Ok(()), "{stored}");
    }
}

const READ: &str = r#"
    const now = await transaction.read([BankAccount.ref_for("a").state(), BankAccount.ref_for("b").state()]);
    return match now over
      on Read { states } -> states.get(0).balance + states.get(1).balance,
      on Fault { reason } -> reason.length,
      on Unavailable { reason } -> reason.length
    end;"#;

#[test]
fn a_program_reads_a_state_that_is_public() {
    let both = BANK.replace("define record", "define pub record");
    assert_eq!(check(&both, IMPORTS, READ), Ok(()));
    assert_eq!(
        check(
            &both.replace("define pub record", "pub define record"),
            IMPORTS,
            READ
        ),
        Ok(())
    );
    refused(BANK, READ, "state");
    refused(&both, &READ.replace("(1).balance", "(1).wrong"), "wrong");
    // The program gets a copy, and cannot change it.
    let changed = READ.replace("return match now over", "do match now over on Read { states } -> { set states.get(0).balance <- 1; } on _ -> {} end\n    return match now over");
    assert_ne!(changed, READ);
    refused(&both, &changed, "");
}

#[test]
fn states_that_are_plain_values_or_enums() {
    for (state, first, used) in [
        ("int", "0", "states.get(0) + 1"),
        ("bool", "false", "if states.get(0) then 1 else 0 fi"),
        ("string", "\"\"", "states.get(0).length"),
        ("Door", "Door.Shut", "times(states.get(0))"),
    ] {
        let bank = format!(
            "use namespace demo.plain;\ndefine pub enum Door {{ Shut, Open {{ times: int, by: string, now: bool }} }}\n\
             define pub durable actor Plain implements EventSourced<{state}, int, int> as\n\
             state {{ let {state} now = {first}; }}\n\
             pure decide({state} now, int command): Result<Array<int>, string> {{ return Ok([1]); }}\n\
             pure apply_event({state} now, int event): {state} {{ return now; }}\nend\n"
        );
        let mut imports = "import class Plain from \"./bank.atto\";\nimport module transaction from std.distributed.transaction;\n".to_owned();
        if state == "Door" {
            imports += "import enum Door from \"./bank.atto\";\n\
                        fnc times(Door door): int { return match door over on Shut -> 0, on Open { times, by, now } -> times + by.length end; }\n";
        }
        let main = format!(
            "const now = await transaction.read([Plain.ref_for(\"a\").state()]);\n\
             do match now over on Read {{ states }} -> {{ return {used}; }} on _ -> {{ return 2; }} end"
        );
        assert_eq!(check(&bank, &imports, &main), Ok(()), "{state}");
    }
}

#[test]
fn a_mistake_in_the_actor_is_shown_with_its_file() {
    let wrong = BANK.replace("account.balance + amount", "account.wrong + amount");
    let error = check(&wrong, IMPORTS, "return 1;").expect_err("a mistake");
    assert!(
        error.contains("bank.atto: E_EVENT_SOURCED_ACTOR"),
        "{error}"
    );
}

/// The runtime of atto-source.llvm finds the actors in the object of the program.
#[test]
fn the_object_of_a_program_has_its_actors() {
    let has = |object: &[u8], text: &str| {
        let text = text.as_bytes();
        object.windows(text.len()).any(|found| found == text)
    };
    let mode = "emit-hosted-nominal-object-v1";
    let sent = r#"const r = await transaction.submit("open", BankAccount.ref_for("a").command(BankCommand.Close)); return 1;"#;
    let object = compile(mode, BANK, IMPORTS, sent).unwrap();
    assert!(has(&object, "atto_event_sourced_programs_v1"));
    assert!(has(&object, "atto_actor0.atto_event_sourced_decide"));
    assert!(has(&object, "demo.bank"));
    let object = compile(mode, BANK, "", "return 1;").unwrap();
    assert!(!has(&object, "atto_event_sourced") && !has(&object, "demo.bank"));
    // Without an actor, there is nothing to send to, but the program still starts.
    let imports = "import module transaction from std.distributed.transaction;\n";
    let sent = r#"const r = await transaction.commit("a", []); return 1;"#;
    assert!(compile(mode, BANK, imports, sent).is_ok());
}

/// Only the library file can send the text of a command to the runtime.
#[test]
fn a_program_cannot_call_the_runtime_itself() {
    refused(
        BANK,
        "const r = trap! await host_actors.call(\"x\"); return 1;",
        "E_HOST_OPERATION",
    );
}
