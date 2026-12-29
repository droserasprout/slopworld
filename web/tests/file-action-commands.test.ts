// File-action command lines from Library templates.
import { describe, expect, it } from "vitest";
import { fileActionCommand, quote, words } from "../src/views/files/fileActionCommands";

describe("file action commands", () => {
  it("file action paths are never reinterpreted as placeholders", () => {
    expect(
      fileActionCommand(
        "cat {{ absolute_path }} {{ relative_path }}",
        "/tmp/{{ absolute_path }}'{{ relative_path }}$(id)",
        "{{ absolute_path }}'{{ relative_path }}$(id)",
      ),
    ).toBe(
      "cat '/tmp/{{ absolute_path }}'\\''{{ relative_path }}$(id)' './{{ absolute_path }}'\\''{{ relative_path }}$(id)'",
    );
    const path = "/repo/{{ relative_path }}'s.txt";
    const relative = "{{ absolute_path }}'s.txt";
    expect(fileActionCommand("ls -- {{ absolute_path }} {{ relative_path }}", path, relative)).toBe(
      "ls -- " + quote(path) + " " + quote(`./${relative}`),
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
    expect(fileActionCommand('code "{{ relative_path }}"', "/p/a", `a"$(id)"`)).toBe(`code ""'./a"$(id)"'""`);
  });

  it("a relative path never reads as an option", () => {
    const argv = (relative?: string) =>
      words(fileActionCommand("vim {{ relative_path }}", "/p/x", relative)).map((word) => word.value);
    for (const name of ["+!x", "-rf", "src/a.ts"]) expect(argv(name)).toEqual(["vim", `./${name}`]);
    for (const root of [".", undefined]) expect(argv(root)).toEqual(["vim", "."]);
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
    const command = fileActionCommand("sh -c 'cat \"$1\"' sh {{ absolute_path }}", "/p/x$(id)y");
    expect(words(command).map((word) => word.value)).toEqual(["sh", "-c", 'cat "$1"', "sh", "/p/x$(id)y"]);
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
    expect(fileActionCommand("cd $(pwd) && code {{ absolute_path }}", "/p/a")).toBe("cd $(pwd) && code '/p/a'");
    expect(fileActionCommand("echo '$(' {{ absolute_path }}", "/p/a")).toBe("echo '$(' '/p/a'");
  });

  it("quotes argv the way a shell would", () => {
    expect(quote("a b")).toBe("'a b'");
    expect(quote("it's")).toBe("'it'\\''s'");
    expect(quote(null)).toBe("''");
  });

  it("templates file actions with the requested path", () => {
    expect(fileActionCommand("rm -- {{ absolute_path }}", "/repo/file name", "file name")).toBe(
      "rm -- '/repo/file name'",
    );
    expect(fileActionCommand("rm -- {{ relative_path }}", "/repo/file name", "file name")).toBe("rm -- './file name'");
    expect(fileActionCommand("rm", "/repo/file name", "file name")).toBe("rm '/repo/file name'");
  });
});
