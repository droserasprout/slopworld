use super::*;
use crate::config::ApprovalRequestCfg;

const PROJECT: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";
const ALICE: &str = "aaaaaaaaaaaaaaaa";
const BOB: &str = "bbbbbbbbbbbbbbbb";

fn agent(identity: &str, access: FlowAccess) -> Caller {
    Caller::Agent(AgentCaller {
        identity: identity.into(),
        name: if identity == ALICE { "alice" } else { "bob" }.into(),
        project: Some(PROJECT.into()),
        access,
    })
}

fn owned_by(identity: &str) -> FlowOwner {
    FlowOwner::Agent {
        id: identity.into(),
        name: "someone".into(),
    }
}

fn settings(mode: FlowMode, owner: FlowOwner, approved: bool) -> FlowSettingsCfg {
    FlowSettingsCfg {
        mode,
        owner,
        approved,
        needs_review: false,
        approval_request: None,
    }
}

/// The settings an accepted change commits.
fn applied(settled: Result<Settled, Refusal>) -> FlowSettingsCfg {
    match settled {
        Ok(Settled::Apply(next)) => next,
        other => panic!("expected settings to apply: {other:?}"),
    }
}

#[test]
fn the_user_reads_and_changes_every_flow() {
    assert_eq!(Caller::Host.may_read(OTHER), Ok(()));
    assert_eq!(Caller::Host.may_change(OTHER, None), Ok(()));
    assert_eq!(
        Caller::Host.may_change(PROJECT, Some(&owned_by(ALICE))),
        Ok(())
    );
}

#[test]
fn deny_reaches_nothing() {
    let denied = agent(ALICE, FlowAccess::Deny);
    assert!(matches!(
        denied.may_read(PROJECT),
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        denied.may_change(PROJECT, None),
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        denied.may_change(PROJECT, Some(&owned_by(ALICE))),
        Err(Refusal::Forbidden(_))
    ));
}

#[test]
fn own_reads_the_project_and_changes_only_its_flows() {
    let own = agent(ALICE, FlowAccess::Own);
    assert_eq!(own.may_read(PROJECT), Ok(()));
    assert_eq!(own.may_change(PROJECT, None), Ok(()), "creates");
    assert_eq!(own.may_change(PROJECT, Some(&owned_by(ALICE))), Ok(()));
    assert!(matches!(
        own.may_change(PROJECT, Some(&owned_by(BOB))),
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        own.may_change(PROJECT, Some(&FlowOwner::Host)),
        Err(Refusal::Forbidden(_))
    ));
}

#[test]
fn project_changes_every_flow_of_its_project_only() {
    let project = agent(ALICE, FlowAccess::Project);
    assert_eq!(project.may_change(PROJECT, Some(&owned_by(BOB))), Ok(()));
    assert_eq!(project.may_change(PROJECT, Some(&FlowOwner::Host)), Ok(()));
    assert!(matches!(
        project.may_read(OTHER),
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        project.may_change(OTHER, None),
        Err(Refusal::Forbidden(_))
    ));
    let homeless = Caller::Agent(AgentCaller {
        identity: ALICE.into(),
        name: "alice".into(),
        project: None,
        access: FlowAccess::Project,
    });
    assert!(matches!(
        homeless.may_read(PROJECT),
        Err(Refusal::Forbidden(_))
    ));
}

#[test]
fn new_flows_start_off_owned_by_their_writer() {
    let by_agent = after_save(&agent(ALICE, FlowAccess::Own), true, None, true, false);
    assert_eq!(
        by_agent,
        settings(FlowMode::Off, owned_by_named(ALICE, "alice"), false)
    );
    let by_user = after_save(&Caller::Host, true, None, true, false);
    assert_eq!(by_user, settings(FlowMode::Off, FlowOwner::Host, false));
}

fn owned_by_named(identity: &str, name: &str) -> FlowOwner {
    FlowOwner::Agent {
        id: identity.into(),
        name: name.into(),
    }
}

