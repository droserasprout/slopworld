use super::*;

/// Records appended events, or refuses them all.
#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<NewEvent>>,
    fail: bool,
}

impl EventSink for Recorder {
    fn append(&self, event: NewEvent) -> anyhow::Result<i64> {
        anyhow::ensure!(!self.fail, "event log unavailable");
        let mut events = self
            .events
            .lock()
            .map_err(|error| anyhow::anyhow!("recorder poisoned: {error}"))?;
        events.push(event);
        Ok(i64::try_from(events.len())?)
    }
}

impl Recorder {
    fn kinds(&self) -> Vec<&'static str> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.kind.name())
            .collect()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    store: DecisionStore,
    events: Arc<Recorder>,
}

fn fixture() -> Fixture {
    fixture_with(Recorder::default())
}

fn fixture_with(recorder: Recorder) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::flows::store::FILE_NAME);
    let events = Arc::new(recorder);
    Fixture {
        store: DecisionStore::new(path.clone(), events.clone()),
        path,
        events,
        _dir: dir,
    }
}

const NOW: u64 = 1_000_000;

/// What an expiry pass expired; it must not fail.
async fn expire(store: &DecisionStore, now: u64) -> Vec<Decision> {
    let committed = store.expire_due(now).await;
    committed.value.unwrap();
    committed.expired
}

fn agent() -> Actor {
    Actor::Agent {
        id: "state-a".into(),
        name: "alice".into(),
    }
}

fn choice(key: &str, comment: CommentRule) -> DecisionChoice {
    DecisionChoice {
        key: key.into(),
        label: String::new(),
        comment,
    }
}

fn ask(title: &str) -> AskRequest {
    AskRequest {
        project: "p1".into(),
        asker: agent(),
        run: None,
        idx: None,
        thread: None,
        title: title.into(),
        body: "Body *Markdown*".into(),
        about: vec![Reference {
            kind: RefKind::Card,
            id: "SW-1".into(),
            label: "Ship it".into(),
            card: String::new(),
        }],
        choices: vec![
            choice("land", CommentRule::None),
            choice("changes", CommentRule::Required),
        ],
        comment: CommentRule::None,
        items: Vec::new(),
        deadline_ms: None,
        default_choice: None,
    }
}

/// A run asking from a call site, as `ask.host` will.
fn run_ask(title: &str, run: &str) -> AskRequest {
    AskRequest {
        asker: Actor::Run {
            flow: "deliver".into(),
            run: run.into(),
        },
        run: Some(run.into()),
        idx: Some(4),
        thread: Some(format!("run:{run}:12")),
        ..ask(title)
    }
}

fn seed_run(path: &std::path::Path, run: &str) {
    let db = crate::flows::store::open(path).unwrap();
    db.execute(
        "INSERT OR IGNORE INTO sources VALUES ('h', 'p1', 'deliver.star', '', 0)",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO runs (id, project, flow, entry, inputs, trigger, owner, mode, status, started_ms, updated_ms)
         VALUES (?1, 'p1', 'deliver', 'h', '{}', '{}', '{}', 'on', 'needs_you', 0, 0)",
        [run],
    )
    .unwrap();
}

fn reply(choice: &str, comment: &str) -> Reply {
    Reply {
        choice: choice.into(),
        comment: comment.into(),
        items: Vec::new(),
    }
}

