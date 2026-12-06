//! Host reader command lines.
//!
//! The daemon splits a command line into argv the way a shell would, so every path
//! is quoted here. Pager, editor and highlighter come from the daemon config; line
//! numbers and syntax themes are local reader appearance.

const LESS_SCROLL = "--shift=1 --wheel-lines=1";
/** The terminal translates both wheel axes into arrows when mouse reporting is off. */
const MOOR_OPTIONS = "--shift=1 --terminal-fg --lang=text --mousemode=select";
const DELTA_PAGER = "core.pager=LESS=R delta --paging=always";

export function quote(value: string | null | undefined): string {
  return "'" + (value ?? "").replaceAll("'", "'\\''") + "'";
}

function app(value: string | null | undefined, fallback: string): string {
  return !value?.trim() ? fallback : value.trim();
}

function fileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

export interface CommandWord {
  readonly value: string;
  readonly start: number;
  readonly end: number;
  readonly quoted: boolean;
}

/** Decode shell words without expanding them; keep source offsets for safe insertion. */
export function words(command: string | null | undefined): CommandWord[] {
  const text = command ?? "";
  const result: CommandWord[] = [];
  const space = (c: string) => /\s/.test(c);
  let at = 0;
  while (at < text.length) {
    while (at < text.length && space(text[at]!)) at++;
    if (at === text.length) break;
    const start = at;
    let quote = "";
    let quoted = false;
    let value = "";
    while (at < text.length) {
      const c = text[at]!;
      if (!quote && space(c)) break;
      at++;
      if (c === "\\" && quote !== "'" && at < text.length) {
        const next = text[at]!;
        if (!quote || next === '"' || next === "\\" || next === "$" || next === "`" || next === "\n") {
          quoted = true;
          at++;
          if (next !== "\n") value += next;
          continue;
        }
      }
      if (c === quote && quote) {
        quote = "";
        quoted = true;
        continue;
      }
      if (!quote && (c === "'" || c === '"')) {
        quote = c;
        quoted = true;
        continue;
      }
      value += c;
    }
    result.push({ value, start, end: at, quoted });
  }
  return result;
}

function executable(value: string | null | undefined, fallback = ""): string {
  return words(app(value, fallback))[0]?.value ?? "";
}

/** Insert options before an unquoted `--` or placeholder word, else append them. */
function insertOptions(command: string, options: string, placeholder: string): string {
  const list = words(command);
  for (let i = 1; i < list.length; i++) {
    const word = list[i]!;
    if (!word.quoted && (word.value === "--" || word.value === placeholder)) {
      return command.slice(0, word.start) + options + " " + command.slice(word.start);
    }
  }
  return command + " " + options;
}

const options = (command: string, extra: string) => insertOptions(command, extra, "{file}");

const PLACEHOLDER = /^\{\{ (absolute_path|relative_path) \}\}/;

