import test from 'node:test';
import assert from 'node:assert/strict';
test('page transfers its visible canvas and retires the worker when the workspace is ready',async t=>{
  const {startLoading}=await import('../../runtime/wwwroot/loading.js');
  const surface={},messages=[];
  let instance, terminated=false, removed=false;
  const canvas={dataset:{},setAttribute(){},transferControlToOffscreen:()=>surface,remove(){removed=true;}};
  const view=new EventTarget();
  const document={body:{classList:{add(){},remove(){}},style:{setProperty(){}},prepend(){}},createElement:()=>canvas};
  const globals={window:view,document,requestAnimationFrame:cb=>setImmediate(cb),Worker:class{
    constructor(url,options){
      assert.ok(url.pathname.endsWith('/loading-worker.js'));
      assert.equal(options.type,'module');
      instance=this;
    }
    postMessage(message,transfer){messages.push({message,transfer});}
    terminate(){terminated=true;}
  }};
  for(const [name,value] of Object.entries(globals)){
    const previous=Object.getOwnPropertyDescriptor(globalThis,name);
    Object.defineProperty(globalThis,name,{value,configurable:true});
    t.after(()=>{if(previous)Object.defineProperty(globalThis,name,previous);else delete globalThis[name];});
  }
  const controller=await startLoading(new URLSearchParams());
  assert.equal(messages[0].message.canvas,surface);
  assert.deepEqual(messages[0].transfer,[surface]);
  controller.status('Loading assemblies');
  controller.finish();
  assert.equal(removed,true);
  assert.equal(terminated,true);
  assert.deepEqual(messages.map(m=>m.message.type),['start','status']);
});