#[tokio::test]
async fn ask_then_answer_records_the_answer_once_and_appends_events() {
    let f = fixture();
    let asked = f.store.ask(ask("Deploy?"), NOW).await.value.unwrap();
    assert_eq!(asked.state, DecisionState::Open);
    assert_eq!(asked.thread, format!("ask:{}", asked.id));
    assert_eq!(
        asked.choices[0].label, "land",
        "an empty label takes the key"
    );
    assert_eq!(f.store.open_counter().load(Ordering::Acquire), 1);
    assert_eq!(f.store.open().await.unwrap(), vec![asked.clone()]);

    let answered = f
        .store
        .answer(&asked.id, reply("land", ""), NOW + 5)
        .await
        .value
        .unwrap();
    assert_eq!(answered.state, DecisionState::Answered);
    assert_eq!(
        answered.answer,
        Some(AnswerRecord {
            choice: "land".into(),
            comment: String::new(),
            items: Vec::new(),
            by: AnsweredBy::Host,
            at_ms: NOW + 5,
        })
    );
    assert!(f.store.open().await.unwrap().is_empty());
    assert_eq!(f.store.open_counter().load(Ordering::Acquire), 0);

    // The first answer wins; later ones are refused and change nothing.
    let again = f
        .store
        .answer(&asked.id, reply("changes", "no"), NOW + 9)
        .await
        .value;
    assert!(matches!(
        again,
        Err(DecisionError::Closed(DecisionState::Answered))
    ));
    assert_eq!(f.store.get(&asked.id).await.unwrap(), Some(answered));
    assert_eq!(
        f.events.kinds(),
        vec!["decision.asked", "decision.answered"]
    );
    let events = f.events.events.lock().unwrap();
    assert_eq!(events[0].actor, agent());
    assert_eq!(events[1].actor, Actor::Host);
    assert!(matches!(
        &events[1].kind,
        EventKind::DecisionAnswered { choice, by, .. } if choice == "land" && by == "host"
    ));
}

#[tokio::test]
async fn answers_follow_the_choices_and_their_comment_rules() {
    let f = fixture();
    let id = f.store.ask(ask("Deploy?"), NOW).await.value.unwrap().id;
    for (choice, comment, expected) in [
        ("ship", "", "not a choice"),
        ("changes", "  ", "needs a comment"),
        ("land", "why not", "takes no comment"),
        ("", "", "not a choice"),
    ] {
        let refused = f.store.answer(&id, reply(choice, comment), NOW).await.value;
        let Err(DecisionError::Invalid(message)) = refused else {
            panic!("{choice:?}/{comment:?} was not refused: {refused:?}");
        };
        assert!(message.contains(expected), "{message}");
    }
    let answered = f
        .store
        .answer(&id, reply("changes", " Fix the tests "), NOW)
        .await
        .value
        .unwrap();
    assert_eq!(answered.answer.unwrap().comment, "Fix the tests");

    // An open question takes a comment and no choice.
    let open = AskRequest {
        choices: Vec::new(),
        comment: CommentRule::Required,
        ..ask("What next?")
    };
    let id = f.store.ask(open, NOW).await.value.unwrap().id;
    assert!(matches!(
        f.store.answer(&id, reply("land", "x"), NOW).await.value,
        Err(DecisionError::Invalid(_))
    ));
    assert!(matches!(
        f.store.answer(&id, reply("", ""), NOW).await.value,
        Err(DecisionError::Invalid(_))
    ));
    let answered = f
        .store
        .answer(&id, reply("", "Rebase first"), NOW)
        .await
        .value
        .unwrap();
    assert_eq!(answered.answer.unwrap().choice, "");
    assert!(matches!(
        f.store
            .answer("0000000000000000", reply("", "x"), NOW)
            .await
            .value,
        Err(DecisionError::NotFound)
    ));
}

#[tokio::test]
async fn asks_are_validated_before_anything_is_written() {
    let f = fixture();
    let cases: Vec<(AskRequest, &str)> = vec![
        (
            AskRequest {
                deadline_ms: Some(NOW + 1000),
                default_choice: Some("ship".into()),
                ..ask("a")
            },
            "not one of the choices",
        ),
        (
            AskRequest {
                deadline_ms: Some(NOW + 1000),
                ..ask("a")
            },
            "needs a default",
        ),
        (
            AskRequest {
                default_choice: Some("land".into()),
                ..ask("a")
            },
            "needs a deadline",
        ),
        (
            AskRequest {
                deadline_ms: Some(NOW),
                default_choice: Some("land".into()),
                ..ask("a")
            },
            "already passed",
        ),
        (
            AskRequest {
                choices: Vec::new(),
                ..ask("a")
            },
            "open question",
        ),
        (
            AskRequest {
                comment: CommentRule::Optional,
                ..ask("a")
            },
            "each choice",
        ),
        (
            AskRequest {
                choices: vec![
                    choice("a", CommentRule::None),
                    choice(" a ", CommentRule::None),
                ],
                ..ask("a")
            },
            "given twice",
        ),
        (
            AskRequest {
                body: String::new(),
                ..ask(" ")
            },
            "title or a body",
        ),
        (
            AskRequest {
                run: Some("r1".into()),
                ..ask("a")
            },
            "names a run",
        ),
    ];
    for (request, expected) in cases {
        let Err(DecisionError::Invalid(message)) = f.store.ask(request, NOW).await.value else {
            panic!("ask expecting `{expected}` was accepted");
        };
        assert!(message.contains(expected), "{message} lacks {expected}");
    }
    assert!(f.store.recent().await.unwrap().is_empty());
    assert!(f.events.kinds().is_empty());

    // A missing title comes from the body's first line.
    let titled = f
        .store
        .ask(
            AskRequest {
                body: "\n## Land the branch?\nDetails".into(),
                ..ask("")
            },
            NOW,
        )
        .await
        .value
        .unwrap();
    assert_eq!(titled.title, "Land the branch?");
}

