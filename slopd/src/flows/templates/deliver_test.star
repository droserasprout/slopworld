# Tests for Deliver: each one scripts the results of the calls the flow makes, in order.

WT = fake.worktree(name="flows", cards=[fake.card(key="SW-1")])
AGENT = fake.agent(name="slop-1")
INPUTS = {"worktree": WT, "agent": AGENT}

def review_round(verdict="approve", notes="looks fine", moved=True, passed=True):
    """A clean rebase, the checks when it moved, and an AI review with this verdict."""
    steps = [expect("worktree.rebase", ok=True, moved=moved)]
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

def commands(r):
    return [args["args"] for args in r.args if "command" in args]

def test_land_after_approval():
    r = run_flow(inputs=INPUTS, script=review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true(r.value.ok)
    assert_eq(r.calls, ["worktree.rebase", "checks.run", "prompt", "worker.spawn", "worker.result",
                        "card.update", "ask.host", "host.run", "worktree.land"])
    assert_eq(r.args[0]["onto"], "main")
    assert_eq(r.args[3]["template"], "claude-reviewer")
    assert_true(r.args[3]["one_shot"])
    assert_eq(r.args[5]["column"], "review")
    assert_eq(r.args[5]["assignee"], "host")
    assert_eq(commands(r), [["status"]])

def test_unmoved_branch_skips_the_checks():
    r = run_flow(inputs=INPUTS, script=review_round(moved=False) + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true("checks.run" not in r.calls)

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
    r = run_flow(inputs=INPUTS, script=script + [expect("card.update", [])])
    assert_eq(r.status, "failed")
    assert_eq(r.error, "gave up after 6 rounds")
    assert_eq(r.calls[-1], "card.update")
    assert_eq(r.args[-1]["column"], "blocked")
    assert_eq(r.args[-1]["comment"], "Deliver gave up after 6 rounds.")
    assert_eq(len(r.calls), 13)
