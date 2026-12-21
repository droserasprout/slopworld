//! Scripted replays for the landing-page demo. A scene arranges the workspace, then
//! plays a timeline against `World` in a loop. Time stops while the frame is off screen.

import type { AppContext } from "../app/context";
import { gentleTips } from "../app/tips";
import { openSessionEditor } from "../views/agents/SessionEditor";
import { openFileView } from "../views/readers/targets";
import { groups, type LayoutNode } from "../workspace/layout";
import { bold, dim, green, orange, red } from "./content";
import type { Run } from "./daemon";
import { type Checkout, gitStatus, isFile } from "./files";
import {
  agent,
  type CardInit,
  type Column,
  fileScope,
  HOME,
  minutesAgo,
  ROOT,
  SCRIPT_FILES,
  type TaskInit,
  type World,
  type WorldState,
} from "./world";

interface Stage {
  app: AppContext;
  world: World;
  /** Resolves after `ms` of on-screen time. */
  wait(ms: number): Promise<void>;
  /** Whether a visitor has taken over: the replay then leaves the panes alone. */
  driving(): boolean;
  /** Resolves at once during a replay, and never once a visitor drives. */
  replaying(): Promise<void>;
}
type Scene = { setup(stage: Stage): void | Promise<void>; play?(stage: Stage): Promise<void> };

// ---- shells: a prompt that answers a few commands, for the replay and for a visitor ----

interface Shell {
  /** Type `command` at the prompt and run it. */
  run(command: string): Promise<void>;
}

/** Directories outside the project, with what they hold. The default presets hide them
 * from an agent: in its sandbox they are there, and empty (docs/src/sandbox/security.md). */
const HIDDEN: Record<string, string[]> = {
  [`${HOME}/.ssh`]: ["config", "id_ed25519", "id_ed25519.pub", "known_hosts"],
  [`${HOME}/git/billing`]: ["Cargo.toml", ".env", "src"],
};
/** Files outside the project a shell can read, unless they sit in a hidden directory. */
const OUTSIDE_FILES: Record<string, string> = {
  [`${HOME}/git/billing/.env`]: "DATABASE_URL=postgres://billing@db/billing",
};
/** Startup files the sandbox keeps read-only. */
const PROTECTED = [".profile", ".bashrc", ".zshrc", ".config"].map((name) => `${HOME}/${name}`);

const resolve = (arg: string) =>
  (arg.startsWith("~") ? HOME + arg.slice(1) : arg.startsWith("/") ? arg : `${ROOT}/${arg}`).replace(/\/+$/, "");
const within = (path: string, dir: string) => path === dir || path.startsWith(`${dir}/`);

/** `git status` of a checkout, short of the hints. */
function status(files: Checkout, branch: string): Run[][] {
  const rows = gitStatus(files);
  if (!rows.length) return [[`On branch ${branch}`], ["nothing to commit, working tree clean"]];
  const staged = rows.filter((row) => row.status[0] !== " " && row.status[0] !== "?");
  const unstaged = rows.filter((row) => row.status[1] !== " " && row.status[1] !== "?");
  const untracked = rows.filter((row) => row.status === "??");
  const word = (code: string) => (code === "A" ? "new file" : code === "D" ? "deleted" : "modified");
  const out: Run[][] = [[`On branch ${branch}`]];
  if (staged.length)
    out.push(["Changes to be committed:"], ...staged.map((row) => [green(`\t${word(row.status[0]!)}:   ${row.path}`)]));
  if (unstaged.length)
    out.push(
      ["Changes not staged for commit:"],
      ...unstaged.map((row) => [red(`\t${word(row.status[1]!)}:   ${row.path}`)]),
    );
  if (untracked.length) out.push(["Untracked files:"], ...untracked.map((row) => [red(`\t${row.path}`)]));
  return out;
}

/** The output of `command` in the checkout `files` on `branch`, or null for one the demo does not know. */
function answer(command: string, sandboxed: boolean, files: Checkout, branch: string): Run[][] | null {
  // A redirect writes to its target: allowed, unless the sandbox protects the path.
  const redirect = /\s>>?\s*(\S+)\s*$/.exec(command);
  if (redirect) {
    const target = resolve(redirect[1]!);
    const shell = sandboxed ? "bash" : "zsh";
    return sandboxed && PROTECTED.some((each) => within(target, each))
      ? [[red(`${shell}: ${target}: Read-only file system`)]]
      : [];
  }
  const [name = "", ...args] = command.trim().split(/\s+/);
  const path = resolve(args.find((each) => !each.startsWith("-")) ?? "");
  const inside = within(path, ROOT);
  const relative = path.slice(ROOT.length + 1);
  const hidden = Object.keys(HIDDEN).find((dir) => within(path, dir));
  const missing: Run[][] = [
    [red(`${name}: ${name === "ls" ? `cannot access '${path}'` : path}: No such file or directory`)],
  ];
  if (name === "pwd") return [[ROOT]];
  if (name === "whoami") return [["dev"]];
  if (name === "echo") return [[args.join(" ")]];
  if (name === "touch") return [];
  if (name === "curl") return [[green("HTTP/2 200")]];
  if (name === "git") return status(files, branch);
  if (name === "ls") {
    const listing = inside ? files.tree[relative] : undefined;
    if (listing) return [[[...(listing.dirs ?? []), ...(listing.files ?? [])].join("  ")]];
    if (inside) return isFile(files, relative) ? [[relative.split("/").pop()!]] : missing;
    if (path === `${HOME}/git`) return [["billing  slopworld"]];
    if (path === HOME) return [["git  notes"]];
    if (hidden === path) return sandboxed ? [] : [[HIDDEN[path]!.join("  ")]];
    return missing;
  }
  if (name === "cat") {
    if (inside && isFile(files, relative))
      return (files.text[relative] ?? "")
        .replace(/\n$/, "")
        .split("\n")
        .map((line) => [line]);
    return (sandboxed && hidden) || !OUTSIDE_FILES[path] ? missing : [[OUTSIDE_FILES[path]]];
  }
  return null;
}

