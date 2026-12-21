use super::*;

fn commands(list: &[&str]) -> Vec<String> {
    list.iter().map(|command| (*command).to_owned()).collect()
}

#[test]
fn a_host_owned_flow_may_run_exactly_its_limits() {
    let limits = commands(&["vm-live", "deploy"]);
    assert_eq!(host_commands(&Actor::Host, &[], &limits), limits);
    assert!(host_commands(&Actor::Host, &commands(&["rm"]), &[]).is_empty());
}

#[test]
fn an_agent_owned_flow_may_run_its_owners_commands_within_its_limits() {
    let owner = Actor::Agent {
        id: "a1".to_owned(),
        name: "slop-1".to_owned(),
    };
    let granted = commands(&["vm-live", "status"]);
    assert_eq!(
        host_commands(&owner, &granted, &commands(&["vm-live", "deploy"])),
        ["vm-live"]
    );
    assert!(
        host_commands(&owner, &granted, &[]).is_empty(),
        "no limits, no commands"
    );
    assert!(host_commands(&owner, &[], &commands(&["vm-live"])).is_empty());
}
