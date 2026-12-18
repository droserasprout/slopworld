//! Canned workspace data for the landing-page demo: one project, a few agents, and the
//! replies the views read. Invented content; shapes follow `shared/slopworld.proto`.

import type { MessageInitShape } from "@bufbuild/protobuf";
import type {
  BoardCardSchema,
  LibraryItemSchema,
  NotificationSchema,
  ProjectSchema,
  SessionViewSchema,
  TaskSchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import { fileText, patchText, setFileText } from "./content";
import type { DemoDaemon } from "./daemon";

export type SessionInit = MessageInitShape<typeof SessionViewSchema>;
export type TaskInit = MessageInitShape<typeof TaskSchema>;
export type CardInit = MessageInitShape<typeof BoardCardSchema>;
type ProjectInit = MessageInitShape<typeof ProjectSchema>;
type LibraryInit = MessageInitShape<typeof LibraryItemSchema>;
type NoticeInit = MessageInitShape<typeof NotificationSchema>;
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
type BoardEdit = Partial<Record<"action" | "card" | "column" | "before" | "text" | "kind", string>> & {
  entryId?: bigint;
  data?: Uint8Array;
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

let worktrees = [
  { id: "main", projectId: "p-slopworld", name: "main", path: ROOT, phase: "ready", branch: "main", head: "6d3f7b2" },
  {
    id: "preset-path-check",
    projectId: "p-slopworld",
    name: "preset-path-check",
    path: `${ROOT}/.worktrees/preset-path-check`,
    phase: "ready",
    branch: "preset-path-check",
    head: "6d3f7b2",
  },
];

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

/** Directory listings by path relative to a checkout root. A visitor's file changes edit them in place. */
export const tree: Record<string, { dirs?: string[]; files?: string[] }> = {
  "": { dirs: ["docs", "notes", "slopd", "web"], files: ["AGENTS.md", "Cargo.toml", "README.md", "justfile"] },
  slopd: { dirs: ["src"], files: ["Cargo.toml"] },
  "slopd/src": { dirs: ["sandbox", "sessions"], files: ["main.rs"] },
  "slopd/src/sandbox": { files: ["mod.rs", "plan.rs", "presets.rs", "presets_tests.rs"] },
  "slopd/src/sessions": { files: ["mod.rs", "tmux.rs"] },
  docs: { files: ["book.toml"] },
  notes: { files: ["README.md", "sandbox-isolation.md"] },
  web: { files: ["package.json", "vite.config.ts"] },
};

/** A path under ROOT, relative to its checkout: a worktree holds the same files as the main one. */
const checkoutRelative = (path: string) =>
  path
    .slice(ROOT.length)
    .replace(/^\/\.worktrees\/[^/]+/, "")
    .replace(/^\//, "");
const parent = (path: string) => path.slice(0, Math.max(path.lastIndexOf("/"), 0));
const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);
const base = (path: string) => path.slice(path.lastIndexOf("/") + 1);
/** Whether `path` is a file in `tree`. */
const listed = (path: string) => !!tree[parent(path)]?.files?.includes(base(path));
const allFiles = () => Object.entries(tree).flatMap(([dir, { files = [] }]) => files.map((file) => join(dir, file)));
/** Pictures a visitor attached to cards, by attachment id. */
const pictures = new Map<string, { mime: string; data: Uint8Array }>();
/** Each saved file's version, so a reader reloads it after a save. */
const stamps = new Map<string, number>();

/** Rename `from` to `to`, or remove it when `to` is undefined, with everything under it. */
function move(from: string, to: string | undefined): void {
  const home = tree[parent(from)];
  if (!home) return;
  const name = base(from);
  const wasFile = !!home.files?.includes(name);
  home.files = home.files?.filter((each) => each !== name);
  home.dirs = home.dirs?.filter((each) => each !== name);
  if (to !== undefined) {
    tree[parent(to)] ??= {};
    const target = tree[parent(to)]!;
    if (wasFile) target.files = [...(target.files ?? []), base(to)].sort();
    else target.dirs = [...(target.dirs ?? []), base(to)].sort();
  }
  const renamed = (path: string) => (to === undefined ? undefined : to + path.slice(from.length));
  for (const path of wasFile ? [from] : allFiles().filter((each) => each.startsWith(`${from}/`))) {
    const text = fileText(path);
    setFileText(path, undefined);
    const next = renamed(path);
    if (next !== undefined && text.length) setFileText(next, text);
  }
  if (!wasFile)
    for (const dir of Object.keys(tree).filter((each) => each === from || each.startsWith(`${from}/`))) {
      const next = renamed(dir);
      if (next !== undefined) tree[next] = tree[dir]!;
      delete tree[dir];
    }
}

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

/** A search's include or exclude list: comma-separated globs, matched against the path and its name. */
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
  return (path) => globs.some((each) => each.test(path) || each.test(base(path)));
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
      { case: "projects", value: { projects: [project], checkouts: [{ project: project.name, worktrees }] } },
      { case: "library", value: { library: libraryItems } },
      { case: "usage", value: this.usage() },
    ];
    daemon.on("health", () => ({ ok: true, version: "0.3.0", hostname: "tank", protocolVersion: 2 }));
    daemon.on("sessions", () => ({ sessions: this.sessions }));
    daemon.on("session", ({ params }) => this.sessions.find((each) => each.name === params.name));
    daemon.on("projects", () => ({ projects: [project], checkouts: [{ project: project.name, worktrees }] }));
    daemon.on("worktrees", () => ({ worktrees }));
    daemon.on("library", () => ({ library: libraryItems }));
    daemon.on("usage", () => this.usage());
    daemon.on("tasks", () => ({ tasks: this.tasks }));
    daemon.on("task", ({ params }) => ({ task: this.tasks.find((each) => each.id === params.id) }));
    daemon.on("boards", ({ query }) => this.boards(query.get("archived") === "true"));
    daemon.on("boardAttachment", ({ params }) => {
      const picture = pictures.get(params.id ?? "");
      return picture ?? { mime: "image/svg+xml", data: new TextEncoder().encode(LAUNCH_ERROR) };
    });
    daemon.on("templates", () => ({
      templates: [
        { name: "review", version: 1n, description: "Read-only reviewer" },
        { name: "tests", version: 1n, description: "Runs the test suite and reports" },
        { name: "deploy", version: 1n, description: "Release and deploy" },
      ],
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
      const listing = tree[checkoutRelative(path)] ?? {};
      return { path, dirs: listing.dirs ?? [], files: listing.files ?? [] };
    });
    daemon.on("git", ({ query }) => {
      const path = query.get("path") ?? ROOT;
      const sum = (pick: (file: { added: bigint; deleted: bigint }) => bigint) =>
        this.gitFiles.reduce((total, file) => total + pick(file), 0n);
      return {
        repo: true,
        path,
        root: path,
        branch: "main",
        changed: BigInt(this.gitFiles.length),
        added: sum((file) => file.added),
        deleted: sum((file) => file.deleted),
        countsComplete: true,
        files: this.gitFiles,
      };
    });
    daemon.on("config", () => ({
      path: "~/.config/slopworld/config.toml",
      values: {
        project: [project],
        session: [
          {
            name: "lead",
            project: "slopworld",
            command: "claude",
            sandbox: ["claude", "rust"],
            network: "private",
            limits: { cpuPct: 400, memoryMb: 8192 },
            autoResume: true,
            workers: { enabled: true, templates: ["review", "tests"] },
            permissions: {
              followup: "none",
              cancel: "none",
              boardAccess: "write",
              ownProjectBoard: true,
              worktrees: true,
            },
          },
        ],
      },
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
    daemon.on("read", ({ query }) => {
      const path = query.get("path") ?? "";
      const text = fileText(checkoutRelative(path)).join("\n");
      return { text: text && `${text}\n`, path, bytes: BigInt(text.length) };
    });
    daemon.on("fileStat", ({ query }) => {
      const path = checkoutRelative(query.get("path") ?? "");
      return { isFile: listed(path), stamp: String(stamps.get(path) ?? 1) };
    });
    this.#files(daemon);
    daemon.change("gitPatch", ({ request }) => {
      const asked = (request.paths as string[] | undefined) ?? [];
      const within = (path: string) =>
        !asked.length || asked.some((each) => path === each || path.startsWith(`${each}/`));
      return {
        text: this.gitFiles
          .filter((file) => within(file.path))
          .map((file) => patchText(file.path))
          .join(""),
      };
    });

    daemon.change("run", ({ request }) => {
      const session = shell(this.#fresh("zsh"), { label: "zsh", project: String(request.project ?? "") });
      this.sessions = [...this.sessions, session];
      this.publishSessions();
      this.started(session);
      return { ok: true, session: session.name };
    });
    // A visitor's new agent runs the chosen command in the project, as a scripted program.
    const create = (config: Record<string, unknown>, fallback: string): SessionInit => {
      const text = (key: string) => (typeof config[key] === "string" ? (config[key] as string) : "");
      const command = text("command") || "claude";
      const sandbox = (config.sandbox as string[] | undefined)?.length ? (config.sandbox as string[]) : [command];
      const session = agent(this.#fresh(text("name") || fallback), command, "idle", {
        label: text("label"),
        project: text("project") || project.name,
      });
      session.runtime = { ...session.runtime, stateSince: BigInt(Date.now()), lastChange: BigInt(Date.now()) };
      session.launch = { ...session.launch, command, commandPreset: command, agent: command, sandbox };
      this.sessions = [...this.sessions, session];
      this.publishSessions();
      this.started(session, text("initialPrompt"));
      return session;
    };
    daemon.change("sessionCreate", ({ request }) => {
      create(request, "agent");
      return ok;
    });
    daemon.change("templateCreate", ({ params, request }) => {
      const overrides = (request.overrides ?? {}) as Record<string, unknown>;
      const name = String(request.name || params.name || "agent");
      const session = create({ ...overrides, name, project: request.project }, name);
      return { ok: true, session: session.name };
    });
    daemon.change("sessionUpdate", ({ params, request }) => {
      const label = typeof request.label === "string" ? request.label : undefined;
      this.sessions = this.sessions.map((each) =>
        each.name === params.name ? ({ ...each, ...(label === undefined ? {} : { label }) } as SessionInit) : each,
      );
      this.publishSessions();
      return ok;
    });
    this.#workers(daemon, create);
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
      this.publishSessions();
      return ok;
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
      const operation = request.operation as { case?: string; value?: { path?: string } } | undefined;
      const selected = (path: string) => {
        const target = operation?.value?.path ?? "";
        return path === target || path.startsWith(`${target}/`);
      };
      const staged = (status: string) => (status === "??" ? "A " : `${status[0] === " " ? status[1] : status[0]} `);
      const unstaged = (status: string) => (status[0] === "A" ? "??" : ` ${status[0]}`);
      const each = (pick: (path: string) => boolean, change: (status: string) => string) => {
        this.gitFiles = this.gitFiles.map((file) =>
          pick(file.path) ? { ...file, status: change(file.status) } : file,
        );
      };
      const isStaged = (status: string) => status[0] !== " " && status !== "??";
      if (operation?.case === "stage") each(selected, staged);
      else if (operation?.case === "unstage") each(selected, unstaged);
      else if (operation?.case === "stageAll") each(() => true, staged);
      else if (operation?.case === "unstageAll")
        each(
          () => true,
          (status) => (isStaged(status) ? unstaged(status) : status),
        );
      else if (operation?.case === "discard") this.gitFiles = this.gitFiles.filter((file) => !selected(file.path));
      else if (operation?.case === "commit") this.gitFiles = this.gitFiles.filter((file) => !isStaged(file.status));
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
    daemon.change("tasks", ({ request }) => {
      const number = Math.max(...this.tasks.map((each) => Number(each.id?.slice(2)) || 0), 118) + 1;
      const body = String(request.body ?? "");
      const task = stamp({ id: `t-${number}`, from: "host", to: String(request.to ?? ""), body }, "queued");
      this.tasks = [{ ...task, createdMs: task.updatedMs } as TaskInit, ...this.tasks];
      return { task: this.tasks[0] };
    });

    daemon.change("boards", ({ request }) => {
      this.#editBoard(request as BoardEdit);
      return this.boards(false);
    });
  }

  /** Change card `key`, and move it to the end of `column` when given, as `board move-card`
   * does without `--before`. Returns the line `slopctl` prints for the card afterwards
   * (`card_summary`). */
  editCard(key: string, change: (card: CardInit) => Partial<CardInit>, column?: Column): string {
    const columns = Object.keys(this.cards) as Column[];
    const home = columns.find((each) => this.cards[each].some((card) => card.key === key));
    const found = home && this.cards[home].find((card) => card.key === key);
    // A list the visitor removed or renamed away leaves the replay's move undone.
    if (!home || !found || (column && !this.cards[column])) return "";
    const changed = { ...found, ...change(found) } as CardInit;
    if (column && column !== home) {
      this.cards[home] = this.cards[home].filter((card) => card !== found);
      this.cards[column] = [...this.cards[column], changed];
    } else this.cards[home] = this.cards[home].map((card) => (card === found ? changed : card));
    const name = this.columns.find((each) => each.id === (column ?? home))?.name ?? "";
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
    return comment(Date.now() + ++this.#entries, author, text, 0);
  }
  #entries = 0;

  #fresh(base: string): string {
    let name = base;
    for (let n = 2; this.sessions.some((each) => each.name === name); n++) name = `${base}-${n}`;
    return name;
  }

  #runtime(name: string, change: NonNullable<SessionInit["runtime"]>): void {
    this.sessions = this.sessions.map((each) =>
      each.name === name
        ? ({ ...each, runtime: { ...each.runtime, ...change, stateSince: BigInt(Date.now()) } } as SessionInit)
        : each,
    );
  }

  /** A board edit as `slopd` applies it, on the canned board; `delete-archive` is the
   * one edit left out, since the demo has no archived boards. */
  #editBoard({ action, card: id, column, before, text = "", kind = "", entryId, data }: BoardEdit): void {
    const columns = this.columns.map((each) => each.id);
    const home = columns.find((each) => this.cards[each]?.some((card) => card.id === id));
    const found = home ? this.cards[home]!.find((card) => card.id === id) : undefined;
    const update = (change: (card: CardInit) => Partial<CardInit>) => {
      if (home && found)
        this.cards[home] = this.cards[home]!.map((card) =>
          card === found ? ({ ...card, ...change(card) } as CardInit) : card,
        );
    };
    const target = columns.find((each) => each === column);
    const listAt = (list: string) => this.columns.findIndex((each) => each.id === list);
    const nextId = () => BigInt(Date.now()) + BigInt(++this.#entries);

    // Lists and the board itself.
    if (action === "add-column" && text) {
      let n = this.columns.length + 1;
      while (columns.includes(`list-${n}`)) n++;
      this.columns = [...this.columns, { id: `list-${n}`, name: text }];
      this.cards[`list-${n}`] = [];
      return;
    }
    if (action === "rename-column" && target && text) {
      this.columns = this.columns.map((each) => (each.id === target ? { ...each, name: text } : each));
      return;
    }
    if (action === "move-column" && target) {
      const moved = this.columns[listAt(target)]!;
      const rest = this.columns.filter((each) => each !== moved);
      const at = rest.findIndex((each) => each.id === before);
      this.columns = at < 0 ? [...rest, moved] : [...rest.slice(0, at), moved, ...rest.slice(at)];
      return;
    }
    if (action === "remove-column" && target) {
      if (this.columns.length > 1 && !this.cards[target]?.length) {
        this.columns = this.columns.filter((each) => each.id !== target);
        delete this.cards[target];
      }
      return;
    }
    if (action === "set-column-role" && target) {
      // At most one list holds each role.
      this.columns = this.columns.map((each) =>
        each.id === target ? { ...each, role: text } : each.role === text ? { ...each, role: "" } : each,
      );
      return;
    }
    if (action === "archive-column" && target) {
      const now = BigInt(Date.now());
      this.cards[target] = this.cards[target]!.map((card) => (card.archivedMs ? card : { ...card, archivedMs: now }));
      return;
    }
    if (action === "set-prefix" && /^[A-Z][A-Z0-9]*$/.test(text) && text !== this.prefix) {
      for (const list of columns) {
        this.cards[list] = this.cards[list]!.map((card) => {
          const number = card.key?.slice(this.prefix.length + 1);
          return { ...card, key: `${text}-${number}`, previousKeys: [...(card.previousKeys ?? []), card.key ?? ""] };
        });
      }
      this.prefix = text;
      return;
    }
    if (action === "add-card" && target && text) {
      const numbers = columns.flatMap((each) =>
        this.cards[each]!.map((card) => Number(card.key?.slice(this.prefix.length + 1)) || 0),
      );
      this.cards[target] = [...this.cards[target]!, card(`${this.prefix}-${Math.max(0, ...numbers) + 1}`, text)];
      return;
    }

    // One card.
    if (!found || !home) return;
    if (action === "move-card" && target) {
      this.cards[home] = this.cards[home]!.filter((card) => card !== found);
      const cards = this.cards[target]!;
      const at = cards.findIndex((card) => card.id === before);
      this.cards[target] = at < 0 ? [...cards, found] : [...cards.slice(0, at), found, ...cards.slice(at)];
    } else if (action === "remove-card") this.cards[home] = this.cards[home]!.filter((card) => card !== found);
    else if (action === "archive-card") update(() => ({ archivedMs: BigInt(Date.now()) }));
    else if (action === "restore-card") update(() => ({ archivedMs: 0n }));
    else if (action === "title" && text) update(() => ({ title: text }));
    else if (action === "describe") update(() => ({ description: text }));
    else if (action === "assign") update(() => ({ assignee: text }));
    else if (action === "priority") update(() => ({ priority: text }));
    else if (action === "label" && text)
      update((card) => ({ labels: [...new Set([...(card.labels ?? []), text])].sort() }));
    else if (action === "unlabel")
      update((card) => ({ labels: (card.labels ?? []).filter((label) => label !== text) }));
    else if (action === "comment" && text)
      update((card) => ({ comments: [...(card.comments ?? []), this.entry("host", text)] }));
    else if (action === "edit-comment" && text)
      update((card) => ({
        comments: (card.comments ?? []).map((each) => (each.id === entryId ? { ...each, text } : each)),
      }));
    else if (action === "add-check" && text)
      update((card) => ({ checklist: [...(card.checklist ?? []), { id: nextId(), text, done: false }] }));
    else if (action === "edit-check" && text)
      update((card) => ({
        checklist: (card.checklist ?? []).map((item) => (item.id === entryId ? { ...item, text } : item)),
      }));
    else if (action === "remove-check")
      update((card) => ({ checklist: (card.checklist ?? []).filter((item) => item.id !== entryId) }));
    else if (action === "check" || action === "uncheck") {
      const done = action === "check";
      update((card) => ({
        checklist: (card.checklist ?? []).map((item) => (item.id === entryId ? { ...item, done } : item)),
      }));
    } else if (action === "link" && kind && text)
      update((card) => ({
        links: [
          ...(card.links ?? []).filter((each) => each.kind !== kind || each.target !== text),
          { kind, target: text },
        ],
      }));
    else if (action === "unlink")
      update((card) => ({ links: (card.links ?? []).filter((each) => each.kind !== kind || each.target !== text) }));
    else if (action === "attach" && data) {
      const picture = {
        id: `a-${nextId()}`,
        name: text,
        mime: kind,
        size: BigInt(data.length),
        author: "host",
        timestampMs: BigInt(Date.now()),
      };
      pictures.set(picture.id, { mime: kind, data });
      update((card) => ({ attachments: [...(card.attachments ?? []), picture] }));
    } else if (action === "detach")
      update((card) => ({ attachments: (card.attachments ?? []).filter((each) => each.id !== text) }));
  }

  /** Worktrees and workers: a spawned worker is a new scripted agent with its task. */
  #workers(daemon: DemoDaemon, create: (config: Record<string, unknown>, fallback: string) => SessionInit): void {
    const HEAD = "6d3f7b2";
    const publish = () =>
      daemon.emit({
        case: "projects",
        value: { projects: [project], checkouts: [{ project: project.name, worktrees }] },
      });
    const add = (name: string, base = "main") => {
      const id = name.toLowerCase().replace(/[^a-z0-9._-]+/g, "-");
      const tree = {
        id,
        projectId: project.id!,
        name,
        path: `${ROOT}/.worktrees/${id}`,
        phase: "ready",
        branch: id,
        base,
        managed: true,
        head: HEAD,
      };
      worktrees = [...worktrees.filter((each) => each.id !== id), tree];
      publish();
      return tree;
    };
    daemon.change("worktreePreview", () => ({ commit: HEAD }));
    daemon.change("worktrees", ({ request }) =>
      add(String(request.name || "worktree"), String(request.base || "main")),
    );
    daemon.change("worktree", ({ method, params, request }) => {
      const found = worktrees.find((each) => each.id === params.id);
      if (method === "DELETE") {
        worktrees = worktrees.filter((each) => each !== found);
        publish();
        return { ok: true };
      }
      if (found && request.name) {
        worktrees = worktrees.map((each) => (each === found ? { ...each, name: String(request.name) } : each));
        publish();
      }
      return worktrees.find((each) => each.id === params.id) ?? {};
    });
    // A worktree branch on HEAD has nothing to add: landing it fast-forwards nothing.
    daemon.change("worktreeLand", ({ params, request }) => {
      const dry = !!request.dryRun;
      const keep = !!request.keepWorktree;
      const state = dry ? "planned" : "ok";
      if (!dry && !keep) {
        worktrees = worktrees.filter((each) => each.id !== params.id);
        publish();
      }
      return {
        landed: !dry,
        target: "main",
        from: HEAD,
        to: HEAD,
        steps: [
          { name: "fast_forward", state, detail: "main already contains the branch" },
          ...(keep ? [] : [{ name: "remove", state, detail: `worktree ${params.id}` }]),
        ],
      };
    });
    daemon.change("workers", ({ request }) => {
      const template = String(request.template || "worker");
      let worktree = String(request.worktree ?? "");
      if (request.newWorktree) worktree = add(String(request.worktreeName || `${template}-task`)).id;
      const numbers = this.tasks.map((task) => Number(task.id?.slice(2)) || 0);
      const id = `t-${Math.max(0, ...numbers) + 1}`;
      const body = String(request.body ?? "");
      const session = create(
        {
          name: request.name || undefined,
          command: template === "review" ? "codex" : "claude",
          project: request.project,
          initialPrompt: body,
        },
        template,
      );
      session.worker = { enabled: true, taskId: id, durable: !!request.durable };
      if (worktree) session.dir = `${ROOT}/.worktrees/${worktree}`;
      const now = BigInt(Date.now());
      const task: TaskInit = {
        id,
        from: "host",
        to: session.name,
        body,
        // The worker takes its task at once; nothing works it, so it stays accepted.
        status: "accepted",
        createdMs: now,
        updatedMs: now,
        worker: { session: session.name, parent: "host", durable: !!request.durable },
        history: [
          { sender: "host", status: "queued", timestampMs: now },
          { sender: session.name, status: "accepted", timestampMs: now },
        ],
      };
      this.tasks = [task, ...this.tasks];
      this.publishSessions();
      return {
        task,
        worker: { name: session.name, session: session.name, parent: "host", durable: !!request.durable },
      };
    });
  }

  /** Search, quick open, saves and the file menu's create, rename and delete, over `tree`. */
  #files(daemon: DemoDaemon): void {
    const ok = { ok: true };
    const pathOf = (path: string) => checkoutRelative(path.startsWith("/") ? path : `${ROOT}/${path}`);
    daemon.change("saveText", ({ request }) => {
      const path = pathOf(String(request.path ?? ""));
      const text = String(request.text ?? "");
      setFileText(path, text ? text.replace(/\n$/, "").split("\n") : undefined);
      stamps.set(path, (stamps.get(path) ?? 1) + 1);
      return ok;
    });
    daemon.change("files", ({ method, request }) => {
      const path = pathOf(String(request.path ?? ""));
      const name = String(request.name ?? "");
      if (method === "POST") {
        // Created inside `path`, or beside it when it is a file.
        const dir = listed(path) ? parent(path) : path;
        tree[dir] ??= {};
        const entry = tree[dir]!;
        const created = join(dir, name);
        if (request.kind === "folder") {
          entry.dirs = [...new Set([...(entry.dirs ?? []), name])].sort();
          tree[created] ??= {};
        } else entry.files = [...new Set([...(entry.files ?? []), name])].sort();
      } else if (method === "PUT") move(path, join(parent(path), name));
      else if (method === "DELETE") move(path, undefined);
      return ok;
    });
    daemon.on("findFiles", ({ query }) => {
      const q = (query.get("q") ?? "").toLowerCase();
      const limit = Number(query.get("limit")) || 50;
      const scored = allFiles().flatMap((path) => {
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
        throw new DaemonHttpError(400, new Uint8Array(), "Invalid regular expression.");
      }
      const include = glob(query.get("include"));
      const exclude = glob(query.get("exclude"));
      const matches = allFiles()
        .filter((path) => (!include || include(path)) && !exclude?.(path))
        .flatMap((path) =>
          fileText(path).flatMap((text, i) => {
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
    return {
      canWrite: true,
      canAdmin: true,
      boards: [
        {
          id: "p-slopworld",
          name: "slopworld",
          prefix: this.prefix,
          columns: this.columns.map(({ id, name, role }) => {
            const cards = this.cards[id] ?? [];
            return {
              id,
              name,
              role: role ?? "",
              cards: cards.filter((card) => !card.archivedMs),
              archivedCards: archived
                ? cards.filter((card) => card.archivedMs).sort((a, b) => Number(b.archivedMs! - a.archivedMs!))
                : [],
            };
          }),
        },
      ],
    };
  }

  publishSessions(): void {
    this.daemon.emit({ case: "sessions", value: { sessions: this.sessions } });
  }
}