function shell({ world, wait }: Stage, session: string, prompt: Run[], sandboxed = false): Shell {
  const { daemon } = world;
  let line = "";
  let hinted = false;
  const ready = () => {
    line = "";
    daemon.write(session, ...prompt, " ");
  };
  const enter = () => {
    daemon.print(session);
    const command = line.trim();
    if (command === "clear") daemon.clear(session);
    else if (command) {
      // The session's own worktree, or main.
      const id = world.sessions.find((each) => each.name === session)?.worktree || "main";
      const tree = world.worktrees.find((each) => each.id === id);
      const files = world.checkouts[id] ?? world.checkouts.main!;
      const rows = answer(command, sandboxed, files, tree?.branch || tree?.name || "main");
      for (const row of rows ?? [[`${sandboxed ? "bash" : "zsh"}: command not found: ${command.split(/\s+/)[0]}`]]) {
        daemon.print(session, ...row);
      }
      if (!rows && !hinted)
        daemon.print(
          session,
          dim("This shell is part of the demo. It knows ls, cat, echo, touch, pwd, git status and clear."),
        );
      hinted ||= !rows;
    }
    ready();
  };
  const key = (text: string) => {
    line += text;
    daemon.write(session, text);
  };
  daemon.clear(session);
  ready();
  daemon.input(session, (keys, literal) => {
    for (const each of keys) {
      if (literal) key(each.replace(/[\r\n]+/g, " "));
      else if (each === "Enter") enter();
      else if (each === "BSpace" && line) {
        line = [...line].slice(0, -1).join("");
        daemon.erase(session);
      } else if (each === "C-c") {
        daemon.print(session, "^C");
        ready();
      } else if (each === "C-l") {
        daemon.clear(session);
        ready();
      }
    }
  });
  return {
    async run(command) {
      for (const ch of command) {
        key(ch);
        await wait(16 + Math.random() * 28);
      }
      await wait(280);
      enter();
    },
  };
}

const SANDBOX_PROMPT: Run[] = [green("dev@sandbox:~/git/slopworld$")];
const HOST_PROMPT: Run[] = [["34", "~/git/slopworld"], " ", ["35", "main"], " ", green("❯")];

function setState(world: World, name: string, state: "working" | "idle"): void {
  const session = world.sessions.find((each) => each.name === name);
  if (session?.runtime) session.runtime = { ...session.runtime, state, stateSince: BigInt(Date.now()) };
  world.publishSessions();
}

function click(label: string, within = "button, [role=tab]"): void {
  [...document.querySelectorAll<HTMLElement>(within)]
    .find((each) =>
      each.childElementCount === 0 || within !== ".sidebar *" ? each.textContent?.trim() === label : false,
    )
    ?.click();
}
/** Select a sidebar row by its text. */
const pick = (label: string) => click(label, ".sidebar *");

// ---- agent programs: a transcript over a pinned input box, as their TUIs draw it ----

interface Tui {
  /** An empty transcript under the program's banner. */
  reset(): void;
  /** The operator types `text` into the input box and sends it. */
  ask(text: string): Promise<void>;
  /** A message that arrives already written, such as a worker's task. */
  prompt(text: string): void;
  /** A message of the agent's own, already written: one paragraph of tips. */
  note(): void;
  /** A line from the program rather than the agent, such as the demo's answer to a visitor. */
  system(text: string): void;
  /** A tool call and the lines of its result. */
  tool(name: string, arg: string, ...result: Run[][]): void;
  /** A tool call still running: unlit until `tool` draws it with its result. */
  begin(name: string, arg: string): void;
  /** The agent's prose, a few words at a time: `paragraphs` paragraphs of tips, a blank line apart. */
  say(paragraphs?: number): Promise<void>;
  /** A tool call that takes `ms` to come back with its result. */
  run(name: string, arg: string, ms: number, ...result: Run[][]): Promise<void>;
  /** Show the busy line, or change its verb. */
  work(verb: string): void;
  rest(): void;
}

// The agents speak in our loading tips (shared/loading-tips.txt), streamed as the mod's
// loading screen streamed them: tips run together into a paragraph, then a blank line,
// then more. Only the unmarked ones, as Grandma mode showed them.

/** Tips shown lately, so a loop does not repeat itself. */
const recent: string[] = [];
function nextTip(): string {
  const fresh = gentleTips.filter((tip) => !recent.includes(tip));
  const tip = fresh[Math.floor(Math.random() * fresh.length)] ?? "Simulate.";
  recent.push(tip);
  if (recent.length > 60) recent.shift();
  return tip;
}
/** One paragraph of an agent's prose: three to five tips. */
const paragraph = () => Array.from({ length: 3 + Math.floor(Math.random() * 3) }, nextTip).join(" ");

/** The first line `slopctl` prints for a task (`print_task`); the TUI folds the rest. */
const taskOut = (id: string, route: string, status: string, age: string, folded: number): Run[][] => [
  [`${id}  ${route}  [${status}]  ${age}`],
  [dim(`… +${folded} lines`)],
];

const SPIN = ["·", "+", "*", "✶", "*", "+"];

/** Break `text` into lines of at most `width` cells at spaces. */
function wrapWords(text: string, width: number): string[] {
  const lines: string[] = [];
  let line = "";
  for (const word of text.split(" ")) {
    if (line && line.length + 1 + word.length > width) {
      lines.push(line);
      line = word;
    } else line = line ? `${line} ${word}` : word;
    while (line.length > width) {
      lines.push(line.slice(0, width));
      line = line.slice(width);
    }
  }
  lines.push(line);
  return lines;
}

/** The program drawn in each agent terminal, so its busy line can follow the agent's state. */
const tuis = new Map<string, Tui>();
/** The model each program shows on a visitor's new agent. */
const MODELS = { claude: "Opus 5.5", codex: "gpt-5.5", pi: "local · qwen3-coder" };
const NOBODY =
  "Nobody is reading: this is a demo on canned data. Install SlopWorld and the next prompt reaches a real agent.";

