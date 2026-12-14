//! Pairing again in place. When the daemon stops admitting this browser (its session
//! expired, was revoked or fell to a root token rotation, or the browser lost its proof),
//! the transport raises `PairingRequired` and the hub waits in `unpaired`. The workspace
//! stays mounted with its drafts; `pairAgain` runs the pair page's exchange
//! (`pairing/pair.js`) and asks the hub to connect again.

import { fromBinary } from "@bufbuild/protobuf";
import { ErrorSchema } from "../protocol/gen/slopworld_pb";
import { storeBrowserProof } from "./browserProof";
import { daemonPath } from "./daemonPath";

/** Why the daemon refused this browser, from its 401 (`slopd/src/api/browser_auth.rs`). */
export type PairingEnd = "session-ended" | "proof-missing" | "unknown";

/** A production browser's 401: only pairing again lets it in. */
export class PairingRequired extends Error {
  constructor(readonly end: PairingEnd) {
    super("This browser is no longer paired with the daemon");
  }
}

/** The reason code in a 401's `Error` body. */
export function pairingEnd(body: Uint8Array): PairingEnd {
  try {
    switch (fromBinary(ErrorSchema, body).error) {
      case "browser-session-ended":
        return "session-ended";
      case "browser-proof-missing":
        return "proof-missing";
    }
  } catch {
    // Not an `Error` body, as from a proxy's own 401.
  }
  return "unknown";
}

/** The prompt's explanation of why the browser has to pair again. */
export function describePairingEnd(end: PairingEnd): string {
  switch (end) {
    case "session-ended":
      return "The daemon ended this browser's paired session: it went unused until it expired, was revoked, or the daemon's token was rotated.";
    case "proof-missing":
      return "This browser lost its pairing key, as browsers do when they clear site storage (Safari does after a week without a visit).";
    case "unknown":
      return "The daemon no longer accepts this browser.";
  }
}

const PAIRING_CODE = /^[0-9]{6}$/;

/** What a refused exchange means; the pair page explains the same statuses. */
export function pairingRefusal(status: number): string {
  if (status === 403)
    return (
      `Browsers cannot pair at ${location.host}. Pair at a loopback address such as localhost, ` +
      "or at the HTTPS address set in the daemon's SLOPD_WEB_URL."
    );
  if (status === 409) return "Too many browsers are paired. Revoke one with slopctl web revoke, then try again.";
  if (status === 401) return "The code is wrong or expired. Generate a new one with slopctl web pair.";
  if (status >= 502 && status <= 504)
    return "The daemon is not reachable behind this address. Check that it is running.";
  return `Pairing failed (HTTP ${status}). Try again, or check the daemon log.`;
}

/**
 * Exchange a code from `slopctl web pair` for a new session cookie and proof, then let
 * the hub connect again. Resolves to the reason it failed, or null once paired.
 */
export async function pairAgain(code: string, reconnect: () => void): Promise<string | null> {
  const trimmed = code.trim();
  if (!PAIRING_CODE.test(trimmed)) return "Enter the six digits from slopctl web pair.";
  let response: Response;
  try {
    response = await fetch(daemonPath("/pair/exchange"), {
      method: "POST",
      body: new URLSearchParams({ code: trimmed }),
      credentials: "same-origin",
      redirect: "error",
    });
  } catch {
    return "Could not reach the daemon. Try again.";
  }
  if (!response.ok) return pairingRefusal(response.status);
  // The response's cookie is already set; the body is the origin-bound proof.
  storeBrowserProof(await response.text());
  reconnect();
  return null;
}
