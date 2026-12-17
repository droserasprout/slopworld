// Draw the ridgeline at terminal-icon resolution, including a tiny shell prompt on the cabin.
(() => {
  const ctx = document.querySelector("canvas").getContext("2d");
  let seed = 41;
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  function block(color, x, y, w = 1, h = 1) {
    ctx.fillStyle = color;
    ctx.fillRect(Math.floor(x), Math.floor(y), w, h);
  }
  const night = "#16170e", light = "#ffe69a";
  block("#262c20", 0, 0, 200, 80);
  for (let i = 0; i < 85; i++) block(i % 4 ? "#777d55" : light, random()*200, random()*42);
  for (const [x,y] of [[48,13],[112,21],[166,9]]) {
    block("#bdbe7f",x-1,y,3);
    block("#bdbe7f",x,y-1,1,3);
  }
  for (let y = -12; y <= 12; y++) {
    const r = Math.round(Math.sqrt(150-y*y));
    block(light, 79-r, 27+y, 2*r+1);
  }
  for (let i = 0; i < 22; i++) block("#54573a",random()*200,28+random()*14,4+Math.floor(random()*22));
  function pine(color,x,y,h) {
    block(color,x,y-h,1,h);
    for (let i=2; i<h*.93; i++) {
      const r = Math.floor(i*.18 + random()*1.6 - (i%5===0 ? 2 : 0));
      if (r>0) block(color,x-r,y-h+i,2*r+1);
    }
  }
  function ridge(color, heights, trees) {
    for (let x=0; x<200; x++) {
      const n = Math.floor(x/20);
      const y = heights[n]+(heights[n+1]-heights[n])*(x%20)/20+random()*2;
      block(color,x,y,1,80);
      if (trees && random()<.35) pine(color,x,y+2,Math.floor(random()*trees)+4);
    }
  }
  ridge("#828551",[32,39,29,42,37,48,35,29,38,26,38],0);
  ridge("#555e39",[29,40,46,43,51,55,47,42,39,32,28],7);
  ridge("#343d25",[39,45,48,58,60,57,51,53,50,40,33],13);
  ridge(night,[46,55,60,67,69,65,60,60,54,55,44],9);
  for (const [x,h] of [[2,65],[17,56],[29,35],[42,38],[51,23],[104,18],[156,34],[171,45],[184,61],[199,49]]) pine(night,x,68,h);
  block(night,115,48,32,15);
  block(night,119,36,4,10);
  for (let i=0;i<14;i++) block(night,126-i,36+i,10+i*2);
  for (let i=0;i<5;i++) block(light,124+Math.min(i,4-i),49+i,2);
  block(light,130,53,5);
  block(light,140,49,3,5);
  for (let i=0;i<9;i++) block("#a5a36a",120+Math.sin(i)*2+i,34-i*2,2);
  for (let i=0;i<21;i++) block(i%3 ? "#a8ae59" : light, 34+random()*80,50+random()*22);
})();
