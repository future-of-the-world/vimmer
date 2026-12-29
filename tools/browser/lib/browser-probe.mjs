// Development-only observation. Never touches the operator's clipboard.
export function combinedAdmissionDiagnostic(env, name, combinedTrial) {
  const flag = env.VIMMER_COMBINED_ADMISSION_DIAG;
  if (flag === undefined) return undefined;
  if (flag !== '1') throw new Error('VIMMER_COMBINED_ADMISSION_DIAG must be unset or 1');
  if (!combinedTrial) throw new Error('Admission diagnostics require VIMMER_COMBINED_TRIAL=1');
  if (name === 'firefox-stock') return 'firefox-setup';
  if (name === 'safari') return 'safari-transition';
  throw new Error('Admission diagnostics require firefox-stock or safari');
}

export function installProbe({ gpuTimers = false, admissionDiagnostic = false } = {}) {
  const limit = 8192;
  const emptyGl = () => ({
    draws: 0,
    bufferDataCalls: 0,
    bufferDataBytes: 0,
    bufferDataStoreBytes: 0,
    bufferSubDataCalls: 0,
    bufferSubDataBytes: 0,
  });
  const probe = (window.__vimmerProbe = {
    firstDrawMs: null,
    instantiatedMs: null,
    memories: [],
    maxWasmBytes: 0,
    frames: [],
    frameCount: 0,
    phase: false,
    epoch: 0,
    renderer: null,
    audio: [],
    nonzeroAudioBuffers: 0,
    runtimeErrors: [],
    gl: emptyGl(),
    gpuMs: [],
    gpuTimerAvailable: false,
    gpuDisjoint: 0,
    gpuError: null,
    admission: { blur: 0, hidden: 0 },
  });
  let context = null;
  let timer = null;
  const pending = [];
  probe.beginPhase = () => {
    probe.epoch++;
    probe.frames = [];
    probe.frameCount = 0;
    probe.gl = emptyGl();
    probe.gpuMs = [];
    probe.gpuDisjoint = 0;
    probe.admission = { blur: 0, hidden: 0 };
    probe.phase = true;
  };
  probe.frameSamples = () =>
    probe.frameCount <= limit
      ? probe.frames
      : probe.frames.slice(probe.frameCount % limit).concat(probe.frames.slice(0, probe.frameCount % limit));
  const collectGpu = () => {
    if (!context || !timer) return;
    try {
      // Results are polled only for availability, never forced to complete.
      const disjoint = context.getParameter(timer.GPU_DISJOINT_EXT);
      for (let i = pending.length - 1; i >= 0; i--) {
        const item = pending[i];
        if (!disjoint && !context.getQueryParameter(item.query, context.QUERY_RESULT_AVAILABLE)) continue;
        if (disjoint) probe.gpuDisjoint++;
        else if (item.epoch === probe.epoch && probe.gpuMs.length < limit) {
          probe.gpuMs.push(context.getQueryParameter(item.query, context.QUERY_RESULT) / 1e6);
        }
        context.deleteQuery(item.query);
        pending.splice(i, 1);
      }
    } catch (error) {
      probe.gpuError = String(error);
      timer = null;
    }
  };
  window.addEventListener('blur', () => {
    if (probe.phase) probe.admission.blur++;
  });
  document.addEventListener('visibilitychange', () => {
    if (probe.phase && document.visibilityState !== 'visible') probe.admission.hidden++;
  });
  if (admissionDiagnostic) {
    // This tail is independent of beginPhase and uses the page's monotonic clock
    // for both observed DOM events and automation checkpoints.
    const entries = [];
    let dropped = 0;
    const coarse = element => (element?.tagName === 'CANVAS' ? 'canvas' : 'other');
    const record = (type, details) => {
      const entry = {
        ms: performance.now(),
        type,
        focused: document.hasFocus(),
        visibility: document.visibilityState,
        active: coarse(document.activeElement),
        ...details,
      };
      if (entries.length === 64) {
        entries.shift();
        dropped++;
      }
      entries.push(entry);
      return entry;
    };
    const options = { capture: true, passive: true };
    for (const type of ['keydown', 'keyup']) {
      window.addEventListener(
        type,
        event => {
          if (event.code !== 'KeyJ' && event.code !== 'Backslash') return;
          record(type, {
            code: event.code,
            target: coarse(event.target),
            repeat: event.repeat,
            trusted: event.isTrusted,
            alt: event.altKey,
            ctrl: event.ctrlKey,
            meta: event.metaKey,
            shift: event.shiftKey,
          });
        },
        options,
      );
    }
    for (const type of ['focus', 'blur']) {
      window.addEventListener(type, event => record(type, { target: coarse(event.target) }), options);
    }
    document.addEventListener(
      'visibilitychange',
      event => {
        record('visibilitychange', { target: coarse(event.target) });
      },
      options,
    );
    probe.admissionDiagnostic = {
      checkpoint(label, readSnapshot) {
        const entry = record('checkpoint', { label });
        if (readSnapshot) {
          try {
            const {
              public: { mode, cell, half, moving, recording, replaying, fullmap },
              map_framing,
            } = readSnapshot();
            entry.public = { mode, cell, half, moving, recording, replaying, fullmap, map_framing };
          } catch {
            entry.publicUnavailable = true;
          }
        }
      },
      trace: () => ({ clock: 'performance.now()', entries, dropped }),
    };
  }
  window.addEventListener('error', event => probe.runtimeErrors.push(event.message));
  window.addEventListener('unhandledrejection', event => probe.runtimeErrors.push(String(event.reason)));
  const remember = result => {
    const instance = result.instance || result;
    const memory = instance.exports?.memory;
    if (memory && !probe.memories.includes(memory)) probe.memories.push(memory);
    probe.instantiatedMs = performance.now();
    return result;
  };
  for (const name of ['instantiate', 'instantiateStreaming']) {
    const original = WebAssembly[name];
    if (original) WebAssembly[name] = async (...args) => remember(await original.apply(WebAssembly, args));
  }
  const raf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = callback =>
    raf(timestamp => {
      collectGpu();
      let query = null;
      if (
        probe.phase &&
        timer &&
        pending.length < 8 &&
        !context.getQuery(timer.TIME_ELAPSED_EXT, context.CURRENT_QUERY)
      ) {
        query = context.createQuery();
        context.beginQuery(timer.TIME_ELAPSED_EXT, query);
      }
      const start = performance.now();
      try {
        callback(timestamp);
      } finally {
        const cpuMs = performance.now() - start;
        if (query) {
          context.endQuery(timer.TIME_ELAPSED_EXT);
          pending.push({ query, epoch: probe.epoch });
        }
        probe.maxWasmBytes = Math.max(probe.maxWasmBytes, ...probe.memories.map(memory => memory.buffer.byteLength));
        if (probe.phase) {
          const previous = probe.frames[(probe.frameCount - 1) % limit];
          if (previous?.timestamp === timestamp) previous.cpuMs += cpuMs;
          else {
            probe.frames[probe.frameCount % limit] = { timestamp, cpuMs };
            probe.frameCount++;
          }
        }
      }
    });
  for (const name of ['drawElements', 'drawArrays', 'drawElementsInstanced', 'drawArraysInstanced']) {
    const original = WebGL2RenderingContext.prototype[name];
    WebGL2RenderingContext.prototype[name] = function (...args) {
      if (probe.firstDrawMs === null) {
        probe.firstDrawMs = performance.now();
        context = this;
        const extension = this.getExtension('WEBGL_debug_renderer_info');
        probe.renderer = extension
          ? this.getParameter(extension.UNMASKED_RENDERER_WEBGL)
          : this.getParameter(this.RENDERER);
        timer = this.getExtension('EXT_disjoint_timer_query_webgl2');
        probe.gpuTimerAvailable = Boolean(timer);
        if (!gpuTimers) timer = null;
      }
      if (probe.phase) probe.gl.draws++;
      return original.apply(this, args);
    };
  }
  // Actual API payloads, not estimates of live GPU allocation. WebGL2 source
  // offsets/lengths are expressed in elements, not bytes (DataView uses bytes).
  for (const name of ['bufferData', 'bufferSubData']) {
    const original = WebGL2RenderingContext.prototype[name];
    WebGL2RenderingContext.prototype[name] = function (...args) {
      if (probe.phase) {
        const dataIndex = name === 'bufferData' ? 1 : 2;
        const data = args[dataIndex];
        const offsetIndex = 3;
        let bytes = typeof data === 'number' ? data : data?.byteLength || 0;
        if (typeof data !== 'number' && args.length > offsetIndex) {
          const width = data.BYTES_PER_ELEMENT || 1;
          bytes = (args[offsetIndex + 1] || bytes / width - args[offsetIndex]) * width;
        }
        probe.gl[name + 'Calls']++;
        if (name === 'bufferData') probe.gl.bufferDataStoreBytes += bytes;
        if (typeof data !== 'number') probe.gl[name + 'Bytes'] += bytes;
      }
      return original.apply(this, args);
    };
  }
  const Audio = window.AudioContext;
  if (Audio)
    window.AudioContext = class extends Audio {
      constructor(...args) {
        super(...args);
        probe.audio.push(this);
        const create = this.createBufferSource.bind(this);
        this.createBufferSource = () => {
          const source = create();
          const start = source.start.bind(source);
          source.start = (...args) => {
            if (!probe.nonzeroAudioBuffers && source.buffer?.getChannelData(0).some(value => Math.abs(value) > 0.0001))
              probe.nonzeroAudioBuffers++;
            return start(...args);
          };
          return source;
        };
      }
    };
  window.__vimmerClipboard = '';
  Object.defineProperty(navigator, 'clipboard', {
    value: {
      readText: () => {
        throw new Error('Vimmer must use the paste event');
      },
      writeText: async text => {
        window.__vimmerClipboard = text;
      },
    },
  });
  // Keep fixture pastes local rather than reading or modifying the system clipboard.
  document.addEventListener('keydown', event => {
    if (
      event.defaultPrevented ||
      event.target?.id !== 'vimmer' ||
      event.key?.toLowerCase() !== 'v' ||
      event.altKey ||
      event.shiftKey ||
      Boolean(event.metaKey) === Boolean(event.ctrlKey)
    )
      return;
    event.preventDefault();
    const paste = new Event('paste', { bubbles: true, cancelable: true });
    Object.defineProperty(paste, 'clipboardData', {
      value: { getData: type => (type === 'text/plain' ? window.__vimmerClipboard : '') },
    });
    event.target.dispatchEvent(paste);
  });
}
