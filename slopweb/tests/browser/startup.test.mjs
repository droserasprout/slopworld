// Run the production loader against host/managed doubles; no engine or browser.
import test from 'node:test';
import assert from 'node:assert/strict';
import {startRuntime} from '../../runtime/wwwroot/main.js';
import {nativeWasmResource} from '../../runtime/wwwroot/native-wasm.js';
import {renderGui} from '../../runtime/wwwroot/gui.js';

async function start({published=false, query='', failAt='', incomplete=false, chunks=[Uint8Array.of(1)], assetHeaders=null, reports={},render=()=>{},warm=async()=>false}={}) {
  const calls=[];
  const result={textContent:''};
  const window={location:{href:'http://localhost/slopweb-demo/workspace.html'},__loading:{status(){},finish(){calls.push('finish');}}};
  const document={body:{classList:{add(){},remove(){}},prepend(){},style:{setProperty(){}}},
    documentElement:{style:{setProperty(){}}},querySelector:()=>result,getElementById:()=>result,
    createElement:()=>({})};
  const values={EntryReport:{loaded:true},EntryFrame:true,InitializeEco:true,
    WorkspaceFrame:[],WorkspaceUpdate:{commands:[]},WorkspaceFontSnapshot:{},GameSnapshot:{},WorkspaceState:{},...reports};
  const managed=new Proxy({}, {get(_,name){
    return (...args)=>{
      calls.push([name,...args]);
      if(name==='ConfigureCoreLanguage')return args[0]==='Loose' ? 'Loose' : '';
      if(name===failAt) throw new Error('injected '+name);
      if(name==='EntryFrame' || name==='InitializeEco') return values[name];
      if(name in values) return JSON.stringify(typeof values[name]==='function'?values[name](...args):values[name]);
      return 1;
    };
  }});
  const dotnet={
    withResourceLoader(loader){assert.equal(loader,nativeWasmResource);return this;},
    withDebugging(){return this;},
    async create(){
      calls.push('create');
      return {Module:{FS:{createDataFile:(...args)=>calls.push(['mount',...args])}},getAssemblyExports:async()=>({Probe:managed}),
        setModuleImports:(name, methods)=>calls.push([name, methods])};
    },
  };
  const fetch=async path=>{calls.push(['fetch',path]);return {ok:true,headers:new Headers(assetHeaders ?? {'x-slop-decoded-length':incomplete?'2':'1'}),
    arrayBuffer:async()=>new TextEncoder().encode(path).buffer,
    json:async()=>path==='./game/manifest.json'?[{file:'Game.dll'}]:path.endsWith('/files.json')?[['Loose/text.xml', './assets/locales/Loose/0'.length]]:[],
    text:async()=>'{}',
    // Reader-only body, as on browsers without async stream iteration.
    body:{getReader:()=>new ReadableStream({start(controller){
      for (const chunk of chunks) controller.enqueue(chunk);
      controller.close();
    }}).getReader()}};};
  const modules={
    './asset-archive.js':{openAssetArchive:async url=>({response:await fetch(url),stored:Promise.resolve()})},
    './gui.js':{renderGui:render},
    './workspace-diagnostics.js':{inspectWorkspaceCanvas:()=>{calls.push('readPixels');return {visiblePixels:10};}},
    './workspace.js':{startWorkspace(){calls.push('live');return {};}},
    './workspace-rasterizer.js':{installLocalRasterizer:async()=>{}},
    './font-delivery.js':{warmWorkspaceFonts:warm},
    './workspace-fonts.js':{installStartupFonts:async()=>{await warm();return "{}";},dynamicFonts:()=>async()=>{}}
  };
  // Keep host font catalogs empty and preferences disabled; exercise the actual
  // assembly, archive, Entry and presentation ordering without a browser.
  await startRuntime(dotnet,new URLSearchParams('localPreferences=off&width=1280&height=720&'+query),{
    fetch,window,document,published,loadModule:path=>modules[path],paint:async()=>{calls.push('paint');},
  });
  return {calls,result:window.__probeResult,message:result.textContent};
}

