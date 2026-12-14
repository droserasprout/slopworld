const code = new URLSearchParams(location.hash.slice(1)).get("code");
if (code && /^[0-9]{6}$/.test(code)) {
  document.querySelector("#code").value = code;
}
if (location.hash) history.replaceState(null, "", location.pathname + location.search);

const form = document.querySelector("form");
const message = document.querySelector("#message");

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  const button = form.querySelector("button");
  button.disabled = true;
  try {
    const response = await fetch(form.action, {
      method: "POST",
      body: new URLSearchParams(new FormData(form)),
      credentials: "same-origin",
      redirect: "error",
    });
    if (response.ok) {
      // The origin-bound proof (see transport/browserProof.ts, which reads this key).
      localStorage.setItem(`slopworld.browser-proof:${new URL("./", location.href).pathname}`, await response.text());
      location.replace("./");
    } else refused(response.status);
  } catch {
    message.replaceChildren("Could not reach the daemon. Try again.");
  } finally {
    button.disabled = false;
  }
});

const BROWSER_ACCESS_DOCS = "https://slopworld.space/docs/installation/linux.html#browser-access";

/**
 * Explains a refused exchange; the daemon's statuses are in slopd/src/api/browser_auth.rs.
 * The client's in-place prompt says the same (src/transport/pairing.ts).
 */
function refused(status) {
  if (status === 403) {
    // Origin policy, decided before the code is read: the code is still valid elsewhere.
    const link = document.createElement("a");
    link.href = BROWSER_ACCESS_DOCS;
    link.textContent = "Browser access";
    message.replaceChildren(
      `Browsers cannot pair at ${location.host}. Pair at a loopback address such as localhost, for example ` +
        "through an SSH tunnel, or at the HTTPS address set in the daemon's SLOPD_WEB_URL. See ",
      link,
      ".",
    );
  } else if (status === 409)
    message.replaceChildren("Too many browsers are paired. Revoke one with slopctl web revoke, then try again.");
  else if (status === 401)
    message.replaceChildren("The code is wrong or expired. Generate a new one with slopctl web pair.");
  else if (status >= 502 && status <= 504)
    message.replaceChildren("The daemon is not reachable behind this address. Check that it is running.");
  else message.replaceChildren(`Pairing failed (HTTP ${status}). Try again, or check the daemon log.`);
}
