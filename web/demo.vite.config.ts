// Builds the landing-page demo (`demo.html`): the real client on an in-page fake daemon.
// No daemon proxy: the demo answers every request itself.
import { resolve } from "node:path";
import client from "./vite.config";

export default {
  ...client,
  server: { host: "127.0.0.1", port: Number(process.env.SLOPWORLD_DEMO_PORT ?? 1431), strictPort: true },
  build: {
    ...client.build,
    outDir: resolve(import.meta.dirname, "../site/app"),
    emptyOutDir: true,
    rollupOptions: { input: resolve(import.meta.dirname, "demo.html") },
  },
};
