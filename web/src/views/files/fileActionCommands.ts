//! File-action command lines from Library templates.
//!
//! The daemon splits a command line into argv the way a shell would, so every inserted
//! path is quoted here and never re-expanded.

export function quote(value: string | null | undefined): string {
  return "'" + (value ?? "").replaceAll("'", "'\\''") + "'";
}

function fileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

interface CommandWord {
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

const PLACEHOLDER = /^\{\{ (absolute_path|relative_path) \}\}/;

/** Shells, whose `-c`/`--command` operand is parsed as shell code. A first plain word ends their options. */
const SHELLS = new Set(["sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "yash", "fish", "csh", "tcsh"]);
const RUNNERS = new Set(["su", "runuser", "script"]);
const ARGUMENT_REJOINERS = new Set(["ssh", "eval", "watch"]);
const SENTINEL = "\u0000";

/** Refuse a placeholder that a second shell would parse; positional arguments stay allowed. */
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

interface ShellFrame {
  readonly close: string;
  quote: "" | "'" | '"';
  depth: number;
}

/** `./` keeps a root-level name such as `-o` or `+cmd` from reading as an option. */
const relativeOperand = (relative?: string | null) => (!relative || relative === "." ? "." : `./${relative}`);

/**
 * File actions take the host path, the project-relative path, or (without either
 * placeholder) the absolute path appended. Inserted paths are never re-expanded.
 *
 * Placeholders leave their surrounding quotes first; ones in `$(…)`, backquotes, `${…}`
 * or a string another shell parses are refused.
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
      const value = quote(placeholder[1] === "absolute_path" ? path : relativeOperand(relative));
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
