import { rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ClientMessageSchema, EventSchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, openClient, openHostShell, type Page, test } from "./fixtures";

// Terminal history while output streams: live rows rebuilt from row
// deltas match the daemon's complete frames, a reader scrolled up stays in history, and
// every history row it is shown is the row that was at that place in the output.

// A shell of its own: the fixture shells are shared, and 600 ticks would bury their lines.
let shell = "";
const session = () => shell;

// An ink-like inline renderer: static lines scroll into history above a dynamic
// block that is erased and redrawn in place on every tick. It runs until the test has seen
// enough and creates the stop file: a slow page draws only a few of the frames.
const SCRIPT = String.raw`
import os, sys, time
stop = sys.argv[1]
out = sys.stdout
dyn = 0
for tick in range(6000):
    if tick >= 600 and os.path.exists(stop): break
    if dyn: out.write("\x1b[%dA\r\x1b[J" % dyn)
    for k in range(tick % 3):
        out.write("static %d.%d %s\n" % (tick, k, "same" if tick % 5 else "x" * (tick % 40)))
    lines = ["  %d + dynamic row %d of tick %d" % (130 + i, i, tick) for i in range(3 + tick % 6)]
    for l in lines: out.write(l + "\n")
    dyn = len(lines)
    out.flush()
    time.sleep(0.004 if tick < 600 else 0.02)
out.write("stream-done\n")
`;

function terminalInput(page: Page) {
  return page.getByRole("textbox", { name: `Terminal input for ${session()}` });
}

async function openOwnShell(page: Page) {
  await openHostShell(page, "E2E-Checkout");
  const input = page.getByRole("textbox", { name: /^Terminal input for / });
  await expect(input).toBeFocused();
  shell = (await input.getAttribute("aria-label"))!.replace("Terminal input for ", "");
}

