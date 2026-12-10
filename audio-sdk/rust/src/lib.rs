//! Client-side noise reduction for the Novyse comms pipeline.
//!
//! Two nodes, never chained:
//!   `light`  — RNNoise (`nnnoiseless`): 48 kHz, 480 samples per frame (10 ms),
//!              no look-ahead, weights embedded in the binary.
//!   `strong` — the same RNNoise stage plus a downward expander that pushes
//!              whatever it left under the gate a further ~12 dB down: better
//!              on fans and keyboards, slightly more artefacts on quiet
//!              voices.
//!   `heavy`  — DeepFilterNet3, loaded at runtime from the pack the user
//!              installs (`libdf` + model, see `dfpack`). Not in the binary:
//!              when the pack is missing, `heavy` degrades to `light` and
//!              `nf_heavy_available` says so.
//!
//! On top of the node, five independent stages can be switched on and tuned
//! from the settings (`nf_set_filters_global`): a high-pass against rumble and
//! handling noise, a noise gate, a downward expander, a keystroke attenuator
//! and the loudness stage. They run whichever node is selected, including `off`, and in a
//! fixed order — denoise, high-pass, gate, expander, keystroke, loudness —
//! because the gate and the expander have to see the level as the microphone
//! delivered it, not the normalised one.
//!
//! Contract with WebRTC: interleaved `f32`, 10 ms per call, 48 kHz, 1 or 2
//! channels, processed in place. No allocation, no lock and no I/O on the audio
//! thread: the scratch buffers are allocated in `nf_create`.
//!
//! Panics must never cross the C boundary, so the code avoids indexing that can
//! go out of bounds and never unwraps.

use std::ffi::c_char;
use std::slice;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::Mutex;

#[cfg(target_os = "android")]
mod android;

mod config;
mod dsp;
mod expander;
mod filters;
mod gain;
mod gate;
mod high_pass;
mod keystroke;
mod noise;

pub use config::NfFilters;

use config::FilterParams;
use filters::{effective, Filters};
use gain::Gain;
use noise::Node;

/// Node modes shared with the plugin (see `docs/AUDIO.md`).
pub const NF_MODE_OFF: u32 = 0;
pub const NF_MODE_LIGHT: u32 = 1;
pub const NF_MODE_STRONG: u32 = 2;
/// DeepFilterNet3: the model embedded in this build, or the pack installed on
/// the machine (see `dfpack`).
pub const NF_MODE_HEAVY: u32 = 3;

/// The only sample rate the nodes support. WebRTC's audio processing module
/// runs at 48 kHz, so this is also what the callback delivers in practice.
pub const NF_RATE: u32 = 48_000;

/// Monotonic clock for the real-time factor.
///
/// `Instant::now()` panics on the bare wasm target, where the module cannot
/// read a clock at all: there the diagnostic reports zero and the capture
/// keeps working.
struct Clock {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}

impl Clock {
    fn start() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
        }
    }

    fn seconds(&self) -> f32 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start.elapsed().as_secs_f32()
        }
        #[cfg(target_arch = "wasm32")]
        {
            0.0
        }
    }
}

/// 10 ms at 48 kHz. Equal to `nnnoiseless::DenoiseState::FRAME_SIZE`.
pub(crate) const FRAME: usize = 480;

/// -1 dBFS, so the Opus encoder never clips.
pub(crate) const LIMIT: f32 = 0.891;

// Process-wide state shared with the app, which selects the node from another
// thread (its settings callback) while the audio thread processes:
//
// * the mode is an atomic the audio thread reads on every frame, so a switch
//   never locks or blocks the capture;
// * DeepFilterNet instances are created on the caller's thread and published
//   here, so the audio thread never loads the model;
// * every instance stays alive for the process lifetime, since a raw pointer
//   into one can still be read by the audio thread.

/// Mode selected by the app, read by the audio thread on every frame.
static MODE: AtomicU32 = AtomicU32::new(NF_MODE_OFF);

/// Context the app attached with `nf_global_attach`.
static ACTIVE: AtomicPtr<NfCtx> = AtomicPtr::new(std::ptr::null_mut());

/// DeepFilterNet instances loaded for the attached context.
static DF_NODES: Mutex<Vec<Box<DfNode>>> = Mutex::new(Vec::new());

/// Node the attached context uses, null unless the mode is `heavy`.
static DF_ACTIVE: AtomicPtr<DfNode> = AtomicPtr::new(std::ptr::null_mut());

/// Outcome of the DeepFilterNet probe: 0 unknown, 1 ready, 2 unavailable.
/// Cached for the process: loading the model allocates the whole graph
/// (~180 ms), so it happens once, on the caller's thread.
static HEAVY: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
pub struct NfConfig {
    pub mode: u32,
    pub in_rate: u32,
    pub in_channels: u32,
    pub target_rate: u32,
    pub model_dir: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NfCaps {
    /// Processing time of the last 10 ms frame divided by 10 ms.
    pub rtf: f32,
    /// Frames that were not a whole 10 ms block since the last read.
    pub xrun: u32,
    /// Mode actually applied, after degradation.
    pub mode_effective: u32,
    /// Bit 0: `light` available. Bit 1: `strong` available. Bit 2: `heavy`
    /// (DeepFilterNet) available, from the cached probe.
    pub available: u32,
}

/// DeepFilterNet3 running on one 10 ms hop of mono 48 kHz audio.
///
/// The model looks 30 ms ahead (`DfTract::delay`), so the enhanced output is
/// late by that much: the caller cannot compensate, and a 30 ms offset in the
/// own microphone is what every DFN-based client has.
#[cfg(feature = "deep")]
struct DfNode {
    model: deep_filter_rt::tract::DfTract,
    noisy: ndarray::Array2<f32>,
    enhanced: ndarray::Array2<f32>,
}

#[cfg(feature = "deep")]
impl DfNode {
    fn new() -> Option<Self> {
        // Loading the embedded model allocates the whole graph: a panic here
        // must degrade to the lighter node, never take the call down.
        let model = std::panic::catch_unwind(deep_filter_rt::tract::DfTract::default).ok()?;
        Some(Self {
            model,
            noisy: ndarray::Array2::zeros((1, FRAME)),
            enhanced: ndarray::Array2::zeros((1, FRAME)),
        })
    }

