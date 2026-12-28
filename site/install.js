// Copy beside the hero's install command. Without clipboard access it selects the command.
const copy = document.querySelector("#copy");
const command = document.querySelector(".command code");
let restore;
copy.onclick = async () => {
  try {
    await navigator.clipboard.writeText(command.textContent);
  } catch {
    getSelection().selectAllChildren(command);
    return;
  }
  copy.textContent = "Copied";
  clearTimeout(restore);
  restore = setTimeout(() => (copy.textContent = "Copy"), 2000);
};