function tui({ world, wait }: Stage, session: string, kind: "claude" | "codex" | "pi", model: string): Tui {
  const { daemon } = world;
  const claude = kind === "claude";
  const mark = claude ? ">" : "›";
  let input = "";
  let busy: { verb: string; ticks: number; tokens: number } | null = null;
  const bullet = claude ? "●" : dim("•");
  const call = (name: string, arg: string, mark: Run): Run[] =>
    claude ? [mark, " ", bold(name), `(${arg})`] : [mark, " ", bold(name), arg ? ` ${arg}` : ""];
  const say = (...runs: Run[]) => daemon.print(session, ...runs);

  daemon.foot(session, (cols) => {
    const lines: Run[][] = [];
    if (busy) {
      const seconds = Math.floor(busy.ticks * 0.12);
      lines.push(
        claude
          ? [
              orange(`${SPIN[busy.ticks % SPIN.length]} ${busy.verb}… `),
              dim(`(${seconds}s · ↓ ${(busy.tokens / 1000).toFixed(1)}k tokens · esc to interrupt)`),
            ]
          : [dim("• "), bold(busy.verb), dim(` (${seconds}s • esc to interrupt)`)],
      );
      lines.push([]);
    }
    const rule: Run[] = [dim("─".repeat(cols))];
    if (claude) lines.push(rule);
    const chunks = input ? wrapWords(input, Math.max(cols - 3, 8)) : [""];
    const first = lines.length;
    for (const [i, chunk] of chunks.entries()) lines.push([i ? "  " : bold(`${mark} `), chunk]);
    const cursor: [number, number] = [first + chunks.length - 1, 2 + (chunks.at(-1)?.length ?? 0)];
    if (claude) lines.push(rule, [dim("  ▸▸ accept edits on (shift+tab to cycle)")]);
    else lines.push([], [dim(`  ${model} · 84% context left`)]);
    return { lines, cursor };
  });

  // What a visitor types lands in the input box; sending it gets the same answer every time.
  daemon.input(session, (keys, literal) => {
    for (const each of keys) {
      if (literal) input += each.replace(/[\r\n]+/g, " ");
      else if (each === "BSpace") input = [...input].slice(0, -1).join("");
      else if (each === "Enter" && input.trim()) {
        program.prompt(input.trim());
        input = "";
        // A replay in between has redrawn the terminal: the answer is dropped.
        const generation = world.generation;
        setTimeout(() => generation === world.generation && program.system(NOBODY), 700);
      }
    }
    daemon.foot(session);
  });

  const program: Tui = {
    reset() {
      input = "";
      busy = null;
      daemon.clear(session);
      if (claude) say(orange("✶ "), bold("Claude Code"));
      else say(bold(kind === "pi" ? "pi" : ">_ OpenAI Codex"));
      say(dim(`  ${model} · ~/git/slopworld`));
      say();
    },
    async ask(text) {
      for (const ch of text) {
        input += ch;
        daemon.foot(session);
        await wait(16 + Math.random() * 28);
      }
      await wait(320);
      input = "";
      this.prompt(text);
    },
    prompt(text) {
      daemon.para(session, 2, dim(`${mark} `), text);
      say();
    },
    note() {
      daemon.para(session, 2, bullet, " ", paragraph());
      say();
    },
    system(text) {
      daemon.para(session, 2, dim(`  ${text}`));
      say();
    },
    tool(name, arg, ...result) {
      daemon.para(session, 2, ...call(name, arg, claude ? green("●") : dim("•")));
      for (const [i, line] of result.entries()) {
        daemon.para(session, claude ? 5 : 4, dim(i ? "     " : claude ? "  └  " : "  └ "), ...line);
      }
      say();
    },
    async say(paragraphs = 1) {
      for (let each = 0; each < paragraphs; each++) {
        // Later paragraphs of one message keep the bullet's indent, without the bullet.
        const mark: Run = each ? " " : bullet;
        const words = paragraph().split(" ");
        for (let shown = 1; shown < words.length; shown += 1 + Math.floor(Math.random() * 3)) {
          daemon.draft(session, 2, mark, " ", words.slice(0, shown).join(" "));
          await wait(40 + Math.random() * 70);
        }
        daemon.para(session, 2, mark, " ", words.join(" "));
        say();
      }
    },
    begin(name, arg) {
      daemon.draft(session, 2, ...call(name, arg, dim(claude ? "●" : "•")));
    },
    async run(name, arg, ms, ...result) {
      // The call shows at once, unlit until its result is back.
      this.begin(name, arg);
      await wait(ms);
      this.tool(name, arg, ...result);
    },
    work(verb) {
      const mine = { verb, ticks: busy?.ticks ?? 0, tokens: busy?.tokens ?? 0 };
      busy = mine;
      daemon.foot(session);
      void (async () => {
        while (busy === mine) {
          await wait(120);
          mine.ticks++;
          mine.tokens += Math.floor(Math.random() * 46);
          if (busy === mine) daemon.foot(session);
        }
      })().catch(ended);
    },
    rest() {
      busy = null;
      daemon.foot(session);
    },
  };
  tuis.set(session, program);
  return program;
}

/** The lead's terminal before the replay's prompt: the end of an earlier exchange. */
function earlier(lead: Tui): void {
  lead.reset();
  lead.prompt("Why did the tests agent fail to start this morning?");
  lead.tool("Bash", "journalctl --user -u slopd -n 20 | grep launch", [
    dim("launch aborted: bind source missing: ~/.rustup/toolchains/nightly"),
  ]);
  lead.note();
}

/** The agents no scene follows still have a past: what a visitor finds on opening them. */
function backstage(stage: Stage): void {
  const { world } = stage;
  const open = (name: string, kind: "claude" | "codex" | "pi", model: string) => {
    const program = tui(stage, name, kind, model);
    program.reset();
    return program;
  };
  const docs = open("docs", "codex", "gpt-5.5");
  docs.prompt("Rewrite the sandbox overview so it states the threat model first.");
  docs.tool("Ran", "slopctl task accept", ...taskOut("t-117", "host -> docs", "accepted", "1m ago, moved 0s ago", 3));
  docs.tool("Explored", "", [dim("Read docs/src/sandbox/overview.md, security.md")]);
  docs.note();
  docs.tool("Edited", "docs/src/sandbox/overview.md", [dim("+38 -21")]);
  docs.tool(
    "Ran",
    'slopctl task finish "Rewrote the overview and linked the security model."',
    ...taskOut("t-117", "host -> docs", "done", "51m ago, moved 0s ago", 7),
  );
  docs.note();

  const links = open("docs-links", "pi", "local · qwen3-coder");
  links.prompt("Check every link in the sandbox chapter. Do not edit files.");
  links.tool("Ran", "mdbook-linkcheck docs", [dim("41 links checked, 0 broken")]);
  links.tool(
    "Ran",
    'slopctl task finish "All 41 links resolve."',
    ...taskOut("t-116", "docs -> docs-links", "done", "18m ago, moved 0s ago", 5),
  );

  const tests = open("tests", "pi", "local · qwen3-coder");
  tests.prompt("Run the e2e suite on this branch and report anything flaky.");
  tests.tool("Ran", "slopctl task accept", ...taskOut("t-115", "host -> tests", "accepted", "1m ago, moved 0s ago", 3));
  tests.tool("Ran", "just client-e2e workspace", [green("31 passed"), dim(" (48.2s)")]);
  tests.tool(
    "Ran",
    'slopctl task progress "Workspace specs pass; terminal specs running"',
    ...taskOut("t-115", "host -> tests", "working", "16m ago, moved 0s ago", 5),
  );
  tests.work("Working");

  world.daemon.print("release", dim("[the agent is stopped: start it from its menu]"));
  for (const name of ["~", "zsh"]) shell(stage, name, name === "~" ? [["34", "~"], " ", green("❯")] : HOST_PROMPT);
  world.started = (session, prompt) => {
    if (!session.name) return;
    if (session.host) {
      shell(stage, session.name, HOST_PROMPT);
      return;
    }
    // A custom command runs in the sandbox as a plain shell would.
    const command = session.launch?.commandPreset || "";
    if (!(command in MODELS)) {
      shell(stage, session.name, SANDBOX_PROMPT, true);
      return;
    }
    // A visitor's own agent: the chosen program's screen, and the same answer to every prompt.
    const kind = command as keyof typeof MODELS;
    const program = open(session.name, kind, MODELS[kind]);
    if (prompt?.trim()) {
      program.prompt(prompt.trim());
      program.system(NOBODY);
    }
  };
}