    /// Enhances exactly one hop in place. Returns false when the model could
    /// not run, so the caller can keep the dry signal.
    fn process(&mut self, block: &mut [f32]) -> bool {
        if block.len() != FRAME {
            return false;
        }
        {
            let mut input = self.noisy.row_mut(0);
            for (dst, src) in input.iter_mut().zip(block.iter()) {
                *dst = *src;
            }
        }
        if self
            .model
            .process(self.noisy.view(), self.enhanced.view_mut())
            .is_err()
        {
            return false;
        }
        let output = self.enhanced.row(0);
        for (dst, src) in block.iter_mut().zip(output.iter()) {
            *dst = *src;
        }
        true
    }
}

/// Desktop without the `deep` feature: DeepFilterNet comes from the pack the
/// user installs (`libdf` + model), loaded at runtime.
#[cfg(all(
    not(feature = "deep"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod dfpack;

#[cfg(all(
    not(feature = "deep"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
struct DfNode {
    pack: dfpack::DfPack,
}

#[cfg(all(
    not(feature = "deep"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
impl DfNode {
    fn new() -> Option<Self> {
        dfpack::DfPack::open().map(|pack| Self { pack })
    }

    fn process(&mut self, block: &mut [f32]) -> bool {
        self.pack.process(block)
    }
}

/// Everywhere else (the web module, Android and iOS): the node cannot start,
/// so `heavy` degrades to `light` exactly as it does when the model fails.
#[cfg(all(
    not(feature = "deep"),
    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
))]
struct DfNode;

#[cfg(all(
    not(feature = "deep"),
    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
))]
impl DfNode {
    fn new() -> Option<Self> {
        None
    }

    fn process(&mut self, _block: &mut [f32]) -> bool {
        false
    }
}

pub struct NfCtx {
    mode: u32,
    /// Set by `nf_global_attach`: the mode then comes from `MODE`, since the
    /// app selects it from another thread.
    shared: bool,
    channels: usize,
    node: Option<Node>,
    df: Option<DfNode>,
    /// Loudness stage shared by every node, so switching mode does not change
    /// how loud the microphone sounds.
    loudness: Gain,
    /// Post filters: gate, expander, high-pass and keystroke attenuator.
    filters: Filters,
    /// Selection set with `nf_set_filters` on a context the caller drives
    /// directly; attached contexts read the shared atomics instead.
    filters_params: FilterParams,
    /// Mode the context ends up running, after degradation.
    effective: u32,
    rtf: f32,
    xrun: u32,
}

impl NfCtx {
    fn new(mode: u32, channels: usize) -> Self {
        Self {
            mode,
            shared: false,
            channels,
            node: None,
            df: None,
            loudness: Gain::new(),
            filters: Filters::new(),
            filters_params: FilterParams::default(),
            effective: mode,
            rtf: 0.0,
            xrun: 0,
        }
    }

    /// DeepFilterNet first, falling back to `light` when it cannot start.
    fn load_heavy(&mut self) {
        match DfNode::new() {
            Some(df) => {
                self.df = Some(df);
                self.mode = NF_MODE_HEAVY;
                self.effective = NF_MODE_HEAVY;
                HEAVY.store(1, Ordering::Release);
            }
            None => {
                self.mode = NF_MODE_LIGHT;
                self.effective = NF_MODE_LIGHT;
                self.node = None;
                HEAVY.store(2, Ordering::Release);
            }
        }
    }

    fn ensure_node(&mut self) {
        if self.node.is_some() || self.mode == NF_MODE_OFF {
            return;
        }
        self.node = Some(Node::new(self.channels));
    }

    /// Processes whole 10 ms blocks in place. A partial trailing block is
    /// zero-padded, counted in `xrun` and written back only for its valid part.
    fn process(&mut self, buffer: &mut [f32], channels: usize) {
        let channels = channels.clamp(1, 2);
        if channels != self.channels {
            // The caller changed the channel count without a reset.
            self.channels = channels;
            self.node = None;
        }
        if self.shared {
            // The app selects the node from another thread: pick the mode up
            // here, on the audio thread, where no lock is needed.
            let wanted = MODE.load(Ordering::Acquire);
            if wanted != self.mode {
                self.mode = wanted;
                self.node = None;
                self.effective = wanted;
            }
        }
        // The post filters follow the same pattern as the mode: an attached
        // context reads them from the atomics on every frame, so the settings
        // reach a running call without touching the audio thread.
        let params = if self.shared {
            FilterParams::load()
        } else {
            self.filters_params
        };
        self.filters.configure(params, self.mode, channels);
        // The loudness stage follows the same selection and is independent of
        // the node: it can lift the microphone while the denoiser is off.
        self.loudness
            .configure(params.agc_enabled, params.agc_target_db, params.agc_max_db);
        if self.mode == NF_MODE_OFF {
            // Denoising is off, but the user's gate, expander, high-pass,
            // keystroke filter and gain still run: they are picked
            // independently.
            self.filters.process(buffer, channels);
            self.loudness.process(buffer);
            return;
        }
        if self.mode == NF_MODE_HEAVY {
            self.process_heavy(buffer);
        } else {
            self.process_light(buffer);
        }
    }

