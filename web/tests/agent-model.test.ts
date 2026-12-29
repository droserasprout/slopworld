import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import {
  allStatuses,
  duplicableAgent,
  editableAgent,
  formatAgentStatus,
  labelError,
  matchesStatus,
  parseAgentStatus,
  processName,
  resumableAgent,
  rowSummary,
  sessionNameError,
  shellAgent,
  statusBits,
} from "../src/sidebar/agents/agentModel";

describe("Agents status selection", () => {
  it("round trips every subset and falls back to all for unreadable values", () => {
    for (let bits = 0; bits <= allStatuses; bits++) expect(parseAgentStatus(formatAgentStatus(bits))).toBe(bits);
    expect(parseAgentStatus(["idle"])).toBe(allStatuses);
    expect(parseAgentStatus("Down | IDLE")).toBe(6);
    expect(parseAgentStatus("unrecognized")).toBe(allStatuses);
  });

  it("classifies temporary workers by activity and temporary errands as shells", () => {
    const errand = create(SessionViewSchema, { project: "repo", ephemeral: true });
    expect(matchesStatus(statusBits.Shells, errand)).toBe(true);
    expect(matchesStatus(statusBits.Down, errand)).toBe(false);
    expect(duplicableAgent(errand)).toBe(true);
    expect(shellAgent(errand)).toBe(false);
    const worker = create(SessionViewSchema, { project: "repo", ephemeral: true, worker: { enabled: true } });
    expect(matchesStatus(statusBits.Down, worker)).toBe(true);
    expect(editableAgent(worker)).toBe(true);
    expect(duplicableAgent(worker)).toBe(false);
  });
});

describe("Agent actions and row labels", () => {
  it("only offers resume for a stopped saved agent with daemon resume support", () => {
    const agent = create(SessionViewSchema, { launch: { resumeSupported: true } });
    expect(resumableAgent(agent)).toBe(true);
    for (const extra of [
      { host: true },
      { ephemeral: true },
      { runtime: { alive: true } },
      { runtime: { autoResumePending: true } },
      { worker: { enabled: true } },
    ]) {
      expect(resumableAgent(create(SessionViewSchema, { launch: { resumeSupported: true }, ...extra }))).toBe(false);
    }
  });

  it("checks session names with the daemon's tmux-target rule", () => {
    for (const ok of ["BotOne", "bot-1", "7up", "a;b", "", "ünï"]) expect(sessionNameError(ok)).toBeNull();
    for (const bad of ["Bot One", "a:b", "a.b", "tab\there", "bell\u0007", "bom\ufeff"]) {
      expect(sessionNameError(bad)).toContain("without whitespace");
    }
    for (const bad of ["-flag", "$1", "@w", "%p", "=x", "!x", "~x", "+x", "{x", "a*", "a?", "a[b", "end;"]) {
      expect(sessionNameError(bad)).toContain("letter or digit");
    }
    for (const bad of ["C#", "a#Hb", "a\\b"]) expect(sessionNameError(bad)).toContain("Do not use #");
    expect(sessionNameError("é".repeat(100))).toBeNull();
    expect(sessionNameError("é".repeat(101))).toContain("at most 100");
    // Saved before the rule: it may stay, but not be given to another agent.
    expect(sessionNameError("C#", "C#")).toBeNull();
    expect(sessionNameError("D#", "C#")).toContain("Do not use #");
  });

  it("counts trimmed Unicode scalars and restores a host path only for matching suffixes", () => {
    expect(labelError(" " + "🌱".repeat(60))).toBeNull();
    expect(labelError("🌱".repeat(61))).toBeTruthy();
    const shell = create(SessionViewSchema, {
      name: "repo-zsh",
      project: "repo",
      host: true,
      dir: "/tmp/checkout",
      runtime: { alive: true, title: "..checkout" },
    });
    expect(rowSummary(shell, "tank", "..checkout")).toBe("/tmp/checkout");
    expect(processName(shell)).toBe("zsh");
    expect(rowSummary(create(SessionViewSchema, { ...shell, label: " ..checkout " }), "tank", "..checkout")).toBe(
      "..checkout",
    );
    expect(rowSummary(create(SessionViewSchema, { host: true, runtime: { alive: true } }), "tank", "Tank")).toBe("");
  });

  it("lets a label replace the title and shows the title the caller resolved", () => {
    const agent = create(SessionViewSchema, { name: "dev", runtime: { alive: true, title: "old" } });
    expect(rowSummary(agent, "tank", "✳ Fixing tests")).toBe("✳ Fixing tests");
    expect(rowSummary(agent, "tank", undefined)).toBe("");
    expect(rowSummary(create(SessionViewSchema, { ...agent, label: "Docs" }), "tank", "✳ Fixing tests")).toBe("Docs");
    expect(rowSummary(agent, "tank", "tank")).toBe("");
  });
});