// ---- shared furniture: files in the pager and a shell that keeps running tests ----

const FILES = ["slopd/src/sandbox/presets.rs", "notes/sandbox-isolation.md"];

/** Open the canned files as pinned code tabs, in the group that has focus. */
function openFiles({ app }: Stage): void {
  for (const path of FILES) {
    app.workspace.open("code", { ...fileScope, path, intent: "view", line: "0", pinned: "1" });
  }
}

/** Open the working-tree diff of `path` as the Git tab does, in the preview tab. */
function openDiff({ app }: Stage, path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const patch = JSON.stringify({ mode: "working", paths: [path] });
  const props = { ...fileScope, intent: "diff", root: ROOT, checkout: ROOT, path, label: `diff-${name}`, patch };
  return openFileView(app, "code", props, ["scope", "root", "patch"]);
}

const TESTS = [
  "sandbox::presets::expands_home",
  "sandbox::presets::skips_missing_bind",
  "sandbox::presets::skips_dangling_symlink",
  "sandbox::plan::orders_mounts",
  "sandbox::plan::rejects_protected_paths",
  "sessions::tmux::adopts_running_session",
  "sessions::tmux::recovers_stale_reader",
];

/** Background life: the watch shell reruns tests, and the other agents change state. */
async function ambient({ world, wait }: Stage): Promise<void> {
  const flip = (name: string) => {
    const working = world.sessions.find((each) => each.name === name)?.runtime?.state === "working";
    setState(world, name, working ? "idle" : "working");
    if (working) tuis.get(name)?.rest();
    else tuis.get(name)?.work("Working");
  };
  for (let round = 0; ; round++) {
    const say = (...runs: Run[]) => world.daemon.print("watch", ...runs);
    const total = 41 + TESTS.length;
    // The watcher reruns below its last run: what scrolled off stays in history.
    if (round === 0) {
      world.daemon.clear("watch");
      say(["34", "~/git/slopworld"], " ", ["35", "main"], " ", green("❯"), " just test --watch");
    } else say();
    say(dim("[Running 'cargo test -p slopd']"));
    say(["1;32", "   Compiling"], " slopd v0.3.0 (/home/dev/git/slopworld/slopd)");
    await wait(1500);
    say(["1;32", "    Finished"], " `test` profile [unoptimized + debuginfo] target(s) in 2.41s");
    say(["1;32", "     Running"], " unittests src/main.rs (target/debug/deps/slopd-3f9a1c2e07d5b684)");
    say();
    say(`running ${total} tests`);
    for (const name of TESTS) {
      say("test ", name, " ... ", green("ok"));
      await wait(380 + Math.random() * 500);
    }
    say();
    say(
      "test result: ",
      green("ok"),
      `. ${total} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.38s`,
    );
    say();
    say(dim("[Finished running. Exit status: 0]"));
    await wait(3200);
    flip(round % 2 ? "tests" : "docs");
    await wait(2600);
  }
}

// ---- The lead's turn, shared by the hero and tour scenes ----

/** The daemon raises "agent finished a turn" only after a turn this long (docs/src/agents/notifications.md). */
const MIN_TURN_MS = 30_000;

/** The workspace the hero replay and the tour open on: the lead over a test watcher, two files in tabs. */
function arrange(stage: Stage): void {
  const { app } = stage;
  app.workspace.showSidebarTab("tasks");
  openFiles(stage);
  const lead = app.workspace.open("terminal", { session: "lead" });
  // A phone has no room for a split.
  if (innerWidth >= 600) {
    app.workspace.open("terminal", { session: "watch" }, { side: "down" });
    const root = app.workspace.layout.get();
    if (root?.kind === "split") app.workspace.resize(root.id, [0.66, 0.34]);
    app.workspace.focus(lead);
  }
  earlier(tui(stage, "lead", "claude", "Opus 5.5"));
  void ambient(stage).catch(ended);
}

/** The lead takes SW-42: it fixes the bug, hands the review to a worker and waits on the
 * task, then adds the test the review asks for and updates the card. Returns the reset for the next loop. */
