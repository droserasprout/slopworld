//! Display-only Markdown structure for native previews.

export type Block =
  | { kind: "paragraph" | "heading" | "code"; text: string; level?: number; language?: string }
  | { kind: "quote"; children: Block[] }
  | { kind: "list"; ordered: boolean; items: Block[][] }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "rule" };

const heading = /^ {0,3}(#{1,6})\s+(.+?)\s*#*\s*$/;
const fence = /^ {0,3}(`{3,}|~{3,})\s*([^\s]*)/;
const list = /^ {0,3}([-+*]|\d+[.)])\s+(.*)$/;
const rule = /^ {0,3}(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
const tableRule = /^\s*\|?\s*:?-{3,}:?(?:\s*\|\s*:?-{3,}:?)+\s*\|?\s*$/;
const cells = (line: string) => line.trim().replace(/^\||\|$/g, "").split("|").map((cell) => cell.trim());

export function parseMarkdown(text: string): Block[] {
  return parseBlocks(text.split(/\r?\n/), 0);
}

function parseBlocks(lines: string[], depth: number): Block[] {
  if (depth > 12) return [{ kind: "paragraph", text: lines.join("\n") }];
  const blocks: Block[] = [];
  const begins = (line: string) => heading.test(line) || fence.test(line) || rule.test(line) ||
    list.test(line) || /^ {0,3}>/.test(line);

  for (let i = 0; i < lines.length;) {
    const line = lines[i++]!;
    if (!line.trim()) continue;
    const fenced = fence.exec(line);
    const header = heading.exec(line);
    const item = list.exec(line);
    if (/^\s*<!--/.test(line)) {
      if (!line.includes("-->")) {
        while (i < lines.length && !lines[i++]!.includes("-->")) { /* skip the comment */ }
      }
      continue;
    }
    if (fenced) {
      const body: string[] = [];
      const marker = fenced[1]!;
      const closing = new RegExp(`^ {0,3}${marker[0]}{${marker.length},}\\s*$`);
      while (i < lines.length && !closing.test(lines[i]!)) body.push(lines[i++]!);
      if (i < lines.length) i++;
      blocks.push({ kind: "code", text: body.join("\n"), language: fenced[2] });
    } else if (header) {
      blocks.push({ kind: "heading", text: header[2]!, level: header[1]!.length });
    } else if (/^ {0,3}(?:=+|-+)\s*$/.test(lines[i] ?? "")) {
      blocks.push({ kind: "heading", text: line.trim(), level: lines[i++]!.trim().startsWith("=") ? 1 : 2 });
    } else if (rule.test(line)) {
      blocks.push({ kind: "rule" });
    } else if (/^ {0,3}>/.test(line)) {
      const strip = (quoted: string) => quoted.replace(/^ {0,3}> ?/, "");
      const quoted = [strip(line)];
      while (/^ {0,3}>/.test(lines[i] ?? "")) quoted.push(strip(lines[i++]!));
      blocks.push({ kind: "quote", children: parseBlocks(quoted, depth + 1) });
    } else if (item) {
      const items: Block[][] = [];
      const ordered = /^\d/.test(item[1]!);
      let next: RegExpExecArray | null = item;
      while (next && /^\d/.test(next[1]!) === ordered) {
        const body = [next[2]!];
        const indent = next[0].length - next[2]!.length;
        while ((lines[i]?.match(/^ +/)?.[0].length ?? 0) >= indent) body.push(lines[i++]!.slice(indent));
        items.push(parseBlocks(body, depth + 1));
        next = list.exec(lines[i] ?? "");
        if (next && /^\d/.test(next[1]!) === ordered) i++;
      }
      blocks.push({ kind: "list", ordered, items });
    } else if (line.includes("|") && tableRule.test(lines[i] ?? "")) {
      i++;
      const rows: string[][] = [];
      while ((lines[i] ?? "").includes("|")) rows.push(cells(lines[i++]!));
      blocks.push({ kind: "table", headers: cells(line), rows });
    } else {
      const paragraph = [line];
      while (lines[i]?.trim() && !begins(lines[i]!)) paragraph.push(lines[i++]!);
      blocks.push({ kind: "paragraph", text: paragraph.join("\n") });
    }
  }
  return blocks;
}