test('product startup enters the workspace without running compatibility or colony probes',async()=>{
  const {calls,result}=await start();
  assert.equal(result.error,undefined);
  const platform=calls.findIndex(c=>c[0]==='InstallPlatform');
  const likes=calls.findIndex(c=>c[0]==='jukebox-likes');
  assert.ok(likes>=0 && likes<platform);
  assert.equal(typeof calls[likes][1].write, 'function');
  assert.ok(platform>calls.findIndex(c=>c[0]==='LoadAssembly'));
  assert.ok(platform<calls.findIndex(c=>c[0]==='StartEntry'));
  assert.ok(calls.indexOf('live')>calls.findIndex(c=>c[0]==='InitializeEco'));
  assert.ok(calls.some(c=>c[0]==='WorkspaceFrame' && c[1]==='http://localhost/slopweb-demo/'));
  assert.equal(result.workspace.frames,1);
  assert.equal(calls.includes('readPixels'),false);
  assert.equal(calls.some(c=>c[0]==='EntryReport'),false);
  assert.equal(calls.some(c=>c[0]==='WorkspaceUpdate'),false);
  assert.deepEqual(calls.filter(c=>c[0]==='mount'),[['mount','/','Assets.zip',Uint8Array.of(1),true,false,true]]);
  for(const name of ['Run','Deep','Jobs','RequestPlay','LoadGame','SaveGame','GuiControlProbe'])
    assert.equal(calls.some(c=>c[0]===name),false,name);
});

test('mod dependencies load before the platform adapter resolves mod types',async()=>{
  for(const published of [false,true]) {
    const {calls,result}=await start({published});
    assert.equal(result.error,undefined);
    const installs=published
      ? calls.filter(c=>c[0]==='LoadPublishedAssembly').map(c=>c[1])
      : calls.filter(c=>c[0]==='LoadAssembly').map(c=>new TextDecoder().decode(c[1]).split('/').pop().replace(/\.dll$/,''));
    assert.deepEqual(installs,['Game','0Harmony','Google.Protobuf','Markdig','AngleSharp','Tomlyn','SlopWorld','Adapters']);
    const lastInstall=calls.findLastIndex(c=>c[0]===(published?'LoadPublishedAssembly':'LoadAssembly'));
    assert.ok(lastInstall<calls.findIndex(c=>c[0]==='InstallPlatform'));
  }
});

test('profile startup inspects the presented canvas once',async()=>{
  const {calls,result}=await start({query:'profile'});
  assert.equal(result.workspace.visiblePixels,10);
  assert.equal(calls.filter(c=>c[0]==='EntryReport').length,1);
  assert.equal(calls.filter(c=>c==='readPixels').length,1);
});

test('startup applies the initial upload before the font redraw and hands off immediately',async()=>{
  const previousDocument=globalThis.document,previousImageData=globalThis.ImageData;
  const context=new Proxy({}, {get:(_,method)=>{
    if(method==='getTransform')return ()=>({a:1,b:0,c:0,d:1,e:0,f:0});
    return ()=>{};
  }});
  const canvas=()=>({width:1280,height:720,getContext:()=>context});
  globalThis.document={createElement:canvas};
  globalThis.ImageData=class {};
  const target=canvas(),id=-127;
  const upload={kind:'image',value:{id,width:1,height:1,pixels:'/////w=='}};
  const draw={kind:'imageBatch',value:{id,color:[1,1,1,1],quads:[0,0,1,1,0,0,1,1]}};
  const emitted=[],rendered=[];
  let warmups=0;
  const packet=commands=>{emitted.push(commands);return commands;};
  try {
    const {calls,result}=await start({query:'nativeFonts',
      warm:async()=>++warmups===2,
      reports:{
        WorkspaceFrame:()=>packet([upload,draw]),
        WorkspaceUpdate:()=>({commands:packet([draw])})
      },
      // Use the real resource consumer so a lost upload reproduces the reported
      // Missing GUI image error, rather than just checking mocked call counts.
      render:(_canvas,commands)=>{renderGui(target,commands);rendered.push(commands);}
    });
    assert.equal(result.error,undefined);
    assert.ok(calls.includes('live'));
    assert.equal(result.workspace.frames,2);
    assert.equal(emitted.length,2);
    assert.deepEqual(rendered,emitted);
  } finally {
    renderGui(target,[{kind:'releaseImage',value:id}]);
    globalThis.document=previousDocument;globalThis.ImageData=previousImageData;
  }
});

