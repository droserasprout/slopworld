import {loadingHints} from './loading-quotes.js';

// Firefox interpreted startup trace, milliseconds between successive markers.
// The final stage uses the connected dev warm ready time, excluding the offline daemon timeout.
const durations=new Map([
  ['Starting the .NET runtime',720], ['Loading game assemblies',490],
  ['Streaming assets/Eco.zip',396], ['Installing mod assemblies and platform',341],
  ['Installing assets/Core.zip and language',450], ['Starting the game entry point',908],
  ['Entry frame 0',157], ['Entry frame 1',1339], ['Entry frame 2',13365],
  ['Entry frame 3',65], ['Entry frame 4',30], ['Installing mod/Content.zip',53],
  ['Initializing the workspace',469], ['Rendering the first workspace frame',2090],
]);
const total=[...durations.values()].reduce((sum,value)=>sum+value,0);
export function progressClock(now) {
  let ready=false,start=0, duration=durations.values().next().value, since=now();
  return {
    stage(name) {
      if(name==='ready'){ready=true;return;}
      let offset=0;
      for(const [stage,ms] of durations) {
        if(stage===name) {
          if(offset>start){start=offset;duration=ms;since=now();}
          return;
        }
        offset+=ms;
      }
    },
    percent:()=>ready ? 100 : Math.min(99,Math.floor(100*(start+Math.min(duration,Math.max(0,now()-since)))/total)),
  };
}

export function renderLoading(canvas,viewport,referenceAppearance,loadImage,report) {
  const context=canvas.getContext('2d');
  const cancel=new AbortController();
  const clock=progressClock(()=>performance.now());
  let atlas,logo,nextHint,hint='',nextHintAt=Infinity,last=-1;
  function paint(force=false) {
    const now=performance.now(),percent=clock.percent();
    if(now>=nextHintAt){hint=nextHint();nextHintAt=now+4000;force=true;}
    if(!force && percent===last)return;
    if(percent!==last)report('progress',String(percent));
    last=percent;
    const scale=viewport.uiScale,width=canvas.width/scale,height=canvas.height/scale;
    context.setTransform(scale,0,0,scale,0,0);
    context.fillStyle='#000';context.fillRect(0,0,width,height);
    const size=Math.min(64,width*.32,height*.30);
    const font=Math.min(16,width/14,height/8),advance=font/2;
    const gap=16,top=(height-size-gap-font)/2;
    if(logo)context.drawImage(logo,(width-size)/2,top,size,size);
    if(!atlas)return;
    function line(text,x,y) {
      for(const char of text) {
        const code=char.charCodeAt(0),slot=(code>=32 && code<=126 ? code : 63)-32;
        context.drawImage(atlas,(slot%16)*34+1,Math.floor(slot/16)*66+1,32,64,x,y,advance,font);
        x+=advance;
      }
    }
    const status='Loading '+percent+'%...';
    line(status,(width-status.length*advance)/2,top+size+gap);
    if(!hint)return;
    const padding=Math.min(12,width*.04),columns=Math.max(1,Math.floor((width-2*padding)/advance));
    const lines=[];
    let row='';
    for(const word of ('Hint: '+hint).split(/\s+/)) {
      if(row && row.length+1+word.length>columns){lines.push(row);row='';}
      row+=row ? ' '+word : word;
      while(row.length>columns){lines.push(row.slice(0,columns));row=row.slice(columns);}
    }
    if(row)lines.push(row);
    lines.forEach((text,i)=>line(text,padding,height-padding-(lines.length-i)*font));
  }
  const image=(path,install)=>loadImage(path,cancel.signal).then(value=>{
    if(cancel.signal.aborted){value.close?.();return;}
    install(value);paint(true);
  }).catch(()=>{});
  image('./mod/LoadingFont.png',value=>{atlas=value;});
  image('./favicon.png',value=>{logo=value;});
  const settings=referenceAppearance ? fetch('./assets/reference-appearance.json',{signal:cancel.signal})
    .then(r=>r.ok?r.json():null).catch(()=>null) : null;
  Promise.all([settings,fetch('./mod/loading-tips.txt',{signal:cancel.signal})
    .then(r=>r.ok?r.text():'')]).then(([prefs,source])=>{
    if(cancel.signal.aborted)return;
    nextHint=loadingHints(source,prefs?.grandmaMode);
    nextHintAt=0;paint(true);
  }).catch(()=>{});
  function resize(next){viewport=next;canvas.width=next.width;canvas.height=next.height;paint(true);}
  resize(viewport);
  const timer=setInterval(paint,100);
  return {resize,status(name){clock.stage(name);paint();},
    finish(){clearInterval(timer);cancel.abort();logo?.close?.();atlas?.close?.();}};
}