async function leadTurn(stage: Stage): Promise<() => void> {
  const { app, world, wait } = stage;
  const tasks = () => app.services.tasks.feed.refresh();
  const pane = app.workspace.open("terminal", { session: "lead" }, { reuseBy: ["session"] });
  const lead = tui(stage, "lead", "claude", "Opus 5.5");
  // A visitor who takes over opens the worker themselves: it is in the sidebar.
  const steer = (move: () => void) => {
    if (!stage.driving()) move();
  };
  const ok = (passed: number): Run[] => ["test result: ", green("ok"), `. ${passed} passed; 0 failed`];
  // The lead edits main: the turn starts from HEAD with only plan.rs changed.
  const [presets, plan, tests] = SCRIPT_FILES;
  const edit = (path: string) => {
    world.scriptSet(path, { work: "changed" });
    app.services.git.requestRefresh();
  };
  world.scriptReset();
  world.scriptSet(presets!, { work: "head", index: "head" });
  world.scriptSet(tests!, { work: "none", index: "none" });
  // The turn's reset takes back only what the lead wrote on SW-42: a visitor's own edits stay.
  const CARD = "c-SW-42";
  const start = world.findCard(CARD);
  const home = start && { column: start.column, index: world.cards[start.column]!.indexOf(start.card) };
  /** The checklist items the lead ticked, by id, with their text. */
  const checked = new Map<bigint, string>();
  const written = new Set<bigint>();
  const write = (text: string) => {
    const entry = world.entry("lead", text);
    written.add(entry.id);
    return entry;
  };
  /** `slopctl board ARGS` from the lead: SW-42 changes, and the CLI prints its summary line. */
  const board = async (args: string, change: (card: CardInit) => Partial<CardInit>, column?: Column) => {
    const summary = world.editCard(CARD, change, column);
    void app.services.boards.catalog.refresh();
    await lead.run("Bash", `slopctl board ${args}`, 500, [summary || red("Error: card SW-42 is archived or gone")]);
  };
  const check = (id: bigint) =>
    board(`check SW-42 ${id}`, (card) => {
      const item = card.checklist?.find((each) => each.id === id);
      if (!item || item.done) return {};
      checked.set(id, item.text ?? "");
      return {
        checklist: card.checklist?.map((each) => (each === item ? { ...each, done: true } : each)),
        activity: [...(card.activity ?? []), write("Completed a checklist item")],
      };
    });

  // Each loop's turn follows the last one in the transcript, so scrolling back reads them all.
  edit(plan!);
  await wait(900);
  await lead.ask("Take SW-42. Get the fix reviewed before you finish.");
  const started = Date.now();
  setState(world, "lead", "working");
  lead.work("Reading");
  await wait(600);
  await lead.run("Bash", "slopctl board card SW-42", 500, ["SW-42  Fix the preset path check"], [dim("… +22 lines")]);
  await lead.run("Read", "slopd/src/sandbox/presets.rs", 600, [dim("Read 248 lines")]);
  lead.work("Thinking");
  await lead.say();
  world.spend("anthropic_session", 1);
  lead.work("Editing");
  await lead.run(
    "Update",
    "slopd/src/sandbox/presets.rs",
    900,
    [dim("Updated with 12 additions and 3 removals")],
    [dim("214 "), red("-    if !expanded.exists() {")],
    [dim("214 "), green("+    match expanded.symlink_metadata() {")],
  );
  edit(presets!);
  lead.work("Testing");
  await lead.run("Bash", "just test sandbox", 1500, ok(47));
  await check(2n);
  lead.work("Thinking");
  await lead.say();
  await lead.run(
    "Bash",
    'slopctl worker spawn --template review "Review the preset path check. Do not edit files."',
    700,
    ...taskOut("t-118", "lead -> review-1", "queued", "0s ago", 4),
  );
  world.spend("anthropic_session", 1);

  const task: TaskInit & { history: NonNullable<TaskInit["history"]> } = {
    id: "t-118",
    from: "lead",
    to: "review-1",
    body: "Review the preset path check. Do not edit files.",
    status: "queued",
    createdMs: BigInt(Date.now()),
    updatedMs: BigInt(Date.now()),
    worker: { session: "review-1", parent: "lead" },
    history: [{ sender: "lead", status: "queued", timestampMs: BigInt(Date.now()) }],
  };
  const report = (status: string, note?: string) => {
    task.status = status;
    task.updatedMs = BigInt(Date.now());
    task.history = [...task.history, { sender: "review-1", status, note, timestampMs: BigInt(Date.now()) }];
    void tasks();
  };
  world.tasks = [task, ...world.tasks];
  void tasks();
  await wait(500);
  world.sessions = [
    ...world.sessions,
    agent("review-1", "codex", "working", {
      worker: { enabled: true, parent: "lead", taskId: "t-118", parentBound: true },
    }),
  ];
  world.publishSessions();
  const reviewer = tui(stage, "review-1", "codex", "gpt-5.5");
  reviewer.reset();
  let side = "";
  steer(() => {
    app.workspace.focus(pane);
    // On a phone the worker opens as a tab instead of a split.
    side = app.workspace.open("terminal", { session: "review-1" }, innerWidth < 600 ? {} : { side: "right" });
    app.workspace.focus(pane);
  });
  // The lead waits on the task, as the CLI suggests: its turn goes on until the report is in.
  lead.work("Waiting");
  lead.begin("Bash", "slopctl task wait t-118");
  await wait(500);
  reviewer.prompt("Review the preset path check. Do not edit files.");
  reviewer.work("Working");
  await reviewer.run(
    "Ran",
    "slopctl task accept",
    600,
    ...taskOut("t-118", "lead -> review-1", "accepted", "2s ago, moved 0s ago", 3),
  );
  report("accepted");
  await reviewer.run("Ran", "git diff main --stat", 700, [dim("2 files changed, 19 insertions(+), 5 deletions(-)")]);
  await reviewer.run("Explored", "", 1100, [dim("Read presets.rs, plan.rs")]);
  world.spend("openai_weekly", 1);
  await reviewer.run(
    "Ran",
    'slopctl task progress "One finding so far"',
    500,
    ...taskOut("t-118", "lead -> review-1", "working", "6s ago, moved 0s ago", 5),
  );
  report("working", "One finding so far");
  await reviewer.say();
  await reviewer.run(
    "Ran",
    'slopctl task finish "Logic is right. Add a test for dangling symlinks."',
    600,
    ...taskOut("t-118", "lead -> review-1", "done", "14s ago, moved 0s ago", 7),
  );
  report("done", "Logic is right. Add a test for dangling symlinks.");
  reviewer.rest();
  setState(world, "review-1", "idle");
  // The operator reads the review, so the lead's notice later arrives as a toast: the
  // client raises none for the session in the focused pane. A phone keeps the lead in
  // view, since the worker is a tab there.
  steer(() => {
    if (side && innerWidth >= 600) app.workspace.focus(side);
  });
  lead.tool(
    "Bash",
    "slopctl task wait t-118",
    ...taskOut("t-118", "lead -> review-1", "done", "15s ago, moved 0s ago", 7),
  );
  lead.work("Reading");
  await lead.say();
  lead.work("Editing");
  await lead.run("Update", "slopd/src/sandbox/presets_tests.rs", 900, [dim("Added 7 lines")]);
  edit(tests!);
  lead.work("Testing");
  await lead.run("Bash", "just test sandbox", 1500, ok(48));
  world.spend("anthropic_session", 1);
  await check(3n);
  await check(4n);
  const note = "Dangling symlinks are skipped like missing binds, with a test. Ready in the Git tab.";
  await board(`comment SW-42 "${note}"`, (card) => ({
    comments: [...(card.comments ?? []), write(note)],
  }));
  const list = (id?: string) => world.columns.find((each) => each.id === id)?.name ?? "";
  let moved = false;
  await board(
    "move-card SW-42 Review",
    (card) => {
      const from = world.findCard(CARD)?.column;
      if (from === "review" || !world.cards.review) return {};
      moved = true;
      return { activity: [...(card.activity ?? []), write(`Moved: ${list(from)} → ${list("review")}`)] };
    },
    "review",
  );
  // Where the move left it: the reset puts it back only from there.
  const placed = moved ? (world.cards.review?.findIndex((each) => each.id === CARD) ?? -1) : -1;
  // The turn runs on until it is long enough for the daemon's notice.
  lead.work("Thinking");
  do await lead.say();
  while (Date.now() - started < MIN_TURN_MS);
  lead.rest();
  setState(world, "lead", "idle");
  const worked = Math.round((Date.now() - started) / 1000);
  world.notify("turn_ended", "lead", "lead finished", `Worked for ${worked}s`);

  return () => {
    if (side) app.workspace.close(side);
    world.sessions = world.sessions.filter((each) => each.id !== "s-review-1");
    world.tasks = world.tasks.filter((each) => each.id !== "t-118");
    world.editCard(CARD, (card) => ({
      checklist: card.checklist?.map((item) =>
        item.done && checked.get(item.id ?? 0n) === item.text ? { ...item, done: false } : item,
      ),
      comments: card.comments?.filter((each) => !written.has(each.id ?? 0n)),
      activity: card.activity?.filter((each) => !written.has(each.id ?? 0n)),
    }));
    const now = world.findCard(CARD);
    if (home && placed >= 0 && now?.column === "review" && world.cards.review!.indexOf(now.card) === placed)
      world.placeCard(CARD, home.column, home.index);
    world.settle();
    world.spend();
    world.publishSessions();
    void tasks();
    void app.services.boards.catalog.refresh();
  };
}

