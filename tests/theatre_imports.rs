//! Exercise real package resolution and native execution, including the
//! deployment unit's transitive dependency on core.deploy_route.
#[path = "support/nominal_guest.rs"]
mod guest;

#[test]
fn cohort_import_preserves_restart_routing_across_rollout_and_rollback() {
    // Unmodified guest from atto-common-source tests/fixtures/guests/deployment.atto.
    // Its 3,000 deterministic steps compare each decision and the whole state.
    let source = concat!(
        "import class CohortRouting from actor.deployment;\n",
        include_str!("fixtures/deployment-guest-v1.atto")
    );
    assert_eq!(guest::run(source), Some(42));
}

#[test]
fn delivery_import_preserves_uncertainty_after_route_replacement() {
    let source = r#"
        import module delivery from core.distributed.delivery;
        pub fnc main(): int {
          if !delivery.route_accepts(3, 7, 4, 7) do return 1; fi
          if delivery.route_accepts(4, 7, 3, 7) do return 2; fi
          if delivery.route_accepts(4, 7, 4, 8) do return 3; fi
          val int lost = delivery.after_loss(1);
          if lost != 4 || delivery.may_write(lost, false, false) do return 4; fi
          if !delivery.may_write(lost, false, true) do return 5; fi
          if delivery.after_answer(1, 3, 2) != lost do return 6; fi
          if delivery.after_return(1, 2) != lost do return 7; fi
          if delivery.admit(true, 17, 17, true, true) != 1 do return 8; fi
          if delivery.admit(true, 17, 17, false, true) != 3 do return 9; fi
          if delivery.admit(false, 17, 18, true, false) != 4 do return 10; fi
          return 42;
        }
    "#;
    assert_eq!(guest::run(source), Some(42));
}