#[tokio::test]
async fn deadlines_expire_to_the_default_and_idle_ticks_skip_the_database() {
    let f = fixture();
    // Before the connection has read the table the tick must look.
    assert!(expire(&f.store, NOW).await.is_empty());
    assert_eq!(f.store.next_deadline.load(Ordering::Acquire), NO_DEADLINE);

    let timed = AskRequest {
        deadline_ms: Some(NOW + 1000),
        default_choice: Some("land".into()),
        ..ask("Deploy?")
    };
    let id = f.store.ask(timed, NOW).await.value.unwrap().id;
    let later = AskRequest {
        deadline_ms: Some(NOW + 5000),
        default_choice: Some("changes".into()),
        ..ask("Later")
    };
    let later = f.store.ask(later, NOW).await.value.unwrap().id;
    assert_eq!(f.store.next_deadline.load(Ordering::Acquire), NOW + 1000);

    assert!(expire(&f.store, NOW + 999).await.is_empty());
    let expired = expire(&f.store, NOW + 1500).await;
    assert_eq!(expired.len(), 1);
    let decision = &expired[0];
    assert_eq!(decision.id, id);
    assert_eq!(decision.state, DecisionState::Expired);
    assert_eq!(
        decision.answer,
        Some(AnswerRecord {
            choice: "land".into(),
            comment: String::new(),
            items: Vec::new(),
            by: AnsweredBy::Deadline,
            at_ms: NOW + 1000,
        })
    );
    assert_eq!(f.store.next_deadline.load(Ordering::Acquire), NOW + 5000);
    // Expired is closed: answering it is a conflict.
    assert!(matches!(
        f.store
            .answer(&id, reply("land", ""), NOW + 2000)
            .await
            .value,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    // Answering the other clears the deadline, so later ticks stay idle.
    f.store
        .answer(&later, reply("land", ""), NOW + 2000)
        .await
        .value
        .unwrap();
    assert_eq!(f.store.next_deadline.load(Ordering::Acquire), NO_DEADLINE);
    assert!(expire(&f.store, NOW + 10_000).await.is_empty());
    let events = f.events.events.lock().unwrap();
    assert!(events.iter().any(|event| matches!(
        (&event.actor, &event.kind),
        (Actor::Daemon, EventKind::DecisionAnswered { choice, by, .. }) if choice == "land" && by == "deadline"
    )));
}

#[tokio::test]
async fn deadlines_survive_a_restart() {
    let f = fixture();
    let timed = AskRequest {
        deadline_ms: Some(NOW + 1000),
        default_choice: Some("land".into()),
        ..ask("Deploy?")
    };
    f.store.ask(timed, NOW).await.value.unwrap();
    let reopened = DecisionStore::new(f.path.clone(), Arc::new(Recorder::default()));
    // Overdue while the daemon was down: the first tick expires it.
    let expired = expire(&reopened, NOW + 60_000).await;
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].answer.as_ref().unwrap().at_ms, NOW + 1000);
}

