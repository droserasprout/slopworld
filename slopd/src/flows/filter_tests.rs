//! Each trigger helper of the flow API, built by evaluating it as a flow would, against
//! matching and non-matching events.

use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::AstModule;

use super::*;
use crate::flows::api::decl::Trigger;
use crate::flows::api::{dialect, globals};
use crate::flows::events::{Actor, CardRef, Outbox};

/// The trigger a flow's expression (`card.moved(to="review")`) declares.
fn trigger(expression: &str) -> TriggerSpec {
    let ast = AstModule::parse("t.star", expression.to_owned(), &dialect()).unwrap();
    let globals = globals();
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        let value = eval.eval_module(ast, &globals).unwrap();
        starlark::values::ValueLike::downcast_ref::<Trigger>(value)
            .unwrap()
            .0
            .clone()
    })
}

fn event(kind: EventKind) -> WorkspaceEvent {
    WorkspaceEvent {
        outbox: kind.outbox(),
        seq: 1,
        project: "p".into(),
        actor: Actor::Host,
        cause: None,
        at_ms: 0,
        kind,
    }
}

fn card() -> CardRef {
    CardRef {
        id: "c".into(),
        key: "SW-1".into(),
        board: "p".into(),
    }
}

fn column(name: &str, role: Option<&str>) -> ColumnRef {
    ColumnRef {
        id: name.to_lowercase(),
        name: name.into(),
        role: role.map(Into::into),
        shadowed: None,
    }
}

fn moved(from: ColumnRef, to: ColumnRef) -> WorkspaceEvent {
    event(EventKind::CardMoved {
        card: card(),
        from,
        to,
    })
}

#[test]
fn card_moved_matches_destination_and_source_by_role_or_name() {
    let ready = || column("TODO", Some("ready"));
    let review = || column("Review", Some("review"));
    let qa = || column("QA", None);
    assert!(matches(&trigger("card.moved()"), &moved(ready(), review())));
    assert!(matches(
        &trigger("card.moved(to=\"review\")"),
        &moved(ready(), review())
    ));
    assert!(matches(
        &trigger("card.moved(to=\"qa\")"),
        &moved(ready(), qa())
    ));
    assert!(!matches(
        &trigger("card.moved(to=\"review\")"),
        &moved(ready(), qa())
    ));
    let both = trigger("card.moved(to=\"review\", source=\"ready\")");
    assert!(matches(&both, &moved(ready(), review())));
    assert!(!matches(&both, &moved(qa(), review())));
    // The filter names the column, not the card: another kind never matches.
    let created = event(EventKind::CardCreated {
        card: card(),
        column: review(),
    });
    assert!(!matches(&trigger("card.moved(to=\"review\")"), &created));
}

#[test]
fn card_created_assigned_labeled_and_commented() {
    let created = event(EventKind::CardCreated {
        card: card(),
        column: column("Backlog", Some("backlog")),
    });
    assert!(matches(&trigger("card.created()"), &created));
    assert!(matches(
        &trigger("card.created(column=\"backlog\")"),
        &created
    ));
    assert!(!matches(
        &trigger("card.created(column=\"ready\")"),
        &created
    ));

    let assigned = |to: Option<&str>| {
        event(EventKind::CardAssigned {
            card: card(),
            to: to.map(Into::into),
        })
    };
    assert!(matches(
        &trigger("card.assigned(to=\"host\")"),
        &assigned(Some("host"))
    ));
    assert!(!matches(
        &trigger("card.assigned(to=\"host\")"),
        &assigned(Some("slop-1"))
    ));
    assert!(!matches(
        &trigger("card.assigned(to=\"host\")"),
        &assigned(None)
    ));
    assert!(matches(&trigger("card.assigned()"), &assigned(None)));

    let labeled = |added: &[&str], removed: &[&str]| {
        event(EventKind::CardLabeled {
            card: card(),
            added: added.iter().map(|l| (*l).to_owned()).collect(),
            removed: removed.iter().map(|l| (*l).to_owned()).collect(),
        })
    };
    assert!(matches(
        &trigger("card.labeled(label=\"bug\")"),
        &labeled(&["Bug"], &[])
    ));
    // Removing a label is not labeling.
    assert!(!matches(
        &trigger("card.labeled(label=\"bug\")"),
        &labeled(&[], &["bug"])
    ));

    let commented = event(EventKind::CardCommented {
        card: card(),
        comment: 3,
    });
    assert!(matches(&trigger("card.commented()"), &commented));
}

#[test]
fn task_finished_and_sent() {
    let finished = |status: &str| {
        event(EventKind::TaskFinished {
            task: "t".into(),
            status: status.into(),
        })
    };
    assert!(matches(&trigger("task.finished()"), &finished("failed")));
    assert!(matches(
        &trigger("task.finished(status=\"done\")"),
        &finished("done")
    ));
    assert!(!matches(
        &trigger("task.finished(status=\"done\")"),
        &finished("failed")
    ));
    let sent = event(EventKind::TaskSent {
        task: "t".into(),
        from: "host".into(),
        to: "slop-1".into(),
    });
    assert!(matches(&trigger("task.sent(to=\"slop-1\")"), &sent));
    assert!(!matches(&trigger("task.sent(to=\"slop-2\")"), &sent));
}

#[test]
fn worktree_and_check_events() {
    let created = event(EventKind::WorktreeCreated {
        worktree: "w".into(),
        name: "feature".into(),
    });
    let removed = event(EventKind::WorktreeRemoved {
        worktree: "w".into(),
        name: "feature".into(),
    });
    let landed = event(EventKind::WorktreeLanded {
        worktree: "w".into(),
        target: "refs/heads/main".into(),
        tip: "abc".into(),
    });
    assert!(matches(&trigger("worktree.created()"), &created));
    assert!(matches(&trigger("worktree.removed()"), &removed));
    assert!(matches(&trigger("worktree.landed()"), &landed));
    assert!(!matches(&trigger("worktree.landed()"), &removed));

    let check = |passed: bool| {
        event(EventKind::CheckFinished {
            run: "r".into(),
            worktree: "w".into(),
            check: "client".into(),
            status: if passed { "passed" } else { "failed" }.into(),
            passed,
        })
    };
    assert!(matches(&trigger("checks.finished()"), &check(false)));
    assert!(matches(
        &trigger("checks.finished(passed=True)"),
        &check(true)
    ));
    assert!(!matches(
        &trigger("checks.finished(passed=True)"),
        &check(false)
    ));
}

#[test]
fn start_schedule_and_unknown_filters_match_nothing() {
    let any = moved(column("A", None), column("B", None));
    assert!(!matches(&trigger("start()"), &any));
    assert!(!matches(&trigger("schedule(every=\"1h\")"), &any));
    let unknown = TriggerSpec::Event {
        kind: "card.moved".into(),
        filter: [("priority".to_owned(), Json::from("high"))].into(),
    };
    assert!(!matches(&unknown, &any));
    assert_eq!(any.outbox, Outbox::Board);
}