#[test]
fn an_agents_save_resets_approval_and_turns_an_approval_bound_flow_off() {
    let approved_on = settings(FlowMode::On, owned_by_named(ALICE, "alice"), true);
    let next = after_save(
        &agent(ALICE, FlowAccess::Own),
        true,
        Some(&approved_on),
        true,
        false,
    );
    assert!(!next.approved);
    assert_eq!(next.mode, FlowMode::Off);
    // A dry run of code nobody approved stops too; without required approval it goes on.
    let approved_dry = settings(FlowMode::DryRun, owned_by_named(ALICE, "alice"), true);
    let next = after_save(
        &agent(ALICE, FlowAccess::Own),
        true,
        Some(&approved_dry),
        true,
        false,
    );
    assert_eq!((next.mode, next.approved), (FlowMode::Off, false));
    let next = after_save(
        &agent(BOB, FlowAccess::Project),
        false,
        Some(&approved_dry),
        true,
        false,
    );
    assert_eq!(next.mode, FlowMode::DryRun);
    // Without required approval the owner's own flow stays on.
    let next = after_save(
        &agent(ALICE, FlowAccess::Own),
        false,
        Some(&approved_on),
        true,
        false,
    );
    assert_eq!(next.mode, FlowMode::On);
}

#[test]
fn an_agent_taking_over_anothers_flow_turns_it_off() {
    let users = settings(FlowMode::On, FlowOwner::Host, false);
    let next = after_save(
        &agent(BOB, FlowAccess::Project),
        false,
        Some(&users),
        true,
        false,
    );
    assert_eq!(next.owner, owned_by_named(BOB, "bob"));
    assert_eq!(
        next.mode,
        FlowMode::Off,
        "the user's permissions never run an agent's code"
    );
}

#[test]
fn the_users_save_keeps_owner_and_approval_unless_the_owner_is_gone() {
    let approved_on = settings(FlowMode::On, owned_by(ALICE), true);
    let next = after_save(&Caller::Host, true, Some(&approved_on), true, false);
    assert_eq!(next, approved_on);
    let next = after_save(&Caller::Host, true, Some(&approved_on), false, false);
    assert_eq!(next.owner, FlowOwner::Host);
    // An open request to approve named the version before: any save settles it.
    let requested = FlowSettingsCfg {
        approval_request: Some(ApprovalRequestCfg {
            decision: "d1".into(),
            hash: "h0".into(),
            mode: FlowMode::On,
        }),
        ..settings(FlowMode::Off, owned_by(ALICE), false)
    };
    let next = after_save(&Caller::Host, true, Some(&requested), true, false);
    assert_eq!(next.approval_request, None);
}

#[test]
fn an_agents_save_of_a_loaded_file_resets_its_loaders() {
    let approved_on = settings(FlowMode::On, owned_by(BOB), true);
    let next = after_loaded_save(&agent(ALICE, FlowAccess::Project), true, &approved_on);
    assert_eq!((next.mode, next.approved), (FlowMode::Off, false));
    let users = settings(FlowMode::On, FlowOwner::Host, false);
    let next = after_loaded_save(&agent(ALICE, FlowAccess::Project), true, &users);
    assert_eq!(
        next.mode,
        FlowMode::Off,
        "a user's flow loading an agent's code"
    );
    let own = settings(FlowMode::On, owned_by(ALICE), false);
    assert_eq!(
        after_loaded_save(&agent(ALICE, FlowAccess::Own), false, &own).mode,
        FlowMode::On
    );
    assert_eq!(
        after_loaded_save(&Caller::Host, true, &approved_on),
        approved_on
    );
}

#[test]
fn approval_states() {
    let agents = settings(FlowMode::Off, owned_by(ALICE), false);
    assert_eq!(approval_state(true, &agents), "pending");
    assert_eq!(approval_state(false, &agents), "not_required");
    assert_eq!(
        approval_state(
            true,
            &FlowSettingsCfg {
                approved: true,
                ..agents
            }
        ),
        "approved"
    );
    assert_eq!(
        approval_state(true, &FlowSettingsCfg::default()),
        "not_required"
    );
}

fn state(valid: bool) -> FlowState<'static> {
    FlowState {
        project_requires: true,
        review_hash: "h1",
        valid,
        owner_gone: false,
    }
}