#[tokio::test]
async fn withdrawing_closes_once_and_a_cancelled_run_takes_its_questions() {
    let f = fixture();
    let id = f.store.ask(ask("Deploy?"), NOW).await.value.unwrap().id;
    let withdrawn = f.store.withdraw(&id, agent(), NOW).await.value.unwrap();
    assert_eq!(withdrawn.state, DecisionState::Withdrawn);
    assert_eq!(withdrawn.answer, None);
    assert!(matches!(
        f.store.withdraw(&id, agent(), NOW).await.value,
        Err(DecisionError::Closed(DecisionState::Withdrawn))
    ));
    assert!(matches!(
        f.store.answer(&id, reply("land", ""), NOW).await.value,
        Err(DecisionError::Closed(DecisionState::Withdrawn))
    ));

    seed_run(&f.path, "r1");
    seed_run(&f.path, "r2");
    let first = f
        .store
        .ask(run_ask("Deploy?", "r1"), NOW)
        .await
        .value
        .unwrap();
    let other = f
        .store
        .ask(run_ask("Deploy?", "r2"), NOW)
        .await
        .value
        .unwrap();
    let cancelled = f
        .store
        .withdraw_for_run("r1", Actor::Daemon, NOW)
        .await
        .value
        .unwrap();
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].id, first.id);
    // Repeated cleanup finds nothing more to withdraw.
    assert!(
        f.store
            .withdraw_for_run("r1", Actor::Daemon, NOW)
            .await
            .value
            .unwrap()
            .is_empty()
    );
    let open: Vec<String> = f
        .store
        .open()
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(open, vec![other.id]);
    assert_eq!(
        f.events.kinds(),
        vec![
            "decision.asked",
            "decision.withdrawn",
            "decision.asked",
            "decision.asked",
            "decision.withdrawn",
        ]
    );
    // The run's own asks name it as their cause.
    let events = f.events.events.lock().unwrap();
    assert_eq!(
        events[2].cause,
        Some(Cause {
            run: "r1".into(),
            flow: "deliver".into(),
        })
    );
    assert_eq!(events[4].cause, None, "the daemon withdrew it");
}

#[tokio::test]
async fn a_repeated_ask_folds_the_threads_earlier_answers_into_one_item() {
    let f = fixture();
    seed_run(&f.path, "r1");
    let first = f
        .store
        .ask(run_ask("Deploy?", "r1"), NOW)
        .await
        .value
        .unwrap();
    f.store
        .answer(&first.id, reply("changes", "Tests fail"), NOW + 1)
        .await
        .value
        .unwrap();
    // A withdrawn ask in the thread is not an earlier answer.
    let dropped = f
        .store
        .ask(run_ask("Deploy?", "r1"), NOW + 2)
        .await
        .value
        .unwrap();
    f.store
        .withdraw(&dropped.id, Actor::Daemon, NOW + 2)
        .await
        .value
        .unwrap();
    let second = f
        .store
        .ask(run_ask("Deploy?", "r1"), NOW + 3)
        .await
        .value
        .unwrap();
    f.store
        .answer(&second.id, reply("changes", "Still red"), NOW + 4)
        .await
        .value
        .unwrap();
    let third = f
        .store
        .ask(run_ask("Deploy?", "r1"), NOW + 5)
        .await
        .value
        .unwrap();
    // Another thread's ask is its own item.
    let elsewhere = f.store.ask(ask("Unrelated"), NOW + 6).await.value.unwrap();

    let open = f.store.open().await.unwrap();
    let ids: Vec<&str> = open.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![elsewhere.id.as_str(), third.id.as_str()],
        "newest first"
    );
    let earlier: Vec<(&str, &str)> = open[1]
        .earlier
        .iter()
        .map(|d| {
            let answer = d.answer.as_ref().unwrap();
            (d.id.as_str(), answer.comment.as_str())
        })
        .collect();
    assert_eq!(
        earlier,
        vec![
            (first.id.as_str(), "Tests fail"),
            (second.id.as_str(), "Still red")
        ]
    );
    assert!(open[0].earlier.is_empty());
    // An earlier ask does not see later ones.
    let read = f.store.get(&second.id).await.unwrap().unwrap();
    assert_eq!(read.earlier.len(), 1);
}

