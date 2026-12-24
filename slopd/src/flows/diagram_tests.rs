//! The diagram of the spec's Deliver example and the shapes each statement makes.

use std::collections::{BTreeMap, HashSet};

use crate::shared::wire::{FlowDiagram, FlowDiagramNode};

/// The diagram of a flow in one file.
fn diagram(source: &str) -> FlowDiagram {
    drawn(&[("f.star", source)])
}

/// The diagram of `f.star` among `files`.
fn drawn(files: &[(&str, &str)]) -> FlowDiagram {
    let sources: BTreeMap<String, String> = files
        .iter()
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect();
    super::diagram("f.star", &sources)
}

/// The Deliver example the API contract tests typecheck (`api/api_tests.rs`), read from that
/// file so the two never drift apart.
fn deliver_source() -> String {
    let file = include_str!("api/api_tests.rs");
    let start = file
        .find("DELIVER: &str = r#\"")
        .map(|at| at + "DELIVER: &str = r#\"".len());
    let start = start.expect("api_tests.rs declares DELIVER");
    let rest = file.get(start..).expect("in bounds");
    let end = rest.find("\"#;").expect("DELIVER ends");
    rest.get(..end).expect("in bounds").to_owned()
}

/// The 1-based line of the first source line containing `needle`.
fn line_of(source: &str, needle: &str) -> u32 {
    let index = source
        .lines()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle} is in the source"));
    u32::try_from(index + 1).expect("small")
}

fn find<'d>(diagram: &'d FlowDiagram, kind: &str, label: &str) -> Vec<&'d FlowDiagramNode> {
    diagram
        .nodes
        .iter()
        .filter(|node| node.kind == kind && node.label == label)
        .collect()
}

fn one<'d>(diagram: &'d FlowDiagram, kind: &str, label: &str) -> &'d FlowDiagramNode {
    let found = find(diagram, kind, label);
    assert_eq!(found.len(), 1, "one {kind} {label}: {:#?}", diagram.nodes);
    found.into_iter().next().expect("one")
}

fn edges_from<'d>(diagram: &'d FlowDiagram, id: &str) -> Vec<(&'d str, &'d str)> {
    diagram
        .edges
        .iter()
        .filter(|edge| edge.from == id)
        .map(|edge| (edge.to.as_str(), edge.label.as_str()))
        .collect()
}

fn node<'d>(diagram: &'d FlowDiagram, id: &str) -> &'d FlowDiagramNode {
    diagram
        .nodes
        .iter()
        .find(|node| node.id == id)
        .expect("edge ends exist")
}

#[test]
fn deliver_has_its_functions_and_a_start_at_main() {
    let source = deliver_source();
    let diagram = diagram(&source);
    let functions: Vec<&str> = diagram
        .nodes
        .iter()
        .filter(|node| node.kind == "function")
        .map(|node| node.label.as_str())
        .collect();
    assert_eq!(functions, ["fix", "review", "deliver"]);
    let start = one(&diagram, "start", "Deliver");
    assert_eq!(start.line, line_of(&source, "flow("));
    let main = one(&diagram, "function", "deliver");
    assert_eq!(edges_from(&diagram, &start.id), [(main.id.as_str(), "")]);
    assert_eq!(main.line, line_of(&source, "def deliver("));
}

#[test]
fn deliver_nodes_are_typed_and_on_their_lines() {
    let source = deliver_source();
    let diagram = diagram(&source);
    // `wait=True` blocks the run: a wait, not a fire-and-forget call.
    let send = one(&diagram, "wait", "task.send");
    assert_eq!(
        (send.function.as_str(), send.line),
        ("fix", line_of(&source, "task.send("))
    );
    let ask = one(&diagram, "ask", "ask.host");
    assert_eq!(
        (ask.function.as_str(), ask.line),
        ("review", line_of(&source, "ask.host("))
    );
    assert_eq!(
        one(&diagram, "call", "wt.rebase").line,
        line_of(&source, "wt.rebase(")
    );
    assert_eq!(
        one(&diagram, "call", "checks.run").line,
        line_of(&source, "checks.run(")
    );
    // `worker.spawn(...).result(...)`: the spawn, then the wait for its result.
    let spawn = one(&diagram, "call", "worker.spawn");
    let result = one(&diagram, "wait", "result");
    assert_eq!(edges_from(&diagram, &spawn.id), [(result.id.as_str(), "")]);
    assert_eq!(one(&diagram, "call", "prompt").function, "deliver");
    assert_eq!(find(&diagram, "call", "host.run").len(), 3);
    assert_eq!(find(&diagram, "call", "card.update").len(), 3);
    assert_eq!(find(&diagram, "call", "fix").len(), 4);
    let review = one(&diagram, "call", "review");
    assert_eq!(review.line, line_of(&source, "you = review("));
    assert_eq!(
        one(&diagram, "fail", "fail: gave up after 6 rounds").function,
        "deliver"
    );
    assert_eq!(
        one(&diagram, "fail", "fail: no decision after 20 asks").function,
        "review"
    );
    // Plain computation (`", ".join`, `range`) leaves no node.
    assert!(
        diagram
            .nodes
            .iter()
            .all(|node| !node.label.contains("join"))
    );
    assert!(diagram.nodes.iter().all(|node| node.line >= 1));
}

