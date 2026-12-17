// Draw at native pixel resolution. Keep the skyline fixed across visits.
const ctx = document.querySelector('canvas').getContext('2d')
let seed = 47
function rand(n) {
  seed = (Math.imul(1664525,seed) + 1013904223) >>> 0
  return Math.floor(seed / 4294967296 * n)
}
function rect(x,y,w,h,c) {
  ctx.fillStyle = c
  ctx.fillRect(Math.round(x),Math.round(y),w,h)
}
function disc(x,y,r,c) {
  for (let row=-r;row<=r;row++) {
    const d = Math.round(Math.sqrt(r*r-row*row))
    rect(x-d,y+row,2*d+1,1,c)
  }
}
function glow(x,y,r,c) {
  const g = ctx.createRadialGradient(x,y,0,x,y,r)
  g.addColorStop(0,c)
  g.addColorStop(1,'transparent')
  rect(x-r,y-r,r*2,r*2,g)
}
function line(x,y,x2,y2,c,sag=0) {
  const n = Math.max(Math.abs(x2-x),Math.abs(y2-y))
  for(let i=0;i<=n;i++){
    const t = i/n
    rect(x+(x2-x)*t,y+(y2-y)*t+4*sag*t*(1-t),1,1,c)
  }
}
const shade='#13160f', ink='#0e110c', rim='#777c50'
const sky = ctx.createLinearGradient(0,0,0,210)
sky.addColorStop(0,'#16170e')
sky.addColorStop(.42,'#323c2a')
sky.addColorStop(.78,'#777a46')
sky.addColorStop(1,'#343e28')
rect(0,0,352,260,sky)
for(let i=0;i<175;i++){
  const x=rand(352),y=rand(132)
  rect(x,y,1,1,['#787e55','#b7b785','#51563a'][rand(3)])
  if(i%15===1){
    rect(x-1,y,3,1,'#b9b875')
    rect(x,y-1,1,3,'#c9c780')
    rect(x,y,1,1,'#ffffcf')
  }
}
glow(269,43,66,'#dade7060')
disc(269,43,18,'#fff2ac')
disc(269,43,17,'#f7e89e')
for(let i=0;i<29;i++){
  const x=rand(30)-15,y=rand(30)-15
  if(x*x+y*y<220) disc(269+x,43+y,rand(3),'#e8db90')
}
for (const [x,y,len] of [[232,60,59],[282,51,72],[46,75,76],[109,43,52],[0,105,113],[220,85,125]]) {
  rect(x,y,len,1,'#94945c')
  for(let i=0;i<20;i++) {
    const h=rand(6)
    rect(x+rand(len-14),y-h,rand(14)+2,h,'#676f4255')
  }
}
function skyline(base,paint,light){
  for(let x=0;x<352;){
    const w=rand(23)+9,y=base+rand(48)
    rect(x,y,w,240-y,paint)
    rect(x+2,y-4,w-5,5,paint)
    if(rand(2)){
      rect(x+4,y-17,1,15,paint)
      rect(x+4,y-17,1,1,'#e78762')
    }
    for(let a=x+2;a<x+w-2;a+=4)
      for(let b=y+3;b<215;b+=6)
        if(rand(3)===0)rect(a,b,2,3,rand(5)?light:'#c8ae61')
    x+=w+rand(6)
  }
}
skyline(88,'#444e32','#81804a')
skyline(122,'#2c3524','#736a3e')
skyline(153,'#1c2419','#5d6237')
// Utility cables, antenna and a water tank on the roof.
for(const v of [7,12,14]) {
  line(0,80+v,145,71,shade,v*2)
  line(235,80,359,55+v,shade,v+4)
}
rect(63,87,3,148,shade)
for(const y of [91,99]) {
  rect(54,y,21,2,shade)
  for(let x=55;x<75;x+=5)rect(x,y-2,2,3,shade)
}
rect(131,51,2,44,ink)
rect(130,49,3,2,'#ec8062')
glow(131,49,8,'#ff895e61')
for(let j=0;j<3;j++)rect(121+j*2,59+j*5,22-j*4,1,ink)
rect(145,79,28,16,shade)
rect(143,78,31,2,rim)
for(let i=0;i<6;i++)rect(149+i*3,83,2,7,'#323827')
for(let x=204;x<240;x+=29)rect(x,75,3,20,ink)
line(205,78,232,93,ink)
line(205,93,232,78,ink)
rect(201,54,36,25,shade)
for(let x=202;x<237;x+=3)rect(x,55,2,23,x>224?'#535637':'#2f3524')
for(let y=0;y<10;y++)rect(199+y*2,55-y,40-4*y,1,'#242919')
line(219,45,240,55,'#989559')
for(const y of [55,62,74,79])rect(200,y,38,2,ink)
for(let y=69;y<=93;y+=4)rect(238,y,7,1,shade)
rect(244,69,1,25,shade)
rect(238,69,1,25,shade)
// Brickwork, lintels and drain pipes.
rect(94,94,194,166,shade)
rect(99,98,184,162,'#353827')
for(let y=99;y<260;y+=3)
  for(let x=99+y%2*4;x<278;x+=8)
    rect(x,y,7,2,['#3f402b','#48462e','#292e21','#383c26'][rand(4)])
