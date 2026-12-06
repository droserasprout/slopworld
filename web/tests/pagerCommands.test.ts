// Host reader command lines.
import { describe, expect, it } from "vitest";
import {
  diffCommand,
  editorCommand,
  fileActionCommand,
  fileCommand,
  filePager,
  highlightEngine,
  isEditorCommand,
  isPagerCommand,
  lessEnv,
  pagerCommand,
  pipePager,
  quote,
  themedCommand,
  words,
} from "../src/views/readers/pagerCommands";

describe("pager commands", () => {
  it("moor preserves highlighting and reader navigation", () => {
    const pager = "'/opt/my tools/moor' -- {file}";
    expect(pipePager(pager)).toBe(
      "'/opt/my tools/moor' --no-linenumbers --shift=1 --terminal-fg --lang=text --mousemode=select --",
    );
    const numbered = filePager(pager, true);
    expect(numbered).toContain("--mousemode=select");
    expect(numbered).toContain("--no-linenumbers=false");
    expect(filePager(pager, false)).toContain("--no-linenumbers=true");
    expect(pagerCommand("moor", "", "/f", 19)).toBe("moor +19 -- '/f'");
    expect(pagerCommand(pager, "", "/f", 19)).toBe("'/opt/my tools/moor' +19 -- '/f'");
    const launch = pagerCommand(numbered, "bat --paging=never -- %s", "/a ' file", 19);
    const parts = words(launch);
    expect(parts[1]!.value).toBe("PAGER_LABEL=/a ' file");
    expect(parts[2]!.value).toBe("sh");
    expect(parts[4]!.value).toBe("bat --paging=never -- " + quote("/a ' file") + ' | exec "$@"');
    expect(launch.endsWith(" +19")).toBe(true);
    expect(isPagerCommand(pager, launch)).toBe(true);
    expect(isPagerCommand("less", launch)).toBe(false);
    expect(pagerCommand("moor", "highlight", "/f")).toContain(quote("highlight '/f' | exec \"$@\""));
  });

  it("Debian batcat preserves bat reader behavior", () => {
    const command = "'/opt/my tools/batcat' --paging=always";
    expect(highlightEngine(command)).toBe("bat");
    expect(themedCommand(command, "ansi")).toContain("--theme='ansi'");
    expect(filePager(command, true)).toContain("--style=numbers");
    expect(pipePager(command)).toContain("--language=txt");
    const launch = pagerCommand(command, "", "/a", 42);
    expect(launch).toContain("LESS='-RSc +42'");
    expect(launch.endsWith(" '/a'")).toBe(true);
  });

  it("file action paths are never reinterpreted as placeholders", () => {
    expect(
      fileActionCommand(
        "cat {{ absolute_path }} {{ relative_path }}",
        "/tmp/{{ absolute_path }}'{{ relative_path }}$(id)",
        "{{ absolute_path }}'{{ relative_path }}$(id)",
      ),
    ).toBe(
      "cat '/tmp/{{ absolute_path }}'\\''{{ relative_path }}$(id)' '{{ absolute_path }}'\\''{{ relative_path }}$(id)'",
    );
    const path = "/repo/{{ relative_path }}'s.txt";
    const relative = "{{ absolute_path }}'s.txt";
    expect(fileActionCommand("ls -- {{ absolute_path }} {{ relative_path }}", path, relative)).toBe(
      "ls -- " + quote(path) + " " + quote(relative),
    );
    expect(fileActionCommand("ls --", path, relative)).toBe("ls -- " + quote(path));
  });

  it("file action paths stay one literal word inside quoted placeholders", () => {
    const path = `/p/x"$(id)"y'z`;
    for (const template of [
      'code "{{ absolute_path }}"',
      "code '{{ absolute_path }}'",
      "code {{ absolute_path }}",
      'code "--file={{ absolute_path }}"',
    ]) {
      const argv = words(fileActionCommand(template, path)).map((word) => word.value);
      expect(argv.slice(1), template).toEqual([template.includes("--file") ? `--file=${path}` : path]);
    }
    expect(fileActionCommand('code "{{ relative_path }}"', "/p/a", `a"$(id)"`)).toBe(`code ""'a"$(id)"'""`);
  });

  it("file actions refuse placeholders that a nested shell would parse again", () => {
    for (const template of [
      "kitty -e sh -c 'nvim {{ absolute_path }}'",
      'alacritty -e bash -c "less {{ absolute_path }}"',
      "bash -lc 'cat {{ relative_path }}; read'",
      "sh -c {{ absolute_path }}",
      "fish --command {{ absolute_path }}",
      "fish --command={{ absolute_path }}",
      "su me -c 'cat {{ absolute_path }}'",
      "su me -c {{ absolute_path }}",
      "ssh host cat {{ absolute_path }}",
      "ssh host cat '{{ absolute_path }}'",
      "eval cat {{ absolute_path }}",
      "watch cat {{ absolute_path }}",
      "/usr/bin/ssh -t host less {{ absolute_path }}",
    ]) {
      expect(() => fileActionCommand(template, "/p/x$(id)y"), template).toThrow(/another shell|command string/);
    }
    // A positional argument reaches the inner shell as data, never as code.
    const command = fileActionCommand("sh -c 'cat \"$1\"' sh {{ absolute_path }}", "/p/x$(id)y");
    expect(words(command).map((word) => word.value)).toEqual(["sh", "-c", 'cat "$1"', "sh", "/p/x$(id)y"]);
    // Single-level quoted words without command text stay allowed.
    for (const template of [
      'code "{{ absolute_path }}"',
      'code "--file={{ absolute_path }}"',
      "bash -c 'wc -l \"$0\"' {{ absolute_path }}",
      "xdg-open {{ absolute_path }}",
      "kitty --hold -e less {{ absolute_path }}",
    ]) {
      expect(() => fileActionCommand(template, "/p/a"), template).not.toThrow();
    }
  });

  it("file actions refuse placeholders inside nested shell contexts", () => {
    for (const template of [
      'code "$(dirname "{{ absolute_path }}")"',
      "code $(dirname {{ absolute_path }})",
      "code `dirname {{ absolute_path }}`",
      ["code $", "{X:-{{ absolute_path }}}"].join(""),
    ]) {
      expect(() => fileActionCommand(template, "/p/a"), template).toThrow();
    }
    // Closed substitutions and quoted `$(` before the placeholder are fine.
    expect(fileActionCommand("cd $(pwd) && code {{ absolute_path }}", "/p/a")).toBe("cd $(pwd) && code '/p/a'");
    expect(fileActionCommand("echo '$(' {{ absolute_path }}", "/p/a")).toBe("echo '$(' '/p/a'");
  });

  it("quoted executables and option boundaries", () => {
    const pager = "'/opt/my tools/less'";
    const command = pagerCommand(pager, "highlight", "/a");
    expect(isPagerCommand(pager, command)).toBe(true);
    expect(isPagerCommand(pager, "env NOTE=" + pager + " cat /a")).toBe(false);
    expect(filePager(pager, true)).toContain("-N");
    const editor = '"/opt/my tools/micro"';
    expect(editorCommand(editor, "/a", 7)).toBe(editor + " -clipboard terminal '/a' +7");
    expect(isEditorCommand(editor, editorCommand(editor, "/a"))).toBe(true);
    expect(themedCommand("highlight --title 'a -- b %s'\t--\t%s", "dark")).toBe(
      "highlight --title 'a -- b %s'\t--style='dark' --\t%s",
    );
    expect(themedCommand("highlight --", "dark")).toBe("highlight --style='dark' --");
    expect(themedCommand("highlight %s", "dark")).toBe("highlight --style='dark' %s");
  });

  it("line numbers belong to source views", () => {
    expect(filePager("less", true)).toBe("less -N --shift=1 --wheel-lines=1");
    expect(filePager("less -N", false)).toBe("less -N -+N --shift=1 --wheel-lines=1");
    expect(filePager("bat --paging=always", true)).toBe(
      "bat --paging=always --style=numbers --decorations=always --wrap=never --pager 'less -RS --shift=1 --wheel-lines=1'",
    );
    expect(filePager("bat --style=numbers -- {file}", false)).toBe(
      "bat --style=numbers --style=plain --decorations=never --wrap=never --pager 'less -RS --shift=1 --wheel-lines=1' -- {file}",
    );
    expect(
      pipePager("bat --paging=always --style=numbers").endsWith(
        "--style=plain --decorations=never --color=never --language=txt --wrap=never --pager 'less -RS --shift=1 --wheel-lines=1'",
      ),
    ).toBe(true);
    expect(filePager("bat --pager 'less -R'", true)).not.toContain("less -RS");
    const first = diffCommand("git diff HEAD", "bat --paging=always", true);
    const second = diffCommand(first, "bat --paging=always", false);
    expect(second).toContain(
      "git -c delta.line-numbers=false -c delta.max-line-length=0 -c delta.max-syntax-highlighting-length=0 diff HEAD",
    );
    expect(second).not.toContain("delta.line-numbers=true");
    expect(filePager("custom-pager", true)).toBe("custom-pager");
  });

  it("diff pager overrides replace safely", () => {
    expect(pipePager("less -- {file}")).toBe("less -+N -S --shift=1 --wheel-lines=1 --");
    expect(pipePager("bat -- {file}")).toBe(
      "bat --style=plain --decorations=never --color=never --language=txt --wrap=never --pager 'less -RS --shift=1 --wheel-lines=1' --",
    );
    const first = diffCommand("git diff -- 'file name'", "less --prompt=it's");
    expect(diffCommand(first, "less -N")).toBe(
      "env LESSANSIENDCHARS=mK DELTA_PAGER='less -N -+N -S --shift=1 --wheel-lines=1' git -c delta.line-numbers=true -c delta.max-line-length=0 -c delta.max-syntax-highlighting-length=0 diff -- 'file name'",
    );
    expect(diffCommand("env DELTA_PAGER='less' git -c delta.line-numbers=false diff", "bat --paging=always")).toBe(
      diffCommand("git diff", "bat --paging=always"),
    );
    expect(diffCommand(diffCommand("git diff", "less"), "more")).toBe(
      "env LESSANSIENDCHARS=mK DELTA_PAGER='more' git -c delta.line-numbers=true -c delta.max-line-length=0 -c delta.max-syntax-highlighting-length=0 diff",
    );
    const themed = diffCommand("git diff HEAD", "less", true, "Monokai Extended");
    expect(themed.startsWith("env BAT_THEME='Monokai Extended' LESSANSIENDCHARS=mK DELTA_PAGER=")).toBe(true);
    expect(themed).toContain(
      "git -c delta.line-numbers=true -c delta.max-line-length=0 -c delta.max-syntax-highlighting-length=0 -c delta.minus-style='syntax auto' diff HEAD",
    );
    expect(diffCommand(themed, "less", true, "Monokai Extended")).toBe(themed);
    const unthemed = diffCommand(themed, "less");
    expect(unthemed).not.toContain("BAT_THEME=");
    expect(unthemed).not.toContain("delta.minus-style=");
    const defaultTheme = diffCommand("git diff", "less", true, "");
    expect(defaultTheme).not.toContain("BAT_THEME=");
    expect(defaultTheme).toContain("delta.minus-style='syntax auto'");
  });

  it("profile code themes preserve pager command boundaries", () => {
    expect(themedCommand("bat --color=always -- %s", "ansi")).toBe("bat --color=always --theme='ansi' -- %s");
    expect(
      diffCommand("git diff", "less", true, "ansi").startsWith("env BAT_THEME='ansi' LESSANSIENDCHARS=mK DELTA_PAGER="),
    ).toBe(true);
    expect(themedCommand("bat --color=always -- %s", "Monokai Extended")).toBe(
      "bat --color=always --theme='Monokai Extended' -- %s",
    );
    expect(themedCommand("pygmentize -O style=monokai", "friendly")).toBe(
      "pygmentize -O style=monokai -P 'style=friendly'",
    );
    expect(themedCommand("highlight --out-format=xterm256", "")).toBe("highlight --out-format=xterm256");
    expect(themedCommand("wrapper bat", "Monokai Extended")).toBe("wrapper bat");
    expect(highlightEngine("'/opt/my tools/bat' --color=always")).toBe("bat");
  });

  it("quotes argv the way a shell would", () => {
    expect(quote("a b")).toBe("'a b'");
    expect(quote("it's")).toBe("'it'\\''s'");
    expect(quote(null)).toBe("''");
  });

  it("templates file and line into commands", () => {
    expect(fileCommand("less", "less", "/f", 5)).toBe("less +5 -- '/f'");
    expect(fileCommand("", "less", "/f")).toBe("less -- '/f'");
    expect(fileCommand("code -g {file}:{line}", "less", "/f", 7)).toBe("code -g '/f':7");
  });

  it("templates file actions with the requested path", () => {
    expect(fileActionCommand("rm -- {{ absolute_path }}", "/repo/file name", "file name")).toBe(
      "rm -- '/repo/file name'",
    );
    expect(fileActionCommand("rm -- {{ relative_path }}", "/repo/file name", "file name")).toBe("rm -- 'file name'");
    expect(fileActionCommand("rm", "/repo/file name", "file name")).toBe("rm '/repo/file name'");
  });

  it("builds pager and editor invocations", () => {
    expect(pagerCommand("bat --paging=always", "", "/f", 19)).toBe("env LESS='-RSc +19' bat --paging=always -- '/f'");
    expect(pagerCommand("'/opt/my tools/bat' -- {file}", "", "/f", 19)).toBe(
      "env LESS='-RSc +19' '/opt/my tools/bat' -- '/f'",
    );
    expect(pagerCommand("bat --highlight-line={line} -- {file}", "", "/f", 19)).toBe(
      "env LESS=-RSc bat --highlight-line=19 -- '/f'",
    );
    expect(pagerCommand("less", "", "/f")).toBe("env LESS=-RSc less -- '/f'");
    expect(lessEnv("highlight")).toBe("LESSOPEN='|highlight %s' LESS=-RSc");
    expect(pipePager("less {file}")).toBe("less -+N -S --shift=1 --wheel-lines=1");
    expect(pipePager("")).toBe("less -+N -S --shift=1 --wheel-lines=1");
    expect(editorCommand("micro", "/f")).toBe("micro -clipboard terminal -- '/f'");
    expect(editorCommand("micro", "/f", 5)).toBe("micro -clipboard terminal '/f' +5");
    expect(editorCommand("micro -clipboard internal", "/f")).toBe("micro -clipboard internal -- '/f'");
    expect(editorCommand("code -g {file}:{line}", "/f", 5)).toBe("code -g '/f':5");
    expect(editorCommand("nano", "/f", 5)).toBe("nano +5 -- '/f'");
    expect(editorCommand("vi", "/f")).toBe("vi -- '/f'");
  });

  it("recognizes configured pager and editor commands", () => {
    expect(isPagerCommand("less", "less -R -- 'f'")).toBe(true);
    expect(isPagerCommand("less", "env LESS=-R less -- 'f'")).toBe(true);
    expect(isPagerCommand("less", "micro 'f'")).toBe(false);
    expect(isEditorCommand("micro", "micro +5 'f'")).toBe(true);
    expect(isEditorCommand("", "micro")).toBe(true);
    expect(isEditorCommand("micro", "less 'f'")).toBe(false);
  });
});
