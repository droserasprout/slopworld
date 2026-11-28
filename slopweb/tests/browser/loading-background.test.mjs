import {test} from 'node:test';
import assert from 'node:assert/strict';
import {backgroundAnimation,loadBackground} from '../../runtime/wwwroot/loading-background.js';

test('workspace dimming shades the completed backdrop and leaves loading undimmed', async t => {
  const manifest = {
    cached: true, width: 100, height: 50, original:'frame', frames: ['frame'],
    animation: {onsetSeconds: 1, onset: 1, depths: 1, phases: 1, offsetX: 2, offsetY: 3},
  };
  let closed = 0, downloads = 0;
  t.mock.method(globalThis, 'fetch', async url => String(url).endsWith('manifest.json')
    ? {ok: true, json: async () => manifest} : {ok: true, blob: async () => {downloads++;return 'frame';}});
  const location = Object.getOwnPropertyDescriptor(globalThis, 'location');
  const bitmap = Object.getOwnPropertyDescriptor(globalThis, 'createImageBitmap');
  Object.defineProperty(globalThis, 'location', {configurable: true, value: {href: 'http://localhost/'}});
  Object.defineProperty(globalThis, 'createImageBitmap', {
    configurable: true, value: async () => ({close: () => closed++}),
  });
  t.after(() => {
    for (const [key, descriptor] of [['location', location], ['createImageBitmap', bitmap]]) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else delete globalThis[key];
    }
  });
  const background = await loadBackground(new AbortController().signal);
  let calls = [], previous;
  const context = {
    globalAlpha: .7, fillStyle: '#abc',
    save() { previous = [this.globalAlpha, this.fillStyle]; },
    restore() { [this.globalAlpha, this.fillStyle] = previous; },
    drawImage() { calls.push(['frame', this.globalAlpha]); },
    fillRect(...rect) { calls.push(['shade', this.globalAlpha, this.fillStyle, ...rect]); },
  };
  background.draw(context, 200, 100);
  assert.deepEqual(calls, [['frame', 1], ['frame', .5]]);
  for (const dim of [0, .3, .65, .8]) {
    calls = [];
    background.draw(context, 200, 100, dim);
    assert.deepEqual(calls, [
      ['frame', 1], ['frame', .5],
      ...(dim ? [['shade', dim, '#000', 0, 0, 200, 100]] : []),
    ]);
    assert.equal(context.globalAlpha, .7);
    assert.equal(context.fillStyle, '#abc');
  }
  background.dispose();
  assert.equal(downloads, 1);
  assert.equal(closed, 2);
});

test('original background publishes before frame decoding and survives an unavailable cache', async t => {
  const manifest = {original:'original.png',width:100,height:50,cached:false};
  const closed=[];
  t.mock.method(globalThis,'fetch',async url=>String(url).endsWith('manifest.json')
    ? {ok:true,json:async()=>manifest} : {ok:true,blob:async()=>String(url)});
  const location=Object.getOwnPropertyDescriptor(globalThis,'location');
  const bitmap=Object.getOwnPropertyDescriptor(globalThis,'createImageBitmap');
  Object.defineProperty(globalThis,'location',{configurable:true,value:{href:'http://localhost/'}});
  Object.defineProperty(globalThis,'createImageBitmap',{configurable:true,value:async name=>({name,close(){closed.push(name);}})});
  t.after(()=>{
    for(const [key,value] of [['location',location],['createImageBitmap',bitmap]])
      if(value)Object.defineProperty(globalThis,key,value);else delete globalThis[key];
  });
  let original;
  const animation=await loadBackground(new AbortController().signal,value=>{original=value;});
  assert.equal(animation,null);
  const draws=[];
  original.draw({drawImage:(...args)=>draws.push(args)},100,100);
  assert.deepEqual(draws[0].slice(1),[-50,0,200,100]);
  assert.equal(closed.length,0);
  original.dispose();
  assert.equal(closed.length,1);
});

test('slow delivery plays the intro forward once and animates only decoded loop phases',()=>{
  const tuning={onset:4,onsetSeconds:1,depths:3,phases:4,phaseSeconds:.1,step:.3,gapMax:8,pull:0,jitter:0};
  const select=backgroundAnimation(tuning,()=>0);
  const frame=(time,count)=>select(time,count).current;
  assert.deepEqual([0,.5,.8,1,2,3].map(t=>frame(t,2)),[0,1,1,1,1,1]);
  assert.equal(frame(3.1,3),2);
  assert.equal(frame(3.2,4),3);
  assert.equal(frame(3.3,5),4);
  const partial=[3.5,3.7,3.9,4.1].map(t=>frame(t,6));
  assert.deepEqual([...new Set(partial)].sort(),[4,5]);
  for(let count=7;count<=16;count++){
    const index=frame(5+count,count);
    assert.ok(index>=4 && index<count);
  }
  assert.ok(frame(25,16)>=8,'Full playback resumes the native selected depth');
});

test('loop depths fetch only the selected JPEGs and release replaced bitmaps', async t => {
  const {backgroundPlayer}=await import('../../runtime/wwwroot/loading-background.js');
  const manifest={frames:['intro','base','middle','deep'],animation:{
    onset:1,onsetSeconds:1,phases:1,depths:3,step:1,gapMax:10,pull:0,jitter:0,
  }};
  const fetched=[],closed=[];
  const location=Object.getOwnPropertyDescriptor(globalThis,'location');
  const bitmap=Object.getOwnPropertyDescriptor(globalThis,'createImageBitmap');
  Object.defineProperty(globalThis,'location',{configurable:true,value:new URL('http://localhost/dev/')});
  Object.defineProperty(globalThis,'createImageBitmap',{configurable:true,
    value:async name=>({close:()=>closed.push(name)})});
  t.after(()=>{
    for(const [key,value] of [['location',location],['createImageBitmap',bitmap]])
      if(value)Object.defineProperty(globalThis,key,value);else delete globalThis[key];
  });
  t.mock.method(globalThis,'fetch',async url=>{
    fetched.push(url.pathname);
    return {ok:true,blob:async()=>url.pathname};
  });
  const state={depth:.5,phase:0,walkAt:0,phaseAt:0,current:null,previous:null};
  const player=backgroundPlayer(manifest,[{close(){}},{close(){}}],state);
  player.advance(0);
  assert.deepEqual(fetched,[]);
  player.advance(1);
  player.advance(1);
  await new Promise(setImmediate);
  state.depth=1;
  player.advance(2);
  await new Promise(setImmediate);
  assert.deepEqual(fetched,['/dev/assets/background/middle','/dev/assets/background/deep']);
  assert.deepEqual(closed,[fetched[0]]);
  player.dispose();
  assert.deepEqual(closed,fetched);
});
