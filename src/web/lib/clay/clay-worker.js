const canvas = new OffscreenCanvas(720, 720);
const gl = canvas.getContext('webgl2', {
  alpha: true,
  premultipliedAlpha: true,
  antialias: true,
  depth: true,
  failIfMajorPerformanceCaveat: true,
});
const failed = () => self.postMessage('failed');

function softwareRenderer() {
  const info = gl.getExtension('WEBGL_debug_renderer_info');
  const renderer = info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : '';
  return /swiftshader|llvmpipe|softpipe|basic render|software/i.test(renderer);
}

async function run() {
  if (!gl || softwareRenderer()) return failed();
  const { start, draw } = await import('./clay.js');
  try {
    start(gl);
  } catch (error) {
    console.error('Paper renderer unavailable:', error);
    return failed();
  }
  canvas.addEventListener('webglcontextlost', failed);
  const contexts = new Map();
  self.onmessage = ({ data: { id, surface, frames, dark, flat } }) => {
    if (surface) {
      const ctx = surface.getContext('2d');
      if (!ctx) return failed();
      contexts.set(id, ctx);
    } else if (frames) {
      for (const frame of frames) {
        const ctx = contexts.get(frame.id);
        if (ctx) draw(ctx, frame, dark, flat);
      }
      self.postMessage('drawn');
    } else {
      contexts.delete(id);
    }
  };
  self.postMessage('ready');
}

run();
