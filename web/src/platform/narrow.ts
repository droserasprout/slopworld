//! Whether the screen is narrow: phones, a portrait tablet, a landscape phone. The shell then
//! shows one thing at a time, with its navigation in a bottom bar.

import { Value } from "../hub/value";

/** Keep in step with the narrow-screen media queries in `styles.css`. */
const NARROW_QUERY = "(max-width: 760px), (pointer: coarse) and (max-height: 520px)";

const query = typeof matchMedia === "function" ? matchMedia(NARROW_QUERY) : undefined;

export const narrowScreen = new Value(query?.matches ?? false);
query?.addEventListener?.("change", () => narrowScreen.set(query.matches));