#[test]
fn deliver_loops_repeat_and_exit() {
    let source = deliver_source();
    let diagram = diagram(&source);
    let rounds = one(&diagram, "loop", "for round in range(6)");
    let from_loop = edges_from(&diagram, &rounds.id);
    let labels: HashSet<&str> = from_loop.iter().map(|(_, label)| *label).collect();
    assert_eq!(labels, HashSet::from(["next", "exit"]));
    let (first, _) = from_loop
        .iter()
        .find(|(_, label)| *label == "next")
        .expect("body");
    assert_eq!(node(&diagram, first).label, "wt.rebase");
    let (after, _) = from_loop
        .iter()
        .find(|(_, label)| *label == "exit")
        .expect("after");
    assert_eq!(node(&diagram, after).label, "card.update");
    // Each `continue` and the end of the body go back to the loop.
    let repeats = diagram
        .edges
        .iter()
        .filter(|edge| edge.to == rounds.id && edge.label != "next")
        .count();
    assert!(
        repeats >= 4,
        "continues and the body's end repeat: {repeats}"
    );
    let main = one(&diagram, "function", "deliver");
    assert!(
        diagram
            .edges
            .iter()
            .filter(|edge| edge.to == rounds.id && edge.from != main.id)
            .all(|edge| edge.label == "repeat" || edge.label == "yes" || edge.label == "no")
    );
}

#[test]
fn deliver_branches_say_yes_and_no_and_ends_have_no_exit() {
    let source = deliver_source();
    let diagram = diagram(&source);
    let rebase_failed = one(&diagram, "branch", "not rebase.ok");
    let labels: HashSet<&str> = edges_from(&diagram, &rebase_failed.id)
        .into_iter()
        .map(|(_, label)| label)
        .collect();
    assert_eq!(labels, HashSet::from(["yes", "no"]));
    for end in diagram
        .nodes
        .iter()
        .filter(|node| node.kind == "return" || node.kind == "fail")
    {
        assert!(
            edges_from(&diagram, &end.id).is_empty(),
            "{end:?} ends its path"
        );
    }
    let land = one(&diagram, "call", "wt.land");
    let returns = edges_from(&diagram, &land.id);
    assert_eq!(returns.len(), 1);
    assert_eq!(node(&diagram, returns[0].0).label, "return wt.land()");
    // `fix` runs off its end: an implicit return closes it.
    assert!(
        diagram
            .nodes
            .iter()
            .any(|node| node.function == "fix" && node.kind == "return" && node.label == "return")
    );
}

#[test]
fn every_edge_joins_listed_nodes() {
    let diagram = diagram(&deliver_source());
    let ids: HashSet<&str> = diagram.nodes.iter().map(|node| node.id.as_str()).collect();
    assert_eq!(ids.len(), diagram.nodes.len(), "IDs are unique");
    for edge in &diagram.edges {
        assert!(
            ids.contains(edge.from.as_str()) && ids.contains(edge.to.as_str()),
            "{edge:?}"
        );
    }
}

#[test]
fn unparsable_source_has_an_empty_diagram() {
    let diagram = diagram("def broken(:\n");
    assert!(diagram.nodes.is_empty() && diagram.edges.is_empty());
}

#[test]
fn computation_only_branches_and_loops_make_no_nodes() {
    let source = "def main(wt: Worktree):\n    names = []\n    for c in wt.cards:\n        names.append(c.key)\n    if names:\n        names.remove(names[0])\n    wt.remove()\n";
    let diagram = diagram(source);
    let kinds: Vec<(&str, &str)> = diagram
        .nodes
        .iter()
        .map(|node| (node.kind.as_str(), node.label.as_str()))
        .collect();
    // `list.remove(x)` is not the worktree's `remove()`.
    assert_eq!(
        kinds,
        [
            ("function", "main"),
            ("call", "wt.remove"),
            ("return", "return")
        ]
    );
}

#[test]
fn break_leaves_the_loop_and_continue_repeats_it() {
    let source = "def main(t: Task):\n    for i in range(3):\n        if i == 1:\n            continue\n        if i == 2:\n            break\n        notify.host(\"x\")\n    sleep(\"1h\")\n";
    let diagram = diagram(source);
    let lp = one(&diagram, "loop", "for i in range(3)");
    let skip = one(&diagram, "branch", "i == 1");
    let stop = one(&diagram, "branch", "i == 2");
    let after = one(&diagram, "wait", "sleep");
    let notify = one(&diagram, "call", "notify.host");
    assert!(edges_from(&diagram, &skip.id).contains(&(lp.id.as_str(), "yes")));
    assert!(edges_from(&diagram, &stop.id).contains(&(after.id.as_str(), "yes")));
    assert!(edges_from(&diagram, &lp.id).contains(&(after.id.as_str(), "exit")));
    assert_eq!(
        edges_from(&diagram, &notify.id),
        [(lp.id.as_str(), "repeat")]
    );
    // No flow() call: no start node.
    assert!(find(&diagram, "start", "start").is_empty());
}

