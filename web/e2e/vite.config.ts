import { join } from "node:path";
import client from "../vite.config";

const cacheDir = process.env.SLOPWORLD_E2E_VITE_CACHE;
if (!cacheDir) throw new Error("Missing private e2e Vite cache");

// Reuse the real client proxy while keeping the fixture independent of the
// checkout's running development server and dependency cache.
// SLOPWORLD_E2E_PREVIEW serves a production build through the same proxy: Solid's
// development build instruments every computation, which swamps timing checks.
export default {
  ...client,
  cacheDir,
  server: { ...client.server, watch: null },
  preview: {
    host: client.server?.host,
    port: client.server?.port,
    strictPort: true,
    cors: false,
    proxy: client.server?.proxy,
  },
  build: { ...client.build, outDir: join(cacheDir, "dist"), emptyOutDir: true },
};