for (const published of [false, true]) {
  const failAt = published ? 'LoadPublishedAssembly' : 'LoadAssembly';
  test(`${failAt} failure identifies the assembly before fetching the archive`, async () => {
    const {calls, message} = await start({published, failAt});
    assert.ok(message.includes(`Game.dll: Error: injected ${failAt}`));
    assert.equal(calls.some(call => call[1] === './assets/Eco.zip'), false);
  });
}

test('colony actions are rejected before creating a runtime',async()=>{
  for(const query of ['play','load','save']) {
    const {calls,result}=await start({query});
    assert.match(result.error,/cannot create or load a colony/);
    assert.equal(calls.includes('create'),false);
  }
});

test('archive chunks and synchronous startup stages admit painting before managed work',async()=>{
  const {calls,result}=await start({query:'nativeFonts',warm:async()=>true});
  assert.equal(result.error,undefined);
  for(const name of ['LoadAssembly','InstallCore','StartEntry','EntryFrame','InstallModContent','InitializeEco','WorkspaceFrame','WorkspaceUpdate']) {
    const indices=calls.flatMap((call,index)=>Array.isArray(call)&&call[0]===name?[index]:[]);
    assert.ok(indices.length>0,name);
    for(const index of indices)assert.equal(calls[index-1],'paint',name);
  }
});

test('incomplete archives abort upload before Entry and report failure',async()=>{
  const {calls,result,message}=await start({incomplete:true});
  assert.match(message,/Streaming assets\/Eco.zip\nError: Incomplete asset transfer: 1\/2/);
  assert.match(result.error,/Incomplete asset transfer/);
  assert.deepEqual(calls.filter(c=>c[0]==='mount'),[]);
  assert.equal(calls.some(c=>c[0]==='StartEntry'),false);
});

test('archive mounting preserves chunk order and rejects overflow before publication',async()=>{
  const chunks=[Uint8Array.of(0,255), Uint8Array.of(128)];
  const startWithLength=size=>start({chunks,assetHeaders:{'x-slop-decoded-length':String(size)}});
  const complete=await startWithLength(3);
  assert.deepEqual(complete.calls.filter(c=>c[0]==='mount'),
    [['mount','/','Assets.zip',Uint8Array.of(0,255,128),true,false,true]]);
  const short=await startWithLength(2);
  assert.match(short.result.error,/exceeds declared length/);
  assert.equal(short.calls.some(c=>c[0]==='mount' || c[0]==='StartEntry'),false);
});

test('compressed archives validate decoded size without a transport length',async()=>{
  for(const contentLength of [null,'20']) {
    const assetHeaders={'content-encoding':'gzip','x-slop-decoded-length':'1'};
    if(contentLength!==null)assetHeaders['content-length']=contentLength;
    const {calls,result}=await start({assetHeaders});
    assert.equal(result.error,undefined);
    assert.deepEqual(calls.filter(c=>c[0]==='mount'),[['mount','/','Assets.zip',Uint8Array.of(1),true,false,true]]);
  }
});

test('missing decoded archive size fails before allocating the browser file',async()=>{
  const {calls,result}=await start({assetHeaders:{'content-length':'1','content-encoding':'gzip'}});
  assert.match(result.error,/Incomplete asset transfer/);
  assert.equal(calls.some(c=>c[0]==='mount'),false);
});

test('failed workspace initialization releases Entry and never starts the live loop',async()=>{
  const {calls,result,message}=await start({failAt:'WorkspaceFrame'});
  assert.match(result.error,/injected WorkspaceFrame/);
  assert.equal(calls.filter(c=>c[0]==='StopEntry').length,1);
  assert.equal(calls.includes('live'),false);
  assert.match(message,/Workspace could not start/);
});