for(const y of [94,149,201,247]){
  rect(90,y,202,7,ink)
  rect(89,y-1,204,2,rim)
  rect(91,y+1,200,3,'#434932')
}
for(const x of [96,282]){
  rect(x,101,2,155,'#57583a')
  for(let y=107;y<254;y+=18)rect(x-1,y,4,2,ink)
}
function office(n,light,wall,shadow,screen){
  ctx.save()
  ctx.translate(106+n%3*58,107+Math.floor(n/3)*52)
  rect(-3,-3,56,45,ink)
  rect(-2,-2,54,43,'#6b6744')
  rect(-1,-1,52,41,ink)
  rect(0,0,50,39,wall)
  rect(0,0,50,5,shadow)
  for(let j=0;j<4;j++)rect(0,j*2,50,1,shadow)
  rect(2,9,14,19,light)
  rect(8,9,1,19,shadow)
  rect(2,16,14,1,shadow)
  rect(30,13,20,2,shadow)
  for(let j=0;j<8;j++)rect(31+j*2,8+rand(3),2,5,j%3?shadow:light)
  rect(21,0,1,8,shade)
  rect(19,7,5,2,shade)
  rect(17,9,9,2,shade)
  rect(18,11,7,1,'#fffbbb')
  glow(21,13,17,light)
  rect(0,32,50,7,shadow)
  if(n%2) ctx.transform(-1,0,0,1,50,0)
  rect(4,29,42,2,ink)
  rect(6,31,3,8,ink)
  rect(39,31,3,8,ink)
  // Monitor, code and mug.
  rect(10,17,15,11,ink)
  rect(11,18,13,9,'#283323')
  for(let i=0;i<4;i++)rect(12+i%2*2,19+i*2,rand(6)+3,1,i===1?light:screen)
  rect(16,28,3,1,ink)
  rect(25,26,3,3,light)
  // A different little terminal bot on each floor.
  rect(31,26,8,10,shade)
  rect(28,28,9,2,shade)
  rect(29,18,12,9,ink)
  rect(28,20,14,5,ink)
  rect(29,20,9,5,screen)
  rect(30,21,7,3,shade)
  for(const x of [31,35])rect(x,22,1,n===5?1:2,screen)
  if(n===1||n===4){
    rect(29,16,3,3,shade)
    rect(38,16,3,3,shade)
  } else {
    rect(35,15,1,4,ink)
    rect(34,14,3,2,screen)
  }
  rect(36,29,6,7,ink)
  rect(32,35,9,2,ink)
  rect(35,36,2,3,ink)
  for(const x of [4,46]){
    rect(x-2,32,5,7,shade)
    rect(x,24,1,9,shade)
    for(let j=0;j<6;j++){
      const y=rand(8)+23
      rect(x-3+rand(4),y,3,2,shade)
    }
  }
  ctx.restore()
}
office(0,'#ffdf82','#d69a4d','#935735','#bde88c')
office(1,'#c0e0b0','#6fa28c','#43695e','#b9f6dc')
office(2,'#ffdb8a','#d49055','#8f513a','#fff6b3')
office(3,'#bad59a','#879959','#565d39','#f5ee95')
office(4,'#f7c571','#c07845','#804735','#ffcfa5')
office(5,'#abb5ab','#657e83','#404958','#c4dfef')
// Trees frame the ground floor.
for(let layer=0;layer<3;layer++){
  for(let x=0;x<365;x+=3){
    const y=235+layer*10-42*Math.min(1,Math.abs(x-191)/153)**4-rand(11)
    const c=['#303b22','#1d2717',shade][layer]
    rect(x,y,7,260-y,c)
    disc(x,y,rand(9)+4,c)
    for(let j=0;j<14;j++)rect(x+rand(12)-6,y-rand(10),2,2,rand(4)?c:'#525b324d')
  }
}