const scenes: Record<string, Scene> = {
  // An agent takes a card, fixes the bug, has a worker review it and updates the card,
  // while a shell reruns the tests underneath and two files sit open in tabs.
  hero: {
    setup: arrange,
    async play(stage) {
      const reset = await leadTurn(stage);
      await stage.wait(5000);
      // Back to the opening state for the next loop, unless a visitor is looking around in this one.
      await stage.replaying();
      reset();
    },
  },

  // Follow the lead's turn with the updated card, sandbox preview and Git tab.
  tour: {
    setup: arrange,
    async play(stage) {
      const { app, world, wait, replaying } = stage;
      const reset = await leadTurn(stage);
      await wait(4500);

      await replaying();
      const board = app.workspace.open("board", {}, { reuseBy: [] });
      await wait(900);
      await replaying();
      app.workspace.setProps(board, { card: "c-SW-42" });
      await wait(7000);
      await replaying();
      app.workspace.setProps(board, { card: "" });
      app.workspace.close(board);

      const lead = app.hub.sessions.get().find((each) => each.name === "lead");
      openSessionEditor(lead ?? (world.sessions.find((each) => each.name === "lead") as never));
      await wait(500);
      click("Preview");
      await wait(7500);
      await replaying();
      document.querySelector(".dialog")?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));

      app.workspace.showSidebarTab("git");
      const diff = openDiff(stage, "slopd/src/sandbox/presets.rs");
      await wait(4000);
      await replaying();
      for (const path of SCRIPT_FILES) world.scriptStage(path);
      app.services.git.requestRefresh();
      await wait(2600);
      await replaying();
      world.scriptCommit("Fix the preset path check");
      app.services.git.requestRefresh();
      await wait(2400);

      await replaying();
      app.workspace.close(diff);
      app.workspace.showSidebarTab("tasks");
      reset();
      await wait(1200);
    },
  },

  // A sandboxed shell in a home it can see: hidden paths are empty, startup files are
  // read-only, the rest of home is writable and the network answers.
  sandbox: {
    setup(stage) {
      const { app, world } = stage;
      app.workspace.toggleSidebar();
      world.sessions = [
        ...world.sessions,
        {
          id: "s-shell",
          name: "lead-shell",
          label: "lead · agent shell",
          project: "slopworld",
          dir: ROOT,
          runtime: { alive: true, runId: 99n, cols: 80, rows: 20, processRunning: true, stateSince: minutesAgo(1) },
        },
      ];
      world.publishSessions();
      app.workspace.open("terminal", { session: "lead-shell" });
      shell(stage, "lead-shell", SANDBOX_PROMPT, true);
    },
    async play(stage) {
      const { wait } = stage;
      await stage.replaying();
      const sandbox = shell(stage, "lead-shell", SANDBOX_PROMPT, true);
      await wait(700);
      for (const command of [
        "ls ~/git",
        "ls ~/git/billing",
        "ls ~/.ssh",
        "echo 'alias ll=\"ls -l\"' >> ~/.bashrc",
        "touch ~/notes/scratch.md",
        "curl -sI https://crates.io | head -1",
      ]) {
        await stage.replaying();
        await sandbox.run(command);
        await wait(1100);
      }
      await wait(5000);
    },
  },

  // The agent editor, walking from its sandbox settings to the launch preview.
  preview: {
    async setup({ app, world, wait }) {
      app.workspace.toggleSidebar();
      await wait(400);
      openSessionEditor(app.hub.sessions.get().find((each) => each.name === "lead") ?? (world.sessions[5] as never));
      await wait(500);
      click("Preview");
    },
    async play({ wait, replaying }) {
      for (const [ms, tab] of [
        [5200, "Sandbox"],
        [3200, "Resource limits"],
        [2600, "Preview"],
      ] as const) {
        await wait(ms);
        await replaying();
        click(tab);
      }
    },
  },

  // The Permissions tab of the agent editor.
  permissions: {
    async setup({ app, world, wait }) {
      app.workspace.toggleSidebar();
      await wait(400);
      openSessionEditor(app.hub.sessions.get().find((each) => each.name === "lead") ?? (world.sessions[5] as never));
      await wait(500);
      click("Permissions");
    },
  },

  // Cards move across the board as their agents report.
  board: {
    setup({ app }) {
      app.workspace.toggleSidebar();
      app.workspace.open("board");
    },
    async play({ app, world, wait, replaying }) {
      // A visitor's own edits stay: the replay stops moving cards once they take over.
      const refresh = async () => {
        await replaying();
        void app.services.boards.catalog.refresh();
      };
      // Each move is taken back at the end of the loop, so a visitor's own edits stay. A card
      // or list the visitor removed or archived leaves its move out.
      const undo: (() => void)[] = [];
      const shift = (id: string, to: Column, front: boolean, assignee?: string) => {
        const found = world.findCard(id);
        if (!found || found.card.archivedMs || !world.cards[to]) return;
        const { column, card } = found;
        const index = world.cards[column]!.indexOf(card);
        if (assignee) world.editCard(id, () => ({ assignee }));
        if (!world.placeCard(id, to, front ? 0 : undefined)) return;
        const placed = world.cards[to]!.indexOf(world.findCard(id)!.card);
        undo.unshift(() => {
          if (assignee) world.editCard(id, (now) => (now.assignee === assignee ? { assignee: card.assignee } : {}));
          // Only a card still where the move left it goes back.
          const now = world.findCard(id);
          if (now?.column === to && world.cards[to]!.indexOf(now.card) === placed) world.placeCard(id, column, index);
        });
      };
      await wait(2200);
      await replaying();
      shift("c-SW-42", "review", true);
      await refresh();
      await wait(2400);
      await replaying();
      shift("c-SW-44", "doing", false, "lead");
      await refresh();
      await wait(2400);
      await replaying();
      shift("c-SW-40", "done", true);
      await refresh();
      await wait(4500);
      await replaying();
      for (const step of undo) step();
      await refresh();
    },
  },

  // The board, then the task's card opened: its checklist, links, picture, comments and history.
  card: {
    setup({ app }) {
      app.workspace.toggleSidebar();
      app.workspace.open("board");
    },
    async play({ app, wait, replaying }) {
      const pane = app.workspace.open("board", {}, { reuseBy: [] });
      await wait(3200);
      await replaying();
      app.workspace.setProps(pane, { card: "c-SW-42" });
      await wait(9000);
      await replaying();
      app.workspace.setProps(pane, { card: "" });
    },
  },

  // The Git tab: read a diff, stage it, read the next one.
  git: {
    setup(stage) {
      stage.app.workspace.showSidebarTab("git");
      openFiles(stage);
      void ambient(stage).catch(ended);
    },
    async play(stage) {
      const { app, world, wait, replaying } = stage;
      const refresh = () => app.services.git.requestRefresh();
      const add = async (path: string) => {
        await replaying();
        world.scriptStage(SCRIPT_FILES.find((each) => each.endsWith(path))!);
        refresh();
      };
      await replaying();
      world.scriptReset();
      refresh();
      // Both diffs share the preview tab, as a click on each Git row would open them.
      let pane = openDiff(stage, "slopd/src/sandbox/presets.rs");
      await wait(3600);
      await replaying();
      pane = openDiff(stage, "slopd/src/sandbox/plan.rs");
      await wait(2600);
      await add("plan.rs");
      await wait(2200);
      await add("presets_tests.rs");
      await wait(2600);
      await replaying();
      app.workspace.close(pane);
      // Committed: the tree is clean until the next loop.
      world.scriptCommit("Fix the preset path check");
      refresh();
      await wait(3200);
    },
  },

  // The Deliver flow: its code and diagram, a run going through rebase, checks and an AI
  // review to your decision in the Inbox, and the answer that lands the branch.
  deliver: {
    setup({ app, world }) {
      app.workspace.showSidebarTab("tasks");
      world.flows.deliver.restart();
      app.workspace.open("flow", { project: "p-slopworld", name: "deliver" }, { reuseBy: ["project", "name"] });
      // A phone shows the run alone, in a tab beside the flow.
      app.workspace.open("run", { id: "r-13" }, innerWidth >= 900 ? { side: "right" } : {});
    },
    async play({ app, world, wait, replaying }) {
      const { deliver } = world.flows;
      const reviewer = (running: boolean) => {
        world.sessions = world.sessions.filter((each) => each.name !== "review-3");
        if (running) world.sessions = [...world.sessions, agent("review-3", "claude", "working", { ephemeral: true })];
        world.publishSessions();
      };
      await replaying();
      deliver.restart();
      app.workspace.open("run", { id: "r-13" }, { reuseBy: ["id"] });
      await wait(2800);
      await replaying();
      deliver.checks();
      await wait(3200);
      await replaying();
      deliver.review();
      reviewer(true);
      await wait(4200);
      await replaying();
      reviewer(false);
      deliver.ask();
      await wait(1600);
      await replaying();
      const decision = deliver.decision;
      const inbox = app.workspace.open("inbox", { decision }, innerWidth >= 900 ? { side: "down" } : {});
      await wait(4800);
      await replaying();
      click("Land", `[data-decision="${CSS.escape(decision)}"] button`);
      await wait(1800);
      await replaying();
      app.workspace.close(inbox);
      app.workspace.open("run", { id: "r-13" }, { reuseBy: ["id"] });
      await wait(5200);
    },
  },

  // The Library tab: saved items one after another, and an errand that comes and goes.
  library: {
    async setup({ app, wait }) {
      app.workspace.showSidebarTab("library");
      await wait(600);
      pick("Review instructions");
    },
    async play({ world, wait, replaying }) {
      const errand = (running: boolean) => {
        world.sessions = world.sessions.filter((each) => each.name !== "explain-1");
        if (running) world.sessions = [...world.sessions, agent("explain-1", "codex", "working", { ephemeral: true })];
        world.publishSessions();
      };
      const steps: [ms: number, row: string, errand?: boolean][] = [
        [3000, "Explain this project"],
        // Running the errand starts a temporary agent, which leaves when it is done.
        [1400, "", true],
        [3600, "Working tree status"],
        [2400, "review", false],
        [2600, "Review instructions"],
      ];
      for (const [ms, row, running] of steps) {
        await wait(ms);
        await replaying();
        if (running !== undefined) errand(running);
        if (row) pick(row);
      }
    },
  },
};