fn change(mode: Option<FlowMode>, approved: Option<bool>, hash: Option<&str>) -> SettingsChange {
    SettingsChange {
        mode,
        approved,
        approved_hash: hash.map(str::to_owned),
    }
}

#[test]
fn only_the_user_approves_and_only_the_saved_version() {
    let pending = settings(FlowMode::Off, owned_by(ALICE), false);
    let refused = change_settings(
        &agent(ALICE, FlowAccess::Project),
        &pending,
        state(true),
        &change(None, Some(true), Some("h1")),
    );
    assert!(matches!(refused, Err(Refusal::Forbidden(_))));
    let stale = change_settings(
        &Caller::Host,
        &pending,
        state(true),
        &change(None, Some(true), Some("h0")),
    );
    assert!(matches!(stale, Err(Refusal::Conflict(_))));
    let unnamed = change_settings(
        &Caller::Host,
        &pending,
        state(true),
        &change(None, Some(true), None),
    );
    assert!(matches!(unnamed, Err(Refusal::Invalid(_))));
    // Approving and turning on at once; it settles an open request.
    let asked = FlowSettingsCfg {
        approval_request: Some(ApprovalRequestCfg {
            decision: "d1".into(),
            hash: "h1".into(),
            mode: FlowMode::On,
        }),
        ..pending
    };
    let approved = applied(change_settings(
        &Caller::Host,
        &asked,
        state(true),
        &change(Some(FlowMode::On), Some(true), Some("h1")),
    ));
    assert_eq!(approved.approval_request, None);
    assert_eq!((approved.mode, approved.approved), (FlowMode::On, true));
}

#[test]
fn agents_ask_the_user_to_turn_on_a_flow_needing_approval() {
    let pending = settings(FlowMode::Off, owned_by(ALICE), false);
    let own = agent(ALICE, FlowAccess::Own);
    for mode in [FlowMode::On, FlowMode::DryRun] {
        let asked = change_settings(&own, &pending, state(true), &change(Some(mode), None, None));
        assert_eq!(asked, Ok(Settled::Ask(mode)));
    }
    // An invalid flow is refused before anyone is asked.
    let invalid = change_settings(
        &own,
        &pending,
        state(false),
        &change(Some(FlowMode::On), None, None),
    );
    assert!(matches!(invalid, Err(Refusal::Conflict(_))));
    // Without required approval, its owner turns it on.
    let unbound = change_settings(
        &own,
        &pending,
        FlowState {
            project_requires: false,
            ..state(true)
        },
        &change(Some(FlowMode::On), None, None),
    );
    assert_eq!(applied(unbound).mode, FlowMode::On);
    // Once approved too.
    let approved = FlowSettingsCfg {
        approved: true,
        ..pending.clone()
    };
    let on = applied(change_settings(
        &own,
        &approved,
        state(true),
        &change(Some(FlowMode::On), None, None),
    ));
    assert_eq!(on.mode, FlowMode::On);
    // Turning off settles its own request.
    let requested = FlowSettingsCfg {
        approval_request: Some(ApprovalRequestCfg {
            decision: "d1".into(),
            hash: "h1".into(),
            mode: FlowMode::On,
        }),
        ..pending
    };
    let off = applied(change_settings(
        &own,
        &requested,
        state(true),
        &change(Some(FlowMode::Off), None, None),
    ));
    assert_eq!((off.mode, off.approval_request), (FlowMode::Off, None));
    // The user dry-runs an unapproved flow, but approves it before On.
    let users_dry = change_settings(
        &Caller::Host,
        &settings(FlowMode::Off, owned_by(ALICE), false),
        state(true),
        &change(Some(FlowMode::DryRun), None, None),
    );
    assert_eq!(applied(users_dry).mode, FlowMode::DryRun);
    let users_try = change_settings(
        &Caller::Host,
        &settings(FlowMode::Off, owned_by(ALICE), false),
        state(true),
        &change(Some(FlowMode::On), None, None),
    );
    assert!(matches!(users_try, Err(Refusal::Conflict(_))));
}

