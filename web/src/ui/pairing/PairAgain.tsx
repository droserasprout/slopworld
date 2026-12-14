//! The prompt over the workspace while the daemon no longer admits this browser
//! (`unpaired`). It leaves every pane, draft and form mounted behind it: a code pairs
//! again in place (`transport/pairing.ts`), and the full pair page opens in a new tab,
//! after which Reconnect picks up the new pairing from shared storage.

import { createSignal } from "solid-js";
import { useApp } from "../../app/context";
import { daemonPath } from "../../transport/daemonPath";
import { describePairingEnd, type PairingEnd, pairAgain } from "../../transport/pairing";
import { Button, Status } from "../kit/Fields";
import "./pairAgain.css";

export function PairAgain(props: { end: PairingEnd }) {
  const { hub } = useApp();
  const [code, setCode] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const submit = async () => {
    if (busy()) return;
    setBusy(true);
    setError(null);
    try {
      setError(await pairAgain(code(), () => hub.reconnect("paired again")));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div class="pair-again">
      <section class="dialog pair-again-card" role="alertdialog" aria-labelledby="pair-again-title">
        <header class="pair-again-title" id="pair-again-title">
          Paired session ended
        </header>
        <form
          class="dialog-body"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <p class="dialog-message">{describePairingEnd(props.end)}</p>
          <p class="dialog-note">
            Your open panes and drafts are kept. Run <code>slopctl web pair</code> on the daemon's host and enter the
            code to continue.
          </p>
          <label class="field">
            <span class="field-label">Pairing code</span>
            <input
              class="input mono"
              name="code"
              value={code()}
              required
              autocomplete="one-time-code"
              inputmode="numeric"
              spellcheck={false}
              maxlength={6}
              pattern="[0-9]{6}"
              disabled={busy()}
              ref={(el) => queueMicrotask(() => el.focus())}
              onInput={(event) => {
                setCode(event.currentTarget.value);
                if (error()) setError(null);
              }}
            />
          </label>
          <div role="status">
            <Status busy={busy()} error={error()} />
          </div>
          <footer class="dialog-actions">
            <a class="pair-again-link" href={daemonPath("/pair")} target="_blank" rel="noopener">
              Open the pairing page
            </a>
            <span class="dialog-actions-gap" />
            <Button disabled={busy()} title="After pairing in another tab" onClick={() => hub.reconnect("retry")}>
              Reconnect
            </Button>
            <Button kind="primary" type="submit" disabled={busy()}>
              Pair this browser
            </Button>
          </footer>
        </form>
      </section>
    </div>
  );
}
