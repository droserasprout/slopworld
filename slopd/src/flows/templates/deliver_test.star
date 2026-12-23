# Tests for Deliver: each one scripts the results of the calls the flow makes, in order.

WT = fake.worktree(name="flows", cards=[fake.card(key="SW-1")])
AGENT = fake.agent(name="slop-1")
INPUTS = {"worktree": WT, "agent": AGENT}

def review_round(verdict="approve", notes="looks fine", moved=True, passed=True):
    """A clean rebase, the checks when it moved, and an AI review with this verdict."""
    steps = [expect("worktree.rebase", ok=True, moved=moved, head="def")]
    if moved:
        steps.append(expect("checks.run", passed=passed, summary="" if passed else "lint: 2 errors"))
        if not passed:
            return steps
    return steps + [
        expect("prompt", "Review SW-1"),
        expect("worker.spawn", agent=fake.agent(name="reviewer"), task=fake.task(id="t-review")),
        expect("worker.result", verdict=verdict, notes=notes),
    ]

def to_review():
    return [expect("card.update", [fake.card(key="SW-1", column="review")])]

def fixed():
    return [expect("task.send", ok=True)]

def land(deployed=False):
    status = "flows" if deployed else ""
    steps = [expect("host.run", ok=True, stdout=status)]
    if deployed:
        steps.append(expect("host.run", ok=True))
    return steps + [expect("worktree.land", ok=True, head="def")]

def stopped():
    """Deliver stops: the cards go to Blocked and you get an alert."""
    return [expect("card.update", [fake.card(key="SW-1", column="blocked")]), expect("notify.host")]

def commands(r):
    return [args["args"] for args in r.args if "command" in args]

def assert_stopped(r, why):
    assert_eq(r.status, "failed")
    assert_true(why in r.error, msg=r.error)
    assert_eq(r.calls[-2:], ["card.update", "notify.host"])
    assert_eq(r.args[-2]["column"], "blocked")
    assert_eq(r.args[-2]["comment"], "Deliver stopped: " + r.error)
    assert_eq(r.args[-1]["text"], "Deliver stopped: " + r.error)