#[tokio::test]
async fn agents_list_only_their_own_decisions() {
    let f = fixture();
    let mine = f.store.ask(ask("Mine"), NOW).await.value.unwrap();
    let theirs = AskRequest {
        asker: Actor::Agent {
            id: "state-b".into(),
            name: "alice".into(),
        },
        ..ask("Theirs, same name")
    };
    let theirs = f.store.ask(theirs, NOW + 1).await.value.unwrap();
    let host = AskRequest {
        asker: Actor::Host,
        ..ask("The user's")
    };
    f.store.ask(host, NOW + 2).await.value.unwrap();

    let listed = f.store.asked_by_agent("state-a").await.unwrap();
    assert_eq!(listed, vec![mine.clone()]);
    assert!(mine.asked_by_agent("state-a"));
    assert!(!theirs.asked_by_agent("state-a"));
    assert_eq!(f.store.recent().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_failing_event_log_does_not_undo_the_change() {
    let f = fixture_with(Recorder {
        fail: true,
        ..Recorder::default()
    });
    let asked = f.store.ask(ask("Deploy?"), NOW).await.value.unwrap();
    assert_eq!(
        f.store.get(&asked.id).await.unwrap().unwrap().state,
        DecisionState::Open
    );
}

#[test]
fn references_parse_kind_and_id() {
    assert_eq!(
        Reference::parse("card:SW-1").unwrap(),
        Reference::new(RefKind::Card, "SW-1")
    );
    assert_eq!(
        Reference::parse(" worktree : abc ").unwrap(),
        Reference::new(RefKind::Worktree, "abc")
    );
    for bad in ["card", "card:", "agent:alice", ""] {
        assert!(
            matches!(Reference::parse(bad), Err(DecisionError::Invalid(_))),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn a_passed_deadline_beats_a_late_answer_or_withdrawal_without_a_tick() {
    let f = fixture();
    let timed = |title: &str| AskRequest {
        deadline_ms: Some(NOW + 1000),
        default_choice: Some("land".into()),
        ..ask(title)
    };
    let answered = f.store.ask(timed("Deploy?"), NOW).await.value.unwrap().id;
    let withdrawn = f.store.ask(timed("Merge?"), NOW).await.value.unwrap().id;

    // No maintenance tick ran: the answer's own transaction expires both first.
    let late = f
        .store
        .answer(&answered, reply("changes", "Too late"), NOW + 2000)
        .await;
    assert!(matches!(
        late.value,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    let expired: Vec<&str> = late.expired.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(expired, vec![answered.as_str(), withdrawn.as_str()]);
    let stored = f.store.get(&answered).await.unwrap().unwrap();
    assert_eq!(stored.state, DecisionState::Expired);
    assert_eq!(
        stored.answer.unwrap().choice,
        "land",
        "the default answered"
    );

    // Already expired by that write: a withdrawal finds it closed and expires nothing new.
    let late = f.store.withdraw(&withdrawn, agent(), NOW + 3000).await;
    assert!(matches!(
        late.value,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    assert!(late.expired.is_empty());

    // Withdrawing past the deadline expires instead.
    let third = f
        .store
        .ask(timed("Tag?"), NOW + 500)
        .await
        .value
        .unwrap()
        .id;
    let late = f.store.withdraw(&third, agent(), NOW + 1500).await;
    assert!(matches!(
        late.value,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    assert_eq!(late.expired.len(), 1);
    assert_eq!(f.store.open_counter().load(Ordering::Acquire), 0);
    assert_eq!(f.store.next_deadline.load(Ordering::Acquire), NO_DEADLINE);
}

#[tokio::test]
async fn every_open_decision_is_listed_however_many() {
    let f = fixture();
    for index in 0..201 {
        f.store
            .ask(ask(&format!("Question {index}")), NOW + index)
            .await
            .value
            .unwrap();
    }
    let open = f.store.open().await.unwrap();
    assert_eq!(open.len(), 201);
    assert_eq!(open[0].title, "Question 200");
    assert_eq!(open[200].title, "Question 0");
    assert_eq!(f.store.open_counter().load(Ordering::Acquire), 201);
    assert_eq!(f.store.recent().await.unwrap().len(), 201);
    assert_eq!(f.store.asked_by_agent("state-a").await.unwrap().len(), 201);
}

#[tokio::test]
async fn replay_pages_through_a_long_thread_without_folding_it() {
    let f = fixture();
    seed_run(&f.path, "r1");
    // One call site asked again and again: every answer is in the same thread.
    for step in 0..250_u64 {
        let asked = f
            .store
            .ask(run_ask("Deploy?", "r1"), NOW + step * 10)
            .await
            .value
            .unwrap();
        f.store
            .answer(&asked.id, reply("land", ""), NOW + step * 10 + 1)
            .await
            .value
            .unwrap();
    }
    let mut after = Some(0);
    let mut pages = Vec::new();
    let mut replayed = Vec::new();
    while let Some(cursor) = after {
        let (page, next) = f.store.answered_about_cards(cursor, 100).await.unwrap();
        pages.push(page.len());
        // Flat rows: replay never reads the thread behind each answer.
        assert!(page.iter().all(|decision| decision.earlier.is_empty()));
        replayed.extend(page.into_iter().map(|decision| decision.id));
        after = next;
    }
    assert_eq!(pages, vec![100, 100, 50]);
    replayed.dedup();
    assert_eq!(replayed.len(), 250);
}

#[tokio::test]
async fn a_run_s_ask_without_a_default_refuses_answers_past_its_deadline_and_expires_unanswered() {
    let f = fixture();
    seed_run(&f.path, "r1");
    seed_run(&f.path, "r2");
    // An agent's ask still needs a default with its deadline.
    let agent_ask = AskRequest {
        deadline_ms: Some(NOW + 1000),
        ..ask("Deploy?")
    };
    assert!(matches!(
        f.store.ask(agent_ask, NOW).await.value,
        Err(DecisionError::Invalid(_))
    ));
    let timed = |run: &str| AskRequest {
        deadline_ms: Some(NOW + 1000),
        ..run_ask("Deploy?", run)
    };
    let late = f.store.ask(timed("r1"), NOW).await.value.unwrap().id;
    let early = f.store.ask(timed("r2"), NOW).await.value.unwrap().id;

    // In time: answered, at its stored time.
    let answered = f
        .store
        .answer(&early, reply("land", ""), NOW + 999)
        .await
        .value
        .unwrap();
    assert_eq!(answered.answer.unwrap().at_ms, NOW + 999);
    // Past the deadline the same transition expires it first: the answer is refused.
    assert!(matches!(
        f.store
            .answer(&late, reply("land", ""), NOW + 1000)
            .await
            .value,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    let expired = f.store.get(&late).await.unwrap().unwrap();
    assert_eq!(expired.state, DecisionState::Expired);
    assert_eq!(expired.answer, None, "nothing answered it");
    assert!(
        f.events.kinds().contains(&"decision.withdrawn"),
        "{:?}",
        f.events.kinds()
    );
}

fn item(key: &str, checked: bool, input: CommentRule) -> DecisionItem {
    DecisionItem {
        key: key.into(),
        label: format!("Row {key}"),
        description: String::new(),
        checked,
        input,
    }
}

fn row(key: &str, checked: bool, text: &str) -> DecisionItemAnswer {
    DecisionItemAnswer {
        key: key.into(),
        checked,
        text: text.into(),
    }
}

/// `a` ticked with optional text, `b` cleared without text, `c` ticked needing text.
fn with_items(title: &str) -> AskRequest {
    AskRequest {
        items: vec![
            item("a", true, CommentRule::Optional),
            item("b", false, CommentRule::None),
            item("c", true, CommentRule::Required),
        ],
        ..ask(title)
    }
}

fn reply_items(choice: &str, items: Vec<DecisionItemAnswer>) -> Reply {
    Reply {
        items,
        ..reply(choice, "")
    }
}

#[tokio::test]
async fn an_answer_carries_every_item_in_the_asked_order_with_defaults_for_the_rest() {
    let f = fixture();
    let asked = f
        .store
        .ask(with_items("Clean up?"), NOW)
        .await
        .value
        .unwrap();
    assert_eq!(asked.items.len(), 3);
    assert_eq!(f.store.get(&asked.id).await.unwrap(), Some(asked.clone()));

    // Rows come in any order; `b` is left out and keeps its default.
    let answered = f
        .store
        .answer(
            &asked.id,
            reply_items(
                "land",
                vec![row(" c ", true, "  keep the log "), row("a", false, "")],
            ),
            NOW + 5,
        )
        .await
        .value
        .unwrap();
    assert_eq!(
        answered.answer.unwrap().items,
        vec![
            row("a", false, ""),
            row("b", false, ""),
            row("c", true, "keep the log"),
        ]
    );
}

#[tokio::test]
async fn item_replies_are_refused_when_unknown_repeated_or_missing_required_text() {
    let f = fixture();
    let asked = f
        .store
        .ask(with_items("Clean up?"), NOW)
        .await
        .value
        .unwrap();
    let refused = |items: Vec<DecisionItemAnswer>| {
        let store = f.store.clone();
        let id = asked.id.clone();
        async move {
            match store
                .answer(&id, reply_items("land", items), NOW + 1)
                .await
                .value
            {
                Err(DecisionError::Invalid(message)) => message,
                other => panic!("expected a refusal, got {other:?}"),
            }
        }
    };
    assert!(
        refused(vec![row("z", true, "")])
            .await
            .contains("`z` is not an item")
    );
    assert!(
        refused(vec![row("a", true, ""), row("a", false, "")])
            .await
            .contains("answered twice")
    );
    // `c` is ticked by default and requires text, so leaving it out is refused too.
    assert!(refused(Vec::new()).await.contains("`c` needs text"));
    assert!(
        refused(vec![row("b", true, "no")])
            .await
            .contains("takes no text")
    );
    assert!(
        refused(vec![row("c", true, &"x".repeat(MAX_ITEM_TEXT_BYTES + 1))])
            .await
            .contains("over")
    );
    // A cleared required row needs no text; the decision is still open after the refusals.
    let answered = f
        .store
        .answer(
            &asked.id,
            reply_items("land", vec![row("c", false, "")]),
            NOW + 2,
        )
        .await
        .value
        .unwrap();
    assert_eq!(answered.answer.unwrap().items[2], row("c", false, ""));

    // A decision without items refuses any row.
    let plain = f.store.ask(ask("Plain"), NOW).await.value.unwrap();
    assert!(matches!(
        f.store
            .answer(&plain.id, reply_items("land", vec![row("a", true, "")]), NOW + 3)
            .await
            .value,
        Err(DecisionError::Invalid(message)) if message.contains("no items")
    ));
}

#[tokio::test]
async fn items_are_validated_when_asked() {
    let f = fixture();
    let refused = |items: Vec<DecisionItem>| {
        let store = f.store.clone();
        async move {
            match store.ask(AskRequest { items, ..ask("Q") }, NOW).await.value {
                Err(DecisionError::Invalid(message)) => message,
                other => panic!("expected a refusal, got {other:?}"),
            }
        }
    };
    assert!(
        refused(vec![item(" ", true, CommentRule::None)])
            .await
            .contains("needs a key")
    );
    assert!(
        refused(vec![
            item("a", true, CommentRule::None),
            item(" a", false, CommentRule::None)
        ])
        .await
        .contains("given twice")
    );
    assert!(
        refused(
            (0..=MAX_ITEMS)
                .map(|n| item(&n.to_string(), true, CommentRule::None))
                .collect()
        )
        .await
        .contains("at most")
    );
    let long_label = DecisionItem {
        label: "l".repeat(MAX_ITEM_LABEL_CHARS + 1),
        ..item("a", true, CommentRule::None)
    };
    assert!(refused(vec![long_label]).await.contains("label"));
    let long_description = DecisionItem {
        description: "d".repeat(MAX_ITEM_DESCRIPTION_CHARS + 1),
        ..item("a", true, CommentRule::None)
    };
    assert!(
        refused(vec![long_description])
            .await
            .contains("description")
    );

    // Limits are inclusive, and an empty label takes the key.
    let fits = DecisionItem {
        label: " ".into(),
        description: "d".repeat(MAX_ITEM_DESCRIPTION_CHARS),
        ..item("a", true, CommentRule::None)
    };
    let asked = f
        .store
        .ask(
            AskRequest {
                items: vec![fits],
                ..ask("Q")
            },
            NOW,
        )
        .await
        .value
        .unwrap();
    assert_eq!(asked.items[0].label, "a");
}

#[tokio::test]
async fn a_deadline_s_default_answers_each_item_with_its_default_tick_and_no_text() {
    let f = fixture();
    let timed = AskRequest {
        deadline_ms: Some(NOW + 1000),
        default_choice: Some("land".into()),
        ..with_items("Clean up?")
    };
    let id = f.store.ask(timed, NOW).await.value.unwrap().id;
    let expired = expire(&f.store, NOW + 1000).await;
    assert_eq!(expired.len(), 1);
    let expected = vec![row("a", true, ""), row("b", false, ""), row("c", true, "")];
    assert_eq!(expired[0].answer.as_ref().unwrap().items, expected);
    // Read back from the row, not only from the expiry pass.
    let read = f.store.get(&id).await.unwrap().unwrap();
    assert_eq!(read.answer.unwrap().items, expected);
}