#[test]
fn invalid_or_orphaned_flows_do_not_turn_on() {
    let users = FlowSettingsCfg::default();
    for mode in [FlowMode::On, FlowMode::DryRun] {
        let refused = change_settings(
            &Caller::Host,
            &users,
            state(false),
            &change(Some(mode), None, None),
        );
        assert!(matches!(refused, Err(Refusal::Conflict(_))), "{mode:?}");
    }
    let orphan = FlowState {
        owner_gone: true,
        ..state(true)
    };
    let refused = change_settings(
        &Caller::Host,
        &settings(FlowMode::Off, owned_by(ALICE), true),
        orphan,
        &change(Some(FlowMode::DryRun), None, None),
    );
    assert!(matches!(refused, Err(Refusal::Conflict(_))));
    // Turning off always works.
    let on = settings(FlowMode::On, FlowOwner::Host, false);
    let off = applied(change_settings(
        &Caller::Host,
        &on,
        state(false),
        &change(Some(FlowMode::Off), None, None),
    ));
    assert_eq!(off.mode, FlowMode::Off);
}

#[test]
fn revoking_approval_turns_an_approval_bound_flow_off() {
    let on = settings(FlowMode::On, owned_by(ALICE), true);
    let revoked = applied(change_settings(
        &Caller::Host,
        &on,
        state(true),
        &change(None, Some(false), None),
    ));
    assert_eq!((revoked.mode, revoked.approved), (FlowMode::Off, false));
}

#[test]
fn a_runs_permissions_are_the_owners_narrowed_by_the_flows_limits() {
    let grant = Grant::host();
    let limits = LimitsSpec {
        host_commands: vec!["vm-live".into(), "rm".into()],
        board: Some("read".into()),
        ..LimitsSpec::default()
    };
    let permissions = grant.narrow(&limits);
    assert_eq!(
        permissions.host_commands,
        BTreeSet::from(["rm".to_owned(), "vm-live".to_owned()])
    );
    assert_eq!(permissions.board_access, BoardAccess::Read);
    assert!(
        permissions.land && permissions.worktrees,
        "the user's runs may land"
    );

    // Undeclared: nothing.
    let permissions = grant.narrow(&LimitsSpec::default());
    assert!(permissions.host_commands.is_empty());
    assert_eq!(permissions.board_access, BoardAccess::Admin);

    // An agent's grant is its own permissions; a limit never widens them, and its commands
    // are its own host_commands ∩ the declared ones.
    let agent = Grant::agent(
        AgentPermissions {
            board_access: BoardAccess::Read,
            host_commands: BTreeSet::from(["vm-live".to_owned(), "deploy".to_owned()]),
            ..AgentPermissions::default()
        },
        WorkerPolicy::default(),
    );
    let permissions = agent.narrow(&LimitsSpec {
        host_commands: vec!["vm-live".into(), "rm".into()],
        board: Some("write".into()),
        ..LimitsSpec::default()
    });
    assert_eq!(
        permissions.host_commands,
        BTreeSet::from(["vm-live".to_owned()])
    );
    assert_eq!(
        agent.missing_commands(&LimitsSpec {
            host_commands: vec!["vm-live".into(), "rm".into()],
            ..LimitsSpec::default()
        }),
        vec!["rm"]
    );
    assert_eq!(permissions.board_access, BoardAccess::Read);
    let permissions = agent.narrow(&LimitsSpec {
        board: Some("bogus".into()),
        ..LimitsSpec::default()
    });
    assert_eq!(permissions.board_access, BoardAccess::Off);
}