    /// RNNoise path: denoise, post filters, then the loudness stage, one 10 ms
    /// block at a time.
    fn process_light(&mut self, buffer: &mut [f32]) {
        let started = Clock::start();
        self.ensure_node();
        let channels = self.channels;
        let frame_samples = FRAME * channels;
        let mut offset = 0usize;
        while offset < buffer.len() {
            let available = buffer.len() - offset;
            let take = available.min(frame_samples);
            if take != frame_samples {
                self.xrun = self.xrun.saturating_add(1);
            }
            let Some(node) = self.node.as_mut() else {
                return;
            };

            // Deinterleave, zero padding the tail of a partial block.
            node.dry.fill(0.0);
            for channel in 0..node.channels {
                let scratch = &mut node.dry[channel * FRAME..(channel + 1) * FRAME];
                let mut index = 0usize;
                while index * node.channels + channel < take {
                    scratch[index] = buffer[offset + index * node.channels + channel];
                    index += 1;
                }
            }

            node.denoise();

            // `dry` is planar: each plane goes through the chain as mono, or the
            // filters would read samples from alternating channels.
            let node_channels = node.channels;
            for channel in 0..node_channels {
                let plane = &mut node.dry[channel * FRAME..(channel + 1) * FRAME];
                self.filters.process(plane, 1);
                self.loudness.process(plane);
            }

            // Interleave back, only the samples that came in.
            for channel in 0..node.channels {
                let scratch = &node.dry[channel * FRAME..(channel + 1) * FRAME];
                let mut index = 0usize;
                while index * node.channels + channel < take {
                    buffer[offset + index * node.channels + channel] = scratch[index];
                    index += 1;
                }
            }

            offset += take;
        }
        self.rtf = started.seconds() / 0.010;
    }
}

impl NfCtx {
    /// DeepFilterNet path: whole 10 ms hops, then the shared loudness stage.
    /// A hop the model could not enhance keeps its dry samples.
    fn process_heavy(&mut self, buffer: &mut [f32]) {
        if self.shared {
            // The app loaded the model on its own thread and published it, so
            // the audio thread only reads a pointer here.
            let pointer = DF_ACTIVE.load(Ordering::Acquire);
            if pointer.is_null() {
                return;
            }
            let started = Clock::start();
            let mut block = [0.0f32; FRAME];
            let mut offset = 0usize;
            while offset < buffer.len() {
                let take = (buffer.len() - offset).min(FRAME);
                if take != FRAME {
                    self.xrun = self.xrun.saturating_add(1);
                }
                block[..take].copy_from_slice(&buffer[offset..offset + take]);
                block[take..].fill(0.0);
                // Safety: the node stays alive for the process lifetime and
                // only the audio thread mutates it.
                let enhanced = unsafe { (*pointer).process(&mut block) };
                if enhanced {
                    // DeepFilterNet works one mono hop at a time: the filters
                    // run on the enhanced hop, before the loudness stage.
                    self.filters.process(&mut block[..take], 1);
                    self.loudness.process(&mut block[..take]);
                    buffer[offset..offset + take].copy_from_slice(&block[..take]);
                }
                offset += take;
            }
            self.rtf = started.seconds() / 0.010;
            return;
        }
        if self.df.is_none() {
            self.load_heavy();
        }
        let started = Clock::start();
        let mut block = [0.0f32; FRAME];
        let mut offset = 0usize;
        while offset < buffer.len() {
            let take = (buffer.len() - offset).min(FRAME);
            if take != FRAME {
                self.xrun = self.xrun.saturating_add(1);
            }
            block[..take].copy_from_slice(&buffer[offset..offset + take]);
            block[take..].fill(0.0);
            let enhanced = match self.df.as_mut() {
                Some(df) => df.process(&mut block),
                None => false,
            };
            if enhanced {
                self.filters.process(&mut block[..take], 1);
                self.loudness.process(&mut block[..take]);
                buffer[offset..offset + take].copy_from_slice(&block[..take]);
            }
            offset += take;
        }
        self.rtf = started.seconds() / 0.010;
    }
}

/// Allocates `len` bytes inside the module's memory, aligned for `f32`.
///
/// Only the web module needs it: there the caller (an `AudioWorklet`) has no
/// allocator of its own and must place the sample buffer where the crate
/// expects it. Always pair with `nf_free` and the same `len`.
#[unsafe(no_mangle)]
pub extern "C" fn nf_alloc(len: u32) -> *mut u8 {
    if len == 0 {
        return std::ptr::null_mut();
    }
    match std::alloc::Layout::from_size_align(len as usize, 4) {
        Ok(layout) => unsafe { std::alloc::alloc(layout) },
        Err(_) => std::ptr::null_mut(),
    }
}

/// Frees a block from `nf_alloc`.
///
/// # Safety
/// `ptr` must come from `nf_alloc` with the same `len`, and not be used
/// afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_free(ptr: *mut u8, len: u32) {
    if ptr.is_null() || len == 0 {
        return;
    }
    if let Ok(layout) = std::alloc::Layout::from_size_align(len as usize, 4) {
        unsafe { std::alloc::dealloc(ptr, layout) }
    }
}


