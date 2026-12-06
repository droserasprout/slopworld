import { expect, test } from "./fixtures";

// The browser socket: the app offers the daemon's compressed protocol through the
// proxy, negotiates it, and runs on it.

declare global {
  interface Window {
    appSockets: { url: string; offered: string[]; protocol: string | null; messages: number }[];
  }
}

test("the browser negotiates the daemon's deflate protocol and stays connected on it", async ({ page }) => {
  // Watch the app's own sockets, from before its first connect.
  await page.addInitScript(() => {
    const Native = window.WebSocket;
    window.appSockets = [];
    window.WebSocket = class extends Native {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        const record = {
          url: String(url),
          offered: protocols === undefined ? [] : [protocols].flat(),
          protocol: null as string | null,
          messages: 0,
        };
        window.appSockets.push(record);
        this.addEventListener("open", () => {
          record.protocol = this.protocol;
        });
        this.addEventListener("message", () => {
          record.messages++;
        });
      }
    };
  });
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  const sockets = () =>
    page.evaluate(() => window.appSockets.filter(({ url }) => new URL(url).pathname.endsWith("/ws")));
  const [socket] = await sockets();
  expect(socket).toMatchObject({
    offered: ["slopworld.protobuf.v2.deflate", "slopworld.protobuf.v2"],
    protocol: "slopworld.protobuf.v2.deflate",
  });

  // Session events and terminal frames arrive inflated on that socket.
  await expect(page.getByRole("tree", { name: "Agents" }).getByText("E2E-Shell", { exact: true })).toBeVisible();
  await page.evaluate((name) => {
    type Feed = { live: { get(): { lines: string[] } | null } };
    const app = window as unknown as { slopApp: { hub: { openTerminal(name: string): { feed: Feed } } }; probe: Feed };
    app.probe = app.slopApp.hub.openTerminal(name).feed;
  }, process.env.SLOPWORLD_E2E_SESSION!);
  const screen = () =>
    page.evaluate(() => {
      type Feed = { live: { get(): { lines: string[] } | null } };
      return (window as unknown as { probe: Feed }).probe.live.get()?.lines.join("\n") ?? "";
    });
  await expect.poll(screen, { timeout: 15_000 }).toMatch(/fixture-ready|e2e>/);
  // Still the one socket: nothing failed and reconnected along the way.
  const after = await sockets();
  expect(after).toHaveLength(1);
  expect(after[0]!.messages).toBeGreaterThan(socket!.messages);
});
