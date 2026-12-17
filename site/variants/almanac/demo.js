const captions = {
  hero: document.querySelector('#caption').textContent,
  board: 'Follow tasks from the backlog to review. Each card shows which agent has the work and where it stands.',
  card: 'Open a task to read the checklist, comments and history before you pick up where an agent left off.',
  git: 'Read the diff, stage the files you want and commit from the same workspace where your agents run.',
};

const frame = document.querySelector('.frame');
const viewport = document.querySelector('.viewport');
const client = document.querySelector('iframe');
const hint = document.querySelector('[role=status]');
const chapters = document.querySelectorAll('[data-scene]');
const expand = document.querySelector('#expand');
let scene = 'hero';

function fit() {
  const { clientWidth: width, clientHeight: height } = viewport;
  const narrow = width < 650;
  const minimum = narrow ? ({ board: 570, card: 480 }[scene] ?? 420) : 1120;
  const scale = Math.min(1, width / minimum);
  client.style.width = Math.ceil(width / scale) + 'px';
  client.style.height = Math.ceil(height / scale) + 'px';
  client.style.transform = 'scale(' + scale + ')';
}
new ResizeObserver(fit).observe(viewport);

function replay() {
  hint.textContent = 'Click inside to take control';
  client.src = '../../app/demo.html?scene=' + scene + (viewport.clientWidth < 650 ? '&sidebar=0' : '');
  fit();
}

for (const button of chapters) {
  button.addEventListener('click', () => {
    scene = button.dataset.scene;
    for (const item of chapters) item.setAttribute('aria-pressed', item === button);
    document.querySelector('#caption').textContent = captions[scene];
    replay();
  });
}

function toggleSize() {
  const expanded = frame.classList.toggle('expanded');
  expand.setAttribute('aria-pressed', expanded);
  expand.setAttribute('aria-label', expanded ? 'Restore demo' : 'Expand demo');
  document.querySelectorAll('header, .chapters, footer').forEach(el => el.inert = expanded);
}

function escapeDemo(event) {
  if (event.key === 'Escape' && frame.classList.contains('expanded')) toggleSize();
}

document.querySelector('#replay').addEventListener('click', replay);
expand.addEventListener('click', toggleSize);
window.addEventListener('keydown', escapeDemo);

// The client handles takeover itself. Reflect trusted input in the surrounding toolbar.
client.addEventListener('load', () => {
  const win = client.contentWindow;
  win.addEventListener('keydown', escapeDemo, true);
  for (const type of ['pointerdown', 'keydown']) {
    win.addEventListener(type, event => {
      if (event.isTrusted) hint.textContent = 'You’re in control';
    }, true);
  }
});
if (viewport.clientWidth < 650) replay();
