import { expect, test } from "@playwright/test";

// The browser socket: the daemon's compressed protocol is
// negotiated through the proxy, and the app runs on it.

test("the browser negotiates the daemon's deflate protocol and stays connected on it", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  const protocol = await page.evaluate(
    () =>
      new Promise<string>((resolve, reject) => {
        const url = new URL("/ws", location.href);
        url.protocol = "ws:";
        const socket = new WebSocket(url, ["slopworld.protobuf.v2.deflate", "slopworld.protobuf.v2"]);
        socket.onopen = () => {
          resolve(socket.protocol);
          socket.close();
        };
        socket.onerror = () => reject(new Error("socket error"));
      }),
  );
  expect(protocol).toBe("slopworld.protobuf.v2.deflate");
  // Terminal frames and session events arrive inflated: the sidebar lists the fixture shell.
  await expect(page.getByRole("tree", { name: "Agents" }).getByText("E2E-Shell", { exact: true })).toBeVisible();
});
