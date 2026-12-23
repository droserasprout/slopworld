import { describe, expect, it } from "vitest";
import { ViewHistory } from "../src/sidebar/tree/history";

const pane = (tab: string, path: string) => ({ tab, view: "reader", props: { path } });
const tasks = { tab: "tasks", view: "tasks" };

describe("sidebar view history", () => {
  it("goes back and forward through visited locations and drops forward on a new visit", () => {
    const history = new ViewHistory();
    history.visit(pane("files", "a"));
    history.visit(pane("files", "b"));
    history.visit(tasks);
    expect(history.back()).toEqual(pane("files", "b"));
    expect(history.back()).toEqual(pane("files", "a"));
    expect(history.canBack).toBe(false);
    expect(history.forward()).toEqual(pane("files", "b"));
    history.visit(pane("search", "c"));
    expect(history.canForward).toBe(false);
  });

  it("ignores repeat visits", () => {
    const history = new ViewHistory();
    history.visit(pane("files", "a"));
    history.visit(pane("files", "a"));
    expect(history.canBack).toBe(false);
  });

  it("keeps each screen's latest target", () => {
    const history = new ViewHistory();
    history.visit(pane("files", "a"));
    history.visit(tasks);
    history.visit(pane("files", "b"));
    expect(history.last("files")).toEqual(pane("files", "b"));
    expect(history.last("tasks")).toEqual(tasks);
    expect(history.last("library")).toBeUndefined();
    history.back();
    expect(history.last("files")).toEqual(pane("files", "b"));
  });

  it("bounds both stacks", () => {
    const history = new ViewHistory();
    for (let i = 0; i < 100; i++) history.visit(pane("files", String(i)));
    let steps = 0;
    while (history.back()) steps++;
    expect(steps).toBe(64);
  });
});