/// Creates a context. Returns null for unsupported configurations, which the
/// caller treats as "no filter": the call must keep working.
///
/// # Safety
/// `config` must be null or point to a readable `NfConfig`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_create(config: *const NfConfig) -> *mut NfCtx {
    if config.is_null() {
        return std::ptr::null_mut();
    }
    let config = unsafe { &*config };
    if config.in_rate != NF_RATE || config.target_rate != NF_RATE {
        return std::ptr::null_mut();
    }
    if config.in_channels == 0 || config.in_channels > 2 {
        return std::ptr::null_mut();
    }
    let mode = match config.mode {
        NF_MODE_OFF => NF_MODE_OFF,
        NF_MODE_STRONG => NF_MODE_STRONG,
        NF_MODE_HEAVY => NF_MODE_HEAVY,
        _ => NF_MODE_LIGHT,
    };
    let mut context = Box::new(NfCtx::new(mode, config.in_channels as usize));
    if mode == NF_MODE_HEAVY {
        // Loads the installed pack (or the embedded model); degrades to
        // `light` when it fails.
        context.load_heavy();
    }
    Box::into_raw(context)
}

/// Processes interleaved float frames in place.
///
/// # Safety
/// `ctx` must come from `nf_create` and `buffer` must hold `n_frames *
/// n_channels` readable and writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_process_inplace(
    ctx: *mut NfCtx,
    buffer: *mut f32,
    n_frames: u32,
    n_channels: u32,
) -> i32 {
    if ctx.is_null() || buffer.is_null() || n_channels == 0 || n_channels > 2 {
        return -1;
    }
    let context = unsafe { &mut *ctx };
    let samples = match (n_frames as usize).checked_mul(n_channels as usize) {
        Some(samples) => samples,
        None => return -1,
    };
    if samples == 0 {
        return 0;
    }
    let slice = unsafe { slice::from_raw_parts_mut(buffer, samples) };
    context.process(slice, n_channels as usize);
    0
}

/// Switches node. `heavy` loads the installed pack (or the embedded model) and
/// degrades to `light` when it cannot; `strong` keeps RNNoise and adds the
/// expander.
///
/// # Safety
/// `ctx` must come from `nf_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_set_mode(ctx: *mut NfCtx, mode: u32) -> i32 {
    if ctx.is_null() {
        return -1;
    }
    let context = unsafe { &mut *ctx };
    let wanted = match mode {
        NF_MODE_OFF => NF_MODE_OFF,
        NF_MODE_STRONG => NF_MODE_STRONG,
        NF_MODE_HEAVY => NF_MODE_HEAVY,
        _ => NF_MODE_LIGHT,
    };
    if context.mode != wanted {
        context.mode = wanted;
        context.node = None;
        context.df = None;
        context.effective = wanted;
        if wanted == NF_MODE_HEAVY {
            context.load_heavy();
        }
    }
    0
}

/// Selects the post filters on a context the caller drives directly, e.g. the
/// tests or an embedding that owns the processing loop.
///
/// # Safety
/// `ctx` must come from `nf_create`; `filters` must be null or readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_set_filters(ctx: *mut NfCtx, filters: *const NfFilters) -> i32 {
    if ctx.is_null() || filters.is_null() {
        return -1;
    }
    let filters = unsafe { &*filters };
    let context = unsafe { &mut *ctx };
    context.filters_params = FilterParams::from_c(filters);
    0
}

/// Selects the post filters from the caller's thread, next to
/// `nf_set_mode_global`: an attached context picks them up on its next frame.
///
/// Nothing here touches the audio thread, so switching the gate or the
/// expander during a call never interrupts the capture. The selection is
/// logged once per change, from this thread: that line is what tells a report
/// like "the gate is off but I still hear it" apart from a stage that is still
/// running.
///
/// Returns 0 when accepted and -1 for a null pointer, in which case the
/// previous selection keeps running.
///
/// # Safety
/// `filters` must be null or readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_set_filters_global(filters: *const NfFilters) -> i32 {
    if filters.is_null() {
        return -1;
    }
    let params = FilterParams::from_c(unsafe { &*filters });
    params.store();
    // The raw selection is what is stored; the log shows what the stages will
    // run, with the preset the node adds, so it matches what is heard.
    log_filters(&effective(params, MODE.load(Ordering::Acquire)));
    0
}

/// Writes the selection the audio thread will run to stderr.
///
/// Runs on the caller's thread when the app pushes a settings change, never on
/// the audio thread, so one line per change costs nothing that matters. The
/// body is compiled out on the web, where there is no stderr.
fn log_filters(params: &FilterParams) {
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "[NovyseAudio] filters gate={}({} dBFS range {} dB attack {} ms hold {} ms release {} ms) \
         expander={}({} dBFS ratio {} range {} dB attack {} ms hold {} ms release {} ms) \
         highpass={} keystroke={}(depth {} dB hold {} ms sensitivity {}) gain={}({} dBFS max {} dB)",
        u8::from(params.gate_enabled),
        params.gate_threshold_db,
        params.gate_range_db,
        params.gate_attack_ms,
        params.gate_hold_ms,
        params.gate_release_ms,
        u8::from(params.expander_enabled),
        params.expander_threshold_db,
        params.expander_ratio,
        params.expander_range_db,
        params.expander_attack_ms,
        params.expander_hold_ms,
        params.expander_release_ms,
        if params.high_pass_hz > 0.0 {
            params.high_pass_hz
        } else {
            0.0
        },
        u8::from(params.keystroke_enabled),
        params.keystroke_depth_db,
        params.keystroke_hold_ms,
        params.keystroke_sensitivity,
        u8::from(params.agc_enabled),
        params.agc_target_db,
        params.agc_max_db,
    );
    #[cfg(target_arch = "wasm32")]
    let _ = params;
}

