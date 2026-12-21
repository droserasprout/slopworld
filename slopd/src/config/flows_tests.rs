use super::*;
use crate::config::ProjectCfg;

#[test]
fn flow_names_are_file_stems_that_do_not_name_tests() {
    for name in ["deliver", "a", "0", "land-2", "x_y", "test"] {
        assert!(valid_flow_name(name), "{name}");
    }
    for name in [
        "", "Deliver", "-x", "_x", "a.b", "../x", "a/b", "x_test", "a b", "é",
    ] {
        assert!(!valid_flow_name(name), "{name}");
    }
}

#[test]
fn settings_round_trip_through_a_project_record() {
    let mut project = ProjectCfg::at("p", "/tmp");
    assert!(
        project.flow_approval,
        "agent flows need approval by default"
    );
    project.flow_approval = false;
    project.flows.insert(
        "deliver".into(),
        FlowSettingsCfg {
            mode: FlowMode::DryRun,
            owner: FlowOwner::Agent {
                id: "aaaaaaaaaaaaaaaa".into(),
                name: "alice".into(),
            },
            approved: true,
            needs_review: true,
            approval_request: Some(crate::config::ApprovalRequestCfg {
                decision: "0123456789abcdef".into(),
                hash: "h1".into(),
                mode: FlowMode::On,
            }),
        },
    );
    project
        .flows
        .insert("lib".into(), FlowSettingsCfg::default());
    let text = toml::to_string(&project).unwrap();
    let back: ProjectCfg = toml::from_str(&text).unwrap();
    assert_eq!(back.flows, project.flows);
    assert!(!back.flow_approval);

    // Defaults stay out of the document and come back.
    let plain: ProjectCfg =
        toml::from_str(&toml::to_string(&ProjectCfg::at("p", "/tmp")).unwrap()).unwrap();
    assert!(plain.flow_approval && plain.flows.is_empty());
    let terse: FlowSettingsCfg = toml::from_str("").unwrap();
    assert_eq!(terse, FlowSettingsCfg::default());
    toml::from_str::<FlowSettingsCfg>("mode = \"sometimes\"").unwrap_err();
    toml::from_str::<FlowSettingsCfg>("unknown = 1").unwrap_err();
}

#[test]
fn settings_name_flows_and_owners_well() {
    let mut project = ProjectCfg::at("p", "/tmp");
    project
        .flows
        .insert("ok".into(), FlowSettingsCfg::default());
    check_flow_settings(&project).unwrap();
    project
        .flows
        .insert("../x".into(), FlowSettingsCfg::default());
    check_flow_settings(&project).unwrap_err();
    project.flows.remove("../x");
    project.flows.insert(
        "asks-off".into(),
        FlowSettingsCfg {
            approval_request: Some(crate::config::ApprovalRequestCfg {
                decision: "0123456789abcdef".into(),
                hash: "h1".into(),
                mode: FlowMode::Off,
            }),
            ..FlowSettingsCfg::default()
        },
    );
    check_flow_settings(&project).unwrap_err();
    project.flows.remove("asks-off");
    project.flows.insert(
        "agentic".into(),
        FlowSettingsCfg {
            owner: FlowOwner::Agent {
                id: "not-an-id".into(),
                name: "alice".into(),
            },
            ..FlowSettingsCfg::default()
        },
    );
    check_flow_settings(&project).unwrap_err();
}
