const sessions = [
  ['lead', 'Claude', 'Working', 'hero'],
  ['docs', 'Codex', 'Idle', 'library'],
  ['tests', 'Pi', 'Working', 'board'],
  ['review', 'Codex', 'Working', 'git'],
  ['docs-links', 'Pi', 'Idle', 'card'],
  ['release', 'Claude', 'Down', 'preview'],
]
const scenes = {hero:'Terminals', board:'Board', card:'Task card', git:'Git diff', preview:'Sandbox', library:'Library'}
const get = id => document.getElementById(id)
const frame = document.querySelector('iframe')
const hint = get('hint').textContent
let selected = 0
let scene = 'hero'

function play(name) {
  scene = name
  get('hint').textContent = hint
  for (const button of get('scenes').children) button.setAttribute('aria-pressed',button.value === name)
  const folded = frame.clientWidth < 680 && ['hero','git'].includes(name)
  frame.contentWindow.location.replace('../../app/demo.html?scene=' + name + (folded ? '&sidebar=0' : ''))
}
frame.addEventListener('load', () => {
  const takeOver = event => {
    if (event.isTrusted) get('hint').textContent = 'You’re in control. Replay to restart this scene.'
  }
  for (const type of ['pointerdown','keydown']) frame.contentWindow.addEventListener(type,takeOver,true)
})
for (const [name,label] of Object.entries(scenes)) {
  const button = document.createElement('button')
  button.value = name
  button.textContent = label
  button.setAttribute('aria-pressed',name === scene)
  button.onclick = () => play(name)
  get('scenes').append(button)
}
function select(index) {
  selected = (index + sessions.length) % sessions.length
  const [name,agent,status,target] = sessions[selected]
  for (const [i,room] of Array.from(get('rooms').children).entries()) room.setAttribute('aria-pressed', i === selected)
  const link = get('session')
  link.className = status
  link.innerHTML = '<i></i>' + name + ' <b>/</b> ' + agent + ' <span>' + status + '</span> ↘'
  link.title = 'Open demo · ' + scenes[target]
  link.onclick = () => play(target)
}
sessions.forEach(([name,agent,status],index) => {
  const room = document.createElement('button')
  room.className = status
  room.title = [name,agent,status].join(' · ')
  room.setAttribute('aria-label',room.title)
  room.style.left = (106 + index%3*58)/352*100 + '%'
  room.style.top = (107 + Math.floor(index/3)*52)/260*100 + '%'
  room.innerHTML = '<i></i>'
  room.onclick = () => select(index)
  get('rooms').append(room)
})
select(0)
get('previous').onclick = () => select(selected-1)
get('next').onclick = () => select(selected+1)
get('replay').onclick = () => play(scene)
get('expand').onclick = () => {
  const expanded = document.body.classList.toggle('expanded')
  get('expand').setAttribute('aria-pressed',expanded)
  get('expand').setAttribute('aria-label',expanded ? 'Collapse demo' : 'Expand demo')
  if (!expanded) get('demo').scrollIntoView()
}
play('hero')