/// Processes a buffer in WebRTC's audio processing module format, full scale
/// S16 inside a float (+-32768), in place.
///
/// Every platform's glue (C++, Java and Objective-C) hands the frame over in
/// this format, so the conversion lives here instead of being repeated four
/// times: the glue stays a pass-through.
///
/// # Safety
/// `ctx` must come from `nf_create` and `buffer` must hold `n_frames *
/// n_channels` readable and writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_process_s16_inplace(
    ctx: *mut NfCtx,
    buffer: *mut f32,
    n_frames: u32,
    n_channels: u32,
) -> i32 {
    if ctx.is_null() || buffer.is_null() || n_channels == 0 || n_channels > 2 {
        return -1;
    }
    let samples = match (n_frames as usize).checked_mul(n_channels as usize) {
        Some(samples) => samples,
        None => return -1,
    };
    if samples == 0 {
        return 0;
    }
    let slice = unsafe { slice::from_raw_parts_mut(buffer, samples) };
    for sample in slice.iter_mut() {
        *sample *= 1.0 / 32768.0;
    }
    let context = unsafe { &mut *ctx };
    context.process(slice, n_channels as usize);
    for sample in slice.iter_mut() {
        let value = *sample * 32768.0;
        *sample = if value.is_finite() {
            value.clamp(-32768.0, 32767.0)
        } else {
            0.0
        };
    }
    0
}

/// Drops the internal state, e.g. after a device or rate change.
///
/// # Safety
/// `ctx` must come from `nf_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_reset(ctx: *mut NfCtx) {
    if ctx.is_null() {
        return;
    }
    let context = unsafe { &mut *ctx };
    context.node = None;
    context.filters.reset();
    context.loudness = Gain::new();
    context.xrun = 0;
    context.rtf = 0.0;
}

/// Reports capabilities and recent timings. `xrun` is reset by the read.
///
/// # Safety
/// `ctx` must come from `nf_create`, `out` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_caps(ctx: *mut NfCtx, out: *mut NfCaps) {
    if ctx.is_null() || out.is_null() {
        return;
    }
    let context = unsafe { &mut *ctx };
    unsafe {
        *out = NfCaps {
            rtf: context.rtf,
            xrun: context.xrun,
            mode_effective: context.effective,
            available: 0b11 | if heavy_ready() { 0b100 } else { 0 },
        }
    };
    context.xrun = 0;
}

/// Frees a context created by `nf_create`.
///
/// # Safety
/// `ctx` must come from `nf_create` and must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_destroy(ctx: *mut NfCtx) {
    if ctx.is_null() {
        return;
    }
    if ctx == ACTIVE.load(Ordering::Acquire) {
        ACTIVE.store(std::ptr::null_mut(), Ordering::Release);
    }
    drop(unsafe { Box::from_raw(ctx) });
}

/// Whether the probe already found DeepFilterNet usable.
fn heavy_ready() -> bool {
    HEAVY.load(Ordering::Acquire) == 1
}

/// Loads DeepFilterNet once and caches the outcome for the process.
///
/// Called from the thread that selects the mode or asks the capability,
/// never from the audio thread: the model allocates the whole graph.
fn probe_heavy() -> bool {
    // The app can remove the pack while it runs (the noise option offers it),
    // so a cached answer holds only while the files are still there.
    match cached_heavy(HEAVY.load(Ordering::Acquire), heavy_pack_present()) {
        Some(answer) => {
            if !answer {
                HEAVY.store(2, Ordering::Release);
            }
            return answer;
        }
        None => {}
    }
    let Ok(mut nodes) = DF_NODES.lock() else {
        return false;
    };
    if nodes.is_empty() {
        match DfNode::new() {
            Some(node) => nodes.push(Box::new(node)),
            None => {
                HEAVY.store(2, Ordering::Release);
                return false;
            }
        }
    }
    HEAVY.store(1, Ordering::Release);
    true
}

/// The cached answer, when it still holds.
///
/// A pack that is no longer on disk wins over a probe that once succeeded:
/// the settings offer to remove it, and without this a process that had loaded
/// it would keep `heavy` on offer and report it as installed. A failed probe
/// is trusted only while the files are absent, so a reinstall gets a new
/// attempt instead of the cached refusal.
fn cached_heavy(cached: u32, pack_present: bool) -> Option<bool> {
    match (cached, pack_present) {
        (_, false) => Some(false),
        (1, true) => Some(true),
        _ => None,
    }
}

/// Whether this build has a pack to load: the files in the app data directory
/// for the pack builds, `true` elsewhere (the model is embedded, or there is
/// no DeepFilterNet at all and `DfNode::new` decides).
fn heavy_pack_present() -> bool {
    #[cfg(all(
        not(feature = "deep"),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    {
        dfpack::pack_available()
    }
    #[cfg(not(all(
        not(feature = "deep"),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    {
        true
    }
}

/// Loads the DeepFilterNet node for the attached context. Called from the
/// thread that selects the mode, never from the audio thread, so loading the
/// model never stalls a capture frame.
fn prepare_heavy() {
    if !DF_ACTIVE.load(Ordering::Acquire).is_null() {
        return;
    }
    if !probe_heavy() {
        // No model: keep the lighter node instead of silence.
        MODE.store(NF_MODE_LIGHT, Ordering::Release);
        return;
    }
    let Ok(mut nodes) = DF_NODES.lock() else {
        return;
    };
    if let Some(node) = nodes.first_mut() {
        let pointer: *mut DfNode = &mut **node;
        DF_ACTIVE.store(pointer, Ordering::Release);
    }
}

