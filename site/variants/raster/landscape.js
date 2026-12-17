// Paint at workstation resolution, with ordered dithering between ink levels.
function landscape() {
  const canvas = document.querySelector('#wall');
  const mobile = innerWidth<=820;
  const unit = mobile ? 1.5 : 2;
  const w = canvas.width = Math.ceil(canvas.clientWidth/unit);
  const h = canvas.height = Math.ceil(canvas.clientHeight/unit);
  const ctx = canvas.getContext('2d');
  const intro = document.querySelector('article');
  const start = (intro.offsetTop+intro.offsetHeight)/unit;
  const horizon = Math.floor(mobile ? start+(.74*(document.querySelector('section').offsetTop/unit-start)) : Math.max(start+54,h*.83));
  const sunX = Math.floor(w*(mobile?.55:.19));
  const radius = Math.floor(Math.min(w*.105,(horizon-start)*.39,56));
  const sunY = Math.floor(horizon-radius*1.22);
  let seed = 94;
  const rand = () => (seed=seed*16807%2147483647)/2147483647;
  function rect(color,x,y,width=1,height=1) {
    ctx.fillStyle=color;
    ctx.fillRect(Math.floor(x),Math.floor(y),Math.ceil(width),Math.ceil(height));
  }
  const bayer = [0,8,2,10,12,4,14,6,3,11,1,9,15,7,13,5];
  const sky = ['#191d16','#232a20','#303a2c','#434f36','#616c42','#87904e','#b5ad5b'];
  const water = ['#212c25','#314437','#495838','#697442','#999447'];
  for(let y=0;y<h;y++) {
    const colors = y<horizon ? sky : water;
    const value = y<horizon ? 6*(y/horizon)**2.3 : 4*Math.exp((horizon-y)/29);
    const layer = Math.floor(value);
    rect(colors[layer],0,y,w);
    for(let x=0;x<w;x++) if(bayer[(y%4)*4+x%4] < (value-layer)*16 && colors[layer+1]) rect(colors[layer+1],x,y);
  }
  for(let i=0;i<w*.42;i++){
    const x=rand()*w,y=rand()*horizon*.82;
    rect('#a5a472',x,y);
    if(i%13===0){
      rect('#d6ceb2',x-1,y,3);
      rect('#d6ceb2',x,y-1,1,3);
    }
  }
  for(let dy=-radius;dy<=radius;dy++){
    const dx=Math.floor(Math.sqrt(radius**2-dy**2));
    if(dy>radius*.15 && dy%5===0) continue;
    rect(dy<0?'#f0df8d':'#e7cd69',sunX-dx,sunY+dy,2*dx+1);
  }
  for(let i=0;i<46;i++){
    const x=rand()*w,y=horizon*(.2+rand()*.74);
    for(let j=0;j<10;j++) rect(y<horizon*.6?'#404931':'#97994e',x+rand()*45,y+rand()*5,rand()*36);
  }
  function pine(x,base,size,ink) {
    rect(ink,x-1,base-size,2,size);
    for(let i=1;i<size*.93;i++){
      const spread=i*(.11+rand()*.105)*(1-(i%Math.max(3,Math.floor(size/9)))/size*4);
      const y=base-size+i;
      rect(ink,x-spread,y,1+2*spread);
      if(size>20) for(let j=0;j<spread;j++) rect(ink,x+(rand()-.5)*spread*2.5,y+rand()*3);
    }
  }
  for(let layer=0;layer<3;layer++){
    const ink=['#666f43','#424f35','#26372b'][layer];
    let noise=0;
    for(let x=0;x<w;x++){
      noise=noise*.94+rand()*2-1;
      const distance=Math.min(1,Math.abs(x-sunX)/(radius*2.8));
      const ridge=1.15+.38*Math.sin(x*.033+layer*3)+.18*Math.sin(x*.099+layer);
      const height=Math.max(1,Math.floor((distance+.19)*radius*ridge*(1.19-layer*.42)+noise));
      rect(ink,x,horizon-height,1,height);
      rect(ink,x,horizon,1,Math.max(1,height*.42-rand()*5));
      if(layer===2 && rand()<.5) pine(x,horizon-height+2,3+rand()*10,ink);
      if(layer<2) for(let i=0;i<height*.48;i++) if(rand()<.28) rect('#909149',x,horizon-height+i);
    }
  }
  for(let i=0;i<w*1.7;i++){
    const x=rand()*w,y=horizon+rand()*(h-horizon);
    rect(rand()<.5?'#374630':'#657043',x,y,rand()*13);
    if(i%4===0) rect(rand()<.5?'#dabe63':'#979949',sunX+(rand()-.5)*radius*2.2,y,rand()*radius*.5);
  }
  for(let layer=0;layer<2;layer++){
    const ink=layer?'#11190f':'#1b281b';
    for(let x=0;x<w;x++){
      const edge=Math.min(x,w-x);
      const base=h-(h-horizon)*(.25+.12*Math.sin(x*.025)-layer*.23)-Math.max(0,60-edge)*.8;
      rect(ink,x,base,1,h);
      if(rand()<.18) pine(x,base+3,(.3+rand())*(8+Math.max(0,75-edge)*1.8+Math.max(0,x-w*.28)*.15),ink);
    }
  }
  if(mobile) for(let x=0;x<w;x+=3) pine(x,horizon+60,12+rand()*32+Math.abs(x-sunX)*.45,'#172317');
}
new ResizeObserver(landscape).observe(document.body);
document.fonts.ready.then(landscape);