test("an inline UI streaming below a history reader keeps rows in place and the reader in history", async ({
  page,
}) => {
  test.setTimeout(300_000);
  const script = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "stream.py");
  const stop = `${script}.stop`;
  await writeFile(script, SCRIPT);
  try {
    await openClient(page);
    await openOwnShell(page);

    // Record every live frame the page builds, by sequence.
    await page.evaluate((name) => {
      const app = (
        window as unknown as {
          slopApp: {
            hub: {
              openTerminal(name: string): {
                feed: {
                  live: { get(): { seq: bigint; lines: readonly string[] } | null; subscribe?(fn: () => void): void };
                };
              };
            };
          };
        }
      ).slopApp;
      const { feed } = app.hub.openTerminal(name);
      const seen = new Map<string, string[]>();
      const views: { scrolled: number; off: number; lines: string[] }[] = [];
      Object.assign(window, { seen, views, feedForTest: feed });
      setInterval(() => {
        const frame = feed.live.get();
        if (frame) seen.set(String(frame.seq), [...frame.lines]);
        const view = (
          feed as unknown as { history: { get(): { off: number; lines: readonly string[] } | null } }
        ).history.get();
        // A view is built at one count and then pinned: its rows are checked against the
        // count when its lines were built, and only rows already in history then.
        const scrolledNow = (frame as unknown as { scrolled: number } | null)?.scrolled ?? 0;
        const state = window as unknown as { builtLines?: unknown; built?: { scrolled: number; off: number } };
        if (frame && view) {
          if (state.builtLines !== view.lines) {
            state.builtLines = view.lines;
            state.built = { scrolled: scrolledNow, off: view.off };
          }
          views.push({ scrolled: state.built!.scrolled, off: state.built!.off, lines: [...view.lines] });
        }
      }, 1);
    }, session());

    // An independent socket without row deltas: the daemon's complete frames.
    const url = new URL("/ws", process.env.SLOPWORLD_E2E_URL!);
    url.protocol = "ws:";
    const socket = new WebSocket(url, "slopworld.protobuf.v2");
    socket.binaryType = "arraybuffer";
    const truth = new Map<string, string[]>();
    // Absolute output row -> its text the last time a complete frame showed it.
    const rows = new Map<number, string>();
    socket.onmessage = (event) => {
      const message = fromBinary(EventSchema, new Uint8Array(event.data as ArrayBuffer));
      if (message.payload.case !== "screen") return;
      const view = message.payload.value;
      if (view.name === session() && view.off === 0 && view.requestId === 0n) {
        truth.set(String(view.seq), [...view.lines]);
        for (const [row, line] of view.lines.entries()) rows.set(Number(view.scrolled) + row, line);
      }
    };
    await new Promise((resolve) => {
      socket.onopen = resolve;
    });
    socket.send(
      toBinary(
        ClientMessageSchema,
        create(ClientMessageSchema, {
          payload: { case: "sub", value: { name: session(), rowDelta: false } },
        }),
      ),
    );

    const input = terminalInput(page);
    await input.pressSequentially(`python3 ${script} ${stop}`);
    await input.press("Enter");
    // Read a little above the live screen while it streams, then deeper. Each scroll
    // starts from where the reader was: streaming must not send it back to live.
    await expect.poll(() => Math.max(0, ...rows.keys()), { timeout: 60_000 }).toBeGreaterThan(200);
    let position = 0;
    for (const by of [3, 2, 5, 10]) {
      await page.waitForTimeout(250);
      const next = await page.evaluate((by) => {
        const feed = (window as unknown as { feedForTest: { scrollBy(n: number): void; position: number } })
          .feedForTest;
        const before = feed.position;
        feed.scrollBy(by);
        return { before, after: feed.position };
      }, by);
      expect(next.before, "the reader stayed in history while output streamed").toBeGreaterThanOrEqual(position);
      position = next.after;
    }
    const seenSeqs = () => page.evaluate(() => [...(window as unknown as { seen: Map<string, unknown> }).seen.keys()]);
    await expect
      .poll(async () => (await seenSeqs()).filter((seq) => truth.has(seq)).length, { timeout: 60_000 })
      .toBeGreaterThan(30);
    await writeFile(stop, "");
    await expect
      .poll(() => [...truth.values()].some((lines) => lines.some((line) => line.includes("stream-done"))), {
        timeout: 60_000,
      })
      .toBe(true);
    await page.waitForTimeout(500);
    socket.close();

    const seen = new Map<string, string[]>(
      await page.evaluate(() => [...(window as unknown as { seen: Map<string, string[]> }).seen.entries()]),
    );
    let compared = 0;
    const strip = (lines: string[]) => lines.map((line) => line.replace(/\x1b\[[0-9;:?]*[A-Za-z]/g, "").trimEnd());
    for (const [seq, lines] of seen) {
      const expected = truth.get(seq);
      if (!expected) continue;
      compared++;
      expect(strip(lines), `seq ${seq}`).toEqual(strip(expected));
    }
    const views: { scrolled: number; off: number; lines: string[] }[] = await page.evaluate(
      () => (window as unknown as { views: never }).views,
    );
    const strip1 = (line: string) => line.replace(/\x1b\[[0-9;:?]*[A-Za-z]/g, "").trimEnd();
    let wrong = 0;
    let checked = 0;
    for (const view of views) {
      view.lines.forEach((line, row) => {
        const global = row - view.off;
        if (global >= 0) return;
        const expected = rows.get(view.scrolled + global);
        if (expected === undefined) return;
        checked++;
        if (strip1(expected) !== strip1(line)) {
          if (wrong++ < 5)
            console.error(
              `history row ${view.scrolled + global} (off ${view.off}): shown ${JSON.stringify(strip1(line))} expected ${JSON.stringify(strip1(expected))}`,
            );
        }
      });
    }
    expect(wrong, `${wrong} of ${checked} history rows misplaced`).toBe(0);
    expect(checked).toBeGreaterThan(100);
    expect(compared).toBeGreaterThan(20);
  } finally {
    await rm(script, { force: true });
    await rm(stop, { force: true });
    if (shell) await cleaned(await page.request.delete(`${process.env.SLOPWORLD_E2E_URL}/api/sessions/${shell}`));
  }
});
