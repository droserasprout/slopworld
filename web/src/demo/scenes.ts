//! Scripted replays for the landing-page demo. A scene arranges the workspace, then
//! plays a timeline against `World` in a loop. Time stops while the frame is off screen.

import type { AppContext } from "../app/context";
import { openSessionEditor } from "../views/agents/SessionEditor";
import { openFileView } from "../views/readers/targets";
import { bold, dim, fileText, green, orange, red } from "./content";
import type { Run } from "./daemon";
import { agent, fileScope, HOME, initialGitFiles, minutesAgo, ROOT, type TaskInit, tree, type World } from "./world";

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

/** What exists outside the project. A sandboxed shell sees none of it. */
const OUTSIDE: Record<string, string> = {
  [`${HOME}/.ssh`]: "config  id_ed25519  id_ed25519.pub  known_hosts",
  [`${HOME}/git/billing`]: "Cargo.toml  .env  src",
};

/** The output of `command`, or null for one the demo does not know. */
function answer(command: string, sandboxed: boolean): Run[][] | null {
  const [name = "", ...args] = command.trim().split(/\s+/);
  const arg = args.find((each) => !each.startsWith("-")) ?? "";
  const path = (arg.startsWith("~") ? HOME + arg.slice(1) : arg.startsWith("/") ? arg : `${ROOT}/${arg}`).replace(
    /\/+$/,
    "",
  );
  const inside = path === ROOT || path.startsWith(`${ROOT}/`);
  const relative = path.slice(ROOT.length + 1);
  const missing: Run[][] = [
    [red(`${name}: ${name === "ls" ? `cannot access '${path}'` : path}: No such file or directory`)],
  ];
  if (name === "pwd") return [[ROOT]];
  if (name === "whoami") return [["dev"]];
  if (name === "echo") return [[args.join(" ")]];
  if (name === "curl") return [[green("HTTP/2 200")]];
  if (name === "git")
    return [["On branch main"], ["Changes not staged for commit:"], [red("\tmodified:   slopd/src/sandbox/plan.rs")]];
  if (name === "ls") {
    const listing = inside ? tree[relative] : undefined;
    if (listing) return [[[...(listing.dirs ?? []), ...(listing.files ?? [])].join("  ")]];
    if (inside) return fileText(relative).length ? [[relative.split("/").pop()!]] : missing;
    if (path === `${HOME}/git`) return [[sandboxed ? "slopworld" : "billing  slopworld"]];
    if (path === HOME) return [[sandboxed ? "git" : "git  notes"]];
    return !sandboxed && OUTSIDE[path] ? [[OUTSIDE[path]]] : missing;
  }
  if (name === "cat") {
    if (inside && fileText(relative).length) return fileText(relative).map((line) => [line]);
    return !sandboxed && path === `${HOME}/git/billing/.env`
      ? [["DATABASE_URL=postgres://billing@db/billing"]]
      : missing;
  }
  return null;
}

function shell({ world: { daemon }, wait }: Stage, session: string, prompt: Run[], sandboxed = false): Shell {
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
      const rows = answer(command, sandboxed);
      for (const row of rows ?? [[`${sandboxed ? "bash" : "zsh"}: command not found: ${command.split(/\s+/)[0]}`]]) {
        daemon.print(session, ...row);
      }
      if (!rows && !hinted)
        daemon.print(session, dim("This shell is part of the demo. It knows ls, cat, pwd, git status and clear."));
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
  /** A line of the agent's own prose. */
  note(text: string): void;
  /** A tool call and the lines of its result. */
  tool(name: string, arg: string, ...result: Run[][]): void;
  /** The agent's prose, arriving a few words at a time. */
  say(text: string): Promise<void>;
  /** A tool call that takes `ms` to come back with its result. */
  run(name: string, arg: string, ms: number, ...result: Run[][]): Promise<void>;
  /** Show the busy line, or change its verb. */
  work(verb: string): void;
  rest(): void;
}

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
const NOBODY =
  "Nobody is reading: this is a demo on canned data. Install SlopWorld and the next prompt reaches a real agent.";

