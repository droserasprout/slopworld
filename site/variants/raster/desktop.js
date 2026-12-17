const $ = selector => document.querySelector(selector);
function updateTime() {
  $('time').textContent = new Date().toTimeString().slice(0, 5);
}
updateTime();
setInterval(updateTime, 10000);

// Nine-row bitmap lettering
const letters = [
  [30,51,48,30,3,51,30], [6,6,6,6,6,6,3],
  [0,0,30,51,51,51,30], [0,0,62,51,51,51,62,48,48],
  [99,99,99,107,127,119,99], [0,0,30,51,51,51,30],
  [0,0,55,59,48,48,48], [6,6,6,6,6,6,3], [3,3,31,51,51,51,31]
];
let pixels = '';
let x = 0;
for (const rows of letters) {
  const width = Math.ceil(Math.log2(Math.max(...rows)+1));
  rows.forEach((bits,y) => {
    for (let i=0;i<width;i++) if (bits & (1<<i)) pixels += 'M'+(x+width-i-1)+' '+y+'h1v1h-1z';
  });
  x += width+1;
}
$('h1').insertAdjacentHTML('beforeend', '<svg aria-hidden="true" viewBox="0 0 '+(x+6)+' 9"><path d="'+pixels+'M'+x+' 6h6v1h-6z"/></svg>');

const scenes = [
  ['hero','Workspace', '#a3bf70', 'M2 3h20v14H2zM9 17h6v3h3v2H6v-2h3z', '<path fill="#21271b" d="M4 5h16v10H4z"/><path d="M6 7h2v2H6zm2 2h2v2H8zm-2 2h2v2H6zm5 0h5v2h-5z"/>'],
  ['board','Board','#dcc465','M2 4h20v16H2z','<path fill="#393829" d="M4 8h16v10H4z"/><path d="M5 9h4v6H5zM10 9h4v4h-4zM15 9h4v8h-4z"/>'],
  ['card','Tasks','#d6ceb2','M5 3h14v19H5z','<path fill="#857a63" d="M9 1h6v4H9zM8 8h8v2H8zm0 4h8v2H8zm0 4h5v2H8z"/>'],
  ['git','Git','#8abfaa','M4 2h6v6H8v5h6v-2h2V8h-2V2h6v6h-2v5h-2v2H8v1h2v6H4v-6h2V8H4z','<path fill="#303226" d="M6 4h2v2H6zm10 0h2v2h-2zM6 18h2v2H6z"/>'],
  ['preview','Agents','#85afc7','M3 7h8V4h-1V1h4v3h-1v3h8v4h2v6h-2v3H3v-3H1v-6h2z','<path fill="#21271b" d="M5 10h14v6H5zm3 7h8v2H8z"/><path d="M7 11h3v4H7zm7 0h3v4h-3z"/>'],
  ['library','Library','#bc96b8','M2 4h5v17H2zm6-2h5v19H8zm6 4h5v4h1v4h1v4h1v3h-5v-3h-1v-4h-1v-4h-1z','<path fill="#514054" d="M2 7h5v2H2zm6-2h5v2H8zm7 5h5v2h-5zM2 17h11v2H2z"/>']
];
const client = $('#client');
const screenBox = $('.screen');
const frame = $('iframe');
const statusLine = $('[role=status]');
function fit() {
  const {width,height} = screenBox.getBoundingClientRect();
  const scale = client.classList.contains("large") ? 1 : Math.min(1,width/(width<700 ? 890 : 1080),height/590);
  frame.style.width = Math.ceil(width/scale)+'px';
  frame.style.height = Math.ceil(height/scale)+'px';
  frame.style.transform = 'scale('+scale+')';
}
new ResizeObserver(fit).observe(screenBox);
fit();

let current = 'hero';
function openScene(id) {
  current = id;
  $('#name').textContent = scenes.find(scene=>scene[0]===id)[1];
  for (const icon of $('nav').children) icon.setAttribute('aria-pressed',icon.dataset.id===id);
  statusLine.classList.remove('active');
  statusLine.textContent = 'Click to take over';
  frame.contentWindow.location.replace('../../app/demo.html?scene='+id);
}
for (const [id,label,color,outline,detail] of scenes) {
  const icon = document.createElement('button');
  icon.dataset.id = id;
  icon.setAttribute('aria-pressed',id===current);
  icon.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24" shape-rendering="crispEdges" fill="'+color+'"><path stroke="#14150a" stroke-width="2" paint-order="stroke" d="'+outline+'"/>'+detail+'</svg><span>'+label+'</span>';
  icon.onclick = () => {
    openScene(id);
    client.scrollIntoView({block:'nearest'});
  };
  $('nav').append(icon);
}
frame.onload = () => {
  function takeOver(event) {
    if (!event.isTrusted) return;
    statusLine.classList.add('active');
    statusLine.textContent = 'You’re in control';
  }
  for (const type of ['pointerdown','keydown']) frame.contentWindow.addEventListener(type,takeOver,true);
  frame.contentWindow.addEventListener('keydown',escapeDemo);
};
$('#replay').onclick = () => openScene(current);
function toggleSize() {
  const expanded = client.classList.toggle('large');
  for (const area of document.querySelectorAll("header,article,nav")) area.inert = expanded;
  const button = $('#expand');
  button.title = expanded ? 'Restore demo' : 'Expand demo';
  button.setAttribute('aria-label',button.title);
}
function escapeDemo(event) {
  if (event.key==='Escape' && client.classList.contains('large')) toggleSize();
}
$('#expand').onclick = toggleSize;
addEventListener('keydown',escapeDemo);
