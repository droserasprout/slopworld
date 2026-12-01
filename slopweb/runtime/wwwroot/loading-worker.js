// The transferred canvas presents directly from this worker while Mono occupies
// the window thread. No frame depends on a window callback or message round trip.
import {renderLoading} from './loading-renderer.js';

let renderer;
self.onmessage=({data})=>{
  switch(data.type) {
    case 'start':
      renderer=renderLoading(data.canvas,data.viewport,data.referenceAppearance,
        async (path,signal)=>{
          const response=await fetch(path,{signal});
          if(!response.ok)throw Error('Loading atlas unavailable');
          return createImageBitmap(await response.blob());
        },(key,value)=>self.postMessage({type:'report',key,value}));
      break;
    case 'resize': renderer.resize(data.viewport); break;
    case 'status': renderer.status(data.text); break;
  }
};