/** `{ type: SCENE, scene, sidebar, replay }` from the page: show another scene in this client.
 * A scene seen before comes back as it was left; `replay` starts it over from the opening state. */
const SCENE = "slop-demo-scene";

/** Thrown into the waits of timelines a replay has ended, so they stop quietly. */
class Switched extends Error {}
/** For timelines left running in the background: a replay ends them quietly. */
const ended = (error: unknown) => {
  if (!(error instanceof Switched)) throw error;
};

/** A scene's workspace while another one is showing. */
interface View {
  layout: LayoutNode | null;
  focused: string | null;
  sidebarVisible: boolean;
  sidebarTab: string;
}

export async function runScene(name: string, app: AppContext, world: World): Promise<void> {
  const { workspace } = app;
  const query = new URLSearchParams(location.search);
  // A replay runs only while its frame is on screen.
  let onScreen = true;
  const waiting = new Set<() => void>();
  const running = () => onScreen;
  const wake = () => {
    if (!running()) return;
    for (const resume of waiting) resume();
    waiting.clear();
  };
  // An observer inside a frame measures the frame's own viewport: watch the <iframe> from
  // the page that holds it (same origin; frameElement is null otherwise).
  const host = window.frameElement;
  const Observer = host?.ownerDocument.defaultView?.IntersectionObserver ?? IntersectionObserver;
  new Observer(([entry]) => {
    onScreen = entry?.isIntersecting ?? true;
    wake();
  }).observe(host ?? document.documentElement);
  /** The scene on screen. The others keep their panes in `views` and their timelines hold. */
  let showing = name;
  // A scene's replay yields to a visitor at their first click or key in it.
  const driven = new Set<string>();
  for (const type of ["pointerdown", "keydown"]) {
    addEventListener(type, (event) => event.isTrusted && driven.add(showing), { capture: true });
  }

  // What the scenes change, as it was before the first one: a replay starts over from here.
  const initial = world.snapshot();
  /** Bumped by a replay: every timeline started before it ends at its next wait. */
  let epoch = 0;
  const views = new Map<string, View>();
  const started = new Set<string>();

  /** Waits for the timeline of `scene` (every scene's, without one) until the next replay. */
  const stageFor = (scene?: string): Stage => {
    const active = () => scene === undefined || showing === scene;
    const driving = () => scene !== undefined && driven.has(scene);
    const mine = epoch;
    const current = () => {
      if (mine !== epoch) throw new Switched();
    };
    // Reduced motion does not hold the replay: what changes here is the client's content,
    // not animation.
    const wait = async (ms: number) => {
      current();
      await new Promise((resolve) => setTimeout(resolve, ms));
      while (!running() || !active()) await new Promise<void>((resolve) => waiting.add(resolve));
      current();
    };
    const replaying = async () => {
      current();
      if (driving()) await new Promise<void>(() => undefined);
    };
    return { app, world, wait, driving, replaying };
  };

  const start = async (name: string, sidebar: boolean) => {
    const scene = scenes[name] ?? scenes.hero!;
    started.add(name);
    const stage = stageFor(name);
    await scene.setup(stage);
    // `sidebar=0` folds the sidebar away, as a phone visitor would.
    if (!sidebar && workspace.sidebarVisible.get()) workspace.toggleSidebar();
    void announceReady();
    while (scene.play) await scene.play(stage);
  };
  const opening = () => {
    // The agents no scene follows run in every scene.
    backstage(stageFor());
  };

  addEventListener("message", (event) => {
    const data = event.data as { type?: unknown; scene?: unknown; sidebar?: unknown; replay?: unknown } | null;
    if (event.origin !== location.origin || data?.type !== SCENE || typeof data.scene !== "string") return;
    const next = data.scene;
    const sidebar = data.sidebar !== false;
    if (data.replay) {
      epoch++;
      driven.clear();
      views.clear();
      started.clear();
      showing = next;
      reset(app, world, initial);
      opening();
      void start(next, sidebar).catch(ended);
      return;
    }
    if (next === showing) return;
    // Put this scene's panes away and bring the next one's back: a switch, not a reload.
    views.set(showing, {
      layout: workspace.layout.get(),
      focused: workspace.focused.get(),
      sidebarVisible: workspace.sidebarVisible.get(),
      sidebarTab: workspace.sidebarTab.get(),
    });
    showing = next;
    const view = views.get(next);
    workspace.layout.set(view?.layout ?? null);
    workspace.focused.set(view?.focused ?? null);
    if (workspace.sidebarVisible.get() !== (view?.sidebarVisible ?? true)) workspace.toggleSidebar();
    if (view) workspace.sidebarTab.set(view.sidebarTab);
    if (started.has(next)) wake();
    else void start(next, sidebar).catch(ended);
  });

  // Let the first catalog arrive before arranging panes.
  await new Promise((resolve) => setTimeout(resolve, 300));
  opening();
  await start(name, query.get("sidebar") !== "0").catch(ended);
}

