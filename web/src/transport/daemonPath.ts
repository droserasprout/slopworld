//! Daemon routes as page-relative URLs. A proxy may serve the client below a path
//! (`https://example.org/slopworld/`), so "/api/health" must resolve to that path's
//! "api/health", never to the site root.

export function daemonPath(route: string): string {
  return route.replace(/^\/+/, "");
}