/// Marks `ctx` as the capture context the app drives from another thread: the
/// mode selected with `nf_set_mode_global` then applies to it.
///
/// # Safety
/// `ctx` must come from `nf_create` and stay alive until `nf_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_global_attach(ctx: *mut NfCtx) -> i32 {
    if ctx.is_null() {
        return -1;
    }
    let context = unsafe { &mut *ctx };
    context.shared = true;
    context.mode = MODE.load(Ordering::Acquire);
    context.effective = context.mode;
    context.node = None;
    if context.mode == NF_MODE_HEAVY {
        prepare_heavy();
    }
    ACTIVE.store(ctx, Ordering::Release);
    0
}

/// Selects the node from the caller's thread, e.g. the app's settings
/// callback: an attached context switches on its next frame. Nothing here
/// touches the audio thread.
///
/// Returns 0 when applied and -2 when no context is attached yet, which is not
/// an error: the mode is stored and applies when the context attaches.
#[unsafe(no_mangle)]
pub extern "C" fn nf_set_mode_global(mode: u32) -> i32 {
    let wanted = match mode {
        NF_MODE_OFF => NF_MODE_OFF,
        NF_MODE_STRONG => NF_MODE_STRONG,
        NF_MODE_HEAVY => NF_MODE_HEAVY,
        _ => NF_MODE_LIGHT,
    };
    MODE.store(wanted, Ordering::Release);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "[NovyseAudio] node {}",
        match wanted {
            NF_MODE_LIGHT => "light",
            NF_MODE_STRONG => "strong (RNNoise + expander preset)",
            NF_MODE_HEAVY => "heavy",
            _ => "off",
        }
    );
    // The node can add a stage on its own (`strong`): the log follows it.
    log_filters(&effective(FilterParams::load(), wanted));
    if wanted == NF_MODE_HEAVY {
        prepare_heavy();
    } else {
        DF_ACTIVE.store(std::ptr::null_mut(), Ordering::Release);
    }
    if ACTIVE.load(Ordering::Acquire).is_null() {
        return -2;
    }
    0
}

/// Whether `heavy` can run here: the embedded model or the installed pack
/// loads, creates a DFN3 state and accepts one hop.
///
/// The app calls it before offering `heavy`. It runs on the caller's thread
/// (never the audio thread); `0` means the pack is missing, unusable, or built
/// for another ABI. The answer is cached, but the pack itself is checked on
/// every call, so removing or installing it changes the answer immediately.
#[unsafe(no_mangle)]
pub extern "C" fn nf_heavy_available() -> i32 {
    if probe_heavy() { 1 } else { 0 }
}

