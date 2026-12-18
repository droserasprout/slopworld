//! Canned workspace data for the landing-page demo: one project, a few agents, and the
//! replies the views read. Invented content; shapes follow `shared/slopworld.proto`.

import type { MessageInitShape } from "@bufbuild/protobuf";
import type {
  BoardCardSchema,
  LandCommitSchema,
  LibraryItemSchema,
  NotificationSchema,
  ProjectSchema,
  SessionConfigSchema,
  SessionViewSchema,
  TaskSchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import type { DemoDaemon } from "./daemon";
import {
  addEntry,
  allFiles,
  type Checkout,
  cannedCheckout,
  committedCheckout,
  type GitFile,
  gitEntry,
  hiddenPath,
  isDir,
  isFile,
  join,
  leaf,
  move,
  parent,
  patch,
} from "./files";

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
type CommitInit = MessageInitShape<typeof LandCommitSchema>;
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
  claude: ["~/.claude/projects", "/tmp/claude-0"],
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

/** The scope a file or diff pane of the main checkout belongs to. */
export const fileScope = { scope: SCOPE, source: "files" };

export const initialGitFiles = () => [
  { path: "slopd/src/sandbox/presets.rs", status: "M ", added: 31n, deleted: 9n },
  { path: "slopd/src/sandbox/plan.rs", status: " M", added: 7n, deleted: 2n },
  { path: "slopd/src/sandbox/presets_tests.rs", status: "??", added: 7n, deleted: 0n },
];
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
      workers: { enabled: true, templates: ["review", "tests"] },
      permissions: { followup: "none", cancel: "none", boardAccess: "write", ownProjectBoard: true, worktrees: true },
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
  { name: "Working tree status", kind: "shell", host: true, project: "slopworld", command: "git status --short" },
  { name: "Count lines", kind: "fa", command: "wc -l {{ absolute_path }}", mode: "show" },
  {
    name: "Morning dependency check",
    kind: "timer",
    timer: {
      enabled: true,
      trigger: "calendar",
      schedule: "Mon..Fri 09:00",
      timezone: "Europe/Lisbon",
      action: "worker",
      template: "tests",
      project: "slopworld",
      prompt: "Review instructions",
    },
    timerStatus: { state: "waiting", outcome: "ok", lastAt: minutesAgo(190), nextAt: minutesAgo(-1250) },
  },
];

/** Refuse a request as the daemon does: the client shows `message`. */
function refuse(status: number, message: string): never {
  throw new DaemonHttpError(status, new Uint8Array(), message);
}

/** The commit main's checkout is on as the page opens. */
const HEAD = "6d3f7b2";
/** The preset-path-check worktree's commits, which main lacks. */
const PRESET_COMMITS: (CommitInit & { sha: string })[] = [
  { sha: "a41c9e0", subject: "Skip dangling symlink binds", signed: true },
  { sha: "c27f5d3", subject: "Note skipped binds in the isolation notes", signed: true },
];

/** Main as the page opens, and the preset-path-check worktree with its two commits applied. */
function cannedCheckouts(): Record<string, Checkout> {
  const main = cannedCheckout();
  const branch = committedCheckout(main);
  const append = (path: string, text: string) => {
    branch.text[path] = (branch.base[path] ?? "") + text;
    branch.base[path] = branch.text[path];
  };
  append(
    "slopd/src/sandbox/mod.rs",
    "\n/// Binds a launch skipped because their source is missing.\npub type Skipped = Vec<PathBuf>;\n",
  );
  append("notes/sandbox-isolation.md", "\nA bind whose source is a dangling symlink is skipped, like a missing one.\n");
  return { main, "preset-path-check": branch };
}

/** A short commit id no other commit has. */
let commitNumber = 0x3a7;
const newCommit = () => ((++commitNumber * 0x9e3779b1) >>> 0).toString(16).padStart(8, "0").slice(0, 7);