/** Shells, whose `-c`/`--command` operand is parsed as shell code. A first plain word ends their options. */
const SHELLS = new Set(["sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "yash", "fish", "csh", "tcsh"]);
/** Tools that also run a `-c` operand through a shell but take plain words (a user) first. */
const RUNNERS = new Set(["su", "runuser", "script"]);
/** Tools that join their later arguments into a line another shell parses. */
const ARGUMENT_REJOINERS = new Set(["ssh", "eval", "watch"]);
const SENTINEL = "\u0000";

/**
 * Refuse a placeholder that a second shell would parse: inside a quoted command string
 * (a quoted word that also holds spaces or command separators), as the operand of a
 * shell's `-c`, or after `ssh`, `eval` or `watch`. A positional argument after the
 * command string (`sh -c 'nvim "$1"' sh {{ absolute_path }}`) stays allowed.
 */
function refuseNestedShells(template: string): void {
  const marked = template.replace(/\{\{ (?:absolute_path|relative_path) \}\}/g, SENTINEL);
  if (!marked.includes(SENTINEL)) return;
  const list = words(marked);
  let operand = false;
  let rejoined = false;
  let shell: "" | "shell" | "runner" = "";
  for (const word of list) {
    const holds = word.value.includes(SENTINEL);
    const rest = word.value.replaceAll(SENTINEL, "");
    if (holds && (operand || rejoined || (word.quoted && /[\s;&|<>()`]/.test(rest)))) {
      throw new Error(
        "A path placeholder sits in a command string that another shell parses again. " +
          "Pass it as an argument instead, for example: sh -c 'nvim \"$1\"' sh {{ absolute_path }}",
      );
    }
    const name = fileName(word.value);
    if (operand) {
      operand = false;
      shell = "";
    } else if (shell && /^-[A-Za-z]*c[A-Za-z]*$|^--command$/.test(word.value)) {
      operand = true;
    } else if (shell && /^--command=/.test(word.value)) {
      if (holds) throw new Error("A path placeholder cannot be a shell's command string.");
      shell = "";
    } else if (shell === "shell" && !word.value.startsWith("-")) {
      shell = "";
    }
    if (SHELLS.has(name)) shell = "shell";
    else if (RUNNERS.has(name)) shell = "runner";
    if (ARGUMENT_REJOINERS.has(name)) rejoined = true;
  }
}

/** A shell context the scanner is inside: its closing text and its quote state. */
interface ShellFrame {
  readonly close: string;
  quote: "" | "'" | '"';
  depth: number;
}

/**
 * File actions take the host path, the project-relative path, or (without either
 * placeholder) the absolute path appended. Inserted paths are never re-expanded.
 *
 * Users often write `"{{ absolute_path }}"`. A single-quoted path inside double quotes
 * would keep its own quotes literal and let `$(…)` in a file name run, so each
 * placeholder is closed out of its surrounding quotes first. A placeholder inside
 * `$(…)`, backquotes or `${…}` starts a new shell context that this cannot quote for,
 * so such templates are refused.
 *
 * Quoting is correct for one level of shell parsing only. A command string that
 * another shell parses again (`sh -c '…'`, `bash -c "…"`, `ssh host …`, `eval`,
 * `watch`) would receive the path as code, so `refuseNestedShells` refuses those
 * templates; they pass the path as a positional argument instead
 * (`sh -c 'nvim "$1"' sh {{ absolute_path }}`).
 */
export function fileActionCommand(template: string, path: string, relative?: string | null): string {
  const command = (template ?? "").trim();
  refuseNestedShells(command);
  const frames: ShellFrame[] = [{ close: "", quote: "", depth: 0 }];
  let result = "";
  let substituted = false;
  for (let at = 0; at < command.length; ) {
    const frame = frames[frames.length - 1]!;
    const placeholder = PLACEHOLDER.exec(command.slice(at));
    if (placeholder) {
      if (frames.length > 1) {
        throw new Error(
          "Put {{ absolute_path }} and {{ relative_path }} outside command substitutions and parameter expansions.",
        );
      }
      const value = quote(placeholder[1] === "absolute_path" ? path : (relative ?? "."));
      // Close the surrounding quote, insert the quoted path, then reopen the quote.
      result += frame.quote ? frame.quote + value + frame.quote : value;
      substituted = true;
      at += placeholder[0].length;
      continue;
    }
    const c = command[at]!;
    const next = command[at + 1] ?? "";
    let step = 1;
    if (frame.quote === "'") {
      if (c === "'") frame.quote = "";
    } else if (c === "\\") {
      step = 2;
    } else if (c === "$" && (next === "(" || next === "{")) {
      frames.push({ close: next === "(" ? ")" : "}", quote: "", depth: 0 });
      step = 2;
    } else if (c === "`" && frame.close !== "`") {
      frames.push({ close: "`", quote: "", depth: 0 });
    } else if (frame.quote === '"') {
      if (c === '"') frame.quote = "";
    } else if (c === "'" || c === '"') {
      frame.quote = c;
    } else if (frames.length > 1 && c === "(") {
      frame.depth++;
    } else if (frames.length > 1 && c === frame.close && frame.depth === 0) {
      frames.pop();
    } else if (frames.length > 1 && c === ")") {
      frame.depth = Math.max(0, frame.depth - 1);
    }
    result += command.slice(at, at + step);
    at += step;
  }
  return substituted ? result : command + " " + quote(path);
}

/**
 * Sidebar editors run through slopd, so micro's external clipboard cannot reach the
 * host display from a sandbox. Its terminal backend emits OSC 52 instead.
 */
function microTerminalClipboard(command: string): string {
  if (fileName(executable(command, "micro")) !== "micro" || command.includes("-clipboard")) return command;
  const end = words(command)[0]!.end;
  return command.slice(0, end) + " -clipboard terminal" + command.slice(end);
}

/** Env for a `less` that pipes every file through the highlighter (`%s` is the file). */
export function lessEnv(highlighter: string | null | undefined): string {
  let h = (highlighter ?? "").trim();
  if (!h) return "LESS=-RSc";
  if (!h.includes("%s")) h += " %s";
  return "LESSOPEN=" + quote("|" + h) + " LESS=-RSc";
}

function batOptions(command: string, extra: string): string {
  let result = options(command, extra);
  // bat can wrap before it starts less. Disable both wrap stages.
  if (!/(?:^|\s)--pager(?:=|\s)/.test(result)) result = options(result, "--pager " + quote("less -RS " + LESS_SCROLL));
  return result;
}

/** Git feeds a diff on stdin, so the pager loses its file and line placeholders. */
export function pipePager(pager: string | null | undefined): string {
  const command = app(pager, "less").replaceAll("{file}", "").replaceAll("{line}", "").trim();
  switch (fileName(executable(command, "less"))) {
    case "bat":
    case "batcat":
      // Plain text keeps delta's escapes without --strip-ansi, which bat 0.24 (Ubuntu 24.04) lacks.
      return batOptions(command, "--style=plain --decorations=never --color=never --language=txt --wrap=never");
    case "less":
      return options(command, "-+N -S " + LESS_SCROLL);
    case "moor":
      return options(command, "--no-linenumbers " + MOOR_OPTIONS);
    default:
      return command;
  }
}

/** File numbering belongs to the pager; diff numbering belongs to delta. */
export function filePager(pager: string | null | undefined, lineNumbers: boolean): string {
  const command = app(pager, "less");
  switch (fileName(executable(command, "less"))) {
    case "bat":
    case "batcat":
      return batOptions(
        command,
        (lineNumbers ? "--style=numbers --decorations=always" : "--style=plain --decorations=never") + " --wrap=never",
      );
    case "less":
      return options(command, (lineNumbers ? "-N" : "-+N") + " " + LESS_SCROLL);
    case "moor":
      return options(command, "--no-linenumbers=" + (lineNumbers ? "false" : "true") + " " + MOOR_OPTIONS);
    default:
      return command;
  }
}

const deltaPagerPrefix =
  /^env (?:BAT_THEME='(?:[^']|'\\'')*' )?(?:LESSANSIENDCHARS=mK )?DELTA_PAGER='(?:[^']|'\\'')*' /;
const deltaRenderPrefix =
  /^git -c delta\.line-numbers=(?:true|false) (?:-c delta\.max-line-length=0 -c delta\.max-syntax-highlighting-length=0 )?/;
const deltaBatStylePrefix = /^git -c delta\.minus-style='syntax auto' /;

/**
 * Apply (or replace) the reader overrides on a diff command. A defined `batTheme`
 * means bat is the highlighter; an empty one keeps the tools' own default theme.
 */
export function diffCommand(
  command: string,
  pager: string | null | undefined,
  lineNumbers = true,
  batTheme?: string,
): string {
  let git = (command ?? "").replace(deltaPagerPrefix, "");
  git = git.replace(deltaRenderPrefix, "git ");
  git = git.replace(deltaBatStylePrefix, "git ");
  if (git.startsWith("git ")) {
    if (batTheme !== undefined) git = "git -c delta.minus-style=" + quote("syntax auto") + git.slice(3);
    // Truncating a line before syntax parsing can corrupt highlighting on later lines.
    git =
      "git -c delta.line-numbers=" +
      (lineNumbers ? "true" : "false") +
      " -c delta.max-line-length=0 -c delta.max-syntax-highlighting-length=0" +
      git.slice(3);
  }
  const theme = batTheme ? "BAT_THEME=" + quote(batTheme) + " " : "";
  // Bat starts its own less child, which must keep delta's erase-to-end fill.
  return "env " + theme + "LESSANSIENDCHARS=mK DELTA_PAGER=" + quote(pipePager(pager)) + " " + git;
}

function commandExecutable(command: string, allowEnv: boolean): string | undefined {
  const list = words(command);
  if (!list.length) return;
  let at = 0;
  if (allowEnv && list[0]!.value === "env") {
    at++;
    while (at < list.length && list[at]!.value.indexOf("=") > 0) at++;
  }
  return list[at]?.value;
}

export function isPagerCommand(pager: string | null | undefined, command: string): boolean {
  const name = executable(pager, "less");
  if (commandExecutable(command, true) === name) return true;
  // The preprocessing shell passes the pager as positional arguments.
  const list = words(command);
  let at = 0;
  if (list[0]?.value === "env") {
    at++;
    while (at < list.length && list[at]!.value.indexOf("=") > 0) at++;
  }
  return (
    list.length > at + 4 &&
    list[at]!.value === "sh" &&
    list[at + 1]!.value === "-c" &&
    list[at + 3]!.value === "slopworld-pager" &&
    list[at + 4]!.value === name
  );
}

export function isEditorCommand(editor: string | null | undefined, command: string): boolean {
  return commandExecutable(command, false) === executable(editor, "micro");
}

export function fileCommand(value: string | null | undefined, fallback: string, file: string, line = 0): string {
  const template = app(value, fallback);
  const hasFile = template.includes("{file}");
  const hasLine = template.includes("{line}");
  let command = template.replaceAll("{file}", quote(file)).replaceAll("{line}", String(Math.max(1, line)));
  if (!hasFile) {
    if (line > 0 && !hasLine) command += " +" + Math.max(1, line);
    command += " -- " + quote(file);
  }
  return command;
}

/** The highlighter family that owns a command's theme (`CodeHighlight.Engine`). */
export function highlightEngine(command: string | null | undefined): "" | "highlight" | "pygments" | "bat" {
  switch (fileName(executable(command))) {
    case "highlight":
      return "highlight";
    case "pygmentize":
      return "pygments";
    case "bat":
    case "batcat":
      return "bat";
    default:
      return "";
  }
}

/** Add the profile theme to a recognized highlighter; custom wrappers keep their command. */
export function themedCommand(command: string, theme: string): string {
  const engine = highlightEngine(command);
  if (!engine || !theme) return command;
  const option =
    engine === "highlight"
      ? "--style=" + quote(theme)
      : engine === "bat"
        ? "--theme=" + quote(theme)
        : "-P " + quote("style=" + theme);
  return insertOptions(command, option, "%s");
}

export function pagerCommand(pager: string, highlighter: string, file: string, line = 0): string {
  if (fileName(executable(pager)) === "moor") return moorCommand(pager, highlighter, file, line);
  let environment = lessEnv(highlighter);
  // bat starts less itself; pass less's +LINE through LESS instead of bat's argv.
  if (line > 0 && highlightEngine(app(pager, "less")) === "bat" && !pager.includes("{line}")) {
    environment = environment.replace("LESS=-RSc", "LESS=" + quote("-RSc +" + line));
    line = 0;
  }
  return "env " + environment + " " + fileCommand(pager, "less", file, line);
}

function moorCommand(pager: string, highlighter: string, file: string, line: number): string {
  let h = (highlighter ?? "").trim();
  if (!h) {
    if (line > 0 && !pager.includes("{line}")) pager = options(pager, "+" + line);
    return fileCommand(pager, "moor", file, pager.includes("{line}") ? line : 0);
  }
  // Moor has no LESSOPEN: stream the highlighter into it as positional arguments.
  if (!h.includes("%s")) h += " %s";
  h = h.replaceAll("%s", quote(file));
  let command = pager
    .replaceAll("{file}", "")
    .replaceAll("{line}", String(Math.max(1, line)))
    .trim();
  if (line > 0 && !pager.includes("{line}")) command = options(command, "+" + line);
  const list = words(command);
  const last = list[list.length - 1];
  if (last && !last.quoted && last.value === "--") command = command.slice(0, last.start).trimEnd();
  return "env PAGER_LABEL=" + quote(file) + " sh -c " + quote(h + ' | exec "$@"') + " slopworld-pager " + command;
}

/** micro's +LINE follows the file, so micro skips `fileCommand`'s `+LINE -- FILE` form. */
export function editorCommand(editor: string | null | undefined, file: string, line = 0): string {
  const template = microTerminalClipboard(app(editor, "micro"));
  if (line < 1 || fileName(executable(template, "micro")) !== "micro")
    return fileCommand(template, "micro", file, line);
  const hasFile = template.includes("{file}");
  const hasLine = template.includes("{line}");
  let command = template.replaceAll("{file}", quote(file)).replaceAll("{line}", String(line));
  if (!hasFile) command += " " + quote(file);
  if (!hasLine) command += " +" + line;
  return command;
}

// ------------------------------------------------------------------ Git diffs
// Commands resolve HEAD when they run, so an unborn repository's first commit
// between refresh and click cannot leave a stale decision behind.

/** Shell quoting protects argv; literal pathspecs separately protect Git matching. */
function pathspecs(paths: readonly string[]): string {
  return " -- " + paths.map((path) => quote(":(literal)" + path)).join(" ");
}

export function gitUntrackedDiff(root: string, relative: string): string {
  return (
    "git -C " +
    quote(root) +
    " -c " +
    quote(DELTA_PAGER) +
    " --paginate diff --color=always --no-index -- /dev/null " +
    quote(relative)
  );
}

/** Working tree against HEAD (or the empty tree before the first commit). */
export function gitDiff(root: string, relative: readonly string[] | null): string {
  // A shell alias runs at the repository root and inherits Git's -c options, so the
  // outer command stays a git invocation that `diffCommand` can re-style.
  const script =
    "!f() { if git rev-parse --verify HEAD >/dev/null 2>&1; then base=HEAD; " +
    "else base=$(git hash-object -w -t tree --stdin </dev/null) || return; fi; " +
    'git --paginate diff --color=always "$base" "$@"; }; f';
  return (
    "git -C " +
    quote(root) +
    " -c " +
    quote(DELTA_PAGER) +
    " -c " +
    quote("alias.slopworld-diff=" + script) +
    " slopworld-diff" +
    (relative ? pathspecs(relative) : "")
  );
}

export function gitSectionDiff(root: string, paths: readonly string[], staged: boolean): string {
  return (
    "git -C " +
    quote(root) +
    " -c " +
    quote(DELTA_PAGER) +
    " --paginate diff --color=always" +
    (staged ? " --cached" : "") +
    pathspecs(paths)
  );
}
