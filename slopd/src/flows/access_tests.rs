use super::*;
use crate::config::ApprovalRequestCfg;

const PROJECT: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";

fn agent(access: ProjectScope) -> Caller {
    Caller::Agent(AgentCaller {
        identity: "aaaaaaaaaaaaaaaa".into(),
        name: "alice".into(),
        project: Some(PROJECT.into()),
        access,
    })
}

fn settings(mode: FlowMode, approval: FlowApproval) -> FlowSettingsCfg {
    FlowSettingsCfg {
        mode,
        approval,
        approval_request: None,
    }
}

/// `settings` with an open request to approve.
fn requested(settings: &FlowSettingsCfg) -> FlowSettingsCfg {
    FlowSettingsCfg {
        approval_request: Some(ApprovalRequestCfg {
            decision: "d1".into(),
            hash: "h1".into(),
            mode: FlowMode::On,
        }),
        ..settings.clone()
    }
}

const APPROVALS: [FlowApproval; 3] = [
    FlowApproval::NotRequired,
    FlowApproval::Pending,
    FlowApproval::Approved,
];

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
    assert_eq!(Caller::Host.may_change(OTHER), Ok(()));
}

#[test]
fn an_agent_reads_and_changes_the_flows_of_its_project_when_allowed() {
    let allowed = agent(ProjectScope::Project);
    assert_eq!(allowed.may_read(PROJECT), Ok(()));
    assert_eq!(allowed.may_change(PROJECT), Ok(()));
    let everywhere = agent(ProjectScope::All);
    assert_eq!(everywhere.may_read(OTHER), Ok(()));
    assert_eq!(everywhere.may_change(OTHER), Ok(()));
    let homeless = Caller::Agent(AgentCaller {
        identity: "aaaaaaaaaaaaaaaa".into(),
        name: "alice".into(),
        project: None,
        access: ProjectScope::Project,
    });
    for (caller, project) in [
        (&allowed, OTHER),
        (&homeless, PROJECT),
        (&agent(ProjectScope::Deny), PROJECT),
    ] {
        assert!(matches!(
            caller.may_read(project),
            Err(Refusal::Forbidden(_))
        ));
        assert!(matches!(
            caller.may_change(project),
            Err(Refusal::Forbidden(_))
        ));
    }
}

#[test]
fn an_agents_save_stops_the_flow_and_its_loaders_until_the_user_approves() {
    let agent = agent(ProjectScope::Project);
    let stopped = settings(FlowMode::Off, FlowApproval::Pending);
    assert_eq!(after_save(&agent, None, false), stopped, "a new flow");
    for approval in APPROVALS {
        for mode in [FlowMode::Off, FlowMode::DryRun, FlowMode::On] {
            let before = requested(&settings(mode, approval));
            assert_eq!(
                after_save(&agent, Some(&before), false),
                stopped,
                "{before:?}"
            );
            assert_eq!(
                after_loaded_save(&agent, &before, false),
                stopped,
                "{before:?}"
            );
        }
    }
}

#[test]
fn the_users_save_keeps_mode_and_approval() {
    assert_eq!(
        after_save(&Caller::Host, None, false),
        settings(FlowMode::Off, FlowApproval::NotRequired)
    );
    for approval in APPROVALS {
        let before = settings(FlowMode::DryRun, approval);
        assert_eq!(after_save(&Caller::Host, Some(&before), false), before);
        // An open request to approve named the version before: any save settles it.
        let open = requested(&before);
        assert_eq!(after_save(&Caller::Host, Some(&open), false), before);
        // A save of a file it loads leaves the flow alone.
        assert_eq!(after_loaded_save(&Caller::Host, &open, false), open);
        // Neither shows them an agent's code the flow now loads: that awaits their approval.
        let stopped = settings(FlowMode::Off, FlowApproval::Pending);
        assert_eq!(after_save(&Caller::Host, Some(&open), true), stopped);
        assert_eq!(after_loaded_save(&Caller::Host, &open, true), stopped);
    }
}

fn state(valid: bool) -> FlowState<'static> {
    FlowState {
        review_hash: "h1",
        valid,
        unparsed: None,
    }
}

fn change(mode: Option<FlowMode>, approved: Option<bool>, hash: Option<&str>) -> SettingsChange {
    SettingsChange {
        mode,
        approved,
        approved_hash: hash.map(str::to_owned),
    }
}

fn turn(mode: FlowMode) -> SettingsChange {
    change(Some(mode), None, None)
}

#[test]
fn only_the_user_approves_and_only_the_saved_version() {
    let pending = settings(FlowMode::Off, FlowApproval::Pending);
    let approve = |caller: &Caller, hash: Option<&str>| {
        change_settings(
            caller,
            &pending,
            state(true),
            &change(None, Some(true), hash),
        )
    };
    assert!(matches!(
        approve(&agent(ProjectScope::Project), Some("h1")),
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        approve(&Caller::Host, Some("h0")),
        Err(Refusal::Conflict(_))
    ));
    assert!(matches!(
        approve(&Caller::Host, None),
        Err(Refusal::Invalid(_))
    ));
    // Approving and turning on at once; it settles an open request.
    let approved = applied(change_settings(
        &Caller::Host,
        &requested(&pending),
        state(true),
        &change(Some(FlowMode::On), Some(true), Some("h1")),
    ));
    assert_eq!(approved, settings(FlowMode::On, FlowApproval::Approved));
}