test('reported bootstrap, frame and mod failures stop startup and preserve the cause',async()=>{
  for (const name of ['StartEntry','EntryFrame','InitializeEco']) {
    const {calls,result,message}=await start({failAt:name});
    assert.match(result.error,new RegExp("injected " + name));
    assert.deepEqual(result.entry,{loaded:true});
    assert.match(message,/Workspace could not start/);
    assert.equal(calls.filter(c=>c[0]==='StopEntry').length,1);
    assert.equal(calls.filter(c=>c==='finish').length,1);
    assert.equal(calls.some(c=>c[0]==='WorkspaceFrame'),false);
    assert.equal(calls.includes('live'),false);
    if(name==='StartEntry') assert.equal(calls.some(c=>c[0]==='EntryFrame'),false);
    if(name==='EntryFrame') assert.equal(calls.filter(c=>c[0]==='EntryFrame').length,1);
  }
});

test('unavailable diagnostics preserve the startup error and release Entry',async()=>{
  const {calls,result}=await start({failAt:'StartEntry',reports:{EntryReport(){throw Error('snapshot unavailable');}}});
  assert.match(result.error,/injected StartEntry/);
  assert.match(result.entry.diagnosticError,/snapshot unavailable/);
  assert.equal(calls.filter(c=>c[0]==='StopEntry').length,1);
});

test('unfinished Entry loading fails visibly and releases the engine',async()=>{
  const {calls,result,message}=await start({reports:{EntryFrame:false}});
  assert.match(result.error,/Entry did not finish loading/);
  assert.equal(calls.some(c=>c[0]==='EnableLanguageMenu'),false);
  assert.match(message,/Workspace could not start/);
  assert.equal(calls.filter(c=>c[0]==='EntryFrame').length,5);
  assert.equal(calls.filter(c=>c[0]==='StopEntry').length,1);
  assert.equal(calls.filter(c=>c==='finish').length,1);
  assert.equal(calls.some(c=>c[0]==='InitializeEco'),false);
  assert.equal(calls.includes('live'),false);
});

test('published startup resolves game, adapters and mod dependencies without fetching raw DLLs',async()=>{
  const {calls,result}=await start({published:true});
  assert.equal(result.error,undefined);
  assert.deepEqual(calls.filter(c=>c[0]==='fetch' && c[1].endsWith('.dll')),[]);
});

test('selected Core locale installs before native Entry in both execution modes',async()=>{
  for(const published of [false,true]) {
    const {calls,result}=await start({published,query:'language=Loose'});
    assert.equal(result.error,undefined);
    const transfer=calls.findIndex(c=>c[0]==='fetch'&&c[1]==='./assets/locales/Loose/files.json');
    const install=calls.findIndex(c=>c[0]==='FinishCoreLanguage');
    assert.ok(calls.findIndex(c=>c[0]==='InstallCore')<transfer && transfer<install);
    assert.ok(install<calls.findIndex(c=>c[0]==='StartEntry'));
    assert.ok(calls.findLastIndex(c=>c[0]==='EntryFrame')<calls.findIndex(c=>c[0]==='EnableLanguageMenu'));
  }
});

test('Core preview downloads once when concurrent native draws ask for it',async()=>{
  const {calls}=await start();
  const requests=()=>calls.filter(c=>c[0]==='fetch' && c[1]==='./assets/core-preview.png');
  assert.equal(requests().length,0);
  const preview=calls.find(c=>c[0]==='core-preview')[1];
  preview.request();
  preview.request();
  await new Promise(setImmediate);
  assert.equal(requests().length,1);
  assert.equal(calls.filter(c=>c[0]==='InstallCorePreview').length,1);
});

test('startup marks each stage on the performance timeline with the WASM heap size',async()=>{
  performance.clearMarks();
  await start();
  const marks=performance.getEntriesByType('mark').filter(m=>m.name.startsWith('slopweb '));
  const names=marks.map(m=>m.name.slice('slopweb '.length));
  assert.equal(names[0],'Starting the .NET runtime');
  assert.ok(names.indexOf('Loading game assemblies')<names.indexOf('Entry frame 0'));
  assert.deepEqual(names.filter(n=>n.startsWith('Entry frame')),[0,1,2,3,4].map(f=>'Entry frame '+f));
  assert.equal(names.at(-1),'ready');
  // The double exposes no heap view, so marks keep an explicit null.
  assert.ok(marks.every(m=>m.detail.heap===null));
  performance.clearMarks();
});
