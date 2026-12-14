//! The browser's origin-bound proof. Pairing returns it beside the session cookie, and
//! the pair page (`pairing/pair.js`) and `storeBrowserProof` store it under the same key. A cookie reaches every
//! port of its host name; this storage does not, so the daemon asks for both. The trusted
//! Vite preview has no proof: its proxy authenticates with the daemon token.

import { BROWSER_PROOF_HEADER } from "../protocol/gen/routes";

/** Keyed by the client's path, so two daemons proxied under one origin keep their own. */
function storageKey(): string {
  return `slopworld.browser-proof:${new URL("./", location.href).pathname}`;
}

function browserProof(): string | null {
  try {
    return localStorage.getItem(storageKey());
  } catch {
    // Storage is blocked, or there is no page (unit tests): the daemon will ask to pair.
    return null;
  }
}

/** Keep the proof a pairing returned; `transport/pairing.ts` pairs again in place. */
export function storeBrowserProof(proof: string): void {
  try {
    localStorage.setItem(storageKey(), proof);
  } catch {
    // Blocked storage: the next connect fails and asks to pair again.
  }
}

/** Headers of every client fetch that the cookie authenticates. */
export function clientHeaders(): Record<string, string> {
  const proof = browserProof();
  return {
    // Not CORS-safelisted, so forms and elements cannot send it (see `fetched_by_client`).
    "content-type": "application/x-protobuf",
    ...(proof ? { [BROWSER_PROOF_HEADER]: proof } : {}),
  };
}

/** A WebSocket cannot set headers: the proof travels as a subprotocol the daemon never selects. */
export function proofProtocols(): string[] {
  const proof = browserProof();
  return proof ? [`${BROWSER_PROOF_HEADER}.${proof}`] : [];
}
