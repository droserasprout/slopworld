//! Daemon flow diagnostics as CodeMirror lint ranges, and their counts for the editor's bar.
//!
//! The daemon reports 1-based lines and columns (0 when there is no position), with an
//! exclusive end. A diagnostic without a line marks the start of the document; one without a
//! column marks its whole line; one without an end marks one character. Positions past the
//! text (the reply was for a slightly older draft) clamp to it, never throw.

import type { Diagnostic } from "@codemirror/lint";
import type { Text } from "@codemirror/state";
import type { FlowDiagnostic } from "../../protocol/gen/slopworld_pb";

/** Which of a flow's two files a diagnostic belongs to. */
export type FlowFile = "flow" | "test";

function fileOf(diagnostic: Pick<FlowDiagnostic, "path">, name: string): FlowFile {
  return diagnostic.path === `${name}_test.star` ? "test" : "flow";
}

function offset(doc: Text, line: number, column: number, fallback: "start" | "end"): number {
  const at = doc.line(Math.min(Math.max(line, 1), doc.lines));
  if (column < 1) return fallback === "start" ? at.from : at.to;
  return Math.min(at.from + column - 1, at.to);
}

/** One daemon diagnostic as a CodeMirror range on `doc`. */
export function toLintDiagnostic(doc: Text, diagnostic: FlowDiagnostic): Diagnostic {
  let from = 0;
  let to = 0;
  if (diagnostic.line > 0) {
    from = offset(doc, diagnostic.line, diagnostic.column, "start");
    if (diagnostic.column < 1) to = doc.line(Math.min(diagnostic.line, doc.lines)).to;
    else if (diagnostic.endLine > 0) to = Math.max(from, offset(doc, diagnostic.endLine, diagnostic.endColumn, "end"));
    else to = Math.min(from + 1, doc.lineAt(from).to);
  }
  const severity = diagnostic.severity === "error" ? "error" : diagnostic.severity === "warning" ? "warning" : "info";
  return {
    from,
    to,
    severity,
    source: diagnostic.stage || undefined,
    message: diagnostic.code ? `${diagnostic.message} (${diagnostic.code})` : diagnostic.message,
  };
}

/** The diagnostics of one file of flow `name`, mapped onto that file's text. */
export function lintDiagnostics(
  doc: Text,
  diagnostics: readonly FlowDiagnostic[],
  name: string,
  file: FlowFile,
): Diagnostic[] {
  return diagnostics.filter((each) => fileOf(each, name) === file).map((each) => toLintDiagnostic(doc, each));
}

/** Errors and warnings per file. */
export function diagnosticCounts(diagnostics: readonly FlowDiagnostic[], name: string) {
  const counts = { flow: { errors: 0, warnings: 0 }, test: { errors: 0, warnings: 0 } };
  for (const each of diagnostics) {
    const file = counts[fileOf(each, name)];
    if (each.severity === "error") file.errors++;
    else if (each.severity === "warning") file.warnings++;
  }
  return counts;
}
