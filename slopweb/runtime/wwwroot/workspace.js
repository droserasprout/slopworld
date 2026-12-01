import { collectWorkspaceDiagnostics } from './workspace-diagnostics.js';
// Continuous presentation of the actual mod WindowStack. No DOM agent controls.
import { attachGuiInput } from './gui-input.js';
import { attachInput } from './input.js';
import { workspaceViewport, workspaceParameters, workspaceOption } from './workspace-viewport.js';
import { loadBackground } from './loading-background.js';
import { attachWorkspaceCursor } from './workspace-cursor.js';
import { attachWorkspaceLinks } from './workspace-links.js';
import { attachWorkspaceFullscreen } from './workspace-fullscreen.js';
import { watchJukeboxLikes } from './jukebox-likes.js';
import { attachWorkspaceAudio } from './workspace-audio.js';
import { fallbackFonts } from './font-delivery.js';
import { hostFonts } from './host-fonts.js';
import { WorkspaceScheduler } from './workspace-scheduler.js';

export function startWorkspace(managed, canvas, initialTime = 0) {
  canvas.tabIndex = 0;
  canvas.style.cssText = `display:block;touch-action:none;width:100%;max-width:${canvas.width}px;outline:none`;
  document.body.prepend(canvas);
  const started = performance.now();
  const backgroundAbort = new AbortController();
  let background = null;
  let backgroundStarted = performance.now()/1000;
  let backgroundRequested = false;
  async function startBackground() {
    backgroundRequested = true;
    try {
      const animation = await loadBackground(backgroundAbort.signal);
      if (backgroundAbort.signal.aborted) { animation?.dispose(); return; }
      background = animation;
      backgroundStarted = performance.now()/1000;
    } catch (error) {
      if (error.name !== 'AbortError') console.warn('Workspace background unavailable:', String(error));
    }
  }
  const parameters = workspaceParameters();
  managed.WorkspacePacketCache(workspaceOption(parameters,'packetCache'));
  let rowCommands=parameters.get('rowCommands')==='1';
  if(rowCommands) managed.WorkspaceRowCommands(true);
  const idleYield=workspaceOption(parameters,'idleYield');
  let reuseCanvas=workspaceOption(parameters,'reuseCanvas')||idleYield;
  let scale = workspaceViewport(parameters).uiScale;
  const resize = () => {
    if (!parameters.has('responsive')) return;
    const viewport = workspaceViewport(parameters);
    document.body.style.setProperty('--workspace-height', (viewport.height / viewport.uiScale) + 'px');
    if (canvas.width === viewport.width && canvas.height === viewport.height && scale === viewport.uiScale) return;
    managed.ConfigureWorkspaceViewport(viewport.width, viewport.height, viewport.uiScale);
    canvas.width = viewport.width; canvas.height = viewport.height; scale = viewport.uiScale;
    document.documentElement.style.setProperty('--workspace-aspect', viewport.width / viewport.height);
    document.body.style.setProperty('--workspace-aspect', viewport.width / viewport.height);
  };
  const device = attachInput(canvas, managed, true);
  const cursor = attachWorkspaceCursor(canvas, managed);
  const fullscreen = attachWorkspaceFullscreen(managed);
  const links = attachWorkspaceLinks(managed);
  const audio = attachWorkspaceAudio(managed);
  // Opt-in bounded measurements; ordinary presentation does not retain per-frame data.
  let profile = parameters.has('profile') ? [] : null;
  managed.WorkspaceProfile(profile !== null);
  if (profile) window.__workspaceProfile = profile;
  const recordFrame = sample => { if (profile.length === 4096) profile.shift(); profile.push(sample); };
  const gui = attachGuiInput(canvas, {
    // Clipboard activation flushes synchronously on pointer/key events too.
    // Native capture must see the matching physical button state in that frame.
    beforeFrame: () => device.frame(),
    touchKeyboard: () => managed.WorkspaceTouchKeyboard(),
    activationKey: key => managed.WorkspaceFullscreenKey(key),
    get allowFrameReuse() { return reuseCanvas && !managed.WorkspaceBackgroundVisible(); },
    drawBackground(context) {
      if (!managed.WorkspaceBackgroundVisible()) return;
      // Admission on a later live frame leaves a paint opportunity for the initial UI.
      if (!backgroundRequested && state.frames > 0) void startBackground();
      if (!background) return;
      background.advance(performance.now()/1000-backgroundStarted);
      context.save();context.setTransform(scale,0,0,scale,0,0);
      background.draw(context,canvas.width/scale,canvas.height/scale,managed.WorkspaceBackgroundDimming());
      context.restore();
    },
    get profileFrame() { return profile ? recordFrame : null; },
    ClipboardTake: () => managed.ClipboardTake(),
    ClipboardComplete: (...args) => managed.ClipboardComplete(...args),
    ClipboardCompleteImage: (...args) => managed.ClipboardCompleteImage(...args),
    GuiInputFrame: (batch, packet = 0) => managed.WorkspaceUpdatePacket(batch, initialTime + (performance.now() - started) / 1000, packet),
  });
  let stopped = false;
  const scheduler=new WorkspaceScheduler(()=>update(), {
    deadline:()=>managed.WorkspaceNextUpdateDelay()*1000,
    frameLimit:()=>managed.WorkspaceFrameLimit(),
  });
  const fonts=fallbackFonts(managed,()=>scheduler.wake(true));
  const activity=new AbortController();
  watchJukeboxLikes(window, () => managed.WorkspaceLikesChanged(), activity.signal);
  for (const target of [canvas, gui.textInput])
  for(const event of ['input','compositionstart','compositionupdate','keydown','keyup','pointerdown','pointerup','pointermove','pointercancel','wheel','paste','copy','compositionend','blur'])
    target.addEventListener(event,()=>scheduler.wake(true),{signal:activity.signal});
  for(const event of ['resize','focus','blur'])window.addEventListener(event,()=>scheduler.wake(true),{signal:activity.signal});
  window.visualViewport?.addEventListener('resize',()=>scheduler.wake(true),{signal:activity.signal});
  document.addEventListener('visibilitychange',()=>scheduler.wake(true),{signal:activity.signal});
  managed.WorkspaceWake(()=>scheduler.wake());
  const state = { status: 'starting', frames: 0, source: 'SlopWorld WindowStack' };
  state.fontTimings=()=>({...hostFonts(managed).timings});
  state.rowCommandStats=()=>JSON.parse(managed.WorkspaceRowCommandsStats());
  state.setRowCommands=enabled=>{const previous=managed.WorkspaceRowCommands(enabled);rowCommands=enabled;return previous;};
  state.setCanvasReuse=enabled=>{const previous=reuseCanvas;reuseCanvas=enabled;return previous;};
  state.setIdleYield=enabled=>scheduler.setEnabled(enabled);
  state.setProfiling = enabled => {
    profile = enabled ? [] : null;
    window.__workspaceProfile = profile;
    managed.WorkspaceProfile(enabled);
  };
  const stop = orderly => {
    if (stopped) return;
    stopped = true; scheduler.stop();activity.abort();managed.WorkspaceClearWake();
    audio.dispose(orderly);
    if(rowCommands) managed.WorkspaceRowCommands(false);
    backgroundAbort.abort();background?.dispose();background=null;
    device.dispose(); gui.dispose(); fonts.dispose();
    cursor.dispose(); fullscreen.dispose(); links.dispose();
  };
  const update = () => {
    if (stopped) return;
    try {
      state.frameStarted=performance.now();
      resize();
      const result = gui.frame();
      const title = managed.WorkspaceTitle();
      if (document.title !== title) document.title = title;
      cursor.frame();
      audio.frame();
      void fonts.frame();
      state.commands = result.commands.length;
      collectWorkspaceDiagnostics(managed, state, profile !== null);
      state.frames++; state.status = 'running';
      return result.presentationUnchanged;
    } catch (error) {
      state.status = 'fail'; state.error = String(error); state.stack = error.stack;
      document.querySelector('#result').textContent = JSON.stringify(state, null, 2);
      document.body.classList.remove('ready');
      stop(false);
    }
  };
  window.addEventListener('pagehide', event => {
    if (!event.persisted) stop(true);
  }, {signal:activity.signal});
  scheduler.setEnabled(idleYield);
  window.__workspace = state;
  return state;
}
