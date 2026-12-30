//! Canned workspace data for the landing-page demo: one project, a few agents, and the
//! replies the views read. Invented content; shapes follow `shared/slopworld.proto`.

import type { MessageInitShape } from "@bufbuild/protobuf";
import type {
  BoardCardSchema,
  LibraryItemSchema,
  NotificationSchema,
  ProjectSchema,
  SessionConfigSchema,
  SessionViewSchema,
  TaskSchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import { cannedText } from "./content";
import type { DemoDaemon } from "./daemon";
import {
  addEntry,
  allFiles,
  type Checkout,
  cannedCheckout,
  cannedHead,
  checkoutOf,
  counts,
  type Files,
  type GitFile,
  gitStatus,
  hiddenPath,
  ignorer,
  isDir,
  isFile,
  join,
  leaf,
  move,
  parent,
  patch,
  working,
  writeFile,
} from "./files";
import { DemoFlows } from "./flows";
import { ostCatalog } from "./ost";

export type SessionInit = MessageInitShape<typeof SessionViewSchema>;
export type TaskInit = MessageInitShape<typeof TaskSchema>;
export type CardInit = MessageInitShape<typeof BoardCardSchema>;
type ProjectInit = MessageInitShape<typeof ProjectSchema>;
type LibraryInit = MessageInitShape<typeof LibraryItemSchema>;
type NoticeInit = MessageInitShape<typeof NotificationSchema>;
type ConfigInit = MessageInitShape<typeof SessionConfigSchema>;
/** A worktree as the daemon lists it (`Worktree`), less the attachments it works out on reading. */
interface WorktreeInit {
  id: string;
  projectId: string;
  name: string;
  path: string;
  phase: string;
  branch: string;
  head: string;
  base?: string;
  managed?: boolean;
}
/** The parts of the agent editor's draft the launch preview repeats. */
interface PreviewDraft {
  command?: string;
  sandbox?: string[];
  network?: string;
  limits?: { memoryMb?: number; pids?: number; nofile?: number; cpuPct?: number };
  autostart?: boolean;
  autoResume?: boolean;
  persistentTmp?: boolean;
}
/** A column of the demo board. */
export type Column = "todo" | "doing" | "review" | "done";
/** Board edits as the client sends them (`BoardEdit` in the protocol). */
type BoardEdit = Partial<
  Record<
    "action" | "card" | "column" | "before" | "text" | "kind" | "prefix" | "description" | "priority" | "assignee",
    string
  >
> & {
  entryId?: bigint;
  data?: Uint8Array;
  labels?: string[];
  links?: { kind?: string; target?: string }[];
};
/** A list on the demo board; `role` is what land and moves by role treat it as. */
interface BoardList {
  id: string;
  name: string;
  role?: string;
}
/** Each agent preset's private transcript paths, as its preset lists them. */
const PRIVATE: Record<string, string[]> = {
  claude: ["~/.claude/projects", "/tmp/claude-state"],
  codex: ["~/.codex/sessions", "~/.codex/archived_sessions"],
};

export const HOME = "/home/dev";
export const ROOT = `${HOME}/git/slopworld`;
const now = Date.now();
export const minutesAgo = (minutes: number) => BigInt(Math.round(now - minutes * 60_000));

const project: ProjectInit = {
  id: "p-slopworld",
  name: "slopworld",
  dir: "~/git/slopworld",
  expandedDir: ROOT,
  mounts: [
    { from: "~/.config/git", to: "~/.config/git", mode: "ro" },
    { from: "~/.cargo/registry", to: "~/.cargo/registry", mode: "cache" },
  ],
};

const rule = (text: string) => ({ enabled: true, text });

/** The briefing rules' built-in texts, as in `slopd/src/shared/briefing.rs`. */
const builtinInstructions = {
  worktrees: rule(
    "Change files only in a worktree, never in the project's main checkout. If your task names a worktree, use it; otherwise create one with `slopctl worktree create --name NAME --base BRANCH`. Do not use `git worktree` or your app's own worktree tools. One worktree may serve several related cards. Remove it with `slopctl worktree remove ID` (IDs: `slopctl worktree list`); if it refuses because of ignored build output, run `git clean -fdX` in that worktree first.",
  ),
  delegation: rule(
    "Hand work to another agent with `slopctl worker spawn --template NAME --worktree ID TASK` (template names: `slopctl template list`; the worktree is optional), not your app's built-in subagents. Then run `slopctl task wait ID` once, without a short timeout; it returns when the task ends. Exit status 3 means that the worker stalled: look at it, then send a follow-up and wait again, or cancel the task and spawn from another template. If a dialog holds the worker, ask the user to answer it. Do not poll `task show`, `task list` or `status`.",
  ),
  board: rule(
    "Find cards with `slopctl board show --search TEXT` and read one with `slopctl board card KEY`. Take one with `slopctl board assign KEY` (one assignee per card) and move it to {{ in_progress }}: `slopctl board move-card KEY --role in_progress` (or name the column). Plan as checklist items (`slopctl board check-add KEY TEXT`) and tick them as they land (`slopctl board check KEY ITEM`). Link the worktree, related cards and tasks as soon as they exist: `slopctl board link KEY worktree ID`. Comment only what a later reader needs: decisions, findings that change the plan, what was left out. File a finding outside the card's scope as a new card, after searching for an existing one: `slopctl board add-card COLUMN TITLE --description-file FILE --label NAME --priority LEVEL --link card:KEY`. Its key is on the first line printed; never guess it. While a card waits for a decision, keep it in {{ blocked }}.",
  ),
  finishing: rule(
    "Commit your work in the worktree, run the project's checks with `slopctl check run --worktree ID --wait` and fix what fails. If the work has a card, comment what to try and what you did not verify, then move it to {{ review }}.",
  ),
  asking: rule(
    "When you are blocked or need a decision, do not guess. Ask with `slopctl decision ask TEXT --choice A --choice B` and wait with `slopctl decision wait ID`.",
  ),
};

/** The picture on SW-42: the failed launch as its reporter saw it. Drawn here, so the demo ships no image file. */
const LAUNCH_ERROR = `<svg xmlns="http://www.w3.org/2000/svg" width="720" height="250" font-family="monospace" font-size="15">
<rect width="720" height="250" fill="#1c1c1c"/>
<text x="20" y="38" fill="#8a8a8a">$ slopctl agent start docs-links</text>
<text x="20" y="72" fill="#d3d3d3">Starting docs-links in slopworld...</text>
<text x="20" y="106" fill="#e06c5a">error: sandbox plan failed</text>
<text x="20" y="132" fill="#e06c5a">  bind source does not exist:</text>
<text x="20" y="158" fill="#d3d3d3">  ~/.config/git/allowed_signers -> /mnt/keys/allowed_signers</text>
<text x="20" y="200" fill="#8a8a8a">$ ls -l ~/.config/git/allowed_signers</text>
<text x="20" y="226" fill="#d3d3d3">lrwxrwxrwx 1 dev dev 27 allowed_signers -> /mnt/keys/allowed_signers</text>
</svg>`;

/** A quick-open score: every query character in order, more for runs and for hits in the
 * file name. `undefined` when the path does not match. */
function fuzzy(path: string, query: string): number | undefined {
  let score = 0;
  let at = -1;
  const name = path.lastIndexOf("/") + 1;
  for (const ch of query) {
    if (ch === " ") continue;
    const next = path.indexOf(ch, at + 1);
    if (next < 0) return undefined;
    score += (next === at + 1 ? 3 : 1) + (next >= name ? 2 : 0);
    at = next;
  }
  return score;
}

/** A search's include or exclude list: comma-separated globs. A glob matches a path, one of
 * its directories, or the name of either, so `target` leaves out everything under it. */
function glob(list: string | null): ((path: string) => boolean) | undefined {
  const globs = (list ?? "")
    .split(",")
    .map((each) => each.trim())
    .filter(Boolean)
    .map(
      (each) =>
        new RegExp(
          `^${each
            .replace(/[.+^${}()|[\]\\]/g, "\\$&")
            .replace(/\*\*/g, "\u0000")
            .replace(/\*/g, "[^/]*")
            .replace(/\?/g, "[^/]")
            .replace(/\u0000/g, ".*")}$`,
        ),
    );
  if (!globs.length) return undefined;
  return (path) => {
    const parts = path.split("/");
    const candidates = [...parts.map((_, i) => parts.slice(0, i + 1).join("/")), ...parts];
    return globs.some((each) => candidates.some((candidate) => each.test(candidate)));
  };
}

let nextRun = 1n;

/** The main checkout's scope key, as `scopeKey()` builds it. */
const SCOPE = JSON.stringify(["p-slopworld", "main"]);

function shell(
  name: string,
  options: { dir?: string; label?: string; project?: string; running?: boolean } = {},
): SessionInit {
  return {
    id: `s-${name}`,
    name,
    label: options.label ?? "",
    host: true,
    project: options.project ?? "",
    dir: options.dir ?? ROOT,
    runtime: {
      alive: true,
      processRunning: !!options.running,
      runId: nextRun++,
      cols: 100,
      rows: 30,
      stateSince: minutesAgo(12),
    },
  };
}

/** Terminal titles as the programs set them: what each agent is doing. */
const TITLES: Readonly<Record<string, string>> = {
  lead: "Fix the preset path check",
  docs: "Rewrite the sandbox overview",
  "docs-links": "All 41 links resolve",
  tests: "Running the terminal e2e specs",
  "preset-review": "Review of preset-path-check: approve",
};

/** The scope a file or diff pane of the main checkout belongs to. */
export const fileScope = { scope: SCOPE, source: "files" };

export function agent(
  name: string,
  command: string,
  state: "working" | "idle" | "down",
  extra: SessionInit = {},
): SessionInit {
  const base: SessionInit = {
    id: `s-${name}`,
    name,
    project: "slopworld",
    dir: ROOT,
    runtime: {
      state,
      title: state === "down" ? "" : (TITLES[name] ?? ""),
      alive: state !== "down",
      processRunning: state !== "down",
      cols: 100,
      rows: 30,
      runId: nextRun++,
      stateSince: minutesAgo(state === "working" ? 3 : 41),
      lastChange: minutesAgo(1),
    },
    launch: {
      stateId: name,
      autostart: true,
      autoResume: true,
      command,
      commandPreset: command,
      agent: command,
      network: "private",
      resumeSupported: true,
      sandbox: [command, "rust"],
      limits: { cpuPct: 400, memoryMb: 8192 },
      permissions: {
        followup: "project_agents",
        cancel: "project_agents",
        terminal: "own_workers",
        lifecycle: "own_workers",
        boardAccess: "write",
        boards: "project",
        spawn: "project",
        worktrees: "project",
        flows: "project",
      },
    },
  };
  return { ...base, ...extra } as SessionInit;
}

const comment = (id: number, author: string, text: string, minutes: number) => ({
  id: BigInt(id),
  author,
  text,
  timestampMs: minutesAgo(minutes),
});

function card(key: string, title: string, extra: CardInit = {}): CardInit {
  return { id: `c-${key}`, key, title, ...extra } as CardInit;
}

const libraryItems: LibraryInit[] = [
  { name: "Review instructions", kind: "prompt", text: "Review the changes for correctness and missing tests." },
  { name: "Explain this project", kind: "prompt", agentTemplate: "review", text: "Read the README and summarize it." },
  { name: "Working tree status", kind: "shell", host: true, project: "slopworld", text: "git status --short" },
  { name: "Count lines", kind: "fa", command: "wc -l {{ absolute_path }}", mode: "show_result" },
];

/** Refuse a request as the daemon does: the client shows `message`. */
function refuse(status: number, message: string): never {
  throw new DaemonHttpError(status, new Uint8Array(), message);
}

/** A commit: its subject, its parent and every file it holds. */
interface Commit {
  subject: string;
  parent?: string;
  signed: boolean;
  files: Files;
}
/** The commit main's checkout is on as the page opens. */
const HEAD = "6d3f7b2";
/** The preset-path-check worktree: its id, and its two commits that main lacks. */
const PRESET = "5f2c9a81d4e07b36";

/** The commits as the page opens: HEAD, and preset-path-check's two on top of it. */
function cannedLog(): Record<string, Commit> {
  const head = cannedHead();
  const first = {
    ...head,
    "slopd/src/sandbox/mod.rs": `${head["slopd/src/sandbox/mod.rs"]}\n/// Binds a launch skipped because their source is missing.\npub type Skipped = Vec<PathBuf>;\n`,
  };
  const second = {
    ...first,
    "notes/sandbox-isolation.md": `${head["notes/sandbox-isolation.md"]}\nA bind whose source is a dangling symlink is skipped, like a missing one.\n`,
  };
  return {
    [HEAD]: { subject: "Check preset paths before launch", signed: true, files: head },
    a41c9e0: { subject: "Skip dangling symlink binds", parent: HEAD, signed: true, files: first },
    c27f5d3: { subject: "Note skipped binds in the isolation notes", parent: "a41c9e0", signed: true, files: second },
  };
}

/** A short commit id no other commit has. */
let commitNumber = 0x3a7;
const newCommit = () => ((++commitNumber * 0x9e3779b1) >>> 0).toString(16).padStart(8, "0").slice(0, 7);
/** A worktree id as the daemon allocates them: 16 hex digits. */
let worktreeNumber = 0x51;
const newWorktreeId = () =>
  [0x9e3779b1, 0x85ebca77].map((k) => ((++worktreeNumber * k) >>> 0).toString(16).padStart(8, "0")).join("");

/** The templates' defaults: what an agent made from one starts with. */
const TEMPLATES: Record<string, { description: string; defaults: ConfigInit }> = {
  review: {
    description: "Read-only reviewer",
    defaults: {
      command: "codex",
      sandbox: ["codex", "rust"],
      network: "private",
      permissions: { boardAccess: "read" },
    },
  },
  tests: {
    description: "Runs the test suite and reports",
    defaults: { command: "pi", sandbox: ["pi", "rust"], network: "private", limits: { cpuPct: 400 } },
  },
  deploy: {
    description: "Release and deploy",
    defaults: { command: "claude", sandbox: ["claude"], network: "host" },
  },
};
/** Sessions the demo's own scripts drive, and the agents they start: a visitor's session
 * never takes one of these names, nor renames one. */
const SCRIPTED = ["~", "watch", "zsh", "lead", "docs", "docs-links", "tests", "review-1", "explain-1"];

/** A saved configuration's fields, without the ones a request left unset: they keep the defaults. */
function given(config: ConfigInit | undefined): ConfigInit {
  return Object.fromEntries(
    Object.entries(config ?? {}).filter(
      ([key, value]) => key !== "$typeName" && value !== undefined && !(Array.isArray(value) && !value.length),
    ),
  ) as ConfigInit;
}

/** The launch view of a saved configuration. */
function launchOf(config: ConfigInit): NonNullable<SessionInit["launch"]> {
  const command = config.command ?? "";
  return {
    stateId: config.stateId ?? "",
    command: command || config.cmd || "",
    commandPreset: command,
    agent: command,
    cmd: config.cmd,
    sandbox: config.sandbox ?? [],
    network: config.network || "private",
    limits: config.limits,
    autostart: config.autostart ?? true,
    autoResume: config.autoResume ?? true,
    persistentTmp: config.persistentTmp ?? false,
    resumeSupported: !!command,
    args: config.args,
    permissions: config.permissions,
    initialPrompt: config.initialPrompt ?? "",
  };
}

/** The saved configuration behind a canned agent. */
function configOf(session: SessionInit): ConfigInit {
  const launch = session.launch ?? {};
  return {
    name: session.name,
    label: session.label,
    stateId: launch.stateId,
    project: session.project,
    command: launch.commandPreset,
    sandbox: launch.sandbox,
    network: launch.network,
    limits: launch.limits,
    autostart: launch.autostart,
    autoResume: launch.autoResume,
    permissions: launch.permissions,
    ...(session.worker ? { worker: true, parent: session.worker.parent, taskId: session.worker.taskId } : {}),
  };
}

/** The column roles `set-column-role` accepts. */
const ROLES = ["backlog", "ready", "in_progress", "review", "blocked", "done"];
/** The edits that act on one card. */
const CARD_ACTIONS = [
  ...["move-card", "remove-card", "archive-card", "restore-card", "title", "describe", "assign", "priority"],
  ...["label", "unlabel", "comment", "edit-comment", "remove-comment", "remove-activity", "add-check", "edit-check"],
  ...["remove-check", "check", "uncheck", "link", "unlink", "attach", "detach"],
];

/** Refuse a worktree name as `slopd` does. */
function checkName(name: string): void {
  if (!name) refuse(400, "invalid worktree name");
  if (name.startsWith("-") || !/^[\p{L}\p{N} ._+@-]+$/u.test(name) || name === "." || name === "..")
    refuse(
      400,
      `invalid worktree name ${JSON.stringify(name)}: use letters, digits, spaces and . _ - + @, and do not start with -`,
    );
  if (name === "main" || /^[0-9a-f]{16}$/.test(name))
    refuse(
      400,
      `invalid worktree name ${JSON.stringify(name)}: \`main\` and 16-character hex names are reserved for the main checkout and worktree IDs`,
    );
}

/** The files the scenes' agents change in main: the staged one, the unstaged one, the untracked one. */
const STAGED_FILE = "slopd/src/sandbox/presets.rs";
export const SCRIPT_FILES = [STAGED_FILE, "slopd/src/sandbox/plan.rs", "slopd/src/sandbox/presets_tests.rs"];
/** A version of one of those files: as at HEAD, as the canned change has it, or absent. */
type Version = "head" | "changed" | "none";
const HEAD_FILES = cannedHead();

/** What a replay puts back. */
const STATE = [
  "sessions",
  "tasks",
  "columns",
  "prefix",
  "cards",
  "board",
  "pictures",
  "configs",
  "worktrees",
  "checkouts",
  "log",
  "reviewed",
  "preferences",
  "scriptCommits",
] as const;
export type WorldState = Pick<World, (typeof STATE)[number]>;

export class World {
  sessions: SessionInit[] = [
    shell("~", { dir: HOME }),
    shell("watch", { label: "just test --watch", project: "slopworld", running: true }),
    shell("zsh", { label: "zsh", project: "slopworld" }),
    agent("lead", "claude", "working"),
    agent("docs", "codex", "idle"),
    agent("docs-links", "pi", "idle", {
      worker: { enabled: true, parent: "docs", taskId: "t-116", parentBound: true, durable: true },
    }),
    agent("tests", "pi", "working"),
    agent("release", "claude", "down"),
    // Spawned by the Deliver run under review: the agent tree shows the run as its parent.
    agent("preset-review", "claude", "idle", {
      worker: { enabled: true, parent: "flow:deliver#r-12", taskId: "t-202", durable: false },
    }),
  ];

  tasks: TaskInit[] = [
    {
      id: "t-115",
      from: "host",
      to: "tests",
      body: "Run the e2e suite on this branch and report anything flaky.",
      status: "working",
      note: "Workspace specs pass; terminal specs running",
      createdMs: minutesAgo(18),
      updatedMs: minutesAgo(2),
      history: [
        { sender: "host", status: "queued", timestampMs: minutesAgo(18) },
        { sender: "tests", status: "accepted", timestampMs: minutesAgo(17) },
        {
          sender: "tests",
          status: "working",
          note: "Workspace specs pass; terminal specs running",
          timestampMs: minutesAgo(2),
        },
      ],
    },
    {
      id: "t-116",
      from: "docs",
      to: "docs-links",
      body: "Check every link in the sandbox chapter. Do not edit files.",
      status: "done",
      note: "All 41 links resolve.",
      createdMs: minutesAgo(70),
      updatedMs: minutesAgo(52),
      worker: { session: "docs-links", parent: "docs", durable: true },
      history: [
        { sender: "docs", status: "queued", timestampMs: minutesAgo(70) },
        { sender: "docs-links", status: "accepted", timestampMs: minutesAgo(69) },
        { sender: "docs-links", status: "done", note: "All 41 links resolve.", timestampMs: minutesAgo(52) },
      ],
    },
    {
      id: "t-117",
      from: "host",
      to: "docs",
      body: "Rewrite the sandbox overview so it states the threat model first.",
      status: "done",
      note: "Rewrote the overview and linked the security model.",
      createdMs: minutesAgo(95),
      updatedMs: minutesAgo(44),
      history: [
        { sender: "host", status: "queued", timestampMs: minutesAgo(95) },
        { sender: "docs", status: "accepted", timestampMs: minutesAgo(94) },
        { sender: "docs", status: "working", note: "Reading the security page", timestampMs: minutesAgo(80) },
        {
          sender: "docs",
          status: "done",
          note: "Rewrote the overview and linked the security model.",
          timestampMs: minutesAgo(44),
        },
      ],
    },
  ];

  /** The board's lists in display order; each holds `cards[id]`. */
  columns: BoardList[] = [
    { id: "todo", name: "Todo", role: "ready" },
    { id: "doing", name: "Doing", role: "in_progress" },
    { id: "review", name: "Review", role: "review" },
    { id: "done", name: "Done", role: "done" },
  ];
  /** The prefix of card keys. */
  prefix = "SW";
  /** Each list's cards, archived ones included (`archivedMs` set). */
  cards: Record<Column, CardInit[]> & Record<string, CardInit[]> = {
    todo: [
      card("SW-44", "DNS proxy for granular network access", {
        priority: "high",
        labels: ["sandbox", "network"],
        description: "Private networking is all or nothing. Let an agent reach a list of hosts and nothing else.",
        checklist: [
          { id: 1n, text: "Resolver that answers only for listed hosts", done: false },
          { id: 2n, text: "Per-agent host list in the editor", done: false },
          { id: 3n, text: "Docs: what a proxy does not stop", done: false },
        ],
        comments: [comment(1, "host", "Start from the crates.io and GitHub case.", 310)],
        activity: [comment(2, "host", "Created the card", 312)],
      }),
      card("SW-45", "Per-agent disk quota", {
        labels: ["sandbox"],
        links: [{ kind: "card", target: "c-SW-44" }],
        activity: [comment(1, "host", "Created the card", 300)],
      }),
      card("SW-46", "Time zone picker in Settings", {
        labels: ["ui"],
        comments: [
          comment(1, "tests", "Settings shows times in UTC; the picker should follow the browser's zone.", 95),
        ],
        activity: [comment(2, "tests", "Created the card", 96)],
      }),
    ],
    doing: [
      card("SW-42", "Fix the preset path check", {
        assignee: "lead",
        priority: "high",
        labels: ["sandbox", "bug"],
        description:
          "A bind whose source is a dangling symlink aborts the launch. Skip it like any missing path, and say so in the launch preview.",
        checklist: [
          { id: 1n, text: "Reproduce with a dangling symlink", done: true },
          { id: 2n, text: "Skip the bind instead of failing", done: false },
          { id: 3n, text: "Test for the dangling case", done: false },
          { id: 4n, text: "Review by a second agent", done: false },
        ],
        links: [
          { kind: "worktree", target: PRESET },
          { kind: "card", target: "c-SW-40" },
          { kind: "url", target: "https://slopworld.space/docs/sandbox/sandbox-presets" },
        ],
        attachments: [
          {
            id: "a-1",
            name: "launch-error.png",
            mime: "image/png",
            size: 48212n,
            author: "host",
            timestampMs: minutesAgo(64),
          },
        ],
        comments: [
          comment(1, "host", "docs-links would not start this morning. Picture attached.", 64),
          comment(3, "lead", "Reproduced: resolve_bind checks exists(), which follows the link.", 51),
          comment(4, "host", "Skip it, and say so in the launch preview.", 48),
        ],
        activity: [
          comment(2, "host", "Created the card", 65),
          comment(5, "host", "Attached launch-error.png", 64),
          comment(6, "host", "Assigned to lead", 58),
          comment(7, "lead", "Moved to Doing", 58),
          comment(8, "lead", "Linked worktree preset-path-check", 57),
          comment(9, "lead", "Checked: Reproduce with a dangling symlink", 51),
        ],
      }),
      card("SW-43", "Rewrite sandbox docs", {
        assignee: "docs",
        labels: ["docs"],
        links: [{ kind: "task", target: "t-117" }],
        checklist: [
          { id: 1n, text: "Overview", done: true },
          { id: 2n, text: "Security model", done: true },
          { id: 3n, text: "Preset reference", done: false },
        ],
        comments: [comment(1, "docs", "Overview rewritten and linked to the security model.", 44)],
        activity: [comment(2, "host", "Created the card", 190), comment(3, "docs", "Moved to Doing", 120)],
      }),
    ],
    review: [
      card("SW-40", "Resume the last conversation after restart", {
        assignee: "tests",
        labels: ["agents"],
        links: [{ kind: "task", target: "t-115" }],
        checklist: [
          { id: 1n, text: "Claude", done: true },
          { id: 2n, text: "Codex", done: true },
          { id: 3n, text: "e2e spec", done: true },
        ],
        comments: [comment(1, "tests", "Workspace specs pass; terminal specs still running.", 2)],
        activity: [comment(2, "host", "Created the card", 1500), comment(3, "tests", "Moved to Review", 20)],
      }),
    ],
    done: [
      card("SW-38", "Stage and unstage from the Git tab", {
        labels: ["git", "ui"],
        activity: [comment(1, "lead", "Moved to Done", 2900)],
      }),
      card("SW-39", "Paste images into remote agents", {
        labels: ["agents"],
        activity: [comment(1, "docs", "Moved to Done", 1700)],
      }),
    ],
  };

  /** The board itself: whether the project has one, its revision, and the counters that keep keys and ids unique. */
  board = { name: "slopworld", enabled: true, revision: 1, issued: 46, cardsMade: 0, listsMade: 0 };
  /** Pictures a visitor attached to cards, by attachment id. */
  pictures = new Map<string, { mime: string; data: Uint8Array }>();
  /** The worktree head each card had when it entered review, by card id, then worktree id. */
  reviewed: Record<string, Record<string, string>> = {};

  /** Each agent's saved configuration, as the config file holds it. */
  configs: ConfigInit[] = this.sessions.flatMap((each) => (each.host ? [] : [configOf(each)]));

  /** The project's checkouts: the main one first. A worktree's `landed` is the tip a land
   * fast-forwarded main to, so a later land only cleans up. */
  worktrees: (WorktreeInit & { landed?: string })[] = [
    { id: "main", projectId: "p-slopworld", name: "main", path: ROOT, phase: "ready", branch: "main", head: HEAD },
    {
      id: PRESET,
      projectId: "p-slopworld",
      name: "preset-path-check",
      path: `${ROOT}/.worktrees/preset-path-check`,
      phase: "ready",
      branch: "preset-path-check",
      base: "main",
      managed: true,
      head: "c27f5d3",
    },
  ];
  /** Every commit, by short id. */
  log: Record<string, Commit> = cannedLog();
  /** Each checkout's files, by worktree id. */
  checkouts: Record<string, Checkout> = { main: cannedCheckout(), [PRESET]: checkoutOf(this.log.c27f5d3!.files) };
  /** The client's preferences: they last until the replay starts over. */
  preferences = {
    revision: 1n,
    sharedJson: JSON.stringify({ colorMode: "dark", uiThemeDark: "slopworld-moss" }),
    // The jukebox plays here: the demo has no host player.
    deviceJson: JSON.stringify({ radioOutput: "local" }),
  };

  /** Everything a visitor or a scene changes, so a replay can start over from it. */
  snapshot(): WorldState {
    return structuredClone(Object.fromEntries(STATE.map((key) => [key, this[key]]))) as WorldState;
  }

  /** Start over from `state`: the data, and every terminal, which the scenes draw again. */
  restore(state: WorldState): void {
    const revision = this.preferences.revision;
    Object.assign(this, structuredClone(state));
    this.generation++;
    this.daemon.reset();
    // The client keeps preferences it has read; a newer revision makes it read them again.
    this.preferences.revision = revision + 1n;
    this.daemon.emit({ case: "clientPreferencesChanged", value: { revision: this.preferences.revision } });
    this.board.revision++;
  }

  /** Commits the scenes made on main, which their reset takes back. */
  scriptCommits: string[] = [];

  /** Whether a scene may still change `path` in main: neither its text nor its index holds
   * anything but the versions the scenes write, so a visitor's edit stays. */
  #scripted(path: string): boolean {
    const checkout = this.checkouts.main!;
    const known = [HEAD_FILES[path], cannedText(path), undefined];
    return known.includes(working(checkout, path)) && known.includes(checkout.index[path]);
  }

  /** Put one of the scenes' files of main at a canned version: as at HEAD, as changed, or absent. */
  scriptSet(path: string, versions: { work?: Version; index?: Version }): void {
    if (!this.#scripted(path)) return;
    const checkout = this.checkouts.main!;
    const text = (version: Version) =>
      version === "head" ? HEAD_FILES[path] : version === "changed" ? cannedText(path) : undefined;
    if (versions.work) writeFile(checkout, path, text(versions.work));
    if (versions.index) {
      const staged = text(versions.index);
      if (staged === undefined) delete checkout.index[path];
      else checkout.index[path] = staged;
    }
  }

  /** Stage one of the scenes' files of main as it is. */
  scriptStage(path: string): void {
    if (!this.#scripted(path)) return;
    const checkout = this.checkouts.main!;
    const work = working(checkout, path);
    if (work === undefined) delete checkout.index[path];
    else checkout.index[path] = work;
  }

  /** Commit what the scenes staged in main; their other staged files stay staged. */
  scriptCommit(subject: string): void {
    const checkout = this.checkouts.main!;
    const paths = SCRIPT_FILES.filter((path) => this.#scripted(path) && checkout.index[path] !== checkout.base[path]);
    if (!paths.length) return;
    const main = this.worktrees.find((each) => each.id === "main")!;
    this.scriptCommits = [...this.scriptCommits, this.#commit(main, subject, paths)];
    this.#publishProjects();
  }

  /** The scenes' files of main as the page opened on them, and the scenes' commits taken
   * back while main still sits on one. */
  scriptReset(): void {
    const main = this.worktrees.find((each) => each.id === "main")!;
    const checkout = this.checkouts.main!;
    if (this.scriptCommits.includes(main.head)) {
      let head = main.head;
      while (this.scriptCommits.includes(head)) head = this.log[head]!.parent!;
      for (const path of SCRIPT_FILES) {
        const text = this.log[head]!.files[path];
        if (text === undefined) delete checkout.base[path];
        else checkout.base[path] = text;
      }
      this.worktrees = this.worktrees.map((each) => (each.id === "main" ? { ...each, head } : each));
      this.scriptCommits = [];
    }
    for (const path of SCRIPT_FILES) {
      if (checkout.base[path] !== HEAD_FILES[path]) continue;
      this.scriptSet(path, {
        work: "changed",
        index: path === STAGED_FILE ? "changed" : path in HEAD_FILES ? "head" : "none",
      });
    }
    this.#publishProjects();
  }

  /** Bumped by every replay: a program's late answer checks it before writing. */
  generation = 0;

  /** Flows, runs and the Inbox; the Deliver scene drives its scripted run through it. */
  readonly flows: DemoFlows;

  constructor(readonly daemon: DemoDaemon) {
    this.flows = new DemoFlows(daemon);
    daemon.greeting = () => [
      {
        case: "capabilities",
        value: {
          runtime: "native",
          hostname: "tank",
          perSessionLimits: true,
          findFiles: true,
          radioRelay: true,
          terminal: { scrollbackLines: 5000, minCols: 20, maxCols: 400, minRows: 5, maxRows: 200 },
        },
      },
      { case: "sessions", value: { sessions: this.sessions } },
      { case: "projects", value: this.projects() },
      { case: "library", value: { library: libraryItems } },
      { case: "usage", value: this.usage() },
    ];
    daemon.on("health", () => ({ ok: true, version: "0.3.0", hostname: "tank", protocolVersion: 2 }));
    daemon.on("sessions", () => ({ sessions: this.sessions }));
    daemon.on("session", ({ params }) => this.sessions.find((each) => each.name === params.name));
    daemon.on("projects", () => this.projects());
    daemon.on("worktrees", () => ({ worktrees: this.projects().checkouts[0]!.worktrees }));
    daemon.on("library", () => ({ library: libraryItems }));
    daemon.on("jukebox", () => ostCatalog);
    daemon.on("usage", () => this.usage());
    daemon.on("tasks", () => ({ tasks: this.tasks }));
    daemon.on("task", ({ params }) => ({ task: this.tasks.find((each) => each.id === params.id) }));
    daemon.on("boards", ({ query }) => {
      // The revision moves with every edit: a reader holding it gets `unchanged`.
      const revision = String(this.board.revision);
      if (query.get("since") === revision && !query.get("card") && !query.get("task"))
        return { unchanged: true, revision };
      return {
        ...this.boards(query.get("archived") === "true", {
          summary: query.get("summary") === "true",
          cards: query.getAll("card").filter(Boolean),
          task: query.get("task") ?? "",
        }),
        revision,
      };
    });
    daemon.on("boardAttachment", ({ params }) => {
      const id = params.id ?? "";
      const picture = this.pictures.get(id);
      if (picture) return picture;
      // The canned picture on SW-42, while the card still holds it.
      const held = this.columns.some(({ id: list }) =>
        this.cards[list]?.some((card) => card.attachments?.some((each) => each.id === id)),
      );
      if (id === "a-1" && held) return { mime: "image/svg+xml", data: new TextEncoder().encode(LAUNCH_ERROR) };
      return refuse(404, "attachment not found");
    });
    daemon.on("templates", () => ({
      templates: Object.entries(TEMPLATES).map(([name, { description, defaults }]) => ({
        name,
        version: 1n,
        description,
        defaults,
      })),
    }));
    daemon.on("presets", () => ({
      dir: "~/.config/slopworld/sandbox_presets",
      commands: [
        {
          name: "claude",
          kind: "agent",
          description: "Claude Code",
          cmd: "claude",
          sandbox: ["claude"],
          source: "builtin",
        },
        { name: "codex", kind: "agent", description: "Codex CLI", cmd: "codex", sandbox: ["codex"], source: "builtin" },
        { name: "pi", kind: "agent", description: "pi", cmd: "pi", sandbox: ["pi"], source: "builtin" },
      ],
      presets: [
        { name: "claude", description: "Claude Code configuration and login", source: "builtin" },
        { name: "codex", description: "Codex configuration and login", source: "builtin" },
        { name: "pi", description: "pi configuration", source: "builtin" },
        {
          name: "rust",
          description: "Cargo and rustup toolchains",
          source: "builtin",
          ro: ["~/.rustup"],
          cache: ["~/.cargo/registry"],
        },
      ],
    }));
    daemon.on("browse", ({ query }) => {
      const path = query.get("path") ?? ROOT;
      const found = this.locate(path);
      const listing = found && isDir(found.checkout, found.path) ? found.checkout.tree[found.path]! : undefined;
      if (!found || !listing) return refuse(404, `No such file or directory: ${path}`);
      const { checkout } = found;
      const hidden = query.get("hidden") === "true";
      const wantFiles = query.get("files") === "true";
      const filter = query.get("filter") ?? "";
      const limit = Math.min(Math.max(Number(query.get("limit")) || 500, 1), 500);
      const hideIgnored = query.get("gitignore") === "true";
      const ignored = ignorer(checkout);
      const inside = (name: string) => join(found.path, name);
      const shown = (name: string) => (hidden || !name.startsWith(".")) && name.includes(filter);
      let dirs = (listing.dirs ?? []).filter(shown);
      let files = wantFiles ? (listing.files ?? []).filter(shown) : [];
      if (hideIgnored) {
        dirs = dirs.filter((name) => !ignored(inside(name), true));
        files = files.filter((name) => !ignored(inside(name), false));
      }
      const truncated = dirs.length + files.length > limit;
      dirs = dirs.slice(0, limit);
      files = files.slice(0, Math.max(limit - dirs.length, 0));
      const empty = (name: string) => {
        const entries = checkout.tree[inside(name)] ?? {};
        return ![...(entries.dirs ?? []), ...(entries.files ?? [])].some((each) => hidden || !each.startsWith("."));
      };
      return {
        path,
        parent: path === "/" ? undefined : parent(path) || "/",
        dirs,
        emptyDirs: wantFiles ? dirs.filter(empty) : [],
        gitignoredDirs: hideIgnored ? [] : dirs.filter((name) => ignored(inside(name), true)),
        files,
        gitignoredFiles: hideIgnored ? [] : files.filter((name) => ignored(inside(name), false)),
        truncated,
      };
    });
    daemon.on("git", ({ query }) => {
      const path = query.get("path") ?? ROOT;
      const found = this.locate(path);
      if (!found) return { repo: false, path };
      const files = this.git(found.id);
      const sum = (list: GitFile[], pick: (file: GitFile) => bigint) =>
        list.reduce((total, file) => total + pick(file), 0n);
      return {
        repo: true,
        path,
        root: found.tree.path,
        branch: found.tree.branch,
        changed: BigInt(files.length),
        added: sum(files, (file) => file.added),
        deleted: sum(files, (file) => file.deleted),
        countsComplete: true,
        files,
        parent: found.id === "main" ? undefined : this.#parent(found.tree),
      };
    });
    daemon.on("config", () => ({
      path: "~/.config/slopworld/config.toml",
      values: {
        project: [project],
        session: this.configs,
        daemon: {
          instructions: {
            worktrees: rule(""),
            delegation: rule(""),
            board: rule(""),
            finishing: rule(""),
            asking: rule(""),
          },
        },
      },
      metadata: { builtinInstructions },
    }));
    daemon.dismissed = (ids, session) => this.settle(session ?? "", ids);
    this.#changes(daemon);
    // The fields and their wording follow the daemon's own projection (`settings_preview` in slopd).
    // The values come from the editor's draft, so a change in another tab shows here.
    daemon.change("settingsPreview", ({ request }) => {
      const draft = (request.session ?? {}) as PreviewDraft;
      const limits = draft.limits ?? {};
      const cap = (label: string, value?: number) => `${label}: ${value ? value : "no configured cap"} — agent setting`;
      const command = draft.command || "claude";
      const presets = draft.sandbox ?? [command];
      const rust = presets.includes("rust");
      return {
        title: "Effective settings for next start",
        subtitle: `Project: slopworld — ${ROOT}`,
        notes: [
          "This is saved or draft configuration. It does not describe a running process. The daemon checks mount existence and protected paths at launch.",
        ],
        fields: [
          { label: "Command", values: [`${command} — selected command preset`] },
          { label: "Network", values: [`${draft.network || "private"} — agent setting`] },
          { label: "DNS", values: ["System resolver — agent setting"] },
          {
            label: "Resource limits",
            values: [
              cap("Memory (MiB)", limits.memoryMb),
              cap("Processes", limits.pids),
              cap("Open files", limits.nofile),
              cap("CPU (%)", limits.cpuPct),
            ],
          },
          {
            label: "Sandbox contributions",
            values: [
              "global — global",
              ...presets.map((name) => `${name} — ${name === command ? "command + agent" : "agent"}`),
            ],
          },
          { label: "Allowed", values: ["SlopWorld control — agent"] },
          {
            label: "Startup and session behavior",
            values: [
              `Start with daemon: ${draft.autostart ?? true}`,
              `Auto-resume: ${draft.autoResume ?? true}`,
              `Persistent /tmp: ${draft.persistentTmp ?? false}`,
              "Library prompts are inserted manually from the terminal context menu",
            ],
          },
          {
            label: "Project mounts (next start)",
            values: [
              "~/git/slopworld → ~/git/slopworld — read-write",
              "~/.cargo/registry → ~/.cargo/registry — shared cache",
              "~/git/billing — hidden",
            ],
          },
          // From the built-in presets (slopd/presets): hide-ssh, hide-gpg, hide-agents, hide-cloud,
          // protect-startup and the agent's own preset.
          { label: "Hidden paths", values: ["~/.ssh", "~/.gnupg", "~/.claude", "~/.codex", "~/.pi", "~/.aws"] },
          {
            label: "Read-only paths",
            values: ["~/.profile", "~/.bashrc", "~/.zshrc", "~/.config", ...(rust ? ["~/.rustup"] : [])],
          },
          ...(PRIVATE[command] ? [{ label: "Private paths", values: PRIVATE[command] }] : []),
          { label: "Hidden environment", values: ["SSH_AUTH_SOCK", "GPG_AGENT_INFO", "*_TOKEN", "AWS_*"] },
          { label: "Set environment (final)", values: ["CARGO_TERM_COLOR=always", "DISABLE_AUTOUPDATER=1"] },
        ],
      };
    });
  }

  /** Notifications nobody has looked at yet, as the daemon keeps them. */
  #pending: NoticeInit[] = [];
  #notices = 0n;

  /** Raise a notification as the daemon does: one delivery, and the pending list after it. */
  notify(kind: string, session: string, title: string, body: string, taskId = ""): void {
    const notice = {
      id: ++this.#notices,
      kind,
      session,
      title,
      body,
      taskId,
      persistent: true,
      inApp: true,
      atMs: BigInt(Date.now()),
    };
    this.#pending = [...this.#pending, notice];
    this.daemon.emit({ case: "notification", value: notice });
    this.daemon.emit({ case: "attention", value: { pending: this.#pending } });
  }

  /** Forget the pending notifications of `session`, or all of them. */
  settle(session?: string, ids: readonly bigint[] = []): void {
    const before = this.#pending.length;
    const all = session === undefined && !ids.length;
    this.#pending = this.#pending.filter((each) => !all && each.session !== session && !ids.includes(each.id ?? 0n));
    if (this.#pending.length !== before) this.daemon.emit({ case: "attention", value: { pending: this.#pending } });
  }

  /** Quota used since the page loaded, in percent points by usage row. */
  readonly #spent = new Map<string, number>();

  /** Use up `points` of a quota window, or give back everything spent. */
  spend(key?: string, points = 0): void {
    if (key) this.#spent.set(key, (this.#spent.get(key) ?? 0) + points);
    else this.#spent.clear();
    this.daemon.emit({ case: "usage", value: this.usage() });
  }

  /** Called for each session a visitor starts or creates, so a scene can run a program in
   * it; `prompt` is an agent's first prompt. */
  started: (session: SessionInit, prompt?: string) => void = () => undefined;

  /** What a visitor may change: enough that clicking around does not hit a wall. */
  #changes(daemon: DemoDaemon): void {
    const ok = { ok: true };
    this.#files(daemon);
    this.#sessions(daemon);
    this.#workers(daemon);
    daemon.change("run", ({ request }) => {
      // An agent's shell runs in its sandbox, in its checkout; a host shell in the checkout asked for.
      const like = String(request.like ?? "");
      const source = like ? this.sessions.find((each) => each.name === like) : undefined;
      if (like && !source) refuse(404, `session ${like} not found`);
      const tree = source ? this.#worktreeFor(source.worktree) : this.#worktreeFor(String(request.worktree ?? ""));
      const base = source ? `${like}-shell` : "zsh";
      const session = shell(this.#fresh(base), {
        label: String(request.label || (source ? `shell in ${like}` : "zsh")),
        project: String(source?.project ?? request.project ?? ""),
        dir: tree?.path ?? ROOT,
      });
      Object.assign(session, this.#placement(tree), source ? { host: false } : {});
      this.sessions = [...this.sessions, session];
      this.publishSessions();
      this.started(session);
      return { ok: true, session: session.name };
    });

    daemon.on("clientPreferences", () => this.preferences);
    daemon.change("clientPreferences", ({ request }) => {
      this.preferences = {
        revision: this.preferences.revision + 1n,
        sharedJson: typeof request.sharedJson === "string" ? request.sharedJson : this.preferences.sharedJson,
        deviceJson: typeof request.deviceJson === "string" ? request.deviceJson : this.preferences.deviceJson,
      };
      return this.preferences;
    });

    daemon.change("git", ({ request }) => {
      const id = String(request.worktree || "") || this.locate(String(request.expectedRoot || ROOT))?.id || "main";
      const tree = this.worktrees.find((each) => each.id === id) ?? refuse(404, `worktree ${id} no longer exists`);
      const checkout = this.checkouts[id]!;
      const operation = request.operation as { case?: string; value?: unknown } | undefined;
      const selection = (operation?.value ?? {}) as { path?: string; status?: string };
      const target = selection.path ?? "";
      const selected = (path: string) => !target || path === target || path.startsWith(`${target}/`);
      const tracked = () => [...new Set([...Object.keys(checkout.index), ...allFiles(checkout)])];
      const stage = (path: string) => {
        const work = working(checkout, path);
        if (work === undefined) delete checkout.index[path];
        else checkout.index[path] = work;
      };
      const unstage = (path: string) => {
        const head = checkout.base[path];
        if (head === undefined) delete checkout.index[path];
        else checkout.index[path] = head;
      };
      if (operation?.case === "stage") tracked().filter(selected).forEach(stage);
      else if (operation?.case === "stageAll") tracked().forEach(stage);
      else if (operation?.case === "unstage")
        [...new Set([...Object.keys(checkout.index), ...Object.keys(checkout.base)])].filter(selected).forEach(unstage);
      else if (operation?.case === "unstageAll")
        [...new Set([...Object.keys(checkout.index), ...Object.keys(checkout.base)])].forEach(unstage);
      else if (operation?.case === "discard") {
        // Only what the index lacks: the working file goes back to the index, an untracked one goes.
        const status = selection.status ?? refuse(400, "discard requires a file");
        if (status !== "??" && !(/^[ MARCTD][MDT]$/.test(status) && status !== "DD"))
          refuse(400, "cannot discard this status");
        if (isDir(checkout, target)) refuse(400, "cannot discard a directory");
        if (status === "??") writeFile(checkout, target, undefined);
        else writeFile(checkout, target, checkout.index[target]);
      } else if (operation?.case === "commit") {
        const message = String(operation.value ?? "");
        if (!message.trim()) refuse(400, "empty commit message");
        this.#commit(tree, message);
      }
      this.#publishProjects();
      return ok;
    });

    const close = (ids: unknown, change: (task: TaskInit) => TaskInit | undefined) => {
      const wanted = new Set(ids as string[]);
      this.tasks = this.tasks.flatMap((task) => (wanted.has(task.id ?? "") ? (change(task) ?? []) : task));
      return { committed: [...wanted] };
    };
    const stamp = (task: TaskInit, status: string, note = ""): TaskInit =>
      ({
        ...task,
        status,
        note: note || task.note,
        updatedMs: BigInt(Date.now()),
        history: [...(task.history ?? []), { sender: "host", status, note, timestampMs: BigInt(Date.now()) }],
      }) as TaskInit;
    daemon.change("tasksCancel", ({ request }) => close(request.ids, (task) => stamp(task, "canceled")));
    daemon.change("tasksRemove", ({ request }) => close(request.ids, () => undefined));
    daemon.change("task", ({ params, request }) => {
      close([params.id], (task) => stamp(task, String(request.status ?? task.status), String(request.note ?? "")));
      return { task: this.tasks.find((each) => each.id === params.id) };
    });
    daemon.change("tasks", ({ request, caller }) => {
      const body = String(request.body ?? "");
      const task = stamp({ id: this.#taskId(), from: caller, to: String(request.to ?? ""), body }, "queued");
      this.tasks = [{ ...task, createdMs: task.updatedMs } as TaskInit, ...this.tasks];
      return { task: this.tasks[0] };
    });

    // One edit applies whole or not at all, as slopd runs it in one transaction.
    daemon.change("boards", ({ request }) => {
      const before = structuredClone({
        cards: this.cards,
        columns: this.columns,
        prefix: this.prefix,
        board: this.board,
        pictures: this.pictures,
        reviewed: this.reviewed,
      });
      let created = "";
      try {
        created = this.#editBoard(request as BoardEdit);
      } catch (error) {
        Object.assign(this, before);
        throw error;
      }
      this.board.revision++;
      return { ...this.boards(false), created, revision: String(this.board.revision) };
    });
  }

  /** Commit what checkout `tree` has staged, as a new commit on its branch. */
  #commit(tree: WorktreeInit, subject: string, only?: string[]): string {
    const checkout = this.checkouts[tree.id]!;
    const paths = [...new Set([...Object.keys(checkout.index), ...Object.keys(checkout.base)])].filter(
      (path) => (!only || only.includes(path)) && checkout.index[path] !== checkout.base[path],
    );
    if (!paths.length) refuse(400, "nothing to commit");
    for (const path of paths) {
      const staged = checkout.index[path];
      if (staged === undefined) delete checkout.base[path];
      else checkout.base[path] = staged;
    }
    const sha = newCommit();
    const files = { ...this.log[tree.head]!.files };
    for (const path of paths) {
      if (checkout.base[path] === undefined) delete files[path];
      else files[path] = checkout.base[path];
    }
    this.log[sha] = { subject, parent: tree.head, signed: true, files };
    this.worktrees = this.worktrees.map((each) => (each.id === tree.id ? { ...each, head: sha } : each));
    return sha;
  }

  /** Commit ids from `sha` back to the first commit, newest first. */
  #ancestors(sha: string): string[] {
    const out: string[] = [];
    for (let at: string | undefined = sha; at && this.log[at]; at = this.log[at]!.parent) out.push(at);
    return out;
  }

  /** The commits `tip` has that `base` lacks, oldest first. */
  #ahead(tip: string, base: string): string[] {
    const known = new Set(this.#ancestors(base));
    return this.#ancestors(tip)
      .filter((sha) => !known.has(sha))
      .reverse();
  }

  /** A worktree compared with main, as the Git tab's committed section reads it. */
  #parent(tree: WorktreeInit) {
    const main = this.worktrees[0]!;
    const theirs = new Set(this.#ancestors(main.head));
    const mergeBase = this.#ancestors(tree.head).find((sha) => theirs.has(sha)) ?? "";
    const before = this.log[mergeBase]?.files ?? {};
    const after = this.log[tree.head]?.files ?? {};
    const files = [...new Set([...Object.keys(before), ...Object.keys(after)])]
      .filter((path) => before[path] !== after[path])
      .sort()
      .map((path) => ({
        path,
        status: before[path] === undefined ? "A " : after[path] === undefined ? "D " : "M ",
        ...counts(before[path], after[path]),
      }));
    return {
      name: "main",
      mergeBase,
      ahead: BigInt(this.#ahead(tree.head, main.head).length),
      behind: BigInt(this.#ahead(main.head, tree.head).length),
      files,
      countsComplete: true,
      added: files.reduce((total, file) => total + file.added, 0n),
      deleted: files.reduce((total, file) => total + file.deleted, 0n),
    };
  }

  /** Agents: create, edit, rename, remove and run them, with their saved configuration. */
  #sessions(daemon: DemoDaemon): void {
    const ok = { ok: true };
    const running = (session: SessionInit) => !!session.runtime?.alive;
    daemon.change("sessionCreate", ({ request }) => {
      this.#create(request as ConfigInit);
      return ok;
    });
    daemon.change("templateCreate", ({ params, request }) => {
      const template = TEMPLATES[params.name ?? ""] ?? refuse(404, `template ${params.name} not found`);
      const name = String(request.name || "").trim() || this.#numbered(params.name ?? "agent");
      const session = this.#create({
        ...template.defaults,
        ...given(request.overrides as ConfigInit | undefined),
        name,
        project: String(request.project || project.name),
      } as ConfigInit);
      return { ok: true, session: session.name };
    });
    daemon.change("sessionUpdate", ({ params, request }) => {
      const from = params.name ?? "";
      const session = this.sessions.find((each) => each.name === from) ?? refuse(404, `no such session: ${from}`);
      const saved = this.configs.find((each) => each.name === from) ?? refuse(404, `no such session: ${from}`);
      if (saved.worker) refuse(400, `Task-owned worker ${from} cannot be edited. Retry its task instead.`);
      const config = request as ConfigInit;
      const to = config.name?.trim() || from;
      const tree = this.#worktreeFor(config.worktree);
      const moved =
        (tree?.id ?? "") !== (session.worktree ?? "") || (config.project || saved.project) !== session.project;
      if (moved && running(session)) refuse(400, "stop the session before moving it to another worktree");
      if (to !== from) {
        if (SCRIPTED.includes(from)) refuse(400, `The demo's script drives ${from}; rename an agent you made.`);
        if (running(session)) refuse(400, `stop ${from} before renaming it`);
        this.#claim(to);
      }
      const next: ConfigInit = {
        ...given(config),
        name: to,
        stateId: saved.stateId,
        project: config.project || saved.project,
        command: config.command ?? (config.cmd ? "" : saved.command),
      };
      this.configs = this.configs.map((each) => (each === saved ? next : each)) as ConfigInit[];
      // The new settings apply at the next start; the view shows what it will run.
      this.sessions = this.sessions.map((each) =>
        each === session
          ? ({
              ...each,
              name: to,
              label: next.label ?? "",
              project: next.project,
              ...this.#placement(tree),
              launch: launchOf(next),
            } as SessionInit)
          : each,
      );
      if (to !== from) this.#renamed(from, to);
      this.publishSessions();
      return ok;
    });
    daemon.change("session", ({ params }) => {
      const name = params.name ?? "";
      const session = this.sessions.find((each) => each.name === name) ?? refuse(404, `no such session: ${name}`);
      if (!session.host && running(session)) refuse(400, `Agent ${name} is running. Stop it before deleting it.`);
      this.sessions = this.sessions.filter((each) => each !== session);
      this.configs = this.configs.filter((each) => each.name !== name);
      this.daemon.forget(name);
      this.settle(name);
      this.publishSessions();
      return ok;
    });
    daemon.change("agentPermissions", ({ params, request }) => {
      const name = params.name ?? "";
      const change = { permissions: request.permissions } as ConfigInit;
      this.configs = this.configs.map((each) =>
        each.name === name ? { ...each, ...given(change) } : each,
      ) as ConfigInit[];
      this.sessions = this.sessions.map((each) =>
        each.name === name ? ({ ...each, launch: { ...each.launch, ...given(change) } } as SessionInit) : each,
      );
      this.publishSessions();
      return ok;
    });
    daemon.change("sessionStop", ({ params }) => {
      const name = params.name ?? "";
      const found = this.sessions.find((each) => each.name === name) ?? refuse(404, `no such session: ${name}`);
      // A shell ends with its process; an agent stays, stopped.
      if (found.host) {
        this.sessions = this.sessions.filter((each) => each !== found);
        this.daemon.forget(name);
      } else {
        this.#runtime(name, { state: "down", alive: false, processRunning: false });
        this.daemon.print(name, ["2", "[the agent stopped]"]);
      }
      this.publishSessions();
      return ok;
    });
    for (const route of ["sessionStart", "sessionResume", "sessionRestart"] as const) {
      daemon.change(route, ({ params }) => {
        const name = params.name ?? "";
        const found = this.sessions.find((each) => each.name === name) ?? refuse(404, `no such session: ${name}`);
        if (route === "sessionStart" && running(found)) refuse(400, `${name} is already running`);
        this.#runtime(name, { state: "idle", alive: true, processRunning: true, runId: nextRun++ });
        this.publishSessions();
        // A script draws its own agents; any other session gets a new program.
        if (!this.driven.has(name)) this.started(this.sessions.find((each) => each.name === name)!);
        return ok;
      });
    }
    daemon.change("sessionLabel", ({ params, request }) => {
      this.sessions = this.sessions.map((each) =>
        each.name === params.name ? ({ ...each, label: String(request.label ?? "") } as SessionInit) : each,
      );
      this.configs = this.configs.map((each) =>
        each.name === params.name ? { ...each, label: String(request.label ?? "") } : each,
      );
      this.publishSessions();
      return ok;
    });
  }

  /** Sessions a scene draws itself: starting one leaves its terminal to the scene. The host
   * shells are left out: a restarted one gets a fresh prompt. */
  readonly driven = new Set(SCRIPTED.filter((name) => !["~", "zsh"].includes(name)));

  /** A new agent from its configuration, running the chosen command as a scripted program. */
  #create(config: ConfigInit, worker?: SessionInit["worker"]): SessionInit {
    const name = config.name?.trim() || this.#fresh("agent");
    this.#claim(name);
    const tree = this.#worktreeFor(config.worktree);
    const command = config.command || (config.cmd ? "" : "claude");
    const saved: ConfigInit = {
      ...config,
      name,
      project: config.project || project.name,
      command,
      sandbox: config.sandbox?.length ? config.sandbox : command ? [command] : [],
      stateId: `${name}-${nextRun}`,
    };
    const starts = saved.autostart ?? true;
    const session = agent(name, command, starts ? "idle" : "down", {
      label: saved.label ?? "",
      project: saved.project,
      ...this.#placement(tree),
      ...(worker ? { worker } : {}),
    });
    session.runtime = { ...session.runtime, stateSince: BigInt(Date.now()), lastChange: BigInt(Date.now()) };
    session.launch = launchOf(saved);
    this.configs = [...this.configs, saved];
    this.sessions = [...this.sessions, session];
    this.publishSessions();
    if (starts) this.started(session, saved.initialPrompt);
    else this.daemon.print(name, ["2", "[the agent is stopped: start it from its menu]"]);
    return session;
  }

  /** Refuse `name` for a new or renamed agent when a session holds it, or a script drives it. */
  #claim(name: string): void {
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name)) refuse(400, `invalid session name ${JSON.stringify(name)}`);
    if (this.sessions.some((each) => each.name === name)) refuse(409, `session ${name} already exists`);
    if (SCRIPTED.includes(name) || this.daemon.renamedFrom(name))
      refuse(409, `The demo's script uses the name ${name}; pick another.`);
  }

  /** A session's renamed: its terminal, its tasks and its workers follow. */
  #renamed(from: string, to: string): void {
    this.daemon.rename(from, to);
    const rename = (name?: string) => (name === from ? to : name);
    // Only the tasks that name it change: a script holds the others and updates them in place.
    for (const task of this.tasks) {
      if (task.from !== from && task.to !== from && task.worker?.session !== from && task.worker?.parent !== from)
        continue;
      task.from = rename(task.from);
      task.to = rename(task.to);
      if (task.worker) {
        task.worker.session = rename(task.worker.session) ?? "";
        task.worker.parent = rename(task.worker.parent) ?? "";
      }
    }
    this.tasks = [...this.tasks];
    this.sessions = this.sessions.map((each) =>
      each.worker?.parent === from ? ({ ...each, worker: { ...each.worker, parent: to } } as SessionInit) : each,
    );
    this.configs = this.configs.map((each) => (each.parent === from ? { ...each, parent: to } : each));
  }

  /** The worktree a configuration names, if any; one that is gone is refused. */
  #worktreeFor(id: string | undefined): WorktreeInit | undefined {
    if (!id || id === "main") return undefined;
    return this.worktrees.find((each) => each.id === id) ?? refuse(400, `worktree ${id} no longer exists`);
  }

  /** Where a session in `tree` (main without one) runs. */
  #placement(tree: WorktreeInit | undefined): Pick<SessionInit, "dir" | "worktree" | "worktreeName"> {
    return { dir: tree?.path ?? ROOT, worktree: tree?.id ?? "", worktreeName: tree?.name ?? "" };
  }

  /** The next task id; t-118 belongs to the hero scene's review. */
  #taskId(): string {
    return `t-${Math.max(...this.tasks.map((each) => Number(each.id?.slice(2)) || 0), 118) + 1}`;
  }

  /** The live card `ref` names (its id, key or an earlier key), and the list holding it. */
  findCard(ref: string): { column: string; card: CardInit } | undefined {
    for (const { id } of this.columns) {
      const card = this.cards[id]?.find(
        (each) => each.id === ref || each.key === ref || !!each.previousKeys?.includes(ref),
      );
      if (card) return { column: id, card };
    }
    return undefined;
  }

  /** Put card `id` in list `column` at `index` (the end without one); false when either is gone. */
  placeCard(id: string, column: string, index?: number): boolean {
    const found = this.findCard(id);
    if (!this.board.enabled || !found || found.card.archivedMs || !this.cards[column]) return false;
    this.cards[found.column] = this.cards[found.column]!.filter((each) => each !== found.card);
    const cards = this.cards[column]!;
    const at = index === undefined ? cards.length : Math.min(index, cards.length);
    this.cards[column] = [...cards.slice(0, at), found.card, ...cards.slice(at)];
    this.board.revision++;
    return true;
  }

  /** Change card `ref` as an agent's `slopctl board` edit would, and move it to the end of
   * `column` when given. Returns the line `slopctl` prints for the card afterwards
   * (`card_summary`), or "" when the card or the list is gone or the card is archived. */
  editCard(ref: string, change: (card: CardInit) => Partial<CardInit>, column?: Column): string {
    const found = this.findCard(ref);
    if (!this.board.enabled || !found || found.card.archivedMs || (column && !this.cards[column])) return "";
    const changed = { ...found.card, ...change(found.card) } as CardInit;
    this.cards[found.column] = this.cards[found.column]!.map((each) => (each === found.card ? changed : each));
    if (column && column !== found.column) {
      this.placeCard(changed.id ?? "", column);
      this.#pinReview(changed, column);
    }
    this.board.revision++;
    const name = this.columns.find((each) => each.id === (column ?? found.column))?.name ?? "";
    const checklist = changed.checklist ?? [];
    const comments = changed.comments?.length ?? 0;
    return [
      changed.key,
      name,
      changed.title,
      ...(changed.labels ?? []).map((label) => `#${label}`),
      ...(changed.assignee ? [`@${changed.assignee}`] : []),
      ...(changed.priority ? [`!${changed.priority}`] : []),
      ...(checklist.length ? [`${checklist.filter((item) => item.done).length}/${checklist.length} done`] : []),
      ...(comments ? [`${comments} comment${comments === 1 ? "" : "s"}`] : []),
    ].join("  ");
  }

  /** A comment or activity entry written now by `author`. */
  entry(author: string, text: string) {
    return { id: BigInt(1000 + ++this.#entries), author, text, timestampMs: BigInt(Date.now()) };
  }
  #entries = 0;

  /** `base`, or the first of `base-2`, `base-3`… nobody holds. */
  #fresh(base: string): string {
    let name = base;
    for (let n = 2; this.#taken(name); n++) name = `${base}-${n}`;
    return name;
  }

  /** The first of `base-1`, `base-2`… nobody holds, as workers are named. */
  #numbered(base: string): string {
    let n = 1;
    while (this.#taken(`${base}-${n}`)) n++;
    return `${base}-${n}`;
  }

  #taken(name: string): boolean {
    return this.sessions.some((each) => each.name === name) || SCRIPTED.includes(name) || this.daemon.renamedFrom(name);
  }

  #runtime(name: string, change: NonNullable<SessionInit["runtime"]>): void {
    this.sessions = this.sessions.map((each) =>
      each.name === name
        ? ({ ...each, runtime: { ...each.runtime, ...change, stateSince: BigInt(Date.now()) } } as SessionInit)
        : each,
    );
  }

  /** A board edit as `slopd` applies it, with its refusals and activity entries. Returns the
   * id of the card an add-card made. */
  #editBoard(edit: BoardEdit, author = "host"): string {
    const { action = "", column = "", before = "", kind = "", entryId, data } = edit;
    const text = edit.text ?? "";
    const required = (value: string, what: string) => {
      if (!value.trim()) refuse(400, `${what} is required`);
    };
    const listName = (id: string) => this.columns.find((each) => each.id === id)?.name ?? "";
    const ensureList = () => {
      if (!this.columns.some((each) => each.id === column))
        refuse(400, "destination column no longer belongs to this board");
    };
    const details = !!(edit.description || edit.labels?.length || edit.priority || edit.assignee || edit.links?.length);
    if (details && action !== "add-card")
      refuse(400, "only add-card takes a description, labels, priority, assignee or links");

    // The board itself.
    if (action === "enable-board") {
      required(text, "board name");
      const prefix = edit.prefix?.trim() || this.prefix;
      if (!/^[A-Za-z0-9_-]+$/.test(prefix)) refuse(400, "invalid prefix");
      this.board = { ...this.board, name: text.trim(), enabled: true };
      this.#rekey(prefix);
      return "";
    }
    if (!this.board.enabled) refuse(404, "board no longer exists");
    if (action === "disable-board") {
      this.board = { ...this.board, enabled: false };
      return "";
    }
    if (action === "delete-archive") refuse(400, "deleting an archived board requires explicit confirmation");
    if (action === "set-prefix") {
      required(text, "prefix");
      if (!/^[A-Za-z0-9_-]+$/.test(text)) refuse(400, "invalid prefix");
      this.#rekey(text);
      return "";
    }

    // Lists.
    if (action === "add-column") {
      required(text, "column name");
      let id = "";
      do id = `list-${++this.board.listsMade}`;
      while (this.cards[id]);
      this.columns = [...this.columns, { id, name: text.trim() }];
      this.cards[id] = [];
      return "";
    }
    if (["rename-column", "move-column", "remove-column", "set-column-role", "archive-column"].includes(action)) {
      ensureList();
      if (action === "rename-column") {
        required(text, "column name");
        this.columns = this.columns.map((each) => (each.id === column ? { ...each, name: text } : each));
      } else if (action === "move-column" && before !== column) {
        const moved = this.columns.find((each) => each.id === column)!;
        const rest = this.columns.filter((each) => each !== moved);
        const at = rest.findIndex((each) => each.id === before);
        this.columns = at < 0 ? [...rest, moved] : [...rest.slice(0, at), moved, ...rest.slice(at)];
      } else if (action === "remove-column") {
        const cards = this.cards[column] ?? [];
        if (cards.some((card) => !card.archivedMs)) refuse(400, "move all cards out of the column first");
        // Archived cards outlive their list: they move to the first other one, where a restore puts them back.
        if (cards.length) {
          const other = this.columns.find((each) => each.id !== column);
          if (!other) refuse(400, "the last column still holds archived cards; delete them first");
          this.cards[other.id] = [...this.cards[other.id]!, ...cards];
        }
        this.columns = this.columns.filter((each) => each.id !== column);
        delete this.cards[column];
      } else if (action === "set-column-role") {
        const role = text.trim();
        if (role && !ROLES.includes(role)) refuse(400, `role must be one of ${ROLES.join(", ")}, or empty to clear`);
        const holder = role && this.columns.find((each) => each.id !== column && each.role === role);
        if (holder) refuse(400, `${holder.name} already has role ${role}; clear it first`);
        this.columns = this.columns.map((each) => (each.id === column ? { ...each, role } : each));
      } else if (action === "archive-column") {
        const now = BigInt(Date.now());
        this.cards[column] = this.cards[column]!.map((card) =>
          card.archivedMs
            ? card
            : ({
                ...card,
                archivedMs: now,
                activity: [...(card.activity ?? []), this.entry(author, `Archived from ${listName(column)}`)],
              } as CardInit),
        );
      }
      return "";
    }

    if (action === "add-card") {
      ensureList();
      required(text, "card title");
      const cards = this.cards[column]!;
      const next = before ? cards.indexOf(this.#cardRef(before).card) : -1;
      if (next >= 0 && cards[next]!.archivedMs) refuse(400, "destination card is archived");
      const at = next < 0 ? cards.length : next;
      const id = `card-${++this.board.cardsMade}`;
      const made = card(`${this.prefix}-${++this.board.issued}`, text, {
        id,
        activity: [this.entry(author, `Added to ${listName(column)}`)],
      });
      this.cards[column] = [...cards.slice(0, at), made, ...cards.slice(at)];
      // Each detail goes through the edit that would set it later, as slopd records it.
      const detail = (each: BoardEdit) => this.#editBoard({ ...each, card: id }, author);
      if (edit.description) detail({ action: "describe", text: edit.description });
      if (edit.assignee?.trim()) detail({ action: "assign", text: edit.assignee });
      if (edit.priority) detail({ action: "priority", text: edit.priority });
      for (const label of edit.labels ?? []) detail({ action: "label", text: label });
      for (const link of edit.links ?? []) detail({ action: "link", kind: link.kind, text: link.target });
      return id;
    }

    // One card.
    if (!CARD_ACTIONS.includes(action)) refuse(400, "unknown board action");
    const { column: home, card: found } = this.#cardRef(edit.card ?? "");
    if (action === "restore-card") {
      if (!found.archivedMs) refuse(400, "card is not archived");
    } else if (action !== "remove-card" && found.archivedMs) refuse(400, "card is archived; restore it first");
    const replace = (changed: CardInit) => {
      this.cards[home] = this.cards[home]!.map((each) => (each === found ? changed : each));
    };
    /** Apply a change; `activity` is recorded only when the change did something. */
    const update = (change: (card: CardInit) => Partial<CardInit>, activity?: string) => {
      const changed = { ...found, ...change(found) } as CardInit;
      const same =
        JSON.stringify(changed, (_, value) => (typeof value === "bigint" ? String(value) : value)) ===
        JSON.stringify(found, (_, value) => (typeof value === "bigint" ? String(value) : value));
      if (!same && activity) changed.activity = [...(changed.activity ?? []), this.entry(author, activity)];
      replace(changed);
    };
    const entryOf = (list: { id?: bigint }[] | undefined, what: string) => {
      const wanted = entryId ?? (/^\d+$/.test(text) ? BigInt(text) : undefined);
      if (!list?.some((each) => each.id === wanted)) refuse(400, `${what} no longer exists`);
      return wanted;
    };

    if (action === "move-card") {
      ensureList();
      const moved =
        home === column
          ? found
          : ({
              ...found,
              activity: [
                ...(found.activity ?? []),
                this.entry(author, `Moved: ${listName(home)} → ${listName(column)}`),
              ],
            } as CardInit);
      // The destination is checked before the card leaves its list.
      const next = before ? this.#cardRef(before) : undefined;
      if (next && next.column !== column) refuse(400, "destination card moved or disappeared");
      if (next?.card.archivedMs) refuse(400, "destination card is archived");
      this.cards[home] = this.cards[home]!.filter((each) => each !== found);
      const cards = this.cards[column]!;
      const at = next ? cards.indexOf(next.card) : -1;
      this.cards[column] = at < 0 ? [...cards, moved] : [...cards.slice(0, at), moved, ...cards.slice(at)];
      if (home !== column) this.#pinReview(moved, column);
    } else if (action === "remove-card") this.cards[home] = this.cards[home]!.filter((each) => each !== found);
    else if (action === "archive-card")
      update(() => ({ archivedMs: BigInt(Date.now()) }), `Archived from ${listName(home)}`);
    else if (action === "restore-card") {
      const target = column || home;
      if (column) ensureList();
      this.cards[home] = this.cards[home]!.filter((each) => each !== found);
      const restored = {
        ...found,
        archivedMs: 0n,
        activity: [...(found.activity ?? []), this.entry(author, `Restored to ${listName(target)}`)],
      } as CardInit;
      this.cards[target] = [...this.cards[target]!, restored];
    } else if (action === "title") {
      required(text, "card title");
      update(() => ({ title: text }), "Changed the title");
    } else if (action === "describe") update(() => ({ description: text }), "Edited the description");
    else if (action === "assign") update(() => ({ assignee: text.trim() }), "Updated the assignment");
    else if (action === "priority")
      update(() => ({ priority: text }), text.trim() ? "Changed the priority" : "Cleared the priority");
    else if (action === "label") {
      required(text, "label");
      update((card) => ({ labels: [...new Set([...(card.labels ?? []), text.trim()])].sort() }), "Added a label");
    } else if (action === "unlabel")
      update((card) => ({ labels: (card.labels ?? []).filter((label) => label !== text.trim()) }), "Removed a label");
    else if (action === "comment") {
      required(text, "comment");
      update((card) => ({ comments: [...(card.comments ?? []), this.entry(author, text)] }));
    } else if (action === "edit-comment") {
      required(text, "comment");
      const id = entryId;
      if (!found.comments?.some((each) => each.id === id)) refuse(400, "comment no longer exists");
      update((card) => ({ comments: card.comments!.map((each) => (each.id === id ? { ...each, text } : each)) }));
    } else if (action === "remove-comment") {
      const id = entryOf(found.comments, "entry");
      update((card) => ({ comments: card.comments!.filter((each) => each.id !== id) }));
    } else if (action === "remove-activity") {
      const id = entryOf(found.activity, "entry");
      update((card) => ({ activity: card.activity!.filter((each) => each.id !== id) }));
    } else if (action === "add-check") {
      required(text, "checklist item");
      const id = BigInt(Math.max(0, ...(found.checklist ?? []).map((item) => Number(item.id ?? 0))) + 1);
      update((card) => ({ checklist: [...(card.checklist ?? []), { id, text, done: false }] }));
    } else if (action === "edit-check" || action === "remove-check" || action === "check" || action === "uncheck") {
      const id = entryOf(found.checklist, "checklist item");
      if (action === "edit-check") {
        required(text, "checklist item");
        update((card) => ({ checklist: card.checklist!.map((item) => (item.id === id ? { ...item, text } : item)) }));
      } else if (action === "remove-check")
        update((card) => ({ checklist: card.checklist!.filter((item) => item.id !== id) }));
      else {
        const done = action === "check";
        update(
          (card) => ({ checklist: card.checklist!.map((item) => (item.id === id ? { ...item, done } : item)) }),
          done ? "Completed a checklist item" : undefined,
        );
      }
    } else if (action === "link") {
      required(kind, "resource kind");
      required(text, "resource target");
      const { stored } = this.#linkTarget(kind, text, found.id ?? "", true);
      update(
        (card) => ({
          links: [
            ...(card.links ?? []).filter((each) => each.kind !== kind || each.target !== stored),
            { kind, target: stored },
          ],
        }),
        "Attached a link",
      );
    } else if (action === "unlink") {
      const { forms } = this.#linkTarget(kind, text, found.id ?? "", false);
      const linked = (each: { kind?: string; target?: string }) =>
        each.kind === kind && forms.includes(each.target ?? "");
      if (!found.links?.some(linked)) refuse(400, `not linked: ${kind} ${text.trim()}`);
      update((card) => ({ links: card.links!.filter((each) => !linked(each)) }), "Removed a link");
    } else if (action === "attach") {
      if (!data?.length) refuse(400, "picture is required");
      const picture = {
        id: `a-${++this.#entries}`,
        name: text || "Pasted image",
        mime: kind,
        size: BigInt(data.length),
        author,
        timestampMs: BigInt(Date.now()),
      };
      this.pictures.set(picture.id, { mime: kind, data });
      update((card) => ({ attachments: [...(card.attachments ?? []), picture] }), "Attached a picture");
    } else if (action === "detach") {
      if (!found.attachments?.some((each) => each.id === text)) refuse(400, "picture no longer exists");
      this.pictures.delete(text);
      update(
        (card) => ({ attachments: (card.attachments ?? []).filter((each) => each.id !== text) }),
        "Removed a picture",
      );
    }
    return "";
  }

  /** What a link to `text` stores, and every form of it an unlink matches: a card by id,
   * key or former key; a worktree by id, name or path. A new link must name a real target. */
  #linkTarget(kind: string, text: string, self: string, linking: boolean): { stored: string; forms: string[] } {
    const target = text.trim();
    if (kind === "card") {
      const found = this.columns
        .flatMap(({ id }) => this.cards[id] ?? [])
        .find(
          (card) =>
            card.id === target ||
            card.key?.toLowerCase() === target.toLowerCase() ||
            !!card.previousKeys?.some((key) => key.toLowerCase() === target.toLowerCase()),
        );
      if (!found) {
        if (linking) refuse(400, `no card ${target}`);
        return { stored: target, forms: [target] };
      }
      if (linking && found.id === self) refuse(400, "a card cannot link to itself");
      return { stored: found.id ?? "", forms: [found.id ?? "", found.key ?? "", ...(found.previousKeys ?? [])] };
    }
    if (kind === "worktree") {
      const tree =
        this.worktrees.find((each) => each.id === target) ??
        this.worktrees.find((each) => each.name === target || each.path === target);
      if (!tree) {
        if (linking) refuse(400, `no worktree ${target} in this project`);
        return { stored: target, forms: [target] };
      }
      return { stored: tree.id, forms: [tree.id, tree.name, tree.path] };
    }
    return { stored: text, forms: [text] };
  }

  /** A card entering the review list pins the heads of its linked worktrees: land checks them. */
  #pinReview(card: CardInit, column: string): void {
    if (this.columns.find((each) => each.id === column)?.role !== "review") return;
    const pins: Record<string, string> = {};
    for (const link of card.links ?? []) {
      const tree = link.kind === "worktree" ? this.worktrees.find((each) => each.id === link.target) : undefined;
      if (tree && tree.id !== "main") pins[tree.id] = tree.head;
    }
    this.reviewed[card.id ?? ""] = { ...this.reviewed[card.id ?? ""], ...pins };
  }

  /** The card a board edit names, or the daemon's refusal. */
  #cardRef(ref: string): { column: string; card: CardInit } {
    return this.findCard(ref) ?? refuse(400, "card no longer belongs to this board");
  }

  /** Give every card the key prefix `prefix`, keeping its number; the old key still finds it. */
  #rekey(prefix: string): void {
    if (prefix === this.prefix) return;
    for (const { id } of this.columns) {
      this.cards[id] = this.cards[id]!.map((each) => {
        const number = each.key?.slice(each.key.lastIndexOf("-") + 1);
        return { ...each, key: `${prefix}-${number}`, previousKeys: [...(each.previousKeys ?? []), each.key ?? ""] };
      });
    }
    this.prefix = prefix;
  }

  /** The checkout `path` lies in, its worktree, and the path inside it. Relative paths are main's. */
  locate(path: string): { id: string; tree: WorktreeInit; checkout: Checkout; path: string } | undefined {
    const full = (path.startsWith("/") ? path : `${ROOT}/${path}`).replace(/\/+$/, "");
    const tree = this.worktrees
      .filter((each) => full === each.path || full.startsWith(`${each.path}/`))
      .sort((a, b) => (b.path?.length ?? 0) - (a.path?.length ?? 0))[0];
    const checkout = tree && this.checkouts[tree.id ?? ""];
    if (!tree || !checkout) return undefined;
    return { id: tree.id ?? "", tree, checkout, path: full.slice((tree.path ?? "").length + 1) };
  }

  /** A checkout's changed files. */
  git(id: string): GitFile[] {
    const checkout = this.checkouts[id];
    return checkout ? gitStatus(checkout) : [];
  }

  /** The project and its checkouts; a worktree lists the sessions attached to it. */
  projects() {
    const worktrees = this.worktrees.map(({ landed: _landed, ...tree }) => ({
      ...tree,
      attachments:
        tree.id === "main"
          ? []
          : this.sessions.filter((each) => each.worktree === tree.id).map((each) => each.name ?? ""),
    }));
    return { projects: [project], checkouts: [{ project: project.name, worktrees }] };
  }

  #publishProjects(): void {
    this.daemon.emit({ case: "projects", value: this.projects() });
  }

  /** Worktrees and workers: a spawned worker is a new scripted agent with its task. */
  #workers(daemon: DemoDaemon): void {
    const ok = { ok: true };
    daemon.change("worktreePreview", ({ request, caller }) => ({
      commit: this.#base(String(request.base ?? ""), caller),
    }));
    daemon.change("worktrees", ({ request, caller }) => ({
      ...this.#addWorktree(
        String(request.name ?? "") || this.#freeName(String(request.baseName ?? "")),
        String(request.base ?? ""),
        String(request.path ?? ""),
        caller,
      ),
    }));
    daemon.change("worktree", ({ method, params, request }) => {
      const id = params.id ?? "";
      const found = this.worktrees.find((each) => each.id === id) ?? refuse(404, `no worktree ${id}`);
      if (id === "main") refuse(400, "the project's own checkout cannot be renamed or removed");
      const attached = this.#attached(id);
      if (attached.length)
        refuse(409, `Worktree remains attached to ${attached.join(", ")}. Remove or move these sessions first.`);
      if (method === "DELETE") {
        if (this.git(id).length)
          refuse(
            400,
            "The worktree has tracked changes, untracked files, or ignored files. Resolve them before removal, or force it.",
          );
        this.#dropWorktree(id);
        return ok;
      }
      if (!found.managed || found.phase !== "ready") refuse(400, "only ready managed worktrees can be renamed");
      const name = String(request.name ?? "").trim();
      checkName(name);
      const path = `${ROOT}/.worktrees/${name}`;
      if (path !== found.path && this.worktrees.some((each) => each.path === path))
        refuse(409, `destination ${path} already exists`);
      const renamed = { ...found, name, path };
      this.worktrees = this.worktrees.map((each) => (each === found ? renamed : each));
      this.#publishProjects();
      const { landed: _landed, ...reply } = renamed;
      return reply;
    });
    daemon.change("worktreeLand", ({ params, request }) => this.#land(params.id ?? "", request));
    daemon.change("workers", ({ request, caller }) => {
      const template = String(request.template || "");
      const defaults = TEMPLATES[template]?.defaults ?? refuse(404, `template ${template} not found`);
      const name = String(request.name ?? "").trim() || this.#numbered(template);
      this.#claim(name);
      const worktree = request.newWorktree
        ? this.#addWorktree(String(request.worktreeName ?? ""), String(request.base ?? ""), "", caller).id
        : String(request.worktree ?? "");
      const id = this.#taskId();
      const body = String(request.body ?? "");
      const durable = !!request.durable;
      // A worker an agent spawns stops with it; one the operator spawns has nobody to follow.
      const parentBound = caller !== "host";
      const session = this.#create(
        {
          ...defaults,
          name,
          project: String(request.project || project.name),
          initialPrompt: body,
          worktree,
          worker: true,
          parent: caller,
          taskId: id,
        },
        { enabled: true, parent: caller, taskId: id, parentBound, durable },
      );
      const now = BigInt(Date.now());
      const task: TaskInit = {
        id,
        from: caller,
        to: session.name,
        body,
        // The worker takes its task at once; nothing works it, so it stays accepted.
        status: "accepted",
        createdMs: now,
        updatedMs: now,
        worker: { session: session.name, parent: caller, durable },
        history: [
          { sender: caller, status: "queued", timestampMs: now },
          { sender: session.name, status: "accepted", timestampMs: now },
        ],
      };
      this.tasks = [task, ...this.tasks];
      return { task, worker: { name: session.name, session: session.name, parent: caller, durable } };
    });
  }

  /** The commit a new worktree starts from: a commit, a branch, a worktree's id or name,
   * or with none the caller's own checkout. */
  #base(revision: string, caller: string): string {
    if (!revision) {
      const own = caller === "host" ? undefined : this.sessions.find((each) => each.name === caller)?.worktree;
      return this.worktrees.find((each) => each.id === (own || "main"))!.head;
    }
    const tree = this.worktrees.find((each) => [each.id, each.name, each.branch].includes(revision));
    if (tree) return tree.head;
    const commit = Object.keys(this.log).find((sha) => revision.length >= 4 && sha.startsWith(revision.slice(0, 7)));
    return commit ?? refuse(400, `unknown revision ${revision}`);
  }

  /** The first free name of `base`, as the daemon picks one; empty without a base. */
  #freeName(base: string): string {
    const taken = (name: string) =>
      name === "main" || this.worktrees.some((each) => each.name === name || each.branch === name);
    let name = base;
    for (let number = 2; name && taken(name); number++) name = `${base}-${number}`;
    return name;
  }

  /** A new worktree at `.worktrees/NAME` from `base`, or one registered at `path`. */
  #addWorktree(given: string, base: string, path: string, caller: string): WorktreeInit {
    const id = newWorktreeId();
    const name = given.trim() || (path ? leaf(path.replace(/\/+$/, "")) : id.slice(0, 8));
    checkName(name);
    const head = this.#base(base, caller);
    const target = path ? path.replace(/\/+$/, "") : `${ROOT}/.worktrees/${name}`;
    if (!path && this.worktrees.some((each) => each.branch === name))
      refuse(409, `local branch "${name}" already exists`);
    if (this.worktrees.some((each) => each.path === target)) refuse(409, `destination ${target} already exists`);
    const tree: WorktreeInit = {
      id,
      projectId: "p-slopworld",
      name,
      path: target,
      phase: "ready",
      branch: name,
      base: base || "main",
      managed: !path,
      head,
    };
    this.worktrees = [...this.worktrees, tree];
    this.checkouts[id] = checkoutOf(this.log[head]!.files);
    this.#publishProjects();
    return tree;
  }

  #dropWorktree(id: string): void {
    this.worktrees = this.worktrees.filter((each) => each.id !== id);
    delete this.checkouts[id];
    this.#publishProjects();
  }

  #attached(id: string): string[] {
    return this.sessions.filter((each) => each.worktree === id).map((each) => each.name ?? "");
  }

  /** Land worktree `id` on main by fast-forward, as `slopd` plans it, refuses it, and
   * records it on the cards that link the worktree. */
  #land(id: string, request: Record<string, unknown>) {
    const tree = this.worktrees.find((each) => each.id === id) ?? refuse(404, `no worktree ${id}`);
    if (id === "main") refuse(400, "the project's own checkout has nothing to land");
    const main = this.worktrees[0]!;
    const tip = tree.head;
    const ahead = this.#ahead(tip, main.head);
    const behind = this.#ahead(main.head, tip).length;
    const dry = !!request.dryRun;
    const options = {
      stop: !!request.stopSessions,
      keep: !!request.keepWorktree,
      checklist: !!request.forceChecklist,
      review: !!request.forceReview,
    };
    const cleanup = !options.keep && !!tree.managed;
    const already = tree.landed === tip && this.#ancestors(main.head).includes(tip);
    const plural = (count: number) => (count === 1 ? "" : "s");
    const unfinished = (task: TaskInit) => ["queued", "accepted", "working"].includes(task.status ?? "");
    const blockers: { code: string; message: string; overridable: boolean }[] = [];
    const block = (code: string, message: string, overridable = false) => blockers.push({ code, message, overridable });

    const dirty = this.git(id).map((file) => file.path);
    if (dirty.length && (cleanup || !already))
      block("dirty", `The worktree has uncommitted changes: ${dirty.join(", ")}. Commit or discard them first.`);
    if (!already) {
      const targetDirty = this.git("main").map((file) => file.path);
      if (!ahead.length) block("nothing_to_land", "The worktree has no commits that main lacks.");
      else {
        if (behind)
          block(
            "not_fast_forward",
            `main has ${behind} commit${plural(behind)} the worktree lacks. Rebase onto main first.`,
          );
        if (targetDirty.length)
          block(
            "target_dirty",
            `The project's checkout has uncommitted or untracked files: ${targetDirty.join(", ")}. Commit or remove them yourself; land never stashes.`,
          );
      }
    }
    // The cards that link this worktree, and what they still ask for.
    const cards = this.columns.flatMap(({ id: list }) =>
      (this.cards[list] ?? [])
        .filter(
          (card) => !card.archivedMs && card.links?.some((link) => link.kind === "worktree" && link.target === id),
        )
        .map((card) => ({ card, list })),
    );
    if (!already) {
      for (const { card } of cards) {
        const open = (card.checklist ?? []).filter((item) => !item.done).map((item) => item.text ?? "");
        if (open.length)
          block(
            "checklist_open",
            `${card.key} has ${open.length} unchecked item${plural(open.length)}: ${open.join("; ")}`,
            true,
          );
      }
      for (const { card } of cards) {
        const pinned = this.reviewed[card.id ?? ""]?.[id];
        if (!pinned || pinned === tip) continue;
        const since = this.#ancestors(tip).includes(pinned) ? this.#ahead(tip, pinned).length : undefined;
        block(
          "review_moved",
          since === undefined
            ? `The branch was rewritten since ${card.key} entered review. Review it again: move the card out of review and back.`
            : `The branch moved since ${card.key} entered review (${since} new commit${plural(since)}). Review it again: move the card out of review and back.`,
          true,
        );
      }
    }
    const attached = this.#attached(id);
    const linkedTasks = new Set(
      cards.flatMap(({ card }) => (card.links ?? []).filter((link) => link.kind === "task").map((link) => link.target)),
    );
    const busy = new Set<string>();
    for (const task of this.tasks.filter(
      (each) => unfinished(each) && (attached.includes(each.to ?? "") || linkedTasks.has(each.id)),
    )) {
      block("task_running", `Task ${task.id} to ${task.to} is still ${task.status}.`);
      busy.add(task.to ?? "");
    }
    if (attached.length && cleanup && !(already && !cleanup)) {
      const stoppable = attached.every((name) => !busy.has(name));
      const hint = stoppable ? " Stopped sessions stay attached, so --stop-sessions lands and keeps the worktree." : "";
      block(
        "attached",
        `Sessions use the worktree: ${attached.join(", ")}. Move or remove them first.${hint}`,
        stoppable,
      );
    }
    const overridden = (each: { code: string; overridable: boolean }) =>
      each.overridable &&
      ((each.code === "attached" && options.stop) ||
        (each.code === "checklist_open" && options.checklist) ||
        (each.code === "review_moved" && options.review));
    const refused = blockers.some((each) => !overridden(each));
    const commits = ahead.map((sha) => ({ sha, subject: this.log[sha]!.subject, signed: this.log[sha]!.signed }));
    const reply = { landed: false, target: "main", from: main.head, to: tip, commits, blockers };
    const count = `${ahead.length} commit${plural(ahead.length)}`;
    if (refused)
      return {
        ...reply,
        steps: [{ name: "check", state: "refused", detail: `${blockers.length} blocker${plural(blockers.length)}` }],
      };

    const stops = options.stop && cleanup ? attached : [];
    const removes = cleanup && !attached.length;
    const keeps = stops.length ? `sessions stay attached: ${stops.join(", ")}` : options.keep ? "kept on request" : "";
    const keys = cards.map(({ card }) => card.key ?? "");
    const state = dry ? "planned" : "ok";
    const steps = [
      { name: "check", state: "ok", detail: already ? "already on main" : `${count} to land on main` },
      already
        ? { name: "fast_forward", state: "skipped", detail: `${tip} is already on main` }
        : { name: "fast_forward", state, detail: `main: ${main.head}..${tip} (${count})` },
    ];
    if (dry) {
      steps.push(
        keys.length
          ? { name: "board", state: "planned", detail: `comment on and move to done: ${keys.join(", ")}` }
          : { name: "board", state: "skipped", detail: "no linked cards" },
      );
      if (stops.length) steps.push({ name: "stop_sessions", state: "planned", detail: stops.join(", ") });
      steps.push({
        name: "remove",
        state: removes ? "planned" : "skipped",
        detail: removes ? `worktree ${tree.name}` : keeps,
      });
      return { ...reply, steps };
    }

    for (const name of stops) this.#runtime(name, { state: "down", alive: false, processRunning: false });
    if (!already) this.#fastForward(tip);
    this.worktrees = this.worktrees.map((each) => (each.id === id ? { ...each, landed: tip } : each));
    // Each linked card gets the land's comment and moves to the done list, as slopd records it.
    const done = this.columns.find((each) => each.role === "done");
    const lines = cards.map(({ card, list }) => {
      if (list === done?.id && already) return `${card.key}: done`;
      let text = already ? `Landed ${tip} on main.` : `Landed ${main.head}..${tip} on main (${count}).`;
      if (options.checklist && card.checklist?.some((item) => !item.done)) text += " Checklist forced.";
      if (
        options.review &&
        blockers.some((each) => each.code === "review_moved" && each.message.includes(` ${card.key} `))
      )
        text += " Landed although the branch moved since review.";
      this.editCard(card.id ?? "", (now) => ({ comments: [...(now.comments ?? []), this.entry("host", text)] }));
      if (!done) return `${card.key}: commented; the board has no done column`;
      if (list !== done.id)
        this.editCard(
          card.id ?? "",
          (now) => ({
            activity: [...(now.activity ?? []), this.entry("host", `Moved: ${this.#listName(list)} → ${done.name}`)],
          }),
          done.id as Column,
        );
      return `${card.key}: done`;
    });
    steps.push(
      keys.length
        ? { name: "board", state: "ok", detail: lines.join("; ") }
        : { name: "board", state: "skipped", detail: "no linked cards" },
    );
    if (stops.length)
      steps.push({ name: "stop_sessions", state: "ok", detail: stops.map((name) => `${name}: stopped`).join("; ") });
    if (removes) this.#dropWorktree(id);
    steps.push({
      name: "remove",
      state: removes ? "ok" : "skipped",
      detail: removes ? `worktree ${tree.name}` : keeps,
    });
    this.publishSessions();
    return { ...reply, landed: !already, steps };
  }

  #listName(id: string): string {
    return this.columns.find((each) => each.id === id)?.name ?? "";
  }

  /** Move main to `tip`: its checkout takes the files that changed between the two commits. */
  #fastForward(tip: string): void {
    const main = this.worktrees[0]!;
    const before = this.log[main.head]!.files;
    const after = this.log[tip]!.files;
    const checkout = this.checkouts.main!;
    for (const path of new Set([...Object.keys(before), ...Object.keys(after)])) {
      if (before[path] === after[path]) continue;
      const text = after[path];
      if (text === undefined) {
        delete checkout.base[path];
        delete checkout.index[path];
      } else {
        checkout.base[path] = text;
        checkout.index[path] = text;
      }
      writeFile(checkout, path, text);
    }
    this.worktrees = this.worktrees.map((each) => (each.id === "main" ? { ...each, head: tip } : each));
  }

  /** Search, quick open, reads, saves and the file menu's create, rename and delete, per checkout. */
  #files(daemon: DemoDaemon): void {
    const ok = { ok: true };
    const encoder = new TextEncoder();
    const missing = (path: string): never => refuse(404, `No such file or directory: ${path}`);
    const where = (path: string) => this.locate(path) ?? missing(path);
    const absolute = (found: { tree: WorktreeInit; path: string }) => join(found.tree.path, found.path);
    daemon.on("read", ({ query }) => {
      const path = query.get("path") ?? "";
      const found = where(path);
      const text = working(found.checkout, found.path) ?? missing(path);
      return { text, path, bytes: BigInt(encoder.encode(text).length) };
    });
    daemon.on("fileStat", ({ query }) => {
      const found = this.locate(query.get("path") ?? "");
      const isFound = !!found && isFile(found.checkout, found.path);
      return { isFile: isFound, stamp: isFound ? String(found.checkout.stamps[found.path] ?? 1) : "" };
    });
    daemon.change("gitPatch", ({ request }) => {
      const found = where(String(request.root || ROOT));
      const { checkout } = found;
      const asked = (request.paths as string[] | undefined) ?? [];
      const within = (path: string) =>
        !asked.length || asked.some((each) => path === each || path.startsWith(`${each}/`));
      const mode = String(request.mode || "working");
      if (mode === "committed") {
        const before = this.log[String(request.base ?? "")]?.files ?? refuse(400, `unknown revision ${request.base}`);
        const after = this.log[found.tree.head]!.files;
        const paths = [...new Set([...Object.keys(before), ...Object.keys(after)])].filter(within).sort();
        return { text: paths.map((path) => patch(path, before[path], after[path])).join("") };
      }
      const rows = this.git(found.id).filter((file) => within(file.path));
      const sides = (path: string, status: string): [string | undefined, string | undefined] => {
        const work = working(checkout, path);
        if (mode === "staged") return [checkout.base[path], checkout.index[path]];
        if (mode === "unstaged") return status === "??" ? [undefined, work] : [checkout.index[path], work];
        if (mode === "untracked") return [undefined, status === "??" ? work : undefined];
        return [checkout.base[path], work];
      };
      return {
        text: rows
          .map((file) => {
            const [before, after] = sides(file.path, file.status);
            return patch(file.path, before, after);
          })
          .join(""),
      };
    });
    daemon.change("saveText", ({ request }) => {
      const root = String(request.root || "");
      const given = String(request.path ?? "");
      const found = where(given.startsWith("/") || !root ? given : join(root, given));
      if (root && this.locate(root)?.id !== found.id) refuse(400, `${given} is outside ${root}`);
      const { checkout, path } = found;
      const current = working(checkout, path) ?? missing(absolute(found));
      if (current !== String(request.original ?? ""))
        refuse(409, "File changed on disk. Copy your edits or reload before saving.");
      writeFile(checkout, path, String(request.text ?? ""));
      this.#publishProjects();
      return ok;
    });
    daemon.change("files", ({ method, request }) => {
      const found = where(String(request.path ?? ""));
      const { checkout, path } = found;
      const name = String(request.name ?? "").trim();
      const exists = (each: string) => isFile(checkout, each) || isDir(checkout, each);
      const free = (each: string) => {
        if (exists(each)) refuse(400, `A path already exists: ${absolute({ ...found, path: each })}.`);
      };
      const named = () => {
        if (!name || name.includes("/") || name === "." || name === "..") refuse(400, "Enter a name without slashes.");
      };
      if (!exists(path)) missing(absolute(found));
      if (method === "POST") {
        named();
        const kind = String(request.kind || "file");
        if (kind !== "file" && kind !== "folder") refuse(400, `unknown kind ${kind}`);
        // Created inside `path`, or beside it when it is a file.
        const dir = isFile(checkout, path) ? parent(path) : path;
        const created = join(dir, name);
        free(created);
        addEntry(checkout, created, kind === "folder" ? "dir" : "file");
      } else if (method === "PUT") {
        named();
        const target = join(parent(path), name);
        if (target !== path) {
          free(target);
          move(checkout, path, target);
        }
      } else move(checkout, path, undefined);
      this.#publishProjects();
      return ok;
    });
    /** The files a search covers: under the asked directory, dot paths and ignored files only when asked. */
    const scope = (query: URLSearchParams) => {
      const asked = query.get("path") ?? ROOT;
      const found = where(asked);
      const hidden = query.get("hidden") === "true";
      const ignored = query.get("gitignore") === "false" ? () => false : ignorer(found.checkout);
      const inside = found.path ? `${found.path}/` : "";
      const files = allFiles(found.checkout).filter(
        (path) => path.startsWith(inside) && (hidden || !hiddenPath(path)) && !ignored(path, false),
      );
      // Paths come back relative to the asked directory.
      return { found, files, relative: (path: string) => path.slice(inside.length) };
    };
    const limitOf = (query: URLSearchParams, fallback: number) => Math.max(Number(query.get("limit")) || fallback, 1);
    daemon.on("findFiles", ({ query }) => {
      const { files, relative } = scope(query);
      const q = (query.get("q") ?? "").toLowerCase();
      const limit = limitOf(query, 50);
      const scored = files.flatMap((path) => {
        const score = fuzzy(relative(path).toLowerCase(), q);
        return score === undefined ? [] : [{ path: relative(path), score }];
      });
      scored.sort((a, b) => b.score - a.score || a.path.length - b.path.length);
      return { path: query.get("path") ?? ROOT, files: scored.slice(0, limit), truncated: scored.length > limit };
    });
    daemon.on("search", ({ query }) => {
      const q = query.get("q") ?? "";
      let pattern: RegExp;
      try {
        const source = query.get("regex") === "true" ? q : q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
        pattern = new RegExp(
          query.get("word") === "true" ? `\\b(?:${source})\\b` : source,
          query.get("case") === "true" ? "u" : "iu",
        );
      } catch {
        refuse(400, "Invalid regular expression.");
      }
      const include = glob(query.get("include"));
      const exclude = glob(query.get("exclude"));
      const { found, files, relative } = scope(query);
      const limit = limitOf(query, 500);
      const matches = files
        .map(relative)
        .filter((path) => (!include || include(path)) && !exclude?.(path))
        .flatMap((path) =>
          (found.checkout.text[(found.path ? `${found.path}/` : "") + path] ?? "").split("\n").flatMap((text, i) => {
            const at = q ? text.search(pattern) : -1;
            // Columns count bytes, as ripgrep reports them.
            const column = BigInt(encoder.encode(text.slice(0, at)).length + 1);
            return at < 0 ? [] : [{ path, line: BigInt(i + 1), column, text }];
          }),
        );
      return { path: query.get("path") ?? ROOT, matches: matches.slice(0, limit), truncated: matches.length > limit };
    });
  }

  usage() {
    const row = (key: string, label: string, provider: string, rank: number, pct: number, resetsIn: number) => ({
      key,
      label,
      provider,
      unit: "pct",
      rank,
      poll: true,
      window: {
        key,
        label,
        pct: Math.min(pct + (this.#spent.get(key) ?? 0), 99),
        unit: "pct",
        resetsIn: BigInt(resetsIn),
      },
    });
    return {
      ok: true,
      fetchedMs: BigInt(Date.now()),
      sources: ["anthropic", "openai"],
      sourceFetchedMs: { anthropic: BigInt(Date.now()), openai: BigInt(Date.now()) },
      rows: [
        row("anthropic_session", "Claude session", "anthropic", 0, 42, 9_400),
        row("anthropic_weekly", "Claude weekly", "anthropic", 1, 18, 410_000),
        row("openai_weekly", "Codex weekly", "openai", 2, 27, 380_000),
      ],
    };
  }

  /** The board as a read asks for it: archived cards only on request; with `cards`, those
   * cards and summaries of the cards they link; with `task`, the cards linking it; with
   * `summary`, no comments or activity. */
  boards(archived: boolean, read: { summary?: boolean; cards?: string[]; task?: string } = {}) {
    const all = this.columns.flatMap(({ id }) => this.cards[id] ?? []);
    const names = (card: CardInit, ref: string) =>
      card.id === ref || card.key === ref || !!card.previousKeys?.includes(ref);
    const named = read.cards?.length ? all.filter((card) => read.cards!.some((ref) => names(card, ref))) : undefined;
    const linked = new Set(
      (named ?? []).flatMap((card) =>
        (card.links ?? []).filter((link) => link.kind === "card").map((link) => link.target),
      ),
    );
    const keep = (card: CardInit) =>
      (!named || named.includes(card) || linked.has(card.id ?? "")) &&
      (!read.task || !!card.links?.some((link) => link.kind === "task" && link.target === read.task));
    const shown = (card: CardInit) => {
      const brief = read.summary || (named && !named.includes(card));
      const counted = { ...card, commentCount: BigInt(card.comments?.length ?? 0) };
      return (brief ? { ...counted, comments: [], activity: [] } : counted) as CardInit;
    };
    return {
      canWrite: true,
      canAdmin: true,
      summary: !!read.summary,
      boards: this.board.enabled
        ? [
            {
              id: "p-slopworld",
              name: this.board.name,
              prefix: this.prefix,
              columns: this.columns.map(({ id, name, role }) => {
                const cards = (this.cards[id] ?? []).filter(keep);
                return {
                  id,
                  name,
                  role: role ?? "",
                  cards: cards.filter((card) => !card.archivedMs).map(shown),
                  archivedCards: archived
                    ? cards
                        .filter((card) => card.archivedMs)
                        .sort((a, b) => Number(b.archivedMs! - a.archivedMs!))
                        .map(shown)
                    : [],
                };
              }),
            },
          ]
        : [],
    };
  }

  /** Send the sessions, and the worktrees whose attachments follow them. */
  publishSessions(): void {
    this.daemon.emit({ case: "sessions", value: { sessions: this.sessions } });
    this.#publishProjects();
  }
}