#[test]
fn an_agents_change_to_code_another_owners_flow_loads_needs_the_users_review() {
    let bob = agent(BOB, FlowAccess::Project);
    // The user's flow, in a project that asks no approval of agents' flows.
    let users = settings(FlowMode::DryRun, FlowOwner::Host, true);
    let next = after_loaded_save(&bob, false, &users);
    assert!(next.needs_review && !next.approved);
    assert_eq!(
        next.mode,
        FlowMode::Off,
        "the user's grant would run bob's code"
    );
    assert_eq!(approval_state(false, &next), "pending");
    // Another agent's flow too; the agent's own flow only loses its approval.
    let alices = settings(FlowMode::Off, owned_by(ALICE), true);
    assert!(after_loaded_save(&bob, false, &alices).needs_review);
    let bobs = settings(FlowMode::On, owned_by(BOB), true);
    let next = after_loaded_save(&bob, false, &bobs);
    assert_eq!(
        (next.needs_review, next.approved, next.mode),
        (false, false, FlowMode::On)
    );

    // Turning it on asks, even for the user, who approves first.
    let reviewing = after_loaded_save(&bob, false, &users);
    let unbound = FlowState {
        project_requires: false,
        ..state(true)
    };
    assert_eq!(
        change_settings(
            &bob,
            &reviewing,
            unbound,
            &change(Some(FlowMode::On), None, None)
        ),
        Ok(Settled::Ask(FlowMode::On))
    );
    assert!(matches!(
        change_settings(
            &Caller::Host,
            &reviewing,
            unbound,
            &change(Some(FlowMode::On), None, None)
        ),
        Err(Refusal::Conflict(_))
    ));
    let approved = applied(change_settings(
        &Caller::Host,
        &reviewing,
        unbound,
        &change(Some(FlowMode::On), Some(true), Some("h1")),
    ));
    assert_eq!(
        (approved.mode, approved.approved, approved.needs_review),
        (FlowMode::On, true, false)
    );

    // No save reviews it, the user's included: a save shows only the flow's own file.
    assert!(after_save(&Caller::Host, false, Some(&reviewing), true, false).needs_review);
    assert!(after_save(&bob, false, Some(&reviewing), true, false).needs_review);
}

#[test]
fn an_agent_asks_to_turn_on_a_flow_it_does_not_own() {
    let bob = agent(BOB, FlowAccess::Project);
    let unbound = FlowState {
        project_requires: false,
        ..state(true)
    };
    for owner in [FlowOwner::Host, owned_by(ALICE)] {
        let theirs = settings(FlowMode::Off, owner.clone(), false);
        for mode in [FlowMode::On, FlowMode::DryRun] {
            assert_eq!(
                change_settings(&bob, &theirs, unbound, &change(Some(mode), None, None)),
                Ok(Settled::Ask(mode)),
                "{owner:?} {mode:?}"
            );
        }
        // Approved by the user: it may.
        let approved = settings(FlowMode::Off, owner, true);
        let on = applied(change_settings(
            &bob,
            &approved,
            unbound,
            &change(Some(FlowMode::On), None, None),
        ));
        assert_eq!(on.mode, FlowMode::On);
        // Turning it off needs nobody.
        let running = settings(FlowMode::On, on.owner, false);
        let off = applied(change_settings(
            &bob,
            &running,
            unbound,
            &change(Some(FlowMode::Off), None, None),
        ));
        assert_eq!(off.mode, FlowMode::Off);
    }
    // Its own flow, where no approval is asked: no question.
    let own = settings(FlowMode::Off, owned_by(BOB), false);
    let on = applied(change_settings(
        &bob,
        &own,
        unbound,
        &change(Some(FlowMode::On), None, None),
    ));
    assert_eq!(on.mode, FlowMode::On);
}

#[test]
fn a_departed_agents_flow_the_user_takes_over_awaits_review_of_what_it_loads() {
    for approved in [false, true] {
        let left = settings(FlowMode::DryRun, owned_by(ALICE), approved);
        let next = after_save(&Caller::Host, false, Some(&left), false, true);
        assert_eq!(next.owner, FlowOwner::Host);
        assert_eq!((next.mode, next.needs_review), (FlowMode::Off, true));
        assert_eq!(approval_state(false, &next), "pending");
        // Loading nothing, the save showed the user everything it runs.
        let next = after_save(&Caller::Host, false, Some(&left), false, false);
        assert!(!next.needs_review);
    }
    // The owner still there, or the user's own flow: a save changes no owner.
    for (owner, exists) in [(owned_by(ALICE), true), (FlowOwner::Host, true)] {
        let kept = settings(FlowMode::On, owner, false);
        assert_eq!(
            after_save(&Caller::Host, false, Some(&kept), exists, true),
            kept
        );
    }
}