/** The templates' defaults: what an agent made from one starts with. */
const TEMPLATES: Record<string, { description: string; defaults: ConfigInit }> = {
  review: {
    description: "Read-only reviewer",
    defaults: {
      command: "codex",
      sandbox: ["codex", "rust"],
      network: "private",
      permissions: { boardAccess: "read", worktrees: false },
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
/** Names the demo's own scripts give the agents they start. */
const SCRIPTED = ["review-1", "explain-1"];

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
    workers: config.workers,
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
    workers: launch.workers,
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
/** A worktree's id and directory name from its name. */
const slug = (name: string) =>
  name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[-.]+|-+$/g, "");

/** What a replay puts back. */
const STATE = [
  "sessions",
  "gitFiles",
  "tasks",
  "columns",
  "prefix",
  "cards",
  "board",
  "pictures",
  "configs",
  "worktrees",
  "checkouts",
  "worktreeGit",
  "commits",
  "forks",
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
  ];

  /** Changed files of the main checkout, as `git status --porcelain` codes. */
  gitFiles = initialGitFiles();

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
    { id: "todo", name: "Todo" },
    { id: "doing", name: "Doing" },
    { id: "review", name: "Review" },
    { id: "done", name: "Done" },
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
      card("SW-46", "Timer schedule preview in local time", {
        labels: ["ui"],
        comments: [comment(1, "tests", "The preview shows UTC while the schedule field takes a time zone.", 95)],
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
          { kind: "worktree", target: `${ROOT}/.worktrees/preset-path-check` },
          { kind: "card", target: "c-SW-40" },
          { kind: "url", target: "https://slopworld.space/sandbox/sandbox-presets.html" },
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

  /** The board itself: whether the project has one, and the counters that keep keys and ids unique. */
  board = { name: "slopworld", enabled: true, issued: 46, cardsMade: 0, listsMade: 0 };
  /** Pictures a visitor attached to cards, by attachment id. */
  pictures = new Map<string, { mime: string; data: Uint8Array }>();

  /** Each agent's saved configuration, as the config file holds it. */
  configs: ConfigInit[] = this.sessions.flatMap((each) => (each.host ? [] : [configOf(each)]));

  /** The project's checkouts: the main one first. */
  worktrees: WorktreeInit[] = [
    { id: "main", projectId: "p-slopworld", name: "main", path: ROOT, phase: "ready", branch: "main", head: HEAD },
    {
      id: "preset-path-check",
      projectId: "p-slopworld",
      name: "preset-path-check",
      path: `${ROOT}/.worktrees/preset-path-check`,
      phase: "ready",
      branch: "preset-path-check",
      base: "main",
      managed: true,
      head: PRESET_COMMITS.at(-1)!.sha,
    },
  ];
  /** Each checkout's files, by worktree id. */
  checkouts: Record<string, Checkout> = cannedCheckouts();
  /** Changed files of the worktrees other than main, by id; main's are `gitFiles`. */
  worktreeGit: Record<string, GitFile[]> = {};
  /** Commits by checkout: main's since the page opened, and each worktree's that main lacks. */
  commits: Record<string, CommitInit[]> = { main: [], "preset-path-check": structuredClone(PRESET_COMMITS) };
  /** How many of main's commits each worktree has. */
  forks: Record<string, number> = { "preset-path-check": 0 };

  /** Everything a visitor or a scene changes, so a replay can start over from it. */
  snapshot(): WorldState {
    return structuredClone(Object.fromEntries(STATE.map((key) => [key, this[key]]))) as WorldState;
  }

  restore(state: WorldState): void {
    Object.assign(this, structuredClone(state));
    this.daemon.forgetRenames();
  }

  constructor(readonly daemon: DemoDaemon) {
    daemon.greeting = () => [
      {
        case: "capabilities",
        value: {
          runtime: "native",
          hostname: "tank",
          perSessionLimits: true,
          findFiles: true,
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
    daemon.on("usage", () => this.usage());
    daemon.on("tasks", () => ({ tasks: this.tasks }));
    daemon.on("task", ({ params }) => ({ task: this.tasks.find((each) => each.id === params.id) }));
    daemon.on("boards", ({ query }) => this.boards(query.get("archived") === "true"));
    daemon.on("boardAttachment", ({ params }) => {
      const picture = this.pictures.get(params.id ?? "");
      return picture ?? { mime: "image/svg+xml", data: new TextEncoder().encode(LAUNCH_ERROR) };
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
      const listing = found?.checkout.tree[found.path] ?? {};
      const shown = (name: string) => query.get("hidden") !== "false" || !name.startsWith(".");
      return { path, dirs: (listing.dirs ?? []).filter(shown), files: (listing.files ?? []).filter(shown) };
    });
    daemon.on("git", ({ query }) => {
      const path = query.get("path") ?? ROOT;
      const found = this.locate(path);
      const files = found ? this.git(found.id) : [];
      const sum = (pick: (file: GitFile) => bigint) => files.reduce((total, file) => total + pick(file), 0n);
      return {
        repo: !!found,
        path,
        root: found?.tree.path ?? path,
        branch: found?.tree.branch ?? "",
        changed: BigInt(files.length),
        added: sum((file) => file.added),
        deleted: sum((file) => file.deleted),
        countsComplete: true,
        files,
      };
    });
    daemon.on("config", () => ({
      path: "~/.config/slopworld/config.toml",
      values: { project: [project], session: this.configs },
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
      const session = shell(this.#fresh("zsh"), { label: "zsh", project: String(request.project ?? "") });
      this.sessions = [...this.sessions, session];
      this.publishSessions();
      this.started(session);
      return { ok: true, session: session.name };
    });

    // Preferences last as long as the page: a changed setting holds until the replay restarts.
    const preferences = {
      revision: 1n,
      sharedJson: JSON.stringify({ colorMode: "dark", uiThemeDark: "slopworld-moss" }),
      deviceJson: "{}",
    };
    daemon.on("clientPreferences", () => preferences);
    daemon.change("clientPreferences", ({ request }) => {
      preferences.revision++;
      if (typeof request.sharedJson === "string") preferences.sharedJson = request.sharedJson;
      if (typeof request.deviceJson === "string") preferences.deviceJson = request.deviceJson;
      return preferences;
    });

    daemon.change("git", ({ request }) => {
      const id = String(request.worktree || "") || this.locate(String(request.expectedRoot || ROOT))?.id || "main";
      const checkout = this.checkouts[id];
      if (!checkout) refuse(404, `worktree ${id} no longer exists`);
      const operation = request.operation as { case?: string; value?: unknown } | undefined;
      const target = (operation?.value as { path?: string } | undefined)?.path ?? "";
      const selected = (path: string) => path === target || path.startsWith(`${target}/`);
      const staged = (status: string) => (status === "??" ? "A " : `${status[0] === " " ? status[1] : status[0]} `);
      const unstaged = (status: string) => (status[0] === "A" ? "??" : ` ${status[0]}`);
      const isStaged = (status: string) => status[0] !== " " && status !== "??";
      let files = this.git(id);
      const each = (pick: (path: string) => boolean, change: (status: string) => string) => {
        files = files.map((file) => (pick(file.path) ? { ...file, status: change(file.status) } : file));
      };
      if (operation?.case === "stage") each(selected, staged);
      else if (operation?.case === "unstage") each(selected, unstaged);
      else if (operation?.case === "stageAll") each(() => true, staged);
      else if (operation?.case === "unstageAll")
        each(
          () => true,
          (status) => (isStaged(status) ? unstaged(status) : status),
        );
      else if (operation?.case === "discard") {
        // Back to the last commit; an untracked file goes.
        for (const file of files.filter((each) => selected(each.path))) {
          const before = checkout.base[file.path];
          if (before === undefined) move(checkout, file.path, undefined);
          else {
            if (!isFile(checkout, file.path)) addEntry(checkout, file.path, "file");
            checkout.text[file.path] = before;
            checkout.stamps[file.path] = (checkout.stamps[file.path] ?? 1) + 1;
          }
        }
        files = files.filter((file) => !selected(file.path));
      } else if (operation?.case === "commit") {
        const committed = files.filter((file) => isStaged(file.status));
        if (!committed.length) refuse(400, "nothing to commit");
        for (const { path } of committed) {
          if (isFile(checkout, path)) checkout.base[path] = checkout.text[path] ?? "";
          else delete checkout.base[path];
        }
        files = files.flatMap((file) => {
          if (!isStaged(file.status)) return [file];
          const left = gitEntry(checkout, file.path);
          return left ? [left] : [];
        });
        const sha = newCommit();
        this.commits[id] = [...(this.commits[id] ?? []), { sha, subject: String(operation.value ?? ""), signed: true }];
        this.worktrees = this.worktrees.map((tree) => (tree.id === id ? { ...tree, head: sha } : tree));
        this.#publishProjects();
      }
      this.setGit(id, files);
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

    daemon.change("boards", ({ request }) => {
      const created = this.#editBoard(request as BoardEdit);
      return { ...this.boards(false), created };
    });
  }

  /** Agents: create, edit, rename, remove and run them, with their saved configuration. */
  #sessions(daemon: DemoDaemon): void {
    const ok = { ok: true };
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
      const session = this.sessions.find((each) => each.name === from) ?? refuse(404, `session ${from} not found`);
      const saved =
        this.configs.find((each) => each.name === from) ?? refuse(404, `session ${from} has no saved configuration`);
      const config = request as ConfigInit;
      const to = config.name?.trim() || from;
      if (to !== from) this.#claim(to);
      const tree = this.#worktreeFor(config.worktree);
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
      if (!this.sessions.some((each) => each.name === name)) refuse(404, `session ${name} not found`);
      this.sessions = this.sessions.filter((each) => each.name !== name);
      this.configs = this.configs.filter((each) => each.name !== name);
      this.settle(name);
      this.publishSessions();
      return ok;
    });
    daemon.change("agentPermissions", ({ params, request }) => {
      const name = params.name ?? "";
      const change = { workers: request.workers, permissions: request.permissions } as ConfigInit;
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
      const found = this.sessions.find((each) => each.name === params.name);
      // A shell ends with its process; an agent stays, stopped.
      if (found?.host) this.sessions = this.sessions.filter((each) => each !== found);
      else this.#runtime(params.name ?? "", { state: "down", alive: false, processRunning: false });
      this.publishSessions();
      return ok;
    });
    for (const route of ["sessionStart", "sessionResume", "sessionRestart"] as const) {
      daemon.change(route, ({ params }) => {
        this.#runtime(params.name ?? "", { state: "idle", alive: true, processRunning: true, runId: nextRun++ });
        this.publishSessions();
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
    const session = agent(name, command, "idle", {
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
    this.started(session, saved.initialPrompt);
    return session;
  }

  /** Refuse `name` for a new or renamed agent when a session holds it, or a script still writes to it. */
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
    this.tasks = this.tasks.map(
      (task) =>
        ({
          ...task,
          from: rename(task.from),
          to: rename(task.to),
          ...(task.worker
            ? { worker: { ...task.worker, session: rename(task.worker.session), parent: rename(task.worker.parent) } }
            : {}),
        }) as TaskInit,
    );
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
    if (!found || found.card.archivedMs || !this.cards[column]) return false;
    this.cards[found.column] = this.cards[found.column]!.filter((each) => each !== found.card);
    const cards = this.cards[column]!;
    const at = index === undefined ? cards.length : Math.min(index, cards.length);
    this.cards[column] = [...cards.slice(0, at), found.card, ...cards.slice(at)];
    return true;
  }

  /** Change card `ref` as an agent's `slopctl board` edit would, and move it to the end of
   * `column` when given. Returns the line `slopctl` prints for the card afterwards
   * (`card_summary`), or "" when the card or the list is gone or the card is archived. */
  editCard(ref: string, change: (card: CardInit) => Partial<CardInit>, column?: Column): string {
    const found = this.findCard(ref);
    if (!found || found.card.archivedMs || (column && !this.cards[column])) return "";
    const changed = { ...found.card, ...change(found.card) } as CardInit;
    this.cards[found.column] = this.cards[found.column]!.map((each) => (each === found.card ? changed : each));
    if (column && column !== found.column) this.placeCard(changed.id ?? "", column);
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
      this.cards[home] = this.cards[home]!.filter((each) => each !== found);
      const cards = this.cards[column]!;
      const at = before ? cards.findIndex((each) => each.id === this.#cardRef(before).card.id) : -1;
      if (before && cards[at]?.archivedMs) refuse(400, "destination card is archived");
      this.cards[column] = at < 0 ? [...cards, moved] : [...cards.slice(0, at), moved, ...cards.slice(at)];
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
      update(
        (card) => ({
          links: [
            ...(card.links ?? []).filter((each) => each.kind !== kind || each.target !== text.trim()),
            { kind, target: text.trim() },
          ],
        }),
        "Attached a link",
      );
    } else if (action === "unlink") {
      if (!found.links?.some((each) => each.kind === kind && each.target === text.trim()))
        refuse(400, `not linked: ${kind} ${text.trim()}`);
      update(
        (card) => ({ links: card.links!.filter((each) => each.kind !== kind || each.target !== text.trim()) }),
        "Removed a link",
      );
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
    } else if (action === "detach")
      update(
        (card) => ({ attachments: (card.attachments ?? []).filter((each) => each.id !== text) }),
        "Removed a picture",
      );
    return "";
  }

  /** The card a board edit names, or the daemon's refusal. */
  #cardRef(ref: string): { column: string; card: CardInit } {
    for (const { id } of this.columns) {
      const card = this.cards[id]?.find(
        (each) => each.id === ref || each.key === ref || !!each.previousKeys?.includes(ref),
      );
      if (card) return { column: id, card };
    }
    return refuse(400, "card no longer belongs to this board");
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
    return id === "main" ? this.gitFiles : (this.worktreeGit[id] ?? []);
  }

  setGit(id: string, files: GitFile[]): void {
    if (id === "main") this.gitFiles = files;
    else this.worktreeGit[id] = files;
  }

  /** Bring the Git status of `paths` in checkout `id` up to date with their text. */
  #touch(id: string, paths: string[]): void {
    const checkout = this.checkouts[id]!;
    let files = this.git(id);
    for (const path of paths) {
      const prior = files.find((each) => each.path === path);
      const next = gitEntry(checkout, path, prior);
      files = prior
        ? files.flatMap((each) => (each === prior ? (next ? [next] : []) : [each]))
        : [...files, ...(next ? [next] : [])];
    }
    this.setGit(id, files);
  }

  /** The project and its checkouts; a worktree lists the sessions attached to it. */
  projects() {
    const worktrees = this.worktrees.map((tree) => ({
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
    const baseOf = (base: string) =>
      this.worktrees.find((each) => each.id === base || each.branch === base) ?? refuse(400, `unknown base ${base}`);
    daemon.change("worktreePreview", ({ request }) => ({ commit: baseOf(String(request.base || "main")).head }));
    daemon.change("worktrees", ({ request }) => ({
      ...this.#addWorktree(String(request.name ?? ""), String(request.base || "main"), String(request.path ?? "")),
    }));
    daemon.change("worktree", ({ method, params, request }) => {
      const id = params.id ?? "";
      const found = this.worktrees.find((each) => each.id === id) ?? refuse(404, `worktree ${id} no longer exists`);
      if (id === "main") refuse(400, "the project's own checkout cannot be renamed or removed");
      if (method === "DELETE") {
        const attached = this.#attached(id);
        if (attached.length)
          refuse(409, `Worktree remains attached to ${attached.join(", ")}. Remove or move these sessions first.`);
        this.#dropWorktree(id);
        return ok;
      }
      const name = String(request.name ?? "").trim();
      if (!name) refuse(400, "worktree name is required");
      // A managed worktree moves with its name; a registered one stays where it is.
      const path = found.managed ? `${ROOT}/.worktrees/${slug(name)}` : found.path;
      if (path !== found.path && this.worktrees.some((each) => each.path === path))
        refuse(409, `destination ${path} already exists`);
      const renamed = { ...found, name, path };
      this.worktrees = this.worktrees.map((each) => (each === found ? renamed : each));
      this.sessions = this.sessions.map((each) =>
        each.worktree === id ? ({ ...each, ...this.#placement(renamed) } as SessionInit) : each,
      );
      this.publishSessions();
      return { ...renamed };
    });
    daemon.change("worktreeLand", ({ params, request }) => this.#land(params.id ?? "", request));
    daemon.change("workers", ({ request, caller }) => {
      const template = String(request.template || "");
      const defaults = TEMPLATES[template]?.defaults ?? refuse(404, `template ${template} not found`);
      const name = String(request.name ?? "").trim() || this.#numbered(template);
      this.#claim(name);
      const worktree = request.newWorktree
        ? this.#addWorktree(String(request.worktreeName || name), String(request.base || "main"), "").id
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

  /** A new worktree off `base` at `.worktrees/NAME`, or one registered at `path`. */
  #addWorktree(given: string, base: string, path: string): WorktreeInit {
    const name = given.trim() || (path ? leaf(path.replace(/\/+$/, "")) : "");
    const id = slug(name);
    if (!id) refuse(400, "worktree name is required");
    const from =
      this.worktrees.find((each) => each.id === base || each.branch === base) ?? refuse(400, `unknown base ${base}`);
    const target = path ? path.replace(/\/+$/, "") : `${ROOT}/.worktrees/${id}`;
    if (!path && this.worktrees.some((each) => each.branch === id)) refuse(409, `local branch "${id}" already exists`);
    if (this.worktrees.some((each) => each.path === target)) refuse(409, `destination ${target} already exists`);
    if (this.worktrees.some((each) => each.id === id)) refuse(409, `worktree ${id} already exists`);
    const tree: WorktreeInit = {
      id,
      projectId: "p-slopworld",
      name,
      path: target,
      phase: "ready",
      branch: id,
      base: from.branch,
      managed: !path,
      head: from.head,
    };
    this.worktrees = [...this.worktrees, tree];
    this.checkouts[id] = committedCheckout(this.checkouts[from.id ?? "main"]!);
    this.worktreeGit[id] = [];
    this.commits[id] = from.id === "main" ? [] : structuredClone(this.commits[from.id ?? ""] ?? []);
    this.forks[id] = from.id === "main" ? (this.commits.main?.length ?? 0) : (this.forks[from.id ?? ""] ?? 0);
    this.#publishProjects();
    return tree;
  }

  #dropWorktree(id: string): void {
    this.worktrees = this.worktrees.filter((each) => each.id !== id);
    delete this.checkouts[id];
    delete this.worktreeGit[id];
    delete this.commits[id];
    delete this.forks[id];
    this.#publishProjects();
  }

  #attached(id: string): string[] {
    return this.sessions.filter((each) => each.worktree === id).map((each) => each.name ?? "");
  }

  /** Land worktree `id` on main by fast-forward, as `slopd` plans and refuses it. */
  #land(id: string, request: Record<string, unknown>) {
    const tree = this.worktrees.find((each) => each.id === id) ?? refuse(404, `worktree ${id} no longer exists`);
    if (id === "main") refuse(400, "the project's own checkout has nothing to land");
    const main = this.worktrees[0]!;
    const commits = this.commits[id] ?? [];
    const dry = !!request.dryRun;
    const cleanup = !request.keepWorktree && !!tree.managed;
    const plural = (count: number) => (count === 1 ? "" : "s");
    const blockers: { code: string; message: string; overridable: boolean }[] = [];
    const block = (code: string, message: string, overridable = false) => blockers.push({ code, message, overridable });

    const dirty = this.git(id).map((file) => file.path);
    if (dirty.length && (cleanup || commits.length))
      block("dirty", `The worktree has uncommitted changes: ${dirty.join(", ")}. Commit or discard them first.`);
    const behind = (this.commits.main?.length ?? 0) - (this.forks[id] ?? 0);
    const changed = this.#landed(id);
    // Git refuses to fast-forward over the project's checkout where it has changes to the same files.
    const clash = this.gitFiles.map((file) => file.path).filter((path) => changed.includes(path));
    if (!commits.length) block("nothing_to_land", "The worktree has no commits that main lacks.");
    else if (behind > 0)
      block(
        "not_fast_forward",
        `main has ${behind} commit${plural(behind)} the worktree lacks. Rebase onto main first.`,
      );
    else if (clash.length)
      block(
        "target_dirty",
        `The project's checkout has uncommitted or untracked files: ${clash.join(", ")}. Commit or remove them yourself; land never stashes.`,
      );
    const attached = this.#attached(id);
    for (const task of this.tasks.filter(
      (each) => attached.includes(each.to ?? "") && ["queued", "accepted", "working"].includes(each.status ?? ""),
    ))
      block("task_running", `Task ${task.id} to ${task.to} is still ${task.status}.`);
    const busy = this.tasks.some(
      (each) => attached.includes(each.to ?? "") && ["queued", "accepted", "working"].includes(each.status ?? ""),
    );
    if (attached.length && cleanup) {
      const hint = busy ? "" : " Stopped sessions stay attached, so --stop-sessions lands and keeps the worktree.";
      block("attached", `Sessions use the worktree: ${attached.join(", ")}. Move or remove them first.${hint}`, !busy);
    }

    const stops = request.stopSessions && cleanup ? attached : [];
    const refused = blockers.some((each) => !(each.overridable && each.code === "attached" && stops.length));
    const reply = { landed: false, target: "main", from: main.head, to: tree.head, commits, blockers };
    const count = `${commits.length} commit${plural(commits.length)}`;
    if (refused)
      return {
        ...reply,
        steps: [{ name: "check", state: "refused", detail: `${blockers.length} blocker${plural(blockers.length)}` }],
      };
    const removes = cleanup && !stops.length;
    const remove = removes
      ? `worktree ${tree.name}`
      : stops.length
        ? `sessions stay attached: ${stops.join(", ")}`
        : "kept on request";
    if (dry)
      return {
        ...reply,
        steps: [
          { name: "check", state: "ok", detail: `${count} to land on main` },
          { name: "fast_forward", state: "planned", detail: `main: ${main.head}..${tree.head}` },
          { name: "remove", state: removes ? "planned" : "skipped", detail: remove },
        ],
      };

    for (const name of stops) this.#runtime(name, { state: "down", alive: false, processRunning: false });
    // main takes the worktree's commits and their files.
    const target = this.checkouts.main!;
    const source = this.checkouts[id]!;
    for (const path of changed) {
      const text = source.base[path];
      if (text === undefined) {
        delete target.base[path];
        move(target, path, undefined);
      } else {
        target.base[path] = text;
        if (!isFile(target, path)) addEntry(target, path, "file");
        target.text[path] = text;
        target.stamps[path] = (target.stamps[path] ?? 1) + 1;
      }
    }
    this.commits.main = [...(this.commits.main ?? []), ...commits];
    this.commits[id] = [];
    this.forks[id] = this.commits.main.length;
    this.worktrees = this.worktrees.map((each) => (each.id === "main" ? { ...each, head: tree.head } : each));
    if (removes) this.#dropWorktree(id);
    else this.#publishProjects();
    this.publishSessions();
    return {
      ...reply,
      landed: true,
      steps: [
        { name: "check", state: "ok", detail: `${count} to land on main` },
        { name: "fast_forward", state: "ok", detail: `main: ${main.head}..${tree.head} (${count})` },
        { name: "remove", state: removes ? "ok" : "skipped", detail: remove },
      ],
    };
  }

  /** The files worktree `id` has committed differently from main. */
  #landed(id: string): string[] {
    const ours = this.checkouts[id]?.base ?? {};
    const theirs = this.checkouts.main?.base ?? {};
    return [...new Set([...Object.keys(ours), ...Object.keys(theirs)])].filter((path) => ours[path] !== theirs[path]);
  }

  /** Search, quick open, reads, saves and the file menu's create, rename and delete, per checkout. */
  #files(daemon: DemoDaemon): void {
    const ok = { ok: true };
    const encoder = new TextEncoder();
    const where = (path: string) => this.locate(path) ?? refuse(404, `No such file or directory: ${path}`);
    const absolute = (found: { tree: WorktreeInit; path: string }) => join(found.tree.path ?? ROOT, found.path);
    daemon.on("read", ({ query }) => {
      const path = query.get("path") ?? "";
      const found = this.locate(path);
      const text = found && isFile(found.checkout, found.path) ? (found.checkout.text[found.path] ?? "") : "";
      return { text, path, bytes: BigInt(encoder.encode(text).length) };
    });
    daemon.on("fileStat", ({ query }) => {
      const found = this.locate(query.get("path") ?? "");
      const isFound = !!found && isFile(found.checkout, found.path);
      return { isFile: isFound, stamp: isFound ? String(found.checkout.stamps[found.path] ?? 1) : "" };
    });
    daemon.change("gitPatch", ({ request }) => {
      const found = this.locate(String(request.root || ROOT));
      if (!found) return { text: "" };
      const asked = (request.paths as string[] | undefined) ?? [];
      const within = (path: string) =>
        !asked.length || asked.some((each) => path === each || path.startsWith(`${each}/`));
      return {
        text: this.git(found.id)
          .filter((file) => within(file.path))
          .map((file) => patch(found.checkout, file.path, found.id === "main"))
          .join(""),
      };
    });
    daemon.change("saveText", ({ request }) => {
      const root = String(request.root || "");
      const given = String(request.path ?? "");
      const found = where(given.startsWith("/") || !root ? given : join(root, given));
      const { checkout, path } = found;
      if (!isFile(checkout, path)) refuse(404, `No such file or directory: ${absolute(found)}`);
      if ((checkout.text[path] ?? "") !== String(request.original ?? ""))
        refuse(409, "File changed on disk. Copy your edits or reload before saving.");
      checkout.text[path] = String(request.text ?? "");
      checkout.stamps[path] = (checkout.stamps[path] ?? 1) + 1;
      this.#touch(found.id, [path]);
      return ok;
    });
    daemon.change("files", ({ method, request }) => {
      const found = where(String(request.path ?? ""));
      const { checkout, path } = found;
      const name = String(request.name ?? "").trim();
      const exists = (each: string) => isFile(checkout, each) || isDir(checkout, each);
      const free = (each: string) => {
        if (exists(each)) refuse(409, `A path already exists: ${absolute({ ...found, path: each })}.`);
      };
      const named = () => {
        if (!name || name.includes("/") || name === "." || name === "..") refuse(400, "Enter a name without slashes.");
      };
      if (method === "POST") {
        named();
        // Created inside `path`, or beside it when it is a file.
        const dir = isFile(checkout, path) ? parent(path) : path;
        const created = join(dir, name);
        free(created);
        addEntry(checkout, created, request.kind === "folder" ? "dir" : "file");
        if (request.kind !== "folder") this.#touch(found.id, [created]);
        return ok;
      }
      if (!path || !exists(path)) refuse(404, `No such file or directory: ${absolute(found)}`);
      if (method === "PUT") {
        named();
        const target = join(parent(path), name);
        if (target === path) return ok;
        free(target);
        const moved = move(checkout, path, target);
        this.#touch(
          found.id,
          moved.flatMap(([from, to]) => (to === undefined ? [from] : [from, to])),
        );
      } else
        this.#touch(
          found.id,
          move(checkout, path, undefined).map(([from]) => from),
        );
      return ok;
    });
    /** The files a search covers: under the asked directory, dot paths only when asked. */
    const scope = (query: URLSearchParams) => {
      const found = where(query.get("path") ?? ROOT);
      const hidden = query.get("hidden") === "true";
      const files = allFiles(found.checkout).filter(
        (path) => (!found.path || path.startsWith(`${found.path}/`)) && (hidden || !hiddenPath(path)),
      );
      return { found, files };
    };
    daemon.on("findFiles", ({ query }) => {
      const { files } = scope(query);
      const q = (query.get("q") ?? "").toLowerCase();
      const limit = Number(query.get("limit")) || 50;
      const scored = files.flatMap((path) => {
        const score = fuzzy(path.toLowerCase(), q);
        return score === undefined ? [] : [{ path, score }];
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
          query.get("case") === "true" ? "" : "i",
        );
      } catch {
        refuse(400, "Invalid regular expression.");
      }
      const include = glob(query.get("include"));
      const exclude = glob(query.get("exclude"));
      const { found, files } = scope(query);
      const matches = files
        .filter((path) => (!include || include(path)) && !exclude?.(path))
        .flatMap((path) =>
          (found.checkout.text[path] ?? "").split("\n").flatMap((text, i) => {
            const at = q ? text.search(pattern) : -1;
            return at < 0 ? [] : [{ path, line: BigInt(i + 1), column: BigInt(at + 1), text }];
          }),
        );
      return { path: query.get("path") ?? ROOT, matches: matches.slice(0, 500), truncated: matches.length > 500 };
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

  /** The board as a full read; archived cards ride along only when the read asks for them. */
  boards(archived: boolean) {
    const counted = (cards: CardInit[]) =>
      cards.map((each) => ({ ...each, commentCount: BigInt(each.comments?.length ?? 0) }) as CardInit);
    return {
      canWrite: true,
      canAdmin: true,
      boards: this.board.enabled ? [this.#board(archived, counted)] : [],
    };
  }

  #board(archived: boolean, counted: (cards: CardInit[]) => CardInit[]) {
    return {
      id: "p-slopworld",
      name: this.board.name,
      prefix: this.prefix,
      columns: this.columns.map(({ id, name, role }) => {
        const cards = this.cards[id] ?? [];
        return {
          id,
          name,
          role: role ?? "",
          cards: counted(cards.filter((card) => !card.archivedMs)),
          archivedCards: archived
            ? counted(cards.filter((card) => card.archivedMs).sort((a, b) => Number(b.archivedMs! - a.archivedMs!)))
            : [],
        };
      }),
    };
  }

  /** Send the sessions, and the worktrees whose attachments follow them. */
  publishSessions(): void {
    this.daemon.emit({ case: "sessions", value: { sessions: this.sessions } });
    this.#publishProjects();
  }
}
