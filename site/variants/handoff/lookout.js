// A seeded, low-resolution forest so the skyline stays put between replays.
const ctx = document.querySelector("canvas").getContext("2d");
let seed = 42;
function random() {
  seed = seed * 16807 % 2147483647;
  return seed / 2147483647;
}
function rect(color, x, y, w = 1, h = 1) {
  ctx.fillStyle = color;
  ctx.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h));
}
function line(color, x, y, dx, dy) {
  const n = Math.max(Math.abs(dx), Math.abs(dy));
  for (let i = 0; i <= n; i++) rect(color, x + dx*i/n, y + dy*i/n);
}
const ink = "#16170e", light = "#f3dc83";
rect("#24291d", 0, 0, 240, 90);
for (let i = 0; i < 70; i++) rect("#808060", random()*240, random()*36);
for (const [x,y] of [[27,22],[92,11],[205,12],[144,29]]) {
  rect("#b6b576", x-1,y,3);
  rect(light, x,y-1,1,3);
}
for (let y = -17; y <= 17; y++) {
  const r = Math.round(Math.sqrt(300 - y*y));
  rect(light, 166-r,35+y,2*r+1);
}
for (let i = 0; i < 46; i++) rect("#555838",random()*240,32+random()*21,3+random()*24);

function pine(color, x, y, h) {
  rect(color,x,y-h,1,h+2);
  for (let i = 3; i < h; i++) {
    const w = Math.floor(i * (.12 + random()*.15));
    rect(color,x-w,y-h+i,w*2+1);
  }
}
function ridge(color, heights, trees) {
  for (let x = 0; x < 240; x++) {
    const t = x/20, i = Math.floor(t);
    const y = heights[i] + (heights[i+1]-heights[i])*(t-i) + random()*2;
    rect(color,x,y,1,90-y);
    if (trees && random() < .38) pine(color,x,y,random()*trees+3);
  }
}
ridge("#87894e",[45,49,44,54,48,39,48,41,47,43,34,42,39]);
ridge("#565f38",[43,47,55,51,59,54,58,51,56,49,49,44,41],3);
ridge("#383f26",[52,57,57,64,69,66,61,64,59,61,54,51,53],8);
ridge("#262d1b",[57,61,67,74,77,78,75,70,72,64,63,55,55],12);

// Lookout, antenna and a cable sagging between poles.
for (let x = 0; x < 120; x++) rect(ink,x,43 + 8*Math.abs(Math.sin((x-52)*Math.PI/66)));
for (const x of [52,118]) {
  rect(ink,x,40,1,33);
  rect(ink,x-2,42,5);
}
for (const dx of [-1,1]) {
  line(ink,61+dx*7,39,dx*4,30);
  line(ink,61+dx*6,39,dx*4,30);
  line(ink,61+dx*7,41,-dx*16,17);
  line(ink,61+dx*8,58,-dx*16,10);
}
rect(ink,48,38,27,3);
rect(ink,51,29,21,10);
rect(ink,48,28,27,2);
for (let i=0;i<5;i++) rect(ink,49+i*2,27-i,25-4*i);
for (let i=0;i<6;i++) rect(i===1?"#bf883f":light,53+3*i,31,2,4);
rect(ink,67,11,1,16);
rect(ink,64,17,7);
rect("#ff9e62",67,10,1,2);
ridge(ink,[63,65,64,65,73,79,83,85,84,80,76,70,69],8);
for (const [x,h] of [[3,50],[15,36],[31,29],[40,18],[85,21],[98,14],[183,12],[206,24],[215,32],[230,47],[238,33]]) pine(ink,x,78,h);
