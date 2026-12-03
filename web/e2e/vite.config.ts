import client from "../vite.config";

const cacheDir = process.env.SLOPWORLD_E2E_VITE_CACHE;
if (!cacheDir) throw new Error("Missing private e2e Vite cache");

// Reuse the real client proxy while keeping the fixture independent of the
// checkout's running development server and dependency cache.
export default {
  ...client,
  cacheDir,
  server: { ...client.server, watch: null },
};