#[test]
fn declarations_and_triggers_make_no_nodes_and_long_labels_are_cut() {
    let source = format!(
        "def main(event):\n    if event.card.title == \"{}\":\n        fail(\"x\")\n\nflow(name=\"T\", on=card.moved(to=\"review\"), main=main)\n",
        "a".repeat(80)
    );
    let diagram = diagram(&source);
    assert!(diagram.nodes.iter().all(|node| node.label != "card.moved"));
    let branch = diagram
        .nodes
        .iter()
        .find(|node| node.kind == "branch")
        .expect("branch");
    assert!(branch.label.ends_with('…'));
    assert_eq!(branch.label.chars().count(), 49);
    let start = one(&diagram, "start", "T");
    assert_eq!(start.function, "");
}

/// A flow whose main hands everything to a loaded file, as `simplify.star` does.
const THIN: &str = "load(\"lib.star\", \"TEMPLATES\", run=\"survey\")\n\ndef main(wt: Worktree):\n    return run(\n        wt=wt,\n        name=\"Thin\",\n    )\n\nflow(name=\"Thin\", on=start(), main=main)\n";
const LIB: &str = "TEMPLATES = [\"a\"]\n\ndef title(text):\n    return text.strip()\n\ndef record(wt, text):\n    notify.host(title(text), about=wt)\n\ndef unused():\n    notify.host(\"never\")\n\ndef survey(wt, name):\n    spawned = [worker.spawn(template=t, worktree=wt) for t in TEMPLATES]\n    for w in spawned:\n        w.wait()\n    record(wt, title(name))\n    return \"done\"\n";

#[test]
fn functions_from_loaded_files_are_drawn_where_the_flow_reaches_them() {
    let diagram = drawn(&[("f.star", THIN), ("lib.star", LIB)]);
    let heads: Vec<(&str, &str)> = diagram
        .nodes
        .iter()
        .filter(|node| node.kind == "function")
        .map(|node| (node.path.as_str(), node.label.as_str()))
        .collect();
    // `unused` is never reached; `title` only computes.
    assert_eq!(
        heads,
        [("", "main"), ("lib.star", "survey"), ("lib.star", "record")]
    );
    // The call carries the function's own name, whatever the load calls it, and enters it.
    let call = one(&diagram, "call", "survey");
    assert_eq!(
        (call.function.as_str(), call.path.as_str(), call.line),
        ("main", "", line_of(THIN, "return run("))
    );
    let returns = edges_from(&diagram, &call.id);
    assert_eq!(node(&diagram, returns[0].0).label, "return run(…)");
    let spawn = one(&diagram, "call", "worker.spawn");
    assert_eq!(
        (spawn.function.as_str(), spawn.path.as_str(), spawn.line),
        ("survey", "lib.star", line_of(LIB, "worker.spawn("))
    );
    assert!(diagram.nodes.iter().all(|node| node.label != "title"));
}

#[test]
fn a_loaded_main_starts_the_diagram() {
    let entry = "load(\"lib.star\", \"survey\")\nflow(name=\"T\", on=start(), main=survey)\n";
    let diagram = drawn(&[("f.star", entry), ("lib.star", LIB)]);
    let start = one(&diagram, "start", "T");
    let head = one(&diagram, "function", "survey");
    assert_eq!(edges_from(&diagram, &start.id), [(head.id.as_str(), "")]);
}

#[test]
fn functions_that_share_a_name_are_told_apart() {
    let entry = "load(\"lib.star\", \"go\")\n\ndef record():\n    notify.host(\"mine\")\n\ndef main():\n    record()\n    go()\n\nflow(name=\"T\", on=start(), main=main)\n";
    let lib = "def record():\n    notify.host(\"theirs\")\n\ndef go():\n    record()\n";
    let diagram = drawn(&[("f.star", entry), ("lib.star", lib)]);
    assert_eq!(one(&diagram, "call", "record").function, "main");
    assert_eq!(one(&diagram, "call", "lib.record").function, "go");
    assert_eq!(one(&diagram, "function", "lib.record").path, "lib.star");
}

#[test]
fn missing_broken_and_cyclic_loads_leave_the_flows_own_diagram() {
    let own = |files: &[(&str, &str)]| {
        let diagram = drawn(files);
        assert_eq!(one(&diagram, "function", "main").path, "");
        diagram.nodes.len()
    };
    assert_eq!(own(&[("f.star", THIN)]), 3);
    assert_eq!(own(&[("f.star", THIN), ("lib.star", "def (")]), 3);
    let back = format!("load(\"f.star\", \"main\")\n{LIB}");
    assert!(own(&[("f.star", THIN), ("lib.star", &back)]) > 3);
}

#[test]
fn a_file_that_only_computes_still_shows_its_functions() {
    let diagram = diagram("def cut(text):\n    return text[:3]\n");
    assert_eq!(one(&diagram, "function", "cut").line, 1);
}
