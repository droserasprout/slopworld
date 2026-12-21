# Deliver: rebase a worktree, run the project checks, get an AI review, then ask you to land it.
#
# Needs, before you turn it on:
# - an agent template named "claude-reviewer" (any one-shot reviewer works; edit REVIEWER);
# - a Library prompt named "review-worktree" for the reviewer's task ({{cards}} lists the cards);
# - a "vm-live" command on the host that deploys a branch to a demo VM ("vm-live NAME"),
#   prints what is live ("vm-live status") and switches back ("vm-live main"), granted to the
#   flow's owner in host_commands. Remove the Deploy choice if you have none.

REVIEWER = "claude-reviewer"
TARGET = "main"
ROUNDS = 6

def fix(agent: Agent, wt: Worktree, text: str):
    # Done only on a head that passed the checks; the finish gate sends failures back itself,
    # and a task that ends without passing fails the run.
    task.send(to=agent, link=wt, text=text, wait=True, timeout="8h")

def review(wt: Worktree, notes: str) -> Answer:
    keys = ", ".join([c.key for c in wt.cards])
    for _ in range(20):
        you = ask.host(
            about=wt,
            title="Deliver %s" % wt.name,
            text="%s: %s\n\nAI review: %s" % (wt.name, keys, notes),
            choices={
                "land": "Land",
                "deploy": "Deploy to demo VM",
                "changes": choice("Request changes", comment="required"),
            },
        )
        if you.choice != "deploy":
            return you
        host.run("vm-live", [wt.name], timeout="30m")
    fail("no decision after 20 asks")

def deliver(worktree: Worktree, agent: Agent):
    wt, cards = worktree, worktree.cards
    for _ in range(ROUNDS):
        rebase = wt.rebase(onto=TARGET)
        if not rebase.ok:
            fix(agent, wt, "%s: rebase on %s conflicts\n%s" % (wt.name, TARGET, rebase.error))
            continue

        # An unmoved branch already passed the checks when its last task finished.
        if rebase.moved:
            c = checks.run(wt, timeout="2h")
            if not c.passed:
                fix(agent, wt, "%s: checks failed\n%s" % (wt.name, c.summary))
                continue

        ai = worker.spawn(
            template=REVIEWER,
            worktree=wt,
            one_shot=True,
            task=prompt("review-worktree", cards=", ".join([c.key for c in cards])),
            result={"verdict": ["approve", "changes"], "notes": "text"},
        ).result(timeout="1h")
        verdict: str = ai.verdict
        notes: str = ai.notes
        if verdict == "changes":
            fix(agent, wt, "AI review asks for changes:\n" + notes)
            continue

        card.update(cards, column="review", assignee="host")
        you = review(wt, notes)
        if you.choice == "land":
            if wt.name in host.run("vm-live", ["status"], timeout="5m").stdout:
                host.run("vm-live", [TARGET], timeout="30m")
            return wt.land()

        card.update(cards, column="in_progress", assignee=agent)
        fix(agent, wt, "Changes requested:\n" + you.comment)

    card.update(cards, column="blocked", assignee="host", comment="Deliver gave up after %d rounds." % ROUNDS)
    fail("gave up after %d rounds" % ROUNDS)

flow(
    name="Deliver",
    description="Rebase, check, AI review, then your decision: deploy, request changes or land.",
    on=start(),
    inputs={"worktree": param.worktree(), "agent": param.agent(default="attached")},
    key="worktree",
    limits=limits(host_commands=["vm-live"]),
    main=deliver,
)
