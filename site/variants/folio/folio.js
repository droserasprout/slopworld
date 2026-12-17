const frame = document.querySelector('iframe');
const scenes = document.querySelectorAll('[data-scene]');
const statusLabel = document.querySelector('[role=status]');
const hint = document.querySelector('.hint');
const expand = document.querySelector('#expand');
const mobile = matchMedia('(max-width: 800px), (max-aspect-ratio: 4/5)');
const wordmark = document.querySelector('.name');

function orientName() {
  wordmark.setAttribute('viewBox', mobile.matches ? '0 0 510 100' : '0 0 100 510');
  wordmark.firstElementChild.setAttribute('transform',
    mobile.matches ? 'translate(0 78)' : 'translate(78 506) rotate(-90)');
}
orientName();
mobile.addEventListener('change', orientName);

function takeOver() {
  statusLabel.textContent = 'You’re in control';
  hint.hidden = true;
}

frame.addEventListener('load', () => {
  for (const event of ['pointerdown', 'keydown']) {
    frame.contentWindow.addEventListener(event, e => {
      if (e.isTrusted) takeOver();
    }, {capture: true, once: true});
  }
  frame.contentWindow.addEventListener('keydown', exitOnEscape);
});

function play(button) {
  for (const scene of scenes) scene.setAttribute('aria-pressed', scene === button);
  statusLabel.textContent = 'Demo playing';
  hint.hidden = false;
  const url = new URL(frame.src);
  url.searchParams.set('scene', button.dataset.scene);
  if (frame.clientWidth < 720) url.searchParams.set('sidebar', '0');
  frame.contentWindow.location.replace(url);
}

for (const scene of scenes) scene.addEventListener('click', () => play(scene));
document.querySelector('#replay').addEventListener('click', () => {
  play(document.querySelector('[data-scene][aria-pressed=true]'));
});
if (frame.clientWidth < 720) play(scenes[0]);

function toggleView() {
  const expanded = document.body.classList.toggle('expanded');
  expand.setAttribute('aria-pressed', expanded);
  expand.title = expanded ? 'Restore page' : 'Expand demo';
  expand.setAttribute('aria-label', expand.title);
  expand.querySelector('path').setAttribute('d', expanded
    ? 'M9 3v6H3m12-6v6h6m0 6h-6v6m-6 0v-6H3'
    : 'M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6');
}

function exitOnEscape(event) {
  if (event.key === 'Escape' && document.body.classList.contains('expanded')) toggleView();
}
expand.addEventListener('click', toggleView);
document.addEventListener('keydown', exitOnEscape);
