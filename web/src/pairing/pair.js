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
    } else if (response.status === 409)
      message.textContent = "Too many browsers are paired. Revoke one with slopctl web revoke, then try again.";
    else message.textContent = "Pairing failed. Check the code or generate a new one.";
  } catch {
    message.textContent = "Could not reach the daemon. Try again.";
  } finally {
    button.disabled = false;
  }
});
