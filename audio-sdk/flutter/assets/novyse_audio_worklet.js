// Runs on the browser's audio thread, inside an AudioWorklet.
//
// The Rust crate is compiled to WebAssembly (see ../../rust/build_web.sh) and
// instantiated here, so the samples never leave the audio thread: the main
// thread only compiles the module once and hands it over in
// `processorOptions`, because a worklet global scope has no `fetch`.
//
// The crate works on whole 10 ms blocks (480 samples at 48 kHz) while a
// worklet gets 128-sample render quanta: one block is filled while the
// previous one plays out. That adds exactly 10 ms of latency and keeps the
// denoiser in step with real time, which feeding it 128 samples would not.

const BLOCK = 480;
const RATE = 48000;

class NovyseAudioProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const processorOptions =
      (options && options.processorOptions) || {};
    this.module = processorOptions.module || null;
    this.mode = 0;
    this.api = null;
    this.ctx = 0;
    this.bufferPtr = 0;
    this.filtersPtr = 0;
    this.filters = null;
    // Whether any post filter is on: with the node off the processor can only
    // pass samples through when this is false too.
    this.filtersActive = false;
    this.channels = 0;
    this.index = 0;
    this.current = null;
    this.next = null;
    this.port.onmessage = (event) => {
      const message = event.data || {};
      if (message.type === 'mode') this.setMode(message.mode | 0);
      if (message.type === 'filters') this.setFilters(message.filters);
    };
    this.open();
  }

  open() {
    if (!this.module || typeof WebAssembly === 'undefined') return;
    // The crate runs at 48 kHz only. The context is created at that rate, so
    // this only guards against a browser that ignored the request.
    if (sampleRate !== RATE) return;
    try {
      const api = new WebAssembly.Instance(this.module, {}).exports;
      const config = api.nf_alloc(24);
      const buffer = api.nf_alloc(BLOCK * 2 * 4);
      // `NfFilters`: 18 floats and 4 flags, 88 bytes.
      const filters = api.nf_alloc(88);
      if (!config || !buffer || !filters) return;
      const view = new DataView(api.memory.buffer);
      view.setUint32(config, 0, true); // node: off, the app selects it
      view.setUint32(config + 4, RATE, true);
      view.setUint32(config + 8, 2, true); // 1 or 2, the crate adapts
      view.setUint32(config + 12, RATE, true);
      view.setUint32(config + 16, 0, true); // no model directory
      const ctx = api.nf_create(config);
      api.nf_free(config, 24);
      if (!ctx) return;
      api.nf_global_attach(ctx);
      this.api = api;
      this.ctx = ctx;
      this.bufferPtr = buffer;
      this.filtersPtr = filters;
      this.applyMode();
      this.applyFilters();
    } catch (error) {
      // No module: the processor stays in passthrough.
      this.api = null;
    }
  }

  setMode(mode) {
    this.mode = mode;
    this.applyMode();
  }

  applyMode() {
    if (!this.api) return;
    try {
      this.api.nf_set_mode_global(this.mode >>> 0);
    } catch (error) {}
  }

  setFilters(filters) {
    this.filters = filters || null;
    this.applyFilters();
  }

  // Mirrors `NfFilters` in rust/src/config.rs, field for field: 18 floats, then
  // 4 flags, in that order.
  applyFilters() {
    const filters = this.filters;
    if (!this.api || !this.filtersPtr || !filters) return;
    try {
      const view = new DataView(this.api.memory.buffer);
      const at = this.filtersPtr;
      const floats = [
        +filters.highPassHz || 0,
        +filters.highPassQ || 0.707,
        +filters.gateThresholdDb || 0,
        +filters.gateRangeDb || 0,
        +filters.gateAttackMs || 0,
        +filters.gateHoldMs || 0,
        +filters.gateReleaseMs || 0,
        +filters.expanderThresholdDb || 0,
        +filters.expanderRatio || 1,
        +filters.expanderRangeDb || 0,
        +filters.expanderAttackMs || 0,
        +filters.expanderHoldMs || 0,
        +filters.expanderReleaseMs || 0,
        +filters.keystrokeDepthDb || 0,
        +filters.keystrokeHoldMs || 0,
        +filters.keystrokeSensitivity || 0,
        +filters.gainTargetDb || 0,
        +filters.gainMaxDb || 0,
      ];
      for (let i = 0; i < floats.length; i++) {
        view.setFloat32(at + i * 4, floats[i], true);
      }
      const flags = at + floats.length * 4;
      view.setUint32(flags + 0, filters.noiseGate ? 1 : 0, true);
      view.setUint32(flags + 4, filters.expander ? 1 : 0, true);
      view.setUint32(flags + 8, filters.keystrokeAttenuation ? 1 : 0, true);
      view.setUint32(flags + 12, filters.gain === false ? 0 : 1, true);
      this.api.nf_set_filters_global(at);
      this.filtersActive = !!(+filters.highPassHz > 0 || filters.noiseGate ||
        filters.expander || filters.keystrokeAttenuation ||
        filters.gain !== false);
    } catch (error) {
      // Keep the dry signal: a filter failure never silences the call.
      this.filtersActive = false;
    }
  }

  reset(channels) {
    this.channels = channels;
    this.index = 0;
    this.current = new Float32Array(BLOCK * channels);
    this.next = new Float32Array(BLOCK * channels);
  }

  process(inputs, outputs) {
    const output = outputs[0];
    if (!output || output.length === 0) return true;
    const input = inputs[0];
    const frames = output[0].length;
    const silent = !input || input.length === 0;

    // Passthrough: nothing connected, no module, or neither the node nor a
    // filter is on. The block buffers are dropped so switching either on
    // starts from a clean delay.
    if (silent || !this.api || (this.mode === 0 && !this.filtersActive)) {
      this.index = 0;
      this.channels = 0;
      this.current = null;
      this.next = null;
      for (let c = 0; c < output.length; c++) {
        const source = silent ? null : input[Math.min(c, input.length - 1)];
        const target = output[c];
        for (let i = 0; i < frames; i++) {
          target[i] = source ? source[i] : 0;
        }
      }
      return true;
    }

    const channels = Math.min(output.length, 2);
    if (this.channels !== channels) this.reset(channels);
    const last = input.length - 1;

    for (let i = 0; i < frames; i++) {
      for (let c = 0; c < channels; c++) {
        const offset = this.index * channels + c;
        output[c][i] = this.current[offset];
        this.next[offset] = input[c <= last ? c : last][i];
      }
      this.index++;
      if (this.index === BLOCK) {
        this.index = 0;
        // `current` becomes the block that was just filled, `next` is reused
        // as the buffer of the following one.
        const filled = this.current;
        this.current = this.next;
        this.next = filled;
        this.denoise();
      }
    }
    for (let c = channels; c < output.length; c++) output[c].fill(0);
    return true;
  }

  denoise() {
    const api = this.api;
    try {
      const samples = new Float32Array(
        api.memory.buffer,
        this.bufferPtr,
        BLOCK * this.channels,
      );
      samples.set(this.current);
      api.nf_process_inplace(this.ctx, this.bufferPtr, BLOCK, this.channels);
      this.current.set(samples);
    } catch (error) {
      // Keep the dry block: never emit silence because of a node error.
    }
  }
}

registerProcessor('novyse-audio-processor', NovyseAudioProcessor);
