import { create, fromBinary, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import type { AppContext } from "../src/app/context";
import {
  AnswerRefused,
  answerComment,
  answerItems,
  answerProblem,
  commentRule,
  decisionsByProject,
  InboxService,
  inboxAlerts,
  itemProblem,
  notifiedDecision,
} from "../src/app/services/inbox";
import { NotificationsService } from "../src/app/services/notifications";
import { Resource } from "../src/hub/resource";
import {
  type BoardCatalog,
  BoardCatalogSchema,
  type Decision,
  DecisionReplySchema,
  DecisionSchema,
  FlowLinkSchema,
  InboxReplySchema,
  NotificationSchema,
} from "../src/protocol/gen/slopworld_pb";
import { askerLabel, deadlineLabel } from "../src/views/inbox/DecisionCard";
import { pendingScroll } from "../src/views/inbox/InboxView";
import {
  decisionLinks,
  flowLinkTarget,
  linkOpens,
  openFlowLink,
  resolveCardLink,
  worktreeScope,
} from "../src/views/inbox/links";
import { refusal, reply, routedHub } from "./routed-hub";
import { deferred, tick } from "./support";

const decision = (id: string, fields: Record<string, unknown> = {}): Decision =>
  create(DecisionSchema, {
    id,
    project: "p1",
    title: id,
    state: "open",
    choices: [
      { key: "land", label: "Land", comment: "none" },
      { key: "changes", label: "Request changes", comment: "required" },
      { key: "deploy", label: "Deploy", comment: "optional" },
    ],
    ...fields,
  } as MessageInitShape<typeof DecisionSchema>);

const notice = (id: bigint, kind = "needs_input", fields = {}) =>
  create(NotificationSchema, { id, kind, session: "a", title: `n${id}`, persistent: true, ...fields });

async function inbox() {
  const daemon = await routedHub();
  const notifications = new NotificationsService(daemon.hub);
  const service = new InboxService(daemon.hub, notifications);
  return { daemon, notifications, service };
}

describe("inbox service", () => {
  it("reads decisions conditionally, refreshed by the inbox push, and counts them with alerts", async () => {
    const { daemon, service } = await inbox();
    let revision = "1";
    let decisions = [decision("d1"), decision("d2", { state: "answered" })];
    daemon.route("GET /api/inbox", ({ query }) =>
      query.get("since") === revision
        ? reply(InboxReplySchema, { unchanged: true, revision })
        : reply(InboxReplySchema, { decisions, revision }),
    );
    service.retain();
    await tick();
    expect(service.openDecisions.get()).toBe(1);
    expect(service.count.get()).toBe(1);
    const held = service.inbox.value.get();

    // Alerts come whole from the attention push; a decision's own notification is not one.
    daemon.push({
      case: "attention",
      value: { pending: [notice(1n), notice(2n, "decision", { decision: "d1" }), notice(3n, "session_died")] },
    });
    await tick();
    expect(service.alerts.get().map(({ id }) => id)).toEqual([3n, 1n]);
    expect(service.count.get()).toBe(3);
    expect(daemon.to("GET /api/inbox")).toHaveLength(1);

    // The inbox push announces the count at once, then the read confirms it.
    daemon.push({ case: "inbox", value: { openDecisions: 0 } });
    expect(service.openDecisions.get()).toBe(0);
    await tick();
    expect(daemon.to("GET /api/inbox")[1]!.query.get("since")).toBe("1");
    expect(service.inbox.value.get()).toBe(held);

    revision = "2";
    decisions = [];
    daemon.push({ case: "inbox", value: { openDecisions: 0 } });
    await tick();
    expect(service.inbox.value.get()?.decisions).toEqual([]);
    expect(service.count.get()).toBe(2);
  });

  it("keeps alerts and the badge while the decisions read fails", async () => {
    const { daemon, service } = await inbox();
    daemon.route("GET /api/inbox", () => {
      throw refusal(501, "The Inbox is not implemented yet");
    });
    service.retain();
    daemon.push({ case: "attention", value: { pending: [notice(1n)] } });
    await tick();
    expect(service.inbox.error.get()).toBe("The Inbox is not implemented yet");
    expect(service.count.get()).toBe(1);
  });

  it("drops a decisions read from a replaced connection", async () => {
    const { daemon, service } = await inbox();
    const reads: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("GET /api/inbox", () => {
      const read = deferred<Uint8Array>();
      reads.push(read);
      return read.promise;
    });
    service.retain();
    await tick();
    await daemon.reconnect();
    reads[0]!.resolve(reply(InboxReplySchema, { decisions: [decision("old")], revision: "1" }));
    await tick();
    expect(service.inbox.value.get()).toBeNull();
    reads[1]!.resolve(reply(InboxReplySchema, { decisions: [decision("new")], revision: "1" }));
    await tick();
    expect(service.inbox.value.get()?.decisions.map(({ id }) => id)).toEqual(["new"]);
  });

  it("answers, then reads the Inbox again", async () => {
    const { daemon, service } = await inbox();
    daemon.route("GET /api/inbox", () => reply(InboxReplySchema, { revision: "1" }));
    daemon.route("POST /api/decisions/d1/answer", ({ body }) => {
      const answer = fromBinary(DecisionReplySchema, body!);
      return reply(
        DecisionSchema,
        decision("d1", { state: "answered", answer: { choice: answer.choice, comment: answer.comment, by: "host" } }),
      );
    });
    const answered = await service.answer(decision("d1"), "changes", "rename it");
    expect(answered.answer).toMatchObject({ choice: "changes", comment: "rename it" });
    expect(daemon.to("GET /api/inbox")).toHaveLength(1);
  });

  it("sends a comment only with a choice that takes one, after switching choices", async () => {
    const { daemon, service } = await inbox();
    const sent: { choice: string; comment: string }[] = [];
    daemon.route("POST /api/decisions/d1/answer", ({ body }) => {
      const { choice, comment } = fromBinary(DecisionReplySchema, body!);
      sent.push({ choice, comment });
      return reply(DecisionSchema, decision("d1", { state: "answered" }));
    });
    // Typed for "Request changes", then the reviewer lands instead.
    const typed = "  rename the flag  ";
    expect(answerProblem(decision("d1"), "land", typed)).toBeNull();
    await service.answer(decision("d1"), "land", typed);
    await service.answer(decision("d1"), "deploy", typed);
    await service.answer(decision("d1"), "changes", typed);
    expect(sent).toEqual([
      { choice: "land", comment: "" },
      { choice: "deploy", comment: "rename the flag" },
      { choice: "changes", comment: "rename the flag" },
    ]);
    expect(answerComment(decision("q", { choices: [], comment: "optional" }), "", " yes ")).toBe("yes");
  });

  it("reports a refused answer with the decision as it stands: the first answer wins", async () => {
    const { daemon, service } = await inbox();
    daemon.route("POST /api/decisions/d1/answer", () => {
      throw refusal(409, "decision d1 was already answered");
    });
    daemon.route("GET /api/decisions/d1", () =>
      reply(DecisionSchema, decision("d1", { state: "answered", answer: { choice: "land", by: "host" } })),
    );
    const refused = await service.answer(decision("d1"), "changes", "no").catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(AnswerRefused);
    expect((refused as AnswerRefused).message).toBe("decision d1 was already answered");
    expect((refused as AnswerRefused).decision?.answer?.choice).toBe("land");
    expect(daemon.to("GET /api/decisions/d1")[0]!.caller).toBe("host");
  });

  it("still reports a refusal when the decision cannot be read again", async () => {
    const { daemon, service } = await inbox();
    daemon.route("POST /api/decisions/d1/answer", () => {
      throw refusal(409, "already answered");
    });
    daemon.route("GET /api/decisions/d1", () => {
      throw refusal(404, "gone");
    });
    const refused = await service.answer(decision("d1"), "land", "").catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(AnswerRefused);
    expect((refused as AnswerRefused).decision).toBeUndefined();
  });

  it("passes other failures through unchanged", async () => {
    const { daemon, service } = await inbox();
    daemon.route("POST /api/decisions/d1/answer", () => {
      throw refusal(501, "Answering decisions is not implemented yet");
    });
    await expect(service.answer(decision("d1"), "land", "")).rejects.not.toBeInstanceOf(AnswerRefused);
  });

  it("forgets another daemon's alerts and refusals on a switch, before the new one's alerts arrive", async () => {
    const { daemon, service } = await inbox();
    const sent: unknown[] = [];
    daemon.hub.send = ((payload: unknown) => {
      sent.push(payload);
      return true;
    }) as typeof daemon.hub.send;
    daemon.route("POST /api/decisions/d1/answer", () => {
      throw refusal(409, "already answered");
    });
    daemon.route("GET /api/decisions/d1", () => reply(DecisionSchema, decision("d1", { state: "answered" })));
    daemon.push({ case: "attention", value: { pending: [notice(1n), notice(2n)] } });
    await service.answer(decision("d1"), "land", "").catch(() => {});
    expect(service.alerts.get()).toHaveLength(2);
    expect([...service.refusals.get().keys()]).toEqual(["d1"]);

    await daemon.switchDaemon(2);
    expect(service.alerts.get()).toEqual([]);
    expect(service.count.get()).toBe(0);
    expect(service.refusals.get().size).toBe(0);
    // A Dismiss all rendered before the switch names the old daemon's IDs: none go out.
    service.dismissAlerts([1n, 2n]);
    expect(sent).toEqual([]);

    daemon.push({ case: "attention", value: { pending: [notice(5n)] } });
    service.dismissAlerts([1n, 5n]);
    expect(sent).toEqual([{ case: "dismiss", value: { ids: [5n], session: undefined } }]);
  });

  it("keeps a refusal only from the daemon that is still connected", async () => {
    const { daemon, service } = await inbox();
    const answer = deferred<Uint8Array>();
    daemon.route("POST /api/decisions/d1/answer", () => answer.promise);
    daemon.route("GET /api/decisions/d1", () => reply(DecisionSchema, decision("d1", { state: "answered" })));
    const answering = service.answer(decision("d1"), "land", "");
    await tick();
    await daemon.switchDaemon(2);
    answer.reject(refusal(409, "already answered"));
    await expect(answering).rejects.toBeInstanceOf(AnswerRefused);
    expect(service.refusals.get().size).toBe(0);
    // The old daemon's decision ID is never sent to the new one.
    expect(daemon.to("GET /api/decisions/d1")).toHaveLength(0);

    daemon.route("POST /api/decisions/d1/answer", () => {
      throw refusal(409, "already answered");
    });
    await service.answer(decision("d1"), "land", "").catch(() => {});
    expect(service.refusals.get().get("d1")?.decision?.state).toBe("answered");
    service.forgetRefusal("d1");
    expect(service.refusals.get().size).toBe(0);
  });

  it("dismisses alerts only when asked", async () => {
    const { daemon, service } = await inbox();
    const sent: unknown[] = [];
    daemon.hub.send = ((payload: unknown) => {
      sent.push(payload);
      return true;
    }) as typeof daemon.hub.send;
    daemon.push({ case: "attention", value: { pending: [notice(1n), notice(2n)] } });
    await tick();
    expect(sent).toEqual([]);
    service.dismissAlerts([2n]);
    expect(sent).toEqual([{ case: "dismiss", value: { ids: [2n], session: undefined } }]);
  });
});

const withItems = (id: string) =>
  decision(id, {
    items: [
      { key: "logs", label: "Old logs", description: "3 GiB", checked: true, input: "none" },
      { key: "cache", label: "Cache", checked: false, input: "required" },
      { key: "tmp", label: "", checked: true, input: "optional" },
    ],
  });

describe("answering with items", () => {
  it("sends every item in the asked order, defaults for those left alone", async () => {
    const { daemon, service } = await inbox();
    const sent: { key: string; checked: boolean; text: string }[][] = [];
    daemon.route("POST /api/decisions/d1/answer", ({ body }) => {
      const { items } = fromBinary(DecisionReplySchema, body!);
      sent.push(items.map(({ key, checked, text }) => ({ key, checked, text })));
      return reply(DecisionSchema, decision("d1", { state: "answered" }));
    });
    await service.answer(withItems("d1"), "land", "");
    await service.answer(
      withItems("d1"),
      "land",
      "",
      new Map([
        ["cache", { checked: true, text: "  build only " }],
        ["logs", { checked: false, text: "typed, then the row took none" }],
      ]),
    );
    expect(sent).toEqual([
      [
        { key: "logs", checked: true, text: "" },
        { key: "cache", checked: false, text: "" },
        { key: "tmp", checked: true, text: "" },
      ],
      [
        { key: "logs", checked: false, text: "" },
        { key: "cache", checked: true, text: "build only" },
        { key: "tmp", checked: true, text: "" },
      ],
    ]);
  });

  it("needs text on a ticked row that requires it, whichever choice answers", () => {
    const asked = withItems("d1");
    expect(itemProblem(asked, new Map())).toBeNull();
    const ticked = new Map([["cache", { checked: true, text: "  " }]]);
    expect(itemProblem(asked, ticked)).toMatch(/“Cache” needs text/);
    expect(answerProblem(asked, "land", "", ticked)).toMatch(/Cache/);
    // The comment's own problem comes first.
    expect(answerProblem(asked, "changes", "", ticked)).toMatch(/needs a comment/);
    expect(answerProblem(asked, "land", "", new Map([["cache", { checked: true, text: "x" }]]))).toBeNull();
    expect(answerItems(asked, new Map()).map(({ key }) => key)).toEqual(["logs", "cache", "tmp"]);
  });
});

describe("answering rules", () => {
  it("needs a comment only where the choice asks for one", () => {
    const open = decision("d1");
    expect(commentRule(open, "changes")).toBe("required");
    expect(commentRule(open, "deploy")).toBe("optional");
    expect(commentRule(open, "land")).toBe("none");
    expect(answerProblem(open, "changes", "  ")).toMatch(/needs a comment/);
    expect(answerProblem(open, "changes", "fix the test")).toBeNull();
    expect(answerProblem(open, "deploy", "")).toBeNull();
    expect(answerProblem(open, "land", "")).toBeNull();
    expect(answerProblem(open, "bogus", "")).toMatch(/Pick/);
    expect(answerProblem(decision("d2", { state: "expired" }), "land", "")).toMatch(/no longer open/);
  });

  it("answers an open question with its comment rule", () => {
    const question = decision("q", { choices: [], comment: "required" });
    expect(answerProblem(question, "", "")).toMatch(/Write an answer/);
    expect(answerProblem(question, "", "the host's")).toBeNull();
    expect(answerProblem(decision("q2", { choices: [], comment: "optional" }), "", "")).toBeNull();
  });

  it("groups open decisions by project, newest first", () => {
    const groups = decisionsByProject([
      decision("a", { createdMs: 1n }),
      decision("b", { createdMs: 5n, project: "p2" }),
      decision("c", { createdMs: 3n }),
      decision("gone", { createdMs: 9n, state: "withdrawn" }),
    ]);
    expect(groups.map(({ project, decisions }) => [project, decisions.map(({ id }) => id)])).toEqual([
      ["p2", ["b"]],
      ["p1", ["c", "a"]],
    ]);
  });

  it("lists alerts newest first without decision notices, and finds a notice's decision", () => {
    const pending = [notice(1n), notice(2n, "decision", { decision: "d9" }), notice(3n, "task_failed")];
    expect(inboxAlerts(pending).map(({ id }) => id)).toEqual([3n, 1n]);
    expect(notifiedDecision(pending[1]!)).toBe("d9");
    expect(notifiedDecision(pending[0]!)).toBeUndefined();
  });

  it("names askers and what a deadline does", () => {
    expect(askerLabel("flow:deliver#r12")).toBe("flow deliver");
    expect(askerLabel("host")).toBe("you");
    expect(askerLabel("claude")).toBe("claude");
    const now = 1_000_000_000;
    const timed = decision("d", { deadlineMs: BigInt(now + 3 * 3_600_000), defaultChoice: "changes" });
    expect(deadlineLabel(timed, now)).toBe("Unanswered in 3h, Request changes applies.");
    expect(deadlineLabel(decision("d", { deadlineMs: BigInt(now - 1), defaultChoice: "land" }), now)).toBe(
      "Deadline passed: Land applies.",
    );
    const noDefault = decision("d", { deadlineMs: BigInt(now + 3_600_000) });
    expect(deadlineLabel(noDefault, now)).toBe("The run will time out in 1h without an answer.");
    expect(deadlineLabel(noDefault, now + 3_600_000)).toBe("Deadline passed without an answer.");
    expect(deadlineLabel(decision("d"), now)).toBeNull();
  });
});

describe("decision links", () => {
  const scope = (worktree: string, name: string, projectId: string) =>
    ({
      key: worktree,
      project: projectId,
      projectId,
      worktree,
      name,
      label: name,
      root: `/${name}`,
      branch: name,
    }) as const;

  it("resolves a worktree by ID, else by name within the decision's project", () => {
    const scopes = [scope("w1", "fix", "p1"), scope("w2", "fix", "p2"), scope("w3", "other", "p1")];
    expect(worktreeScope(scopes, "w3")?.worktree).toBe("w3");
    expect(worktreeScope(scopes, "fix", "p2")?.worktree).toBe("w2");
    expect(worktreeScope(scopes, "gone", "p1")).toBeUndefined();
  });

  it("keeps an ID lookup inside the decision's project: every project has a main checkout", () => {
    const scopes = [
      { ...scope("main", "main", "pa"), key: "pa/main" },
      { ...scope("main", "main", "pb"), key: "pb/main" },
    ];
    expect(worktreeScope(scopes, "main", "pb")?.key).toBe("pb/main");
    expect(worktreeScope(scopes, "main", "pa")?.key).toBe("pa/main");
    expect(worktreeScope(scopes, "main", "pc")).toBeUndefined();
  });

  it("adds the decision's run when its context does not name it", () => {
    const withRun = decision("d", { run: "r-12", about: [{ kind: "worktree", id: "w1", label: "fix" }] });
    expect(decisionLinks(withRun).map(({ kind, id }) => `${kind}:${id}`)).toEqual(["worktree:w1", "run:r-12"]);
    const named = decision("d", { run: "r-12", about: [{ kind: "run", id: "r-12", label: "deliver #12" }] });
    expect(decisionLinks(named).map(({ label }) => label)).toEqual(["deliver #12"]);
    expect(decisionLinks(decision("d"))).toEqual([]);
    expect(linkOpens({ kind: "worktree" })).toBe(true);
    expect(linkOpens({ kind: "run" })).toBe(true);
    expect(linkOpens({ kind: "check" })).toBe(false);
  });

  it("opens a flow link's PROJECT/NAME on that flow's page", () => {
    expect(linkOpens({ kind: "flow" })).toBe(true);
    expect(flowLinkTarget("p1/deliver")).toEqual({ project: "p1", name: "deliver" });
    for (const malformed of ["deliver", "/deliver", "p1/", "p1/a/b"]) expect(flowLinkTarget(malformed)).toBeNull();
    const opened: unknown[][] = [];
    const app = { workspace: { open: (...args: unknown[]) => opened.push(args) } } as unknown as AppContext;
    openFlowLink(app, create(FlowLinkSchema, { kind: "flow", id: "p1/deliver", label: "deliver" }));
    expect(opened).toEqual([["flow", { project: "p1", name: "deliver" }, { reuseBy: ["project", "name"] }]]);
  });
});

describe("card links", () => {
  const catalog = (cards: { id: string; key: string }[]) =>
    create(BoardCatalogSchema, { boards: [{ id: "b1", columns: [{ id: "c1", cards }] }] });

  const nowhere = () => Promise.resolve(create(BoardCatalogSchema));

  it("waits for a catalog not read yet and resolves a key to the card's ID", async () => {
    const daemon = await routedHub();
    const read = deferred<BoardCatalog>();
    const boards = new Resource<BoardCatalog>(daemon.hub, { load: () => read.promise });
    let resolved: unknown = "pending";
    void resolveCardLink({ catalog: boards, readCard: nowhere }, "SW-44").then((found) => {
      resolved = found;
    });
    await tick();
    expect(resolved).toBe("pending");
    read.resolve(catalog([{ id: "c-0042", key: "SW-44" }]));
    await tick();
    expect(resolved).toEqual({ board: "b1", card: "c-0042", archived: false });
  });

  it("reads again for a card the held catalog lacks, and reports one that is nowhere", async () => {
    const daemon = await routedHub();
    let cards = [{ id: "c-1", key: "SW-1" }];
    let failure: string | null = null;
    const boards = new Resource<BoardCatalog>(daemon.hub, {
      load: async () => {
        if (failure) throw new Error(failure);
        return catalog(cards);
      },
    });
    boards.retain();
    await tick();
    cards = [...cards, { id: "c-2", key: "SW-2" }];
    expect(await resolveCardLink({ catalog: boards, readCard: nowhere }, "SW-2")).toEqual({
      board: "b1",
      card: "c-2",
      archived: false,
    });
    expect(await resolveCardLink({ catalog: boards, readCard: nowhere }, "c-1")).toEqual({
      board: "b1",
      card: "c-1",
      archived: false,
    });
    expect(await resolveCardLink({ catalog: boards, readCard: nowhere }, "SW-9")).toBeNull();
    const archived = create(BoardCatalogSchema, {
      boards: [{ id: "b1", columns: [{ id: "c1", archivedCards: [{ id: "c-9", key: "SW-9", archivedMs: 5n }] }] }],
    });
    const readCard = () => Promise.resolve(archived);
    expect(await resolveCardLink({ catalog: boards, readCard }, "SW-9")).toEqual({
      board: "b1",
      card: "c-9",
      archived: true,
    });
    failure = "boards unavailable";
    await expect(resolveCardLink({ catalog: boards, readCard: nowhere }, "SW-9")).rejects.toThrow("boards unavailable");
  });
});

describe("opening a decision", () => {
  it("scrolls once per navigation, once the decision is listed, not on every snapshot", () => {
    const opened = { decision: "d2", nav: "1" };
    expect(pendingScroll(opened, new Set(["d1"]), "")).toBeNull();
    const request = pendingScroll(opened, new Set(["d1", "d2"]), "");
    expect(request).not.toBeNull();
    // Later snapshots with the decision still listed leave the scroll alone.
    expect(pendingScroll(opened, new Set(["d1", "d2", "d3"]), request!)).toBeNull();
    // Opening it again is a new navigation.
    expect(pendingScroll({ decision: "d2", nav: "2" }, new Set(["d2"]), request!)).not.toBeNull();
    expect(pendingScroll({}, new Set(["d2"]), "")).toBeNull();
  });
});