/** The message that tells the page holding the demo that the first scene is on screen. */
const READY = "slop-demo-ready";
let announced = false;
/** Once the first scene is set up and the fonts are in (or 0.8 s on), tell the page: it
 * shows the demo whole then, not pane by pane. Timers, not animation frames: a browser
 * holds those back in a frame below the fold. */
async function announceReady(): Promise<void> {
  if (announced) return;
  announced = true;
  await Promise.race([document.fonts.ready, new Promise((resolve) => setTimeout(resolve, 800))]);
  await new Promise((resolve) => setTimeout(resolve, 50));
  if (window.parent !== window) window.parent.postMessage({ type: READY }, location.origin);
}

/** Back to the workspace and data the page opened on: no dialog, no panes, the sidebar out. */
function reset(app: AppContext, world: World, initial: WorldState): void {
  for (const dialog of document.querySelectorAll(".dialog")) {
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  }
  // A draft's guard would ask before closing; a replay's drafts are not worth keeping.
  app.workspace.closeGuards.clear();
  const root = app.workspace.layout.get();
  for (const pane of root ? groups(root).flatMap((each) => each.panes) : []) app.workspace.close(pane.id);
  if (!app.workspace.sidebarVisible.get()) app.workspace.toggleSidebar();
  world.restore(initial);
  world.settle();
  world.spend();
  world.publishSessions();
  void app.services.tasks.feed.refresh();
  void app.services.boards.catalog.refresh();
  app.services.git.requestRefresh();
}