#[test]
fn an_agent_turns_on_only_a_flow_the_user_approved() {
    let agent = agent(ProjectScope::Project);
    for mode in [FlowMode::On, FlowMode::DryRun] {
        for approval in [FlowApproval::NotRequired, FlowApproval::Pending] {
            let off = settings(FlowMode::Off, approval);
            assert_eq!(
                change_settings(&agent, &off, state(true), &turn(mode)),
                Ok(Settled::Ask(mode)),
                "{approval:?}"
            );
            // An invalid flow is refused before anyone is asked.
            assert!(matches!(
                change_settings(&agent, &off, state(false), &turn(mode)),
                Err(Refusal::Conflict(_))
            ));
        }
        let approved = settings(FlowMode::Off, FlowApproval::Approved);
        let on = applied(change_settings(&agent, &approved, state(true), &turn(mode)));
        assert_eq!(on, settings(mode, FlowApproval::Approved));
    }
    // On, but held since a file changed: the same request asks for the approval.
    let held = settings(FlowMode::On, FlowApproval::Pending);
    let again = |valid| change_settings(&agent, &held, state(valid), &turn(FlowMode::On));
    assert_eq!(again(true), Ok(Settled::Ask(FlowMode::On)));
    assert!(matches!(again(false), Err(Refusal::Conflict(_))));
    // One that already runs needs nobody.
    for approval in [FlowApproval::NotRequired, FlowApproval::Approved] {
        let on = settings(FlowMode::On, approval);
        let kept = applied(change_settings(
            &agent,
            &on,
            state(true),
            &turn(FlowMode::On),
        ));
        assert_eq!(kept, on);
    }
    // Turning off needs nobody, and settles an open request.
    for approval in APPROVALS {
        let running = requested(&settings(FlowMode::On, approval));
        let off = applied(change_settings(
            &agent,
            &running,
            state(true),
            &turn(FlowMode::Off),
        ));
        assert_eq!(off, settings(FlowMode::Off, approval));
    }
}

#[test]
fn the_user_dry_runs_an_unapproved_flow_but_approves_it_before_on() {
    let pending = settings(FlowMode::Off, FlowApproval::Pending);
    let turned = |mode| change_settings(&Caller::Host, &pending, state(true), &turn(mode));
    assert_eq!(
        applied(turned(FlowMode::DryRun)),
        settings(FlowMode::DryRun, FlowApproval::Pending)
    );
    assert!(matches!(turned(FlowMode::On), Err(Refusal::Conflict(_))));
    // Their own flow needs none.
    let own = applied(change_settings(
        &Caller::Host,
        &FlowSettingsCfg::default(),
        state(true),
        &turn(FlowMode::On),
    ));
    assert_eq!(own, settings(FlowMode::On, FlowApproval::NotRequired));
}

#[test]
fn invalid_flows_do_not_turn_on() {
    for mode in [FlowMode::On, FlowMode::DryRun] {
        let refused = change_settings(
            &Caller::Host,
            &FlowSettingsCfg::default(),
            state(false),
            &turn(mode),
        );
        assert!(matches!(refused, Err(Refusal::Conflict(_))), "{mode:?}");
    }
    // Turning off always works.
    let off = applied(change_settings(
        &Caller::Host,
        &settings(FlowMode::On, FlowApproval::NotRequired),
        state(false),
        &turn(FlowMode::Off),
    ));
    assert_eq!(off.mode, FlowMode::Off);
}

#[test]
fn revoking_approval_turns_the_flow_off() {
    let revoke = |approval| {
        applied(change_settings(
            &Caller::Host,
            &settings(FlowMode::On, approval),
            state(true),
            &change(None, Some(false), None),
        ))
    };
    assert_eq!(
        revoke(FlowApproval::Approved),
        settings(FlowMode::Off, FlowApproval::Pending)
    );
    // Nothing to take back from a flow only the user wrote.
    assert_eq!(
        revoke(FlowApproval::NotRequired),
        settings(FlowMode::On, FlowApproval::NotRequired)
    );
}

#[test]
fn a_runs_grant_is_its_projects_narrowed_by_the_flows_limits() {
    let grant = run_grant(&LimitsSpec::default());
    assert!(grant.host_commands.is_empty(), "undeclared: none");
    assert_eq!(grant.permissions.board_access, BoardAccess::Admin);
    assert_eq!(grant.permissions.land, ProjectScope::Project);
    assert_eq!(grant.permissions.worktrees, ProjectScope::Project);
    assert!(
        grant.permissions.sees_board(PROJECT, Some(PROJECT))
            && !grant.permissions.sees_board(OTHER, Some(PROJECT)),
        "its own project's board only"
    );

    let grant = run_grant(&LimitsSpec {
        host_commands: vec!["vm-live".into(), "rm".into()],
        board: Some("read".into()),
        ..LimitsSpec::default()
    });
    assert_eq!(grant.host_commands, ["vm-live", "rm"]);
    assert_eq!(grant.permissions.board_access, BoardAccess::Read);
    let unknown = run_grant(&LimitsSpec {
        board: Some("bogus".into()),
        ..LimitsSpec::default()
    });
    assert_eq!(unknown.permissions.board_access, BoardAccess::Off);
}
