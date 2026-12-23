# Deliver: rebase a worktree, run the project checks, get an AI review, then ask you to land it.
#
# Needs, before you turn it on:
# - an agent template named "claude-reviewer" (any one-shot reviewer works; edit REVIEWER);
# - a Library prompt named "review-worktree" for the reviewer's task ({{cards}} lists the cards);
# - for the demo VM: a "vm-live" command on the host that deploys a branch ("vm-live NAME"),
#   prints the name that is live ("vm-live status") and switches back ("vm-live main"), granted
#   to the flow's owner in host_commands. Without one, start with demo_vm off (or make its
#   default False): Deliver then never offers Deploy and never runs vm-live.
#
# Deliver stops (cards to Blocked, an Inbox alert, the run failed) when a fix does not pass,
# a vm-live call fails or the land is refused. Land needs no session left in the worktree.

REVIEWER = "claude-reviewer"
TARGET = "main"
ROUNDS = 6
VM = "vm-live"

def alert(wt: Worktree, why: str) -> str:
    """Moves the cards to Blocked and alerts you; the caller then fails with `why`."""
    card.update(wt.cards, column="blocked", assignee="host", comment="Deliver stopped: " + why)
    notify.host("Deliver stopped: " + why, about=wt)
    return why

def fix(agent: Agent, wt: Worktree, text: str):
    # Done only on a head that passed the checks; the finish gate sends failures back itself.
    t = task.send(to=agent, link=wt, text=text, wait=True, timeout="8h")
    if not t.ok:
        fail(alert(wt, "%s: the fix did not pass: %s" % (wt.name, t.error)))

def vm(wt: Worktree, args: list[str], timeout: str) -> CommandResult:
    r = host.run(VM, args, timeout=timeout)
    if not r.ok:
        fail(alert(wt, "%s %s failed (exit %d): %s" % (VM, " ".join(args), r.code, (r.stderr or r.stdout).strip())))
    return r

def review(wt: Worktree, notes: str, demo_vm: bool) -> Answer:
    keys = ", ".join([c.key for c in wt.cards])
    choices = {"land": "Land", "changes": choice("Request changes", comment="required")}
    if demo_vm:
        choices["deploy"] = "Deploy to demo VM"
    deployed = ""
    for _ in range(20):
        you = ask.host(
            about=wt,
            title="Deliver %s" % wt.name,
            text="%s: %s\n\nAI review: %s%s" % (wt.name, keys, notes, deployed),
            choices=choices,
        )
        if you.choice != "deploy":
            return you
        r = host.run(VM, [wt.name], timeout="30m")
        deployed = "" if r.ok else "\n\nDeploy failed (exit %d): %s" % (r.code, (r.stderr or r.stdout).strip())
    fail("no decision after 20 asks")

def deliver(worktree: Worktree, agent: Agent, demo_vm: bool = True):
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
        you = review(wt, notes, demo_vm)
        if you.choice == "land":
            # Switch the demo VM back only when this exact branch is the one live there.
            if demo_vm and vm(wt, ["status"], "5m").stdout.strip() == wt.name:
                vm(wt, [TARGET], "30m")
            # The worktree may have changed while the reviewer or the host was deciding.
            landed = wt.land(expected_head=rebase.head)
            if not landed.ok:
                fail(alert(wt, "%s: land refused: %s" % (wt.name, landed.error)))
            return landed

        card.update(cards, column="in_progress", assignee=agent)
        fix(agent, wt, "Changes requested:\n" + you.comment)

    fail(alert(wt, "gave up after %d rounds" % ROUNDS))

flow(
    name="Deliver",
    description="Rebase, check, AI review, then your decision: deploy, request changes or land.",
    on=start(),
    inputs={
        "worktree": param.worktree(),
        "agent": param.agent(default="attached"),
        "demo_vm": param.boolean(default=True, description="Offer Deploy to the demo VM (needs vm-live)"),
    },
    key="worktree",
    limits=limits(host_commands=["vm-live"]),
    main=deliver,
)