def test_land_after_approval():
    r = run_flow(inputs=INPUTS, script=review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true(r.value.ok)
    assert_eq(r.calls, ["worktree.rebase", "checks.run", "prompt", "worker.spawn", "worker.result",
                        "card.update", "ask.host", "host.run", "worktree.land"])
    assert_eq(r.args[0]["onto"], "main")
    assert_eq(r.args[-1]["expected_head"], "def")
    assert_eq(r.args[3]["template"], "claude-reviewer")
    assert_true(r.args[3]["one_shot"])
    assert_eq(r.args[5]["column"], "review")
    assert_eq(r.args[5]["assignee"], "host")
    assert_eq(commands(r), [["status"]])

def test_unmoved_branch_skips_the_checks():
    r = run_flow(inputs=INPUTS, script=review_round(moved=False) + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true("checks.run" not in r.calls)
    assert_eq(r.args[-1]["expected_head"], "def")

def test_rebase_conflict_sends_a_fix():
    script = [expect("worktree.rebase", ok=False, error="conflict in web/src/a.ts")] + fixed()
    r = run_flow(inputs=INPUTS, script=script + review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.calls[:3], ["worktree.rebase", "task.send", "worktree.rebase"])
    fix = r.args[1]
    assert_eq(fix["to"], {"$ref": "agent", "id": "slop-1", "name": "slop-1"})
    assert_true(fix["wait"])
    assert_eq(fix["timeout"], "8h")
    assert_true("conflict in web/src/a.ts" in fix["text"], msg=fix["text"])

def test_failed_checks_send_a_fix():
    script = review_round(passed=False) + fixed()
    r = run_flow(inputs=INPUTS, script=script + review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.calls[:4], ["worktree.rebase", "checks.run", "task.send", "worktree.rebase"])
    assert_true("lint: 2 errors" in r.args[2]["text"], msg=r.args[2]["text"])

def test_ai_review_asks_for_changes():
    script = review_round(verdict="changes", notes="rename the button", moved=False) + fixed()
    r = run_flow(inputs=INPUTS, script=script)
    assert_eq(r.status, "waiting")
    assert_eq(r.calls, ["worktree.rebase", "prompt", "worker.spawn", "worker.result", "task.send", "worktree.rebase"])
    assert_eq(r.args[4]["text"], "AI review asks for changes:\nrename the button")
    assert_true("ask.host" not in r.calls)

def test_deploy_then_land_switches_the_vm_back_to_main():
    script = review_round() + to_review() + [
        answer("deploy"),
        expect("host.run", ok=True),
        answer("land"),
    ] + land(deployed=True)
    r = run_flow(inputs=INPUTS, script=script)
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(commands(r), [["flows"], ["status"], ["main"]])
    assert_eq(len([c for c in r.calls if c == "ask.host"]), 2)

def test_land_leaves_the_vm_alone_when_another_branch_is_live():
    r = run_flow(inputs=INPUTS, script=review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true(["main"] not in commands(r))

def test_request_changes_loops_back_to_the_agent():
    script = review_round() + to_review() + [
        answer("changes", comment="the label is wrong"),
        expect("card.update", [fake.card(key="SW-1")]),
    ] + fixed() + review_round() + to_review() + [answer("land")] + land()
    r = run_flow(inputs=INPUTS, script=script)
    assert_eq(r.status, "done", msg=r.error)
    back = r.args[r.calls.index("ask.host") + 1]
    assert_eq(back["column"], "in_progress")
    assert_eq(back["assignee"], {"$ref": "agent", "id": "slop-1", "name": "slop-1"})
    fix = r.args[r.calls.index("task.send")]
    assert_eq(fix["text"], "Changes requested:\nthe label is wrong")
    assert_eq(len([c for c in r.calls if c == "worker.spawn"]), 2)

def test_gives_up_after_6_rounds():
    script = []
    for _ in range(6):
        script += [expect("worktree.rebase", ok=False, error="conflict")] + fixed()
    r = run_flow(inputs=INPUTS, script=script + stopped())
    assert_stopped(r, "gave up after 6 rounds")
    assert_eq(r.error, "gave up after 6 rounds")
    assert_eq(len(r.calls), 14)

def test_a_fix_that_did_not_pass_stops_before_an_unchanged_head_is_reviewed():
    # The checks still fail after the gate's retries; the head did not move, so a next round
    # would skip the checks. Deliver stops instead, whatever the script would answer next.
    script = review_round(passed=False) + [
        expect("task.send", ok=False, status="failed", error="checks failed after 3 attempts"),
    ] + stopped() + review_round(moved=False) + to_review() + [answer("land")] + land()
    r = run_flow(inputs=INPUTS, script=script)
    assert_stopped(r, "flows: the fix did not pass: checks failed after 3 attempts")
    assert_eq(r.calls, ["worktree.rebase", "checks.run", "task.send", "card.update", "notify.host"])

def test_a_cancelled_or_skipped_fix_stops_the_delivery():
    for error in ["cancelled", "gate skipped: no checks configured"]:
        script = [expect("worktree.rebase", ok=False, error="conflict")]
        script += [expect("task.send", ok=False, error=error)] + stopped()
        r = run_flow(inputs=INPUTS, script=script + review_round(moved=False))
        assert_stopped(r, error)
        assert_eq(len([c for c in r.calls if c == "worktree.rebase"]), 1)

def test_a_refused_land_fails_with_the_reason():
    refused = "Sessions use the worktree: slop-1. Move or remove them first."
    script = review_round() + to_review() + [answer("land")] + land()[:-1] + [
        expect("worktree.land", ok=False, error=refused),
    ] + stopped()
    r = run_flow(inputs=INPUTS, script=script)
    assert_stopped(r, "flows: land refused: " + refused)

def test_land_switches_the_vm_back_only_for_this_exact_branch():
    for live, switched in [("flows\n", True), ("flows-2\n", False), ("old-flows", False), ("", False)]:
        steps = [expect("host.run", ok=True, stdout=live)]
        if switched:
            steps.append(expect("host.run", ok=True))
        script = review_round() + to_review() + [answer("land")] + steps + [expect("worktree.land", ok=True)]
        r = run_flow(inputs=INPUTS, script=script)
        assert_eq(r.status, "done", msg=r.error)
        assert_eq(["main"] in commands(r), switched, msg=live)

def test_a_failed_vm_call_stops_the_land():
    failures = [
        [expect("host.run", ok=False, code=127, stderr="vm-live: not found")],
        [expect("host.run", ok=False, code=-1, stderr="timed out after 300s")],
        [expect("host.run", ok=True, stdout="flows"), expect("host.run", ok=False, code=2, stderr="reset failed")],
    ]
    reasons = ["vm-live status failed (exit 127): vm-live: not found",
               "vm-live status failed (exit -1): timed out after 300s",
               "vm-live main failed (exit 2): reset failed"]
    for steps, why in zip(failures, reasons):
        script = review_round() + to_review() + [answer("land")] + steps + stopped()
        r = run_flow(inputs=INPUTS, script=script + [expect("worktree.land", ok=True)])
        assert_stopped(r, why)
        assert_true("worktree.land" not in r.calls)

def test_a_failed_deploy_is_shown_in_the_next_ask():
    script = review_round() + to_review() + [
        answer("deploy"),
        expect("host.run", ok=False, code=1, stderr="no VM free\n"),
        answer("changes", comment="later"),
        expect("card.update", [fake.card(key="SW-1")]),
    ]
    r = run_flow(inputs=INPUTS, script=script)
    asks = [args for (call, args) in zip(r.calls, r.args) if call == "ask.host"]
    assert_eq(len(asks), 2)
    assert_true("Deploy failed (exit 1): no VM free" in asks[1]["text"], msg=asks[1]["text"])
    assert_true("Deploy failed" not in asks[0]["text"])

def test_without_a_demo_vm_deliver_never_runs_vm_live():
    inputs = {"worktree": WT, "agent": AGENT, "demo_vm": False}
    script = review_round() + to_review() + [answer("land"), expect("worktree.land", ok=True)]
    r = run_flow(inputs=inputs, script=script)
    assert_eq(r.status, "done", msg=r.error)
    assert_true("host.run" not in r.calls)
    ask = r.args[r.calls.index("ask.host")]
    assert_true("deploy" not in str(ask["choices"]), msg=str(ask["choices"]))
