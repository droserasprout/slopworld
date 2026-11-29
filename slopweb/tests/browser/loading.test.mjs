import test from 'node:test';
import assert from 'node:assert/strict';
import {progressClock} from '../../runtime/wwwroot/loading-renderer.js';

test('estimated progress waits at each measured boundary and reserves completion for ready',()=>{
  let now=0;
  const clock=progressClock(()=>now);
  assert.equal(clock.percent(),0);
  clock.stage('Entry frame 2');
  const start=clock.percent();
  now+=6000;
  assert.ok(clock.percent()>start+20);
  now+=60000;
  const end=clock.percent();
  clock.stage('Entry frame 3');
  assert.equal(clock.percent(),end);
  clock.stage('Rendering the first workspace frame');
  now+=60000;
  assert.equal(clock.percent(),99);
  clock.stage('ready');
  assert.equal(clock.percent(),100);
});

test('each build advances smoothly through its own measured stage durations',()=>{
  for(const [aot,steps] of [[false,[['Entry frame 1',920],['Entry frame 2',8590]]],[true,[['Entry frame 1',415],['Entry frame 2',3350]]]]) {
    let now=0;
    const clock=progressClock(()=>now,aot);
    for(const [stage,ms] of steps) {
      clock.stage(stage);
      now+=ms;
    }
    const before=clock.percent();
    clock.stage('Entry frame 3');
    assert.ok(clock.percent()-before<=1,`${aot ? 'AOT' : 'interpreted'} jumps from ${before}%`);
  }
});

test('renderer centers progress, rotates bottom-left hints at four seconds and requests only loading artwork',async t=>{
  const {renderLoading}=await import('../../runtime/wwwroot/loading-renderer.js');
  let now=0,tick;
  t.mock.method(performance,'now',()=>now);
  t.mock.method(globalThis,'setInterval',fn=>{tick=fn;return 123;});
  t.mock.method(globalThis,'clearInterval',()=>{tick=null;});
  t.mock.method(globalThis,'fetch',async()=>new Response('one\ntwo'));
  const rows=new Map(),images=[];
  let logoBounds;
  const context={setTransform(){},fillRect(){rows.clear();},drawImage(image,sx,sy,w,h,x,y){
    if(image.path==='./favicon.png'){logoBounds=[sx,sy,w,h];return;}
    const row=rows.get(y)??{x,text:''};
    row.text+=String.fromCharCode(32+(sx-1)/34+16*(sy-1)/66);
    rows.set(y,row);
  }};
  const view=renderLoading({getContext:()=>context},{width:800,height:600,uiScale:1},false,
    async path=>{images.push(path);return {path};},()=>{});
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(images,['./mod/LoadingFont.png','./favicon.png']);
  assert.deepEqual(logoBounds,[368,252,64,64]);
  assert.deepEqual(rows.get(332),{x:348,text:'Loading 0%...'});
  const hint=()=>rows.get(572);
  const first=hint().text;
  assert.match(first,/^Hint: (one|two)$/);
  assert.equal(hint().x,12);
  now=3999;tick();assert.equal(hint().text,first);
  now=4000;tick();assert.notEqual(hint().text,first);
  view.finish();assert.equal(tick,null);
});
