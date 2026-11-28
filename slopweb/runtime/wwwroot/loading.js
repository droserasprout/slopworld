// The page owns the loading canvas element; its renderer owns the pixels.
import {workspaceViewport} from './workspace-viewport.js';
import {renderLoading} from './loading-renderer.js';
function pageRenderer(canvas,viewport,referenceAppearance) {
  return renderLoading(canvas,viewport,referenceAppearance,async path=>{
    const image=new Image();
    image.src=path;await image.decode();return image;
  },(key,value)=>canvas.setAttribute('aria-label','Loading '+value+'%...'));
}

function workerRenderer(canvas,viewport,referenceAppearance,onFailure) {
  const worker=new Worker(new URL('./loading-worker.js',import.meta.url),{type:'module'});
  worker.onmessage=({data})=>canvas.setAttribute('aria-label','Loading '+data.value+'%...');
  worker.onerror=()=>{worker.terminate();onFailure();};
  try {
    const surface=canvas.transferControlToOffscreen();
    worker.postMessage({type:'start',canvas:surface,viewport,referenceAppearance},[surface]);
  } catch(error) {
    worker.terminate();throw error;
  }
  return {
    resize:viewport=>worker.postMessage({type:'resize',viewport}),
    status:text=>worker.postMessage({type:'status',text}),
    finish() {worker.terminate();},
  };
}

export async function startLoading(parameters) {
  let viewport=workspaceViewport(parameters);
  const referenceAppearance=parameters.has('referenceAppearance');
  document.title='SlopWorld';
  document.body.classList.add('workspace-app','loading');
  const setAspect=()=>document.body.style.setProperty('--workspace-aspect',viewport.width/viewport.height);
  setAspect();
  let message='Starting the .NET runtime',finished=false,renderer;
  function makeCanvas() {
    const canvas=document.createElement('canvas');
    canvas.id='loading-screen';
    canvas.width=viewport.width;canvas.height=viewport.height;
    canvas.setAttribute('aria-label','Loading 0%...');
    canvas.setAttribute('role','img');
    document.body.prepend(canvas);
    return canvas;
  }
  let canvas=makeCanvas();
  const fallback=()=>{
    if(finished)return;
    // A transferred canvas cannot acquire a context on the window thread.
    canvas.remove();canvas=makeCanvas();
    renderer=pageRenderer(canvas,viewport,referenceAppearance);
    renderer.status(message);
  };
  if(typeof Worker==='function' && canvas.transferControlToOffscreen) {
    try {renderer=workerRenderer(canvas,viewport,referenceAppearance,fallback);}
    catch {fallback();}
  } else renderer=pageRenderer(canvas,viewport,referenceAppearance);
  const resize=()=>{
    viewport=workspaceViewport(parameters);setAspect();renderer.resize(viewport);
  };
  if(parameters.has('responsive'))window.addEventListener('resize',resize);
  // Admit a paint before importing WASM; hidden tabs may suspend RAF.
  await new Promise(resolve=>{
    const timer=setTimeout(resolve,100);
    requestAnimationFrame(()=>requestAnimationFrame(()=>{clearTimeout(timer);resolve();}));
  });
  return {
    status(text) {message=text;renderer.status(text);},
    finish() {
      finished=true;window.removeEventListener('resize',resize);
      renderer.finish();canvas.remove();document.body.classList.remove('loading');
    },
  };
}