function tui({ world: { daemon }, wait }: Stage, session: string, kind: "claude" | "codex" | "pi", model: string): Tui {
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
        setTimeout(() => program.note(NOBODY), 700);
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
    note(text) {
      daemon.para(session, 2, claude ? "●" : dim("•"), " ", text);
      say();
    },
    tool(name, arg, ...result) {
      daemon.para(session, 2, ...call(name, arg, claude ? green("●") : dim("•")));
      for (const [i, line] of result.entries()) {
        daemon.para(session, claude ? 5 : 4, dim(i ? "     " : claude ? "  └  " : "  └ "), ...line);
      }
      say();
    },
    async say(text) {
      const words = text.split(" ");
      for (let shown = 1; shown <= words.length; shown += 1 + Math.floor(Math.random() * 3)) {
        daemon.draft(session, 2, bullet, " ", words.slice(0, shown).join(" "));
        await wait(40 + Math.random() * 70);
      }
      this.note(text);
    },
    async run(name, arg, ms, ...result) {
      // The call shows at once, unlit until its result is back.
      daemon.draft(session, 2, ...call(name, arg, dim(claude ? "●" : "•")));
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
      })();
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
  lead.note(
    "The rust preset binds a toolchain symlink whose target is gone, and the preset path check treats that as fatal.",
  );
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
  docs.tool("Ran", "slopctl task accept", [dim("t-117 accepted")]);
  docs.tool("Explored", "", [dim("Read docs/src/sandbox/overview.md, security.md")]);
  docs.tool("Edited", "docs/src/sandbox/overview.md", [dim("+38 -21")]);
  docs.tool("Ran", 'slopctl task finish "Rewrote the overview and linked the security model."', [dim("t-117 done")]);
  docs.note("The overview now opens with the threat model and links the security page.");

  const links = open("docs-links", "pi", "local · qwen3-coder");
  links.prompt("Check every link in the sandbox chapter. Do not edit files.");
  links.tool("Ran", "mdbook-linkcheck docs", [dim("41 links checked, 0 broken")]);
  links.tool("Ran", 'slopctl task finish "All 41 links resolve."', [dim("t-116 done")]);

  const tests = open("tests", "pi", "local · qwen3-coder");
  tests.prompt("Run the e2e suite on this branch and report anything flaky.");
  tests.tool("Ran", "slopctl task accept", [dim("t-115 accepted")]);
  tests.tool("Ran", "just client-e2e workspace", [green("31 passed"), dim(" (48.2s)")]);
  tests.tool("Ran", 'slopctl task progress "Workspace specs pass; terminal specs running"');
  tests.work("Working");

  world.daemon.print("release", dim("[the agent is stopped: start it from its menu]"));
  for (const name of ["~", "zsh"]) shell(stage, name, name === "~" ? [["34", "~"], " ", green("❯")] : HOST_PROMPT);
  world.started = (session) => {
    if (session.name) shell(stage, session.name, HOST_PROMPT);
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
    world.daemon.clear("watch");
    say(["34", "~/git/slopworld"], " ", ["35", "main"], " ", green("❯"), " just test --watch");
    say(dim("[Running 'cargo test -p slopd']"));
    say(["1;32", "   Compiling"], " slopd v0.2.1 (/home/dev/git/slopworld/slopd)");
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

// ---- diffs ------------------------------------------------------------------------

const scenes: Record<string, Scene> = {
  // An agent fixes a bug, spawns a review worker, and reads its report, while a shell
  // reruns the tests underneath and two files sit open in tabs.
  hero: {
    setup(stage) {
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
      void ambient(stage);
    },
    async play(stage) {
      const { app, world, wait } = stage;
      const tasks = () => app.services.tasks.feed.refresh();
      const pane = app.workspace.open("terminal", { session: "lead" }, { reuseBy: ["session"] });
      const lead = tui(stage, "lead", "claude", "Opus 5.5");
      // A visitor who takes over opens the worker themselves: it is in the sidebar.
      const steer = (move: () => void) => {
        if (!stage.driving()) move();
      };
      const ok = (passed: number): Run[] => ["test result: ", green("ok"), `. ${passed} passed; 0 failed`];

      const git = (...files: ReturnType<typeof initialGitFiles>) => {
        world.gitFiles = files;
        app.services.git.requestRefresh();
      };
      const [presets, plan, tests] = initialGitFiles();
      const started = Date.now();

      earlier(lead);
      git({ ...plan!, status: " M" });
      await wait(900);
      await lead.ask("Fix the preset path check, then get it reviewed.");
      setState(world, "lead", "working");
      lead.work("Reading");
      await wait(700);
      await lead.run("Read", "slopd/src/sandbox/presets.rs", 600, [dim("Read 248 lines")]);
      lead.work("Thinking");
      await lead.say(
        "resolve_bind fails on any source that does not exist. A dangling symlink should be skipped like a missing bind.",
      );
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
      git({ ...plan!, status: " M" }, { ...presets!, status: " M", added: 12n, deleted: 3n });
      lead.work("Testing");
      await lead.run("Bash", "just test sandbox", 1500, ok(47));
      lead.work("Thinking");
      await lead.say("Tests pass. Handing the change to a reviewer.");
      await lead.run(
        "Bash",
        'slopctl worker spawn --template review "Review the preset path check. Do not edit files."',
        700,
        [dim("task t-118 queued, worker review-1")],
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
      await lead.say("Waiting for review-1 to report on t-118.");
      lead.rest();
      setState(world, "lead", "idle");
      await wait(500);
      reviewer.prompt("Review the preset path check. Do not edit files.");
      reviewer.work("Working");
      await reviewer.run("Ran", "slopctl task accept", 600, [dim("t-118 accepted")]);
      report("accepted");
      await reviewer.run("Ran", "git diff main --stat", 700, [
        dim("2 files changed, 19 insertions(+), 5 deletions(-)"),
      ]);
      await reviewer.run("Explored", "", 1100, [dim("Read presets.rs, plan.rs")]);
      world.spend("openai_weekly", 1);
      await reviewer.run("Ran", 'slopctl task progress "One finding so far"', 500);
      report("working", "One finding so far");
      await reviewer.say("No test covers a symlink whose target is gone. The logic itself is right.");
      await reviewer.run("Ran", 'slopctl task finish "Logic is right. Add a test for dangling symlinks."', 600, [
        dim("t-118 done"),
      ]);
      report("done", "Logic is right. Add a test for dangling symlinks.");
      reviewer.rest();
      setState(world, "review-1", "idle");
      setState(world, "lead", "working");
      lead.work("Reading");
      await wait(700);
      await lead.say("review-1 finished t-118: the logic is right, one test is missing.");
      lead.work("Editing");
      await lead.run("Update", "slopd/src/sandbox/presets_tests.rs", 900, [dim("Added 7 lines")]);
      git(
        { ...plan!, status: " M" },
        { ...presets!, status: " M", added: 12n, deleted: 3n },
        { ...tests!, status: "??" },
      );
      lead.work("Testing");
      await lead.run("Bash", "just test sandbox", 1500, ok(48));
      world.spend("anthropic_session", 1);
      lead.work("Thinking");
      await lead.say("Done. The change is ready for your review in the Git tab.");
      lead.rest();
      setState(world, "lead", "idle");
      const worked = Math.round((Date.now() - started) / 1000);
      world.notify("turn_ended", "lead", "lead finished", `Worked for ${worked}s`);
      await wait(5000);

      // Back to the opening state for the next loop, unless a visitor is looking around in this one.
      await stage.replaying();
      if (side) app.workspace.close(side);
      world.sessions = world.sessions.filter((each) => each.name !== "review-1");
      world.tasks = world.tasks.filter((each) => each.id !== "t-118");
      world.settle();
      world.spend();
      world.publishSessions();
      void tasks();
    },
  },

  // A sandboxed shell looks for files that were never mounted.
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
        "ls ~/.ssh",
        "cat ~/git/billing/.env",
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
      const start = structuredClone(world.cards);
      const take = (from: keyof World["cards"], key: string) => {
        const found = world.cards[from].find((each) => each.key === key)!;
        world.cards[from] = world.cards[from].filter((each) => each !== found);
        return found;
      };
      await wait(2200);
      await replaying();
      world.cards.review = [take("doing", "SW-42"), ...world.cards.review];
      await refresh();
      await wait(2400);
      await replaying();
      world.cards.doing = [...world.cards.doing, { ...take("todo", "SW-44"), assignee: "lead" }];
      await refresh();
      await wait(2400);
      await replaying();
      world.cards.done = [take("review", "SW-40"), ...world.cards.done];
      await refresh();
      await wait(4500);
      await replaying();
      world.cards = start;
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
      void ambient(stage);
    },
    async play(stage) {
      const { app, world, wait, replaying } = stage;
      const refresh = () => app.services.git.requestRefresh();
      const set = async (path: string, status: string) => {
        await replaying();
        world.gitFiles = world.gitFiles.map((file) => (file.path.endsWith(path) ? { ...file, status } : file));
        refresh();
      };
      await replaying();
      world.gitFiles = initialGitFiles();
      refresh();
      // Both diffs share the preview tab, as a click on each Git row would open them.
      let pane = openDiff(stage, "slopd/src/sandbox/presets.rs");
      await wait(3600);
      await replaying();
      pane = openDiff(stage, "slopd/src/sandbox/plan.rs");
      await wait(2600);
      await set("plan.rs", "M ");
      await wait(2200);
      await set("presets_tests.rs", "A ");
      await wait(2600);
      await replaying();
      app.workspace.close(pane);
      // Committed: the tree is clean until the next loop.
      world.gitFiles = [];
      refresh();
      await wait(3200);
    },
  },

  // The Library tab: saved items one after another, and an errand that comes and goes.
  library: {
    async setup({ app, wait }) {
      app.workspace.showSidebarTab("library");
      await wait(600);
      pick("Morning dependency check");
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
        [2600, "Morning dependency check"],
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

/** The message the landing page posts when a visitor takes a frame over (`site/site.js`). */
const DRIVE = "slop-demo-drive";
/** What the page posts to the frame it brings forward, and to the one it puts away. */
const SHOW = "slop-demo-show";
const HIDE = "slop-demo-hide";

export async function runScene(name: string, app: AppContext, world: World): Promise<void> {
  const scene = scenes[name] ?? scenes.hero!;
  const query = new URLSearchParams(location.search);
  // A replay runs only while its frame is on screen and, where the page stacks several
  // frames in one place, while the page says it is the one showing (`?paused=1`, then SHOW and HIDE).
  let onScreen = true;
  let shown = query.get("paused") !== "1";
  let resume: (() => void) | null = null;
  const running = () => onScreen && shown;
  new IntersectionObserver(([entry]) => {
    onScreen = entry?.isIntersecting ?? true;
    if (running()) resume?.();
  }).observe(document.documentElement);
  addEventListener("message", (event) => {
    if (event.origin !== location.origin || (event.data !== SHOW && event.data !== HIDE)) return;
    shown = event.data === SHOW;
    if (running()) resume?.();
  });
  // `?still=1` (reduced motion) arranges the workspace and then holds every timeline.
  const still = query.get("still") === "1";
  let arranged = false;
  const wait = async (ms: number) => {
    if (still && arranged) await new Promise(() => undefined);
    await new Promise((resolve) => setTimeout(resolve, ms));
    while (!running()) await new Promise<void>((resolve) => (resume = resolve));
  };
  // The replay yields to a visitor at their first click or key, or when the page says so.
  let driving = false;
  for (const type of ["pointerdown", "keydown"]) {
    addEventListener(type, (event) => (driving ||= event.isTrusted), { capture: true });
  }
  addEventListener("message", (event) => (driving ||= event.origin === location.origin && event.data === DRIVE));
  const replaying = () => (driving ? new Promise<void>(() => undefined) : Promise.resolve());
  const stage: Stage = { app, world, wait, driving: () => driving, replaying };
  // Let the first catalog arrive before arranging panes.
  await wait(300);
  await scene.setup(stage);
  backstage(stage);
  // `?sidebar=0` folds the sidebar away, as a phone visitor would.
  if (query.get("sidebar") === "0" && app.workspace.sidebarVisible.get()) app.workspace.toggleSidebar();
  arranged = true;
  if (still) return;
  while (scene.play) await scene.play(stage);
}