/// Tells the crate where the app keeps its data: the DeepFilterNet pack is
/// looked up in `<dir>/audio/dfn`, inside the same folder as the database and
/// the plugin cache, so uninstalling the app removes it too.
///
/// The app passes `getApplicationSupportDirectory()` once at startup, because
/// the path is per platform and per identity (development and production
/// builds have different folders); the crate never guesses it. A probe that
/// already ran is repeated against the new directory.
///
/// # Safety
/// `dir` must be null or a NUL-terminated UTF-8 string.
#[cfg(all(
    not(feature = "deep"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_set_data_dir(dir: *const c_char) -> i32 {
    if dir.is_null() {
        return -1;
    }
    let Ok(text) = unsafe { std::ffi::CStr::from_ptr(dir) }.to_str() else {
        return -1;
    };
    if text.is_empty() {
        return -1;
    }
    dfpack::set_data_directory(std::path::Path::new(text));
    // A probe that failed for the previous directory, or against a pack that
    // has since been installed or removed, gets another chance. The nodes stay
    // (the library is not unloaded): only the answer is recomputed.
    HEAVY.store(0, Ordering::Release);
    0
}

/// Builds that cannot load a pack (web, mobile, embedded model): the data
/// directory is accepted for API parity and ignored.
///
/// # Safety
/// `dir` is not dereferenced.
#[cfg(not(all(
    not(feature = "deep"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
)))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nf_set_data_dir(_dir: *const c_char) -> i32 {
    -1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(mode: u32, channels: u32) -> *mut NfCtx {
        let config = NfConfig {
            mode,
            in_rate: NF_RATE,
            in_channels: channels,
            target_rate: NF_RATE,
            model_dir: std::ptr::null(),
        };
        let ctx = unsafe { nf_create(&config) };
        assert!(!ctx.is_null());
        ctx
    }

    fn run(ctx: *mut NfCtx, buffer: &mut [f32], channels: u32) {
        let frames = (buffer.len() / channels as usize) as u32;
        let code = unsafe { nf_process_inplace(ctx, buffer.as_mut_ptr(), frames, channels) };
        assert_eq!(code, 0);
    }

    fn tone(amplitude: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|index| {
                amplitude * (2.0 * std::f32::consts::PI * 440.0 * index as f32 / 48_000.0).sin()
            })
            .collect()
    }

    #[test]
    fn a_removed_pack_is_not_available_any_more() {
        assert_eq!(cached_heavy(1, true), Some(true));
        assert_eq!(
            cached_heavy(1, false),
            Some(false),
            "the pack was removed after the probe succeeded"
        );
        assert_eq!(cached_heavy(2, false), Some(false));
        assert_eq!(cached_heavy(2, true), None, "a reinstall retries");
        assert_eq!(cached_heavy(0, true), None);
        assert_eq!(cached_heavy(0, false), Some(false));
    }

    #[test]
    fn rejects_unsupported_rate_and_channels() {
        let config = NfConfig {
            mode: NF_MODE_LIGHT,
            in_rate: 44_100,
            in_channels: 1,
            target_rate: NF_RATE,
            model_dir: std::ptr::null(),
        };
        assert!(unsafe { nf_create(&config) }.is_null());
        let config = NfConfig {
            mode: NF_MODE_LIGHT,
            in_rate: NF_RATE,
            in_channels: 3,
            target_rate: NF_RATE,
            model_dir: std::ptr::null(),
        };
        assert!(unsafe { nf_create(&config) }.is_null());
    }

    #[test]
    fn off_is_passthrough_with_the_gain_off() {
        let ctx = context(NF_MODE_OFF, 1);
        // The loudness stage is picked independently and its default is on.
        unsafe { (*ctx).filters_params.agc_enabled = false };
        let mut buffer = vec![0.25f32; FRAME];
        let copy = buffer.clone();
        run(ctx, &mut buffer, 1);
        assert_eq!(buffer, copy);
        unsafe { nf_destroy(ctx) };
    }

    #[test]
    fn off_still_lifts_a_quiet_signal_with_the_gain_on() {
        let ctx = context(NF_MODE_OFF, 1);
        let amplitude = 0.002f32;
        let mut peak = 0.0f32;
        for _ in 0..60 {
            let mut buffer: Vec<f32> = (0..FRAME)
                .map(|index| {
                    amplitude
                        * (2.0 * std::f32::consts::PI * 440.0 * index as f32 / 48_000.0).sin()
                })
                .collect();
            run(ctx, &mut buffer, 1);
            peak = buffer.iter().fold(peak, |acc, value| acc.max(value.abs()));
        }
        assert!(peak > amplitude * 2.0, "{peak}");
        unsafe { nf_destroy(ctx) };
    }

    #[test]
    fn silence_stays_silent_and_finite() {
        let ctx = context(NF_MODE_LIGHT, 1);
        for _ in 0..10 {
            let mut buffer = vec![0.0f32; FRAME];
            run(ctx, &mut buffer, 1);
            assert!(buffer.iter().all(|v| v.is_finite() && v.abs() < 1e-6));
        }
        unsafe { nf_destroy(ctx) };
    }

    #[test]
    fn keeps_length_and_range_on_stereo_noise() {
        let ctx = context(NF_MODE_LIGHT, 2);
        let mut buffer: Vec<f32> = (0..FRAME * 2)
            .map(|index| ((index as f32) * 0.13).sin() * 0.05)
            .collect();
        for _ in 0..20 {
            run(ctx, &mut buffer, 2);
        }
        assert_eq!(buffer.len(), FRAME * 2);
        assert!(buffer.iter().all(|v| v.is_finite()));
        assert!(buffer.iter().all(|v| v.abs() <= LIMIT + 1e-3));
        unsafe { nf_destroy(ctx) };
    }

    #[test]
    fn quiet_input_is_raised_towards_target() {
        let ctx = context(NF_MODE_LIGHT, 1);
        let amplitude = 0.002f32;
        let mut buffer = tone(amplitude, FRAME);
        let mut peak_after = 0.0f32;
        for _ in 0..40 {
            run(ctx, &mut buffer, 1);
            peak_after = buffer.iter().fold(peak_after, |acc, v| acc.max(v.abs()));
        }
        assert!(
            peak_after > amplitude * 1.5,
            "gain did not raise the level: {peak_after}"
        );
        unsafe { nf_destroy(ctx) };
    }

    #[test]
    fn caps_report_light_and_count_partial_frames() {
        let ctx = context(NF_MODE_LIGHT, 1);
        let mut buffer = vec![0.01f32; 100];
        run(ctx, &mut buffer, 1);
        let mut caps = NfCaps::default();
        unsafe { nf_caps(ctx, &mut caps) };
        assert_eq!(caps.available & 1, 1);
        assert_eq!(caps.xrun, 1);
        assert!(caps.rtf.is_finite());
        assert_eq!(caps.mode_effective, NF_MODE_LIGHT);
        unsafe { nf_destroy(ctx) };
    }

    #[cfg(feature = "deep")]
    #[test]
    fn heavy_runs_deepfilternet_and_reports_it() {
        let ctx = context(NF_MODE_HEAVY, 1);
        let mut caps = NfCaps::default();
        unsafe { nf_caps(ctx, &mut caps) };
        assert_eq!(caps.available & 0b11, 0b11, "light and strong are always there");
        assert_eq!(
            caps.available & 0b100,
            0b100,
            "DeepFilterNet model must load from the binary"
        );
        assert_eq!(caps.mode_effective, NF_MODE_HEAVY);
        let mut buffer = tone(0.05, FRAME);
        for _ in 0..5 {
            run(ctx, &mut buffer, 1);
        }
        assert!(buffer.iter().all(|value| value.is_finite()));
        unsafe { nf_destroy(ctx) };
    }

    /// The shipped build carries no model: `heavy` runs only when the pack is
    /// installed, and degrades to `light` (never to silence) when it is not.
    #[cfg(not(feature = "deep"))]
    #[test]
    fn heavy_follows_the_installed_pack() {
        let available = nf_heavy_available() == 1;
        let ctx = context(NF_MODE_HEAVY, 1);
        let mut caps = NfCaps::default();
        unsafe { nf_caps(ctx, &mut caps) };
        assert_eq!(
            caps.available & 0b11,
            0b11,
            "light and strong are always there"
        );
        assert_eq!(
            caps.available & 0b100,
            if available { 0b100 } else { 0 },
            "the advertised capability must match the probe"
        );
        assert_eq!(
            caps.mode_effective,
            if available {
                NF_MODE_HEAVY
            } else {
                NF_MODE_LIGHT
            }
        );
        let mut buffer = tone(0.05, FRAME);
        for _ in 0..24 {
            run(ctx, &mut buffer, 1);
        }
        assert!(buffer.iter().all(|value| value.is_finite()));
        if available {
            assert!(
                buffer.iter().any(|value| *value != 0.0),
                "DeepFilterNet must return the enhanced signal, not silence"
            );
        }
        unsafe { nf_destroy(ctx) };
    }

    /// The pack lives inside the app data directory, so uninstalling the app
    /// removes it with the rest (docs/AUDIO.md §20.6).
    #[cfg(all(
        not(feature = "deep"),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    #[test]
    fn pack_lives_inside_the_app_data_dir() {
        if std::env::var_os("NOVYSE_DFN_DIR").is_some() {
            return;
        }
        let base = std::path::Path::new("/tmp/novyse-data-dir-test");
        dfpack::set_data_directory(base);
        assert_eq!(
            dfpack::pack_directory(),
            Some(base.join("audio").join("dfn"))
        );
    }

    /// End-to-end: with `NOVYSE_DFN_DIR` pointing at the installed pack, the
    /// library loads, creates a DFN3 state and enhances 10 ms hops.
    #[cfg(all(
        not(feature = "deep"),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    #[test]
    fn installed_pack_enhances_a_hop() {
        let Ok(dir) = std::env::var("NOVYSE_DFN_DIR") else {
            return;
        };
        let Some(mut pack) = dfpack::DfPack::open_in(std::path::Path::new(&dir)) else {
            panic!("no usable pack in {dir}");
        };
        let mut block = tone(0.05, FRAME);
        for _ in 0..24 {
            assert!(pack.process(&mut block), "the pack refused a 10 ms hop");
        }
        assert!(block.iter().all(|value| value.is_finite()));
        assert!(block.iter().any(|value| *value != 0.0));
    }

    #[test]
    fn strong_pushes_low_level_noise_further_down_than_light() {
        let amplitude = 0.0005f32;
        let mut light = tone(amplitude, FRAME);
        let mut strong = tone(amplitude, FRAME);
        let ctx_light = context(NF_MODE_LIGHT, 1);
        let ctx_strong = context(NF_MODE_STRONG, 1);
        let mut caps = NfCaps::default();
        unsafe { nf_caps(ctx_strong, &mut caps) };
        assert_eq!(caps.mode_effective, NF_MODE_STRONG);
        for _ in 0..40 {
            run(ctx_light, &mut light, 1);
            run(ctx_strong, &mut strong, 1);
        }
        let peak = |buffer: &[f32]| {
            buffer
                .iter()
                .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
        };
        assert!(
            peak(&strong) < peak(&light),
            "strong={} light={}",
            peak(&strong),
            peak(&light)
        );
        unsafe { nf_destroy(ctx_light) };
        unsafe { nf_destroy(ctx_strong) };
    }

    fn loudest(buffer: &[f32]) -> f32 {
        buffer
            .iter()
            .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
    }

    #[test]
    fn global_filters_reach_an_attached_context() {
        let ctx = context(NF_MODE_OFF, 1);
        assert_eq!(unsafe { nf_global_attach(ctx) }, 0);
        let closed = NfFilters {
            gate_enabled: 1,
            gate_threshold_db: -20.0,
            ..Default::default()
        };
        assert_eq!(unsafe { nf_set_filters_global(&closed) }, 0);
        let mut noise = vec![0.001f32; FRAME];
        for _ in 0..40 {
            run(ctx, &mut noise, 1);
        }
        assert!(loudest(&noise) < 0.0005);
        // The atomics are process-wide: leave them off for the other tests.
        assert_eq!(unsafe { nf_set_filters_global(&NfFilters::default()) }, 0);
        unsafe { nf_destroy(ctx) };
    }

    /// The report behind `nf_set_filters_global` being logged: with every stage
    /// off, the microphone has to come through untouched even after a selection
    /// that closed the gate.
    #[test]
    fn switching_every_stage_off_opens_the_chain_again() {
        let ctx = context(NF_MODE_OFF, 1);
        assert_eq!(unsafe { nf_global_attach(ctx) }, 0);
        let closed = NfFilters {
            gate_enabled: 1,
            gate_threshold_db: -20.0,
            gate_range_db: 80.0,
            ..Default::default()
        };
        assert_eq!(unsafe { nf_set_filters_global(&closed) }, 0);
        let mut noise = vec![0.001f32; FRAME];
        for _ in 0..40 {
            run(ctx, &mut noise, 1);
        }
        assert!(loudest(&noise) < 0.0005, "the gate had to close first");
        assert_eq!(unsafe { nf_set_filters_global(&NfFilters::default()) }, 0);
        let mut fresh = vec![0.001f32; FRAME];
        run(ctx, &mut fresh, 1);
        assert!(
            (loudest(&fresh) - 0.001).abs() < 1e-6,
            "a stage was still running: {}",
            loudest(&fresh)
        );
        unsafe { nf_destroy(ctx) };
    }
}
