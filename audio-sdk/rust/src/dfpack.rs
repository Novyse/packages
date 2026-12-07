//! DeepFilterNet from the pack installed inside the app data directory.
//!
//! The shipped binaries carry no model: `audio-sdk/scripts/install-dfn.sh`
//! puts the upstream `libdf` and `DeepFilterNet3_onnx.tar.gz` in
//! `<app support>/audio/dfn`, the same folder that holds the database and the
//! plugin cache, and this module loads them at runtime through the `df_*` C
//! ABI. Uninstalling the app therefore removes the pack with it.
//!
//! The crate never guesses the directory: the app passes
//! `getApplicationSupportDirectory()` to `nf_set_data_dir` once at startup,
//! because that path is per platform (Linux application id, macOS bundle id,
//! Windows `%APPDATA%\Company\Product`) and only the app knows it.
//!
//! Rules:
//! * the library is opened once, on the caller's thread, and never unloaded;
//! * the state is created there too, never on the audio thread (the model
//!   allocates the whole graph: ~180 ms measured on a laptop);
//! * the model is validated before `df_create`, because the upstream loader
//!   panics on a path it cannot read and a panic across `extern "C"` aborts
//!   the process;
//! * macOS: a dylib in the app data directory needs the app's Team ID or the
//!   `disable-library-validation` entitlement (docs/AUDIO.md §20.8).

use std::ffi::{c_char, c_void, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::FRAME;

/// `DeepFilterNet3_onnx.tar.gz`, the model the install script pins:
/// 7.983.136 bytes, sha256 `c94d91f7…63616`.
const MODEL_BYTES: u64 = 7_983_136;
const MODEL_NAME: &str = "DeepFilterNet3_onnx.tar.gz";

#[cfg(target_os = "linux")]
const LIBRARY_NAME: &str = "libdf.so";
#[cfg(target_os = "macos")]
const LIBRARY_NAME: &str = "libdf.dylib";
#[cfg(target_os = "windows")]
const LIBRARY_NAME: &str = "df.dll";

/// Directory the app keeps its data in, from `nf_set_data_dir`.
static DATA_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

type Create = unsafe extern "C" fn(*const c_char, f32, *const c_char) -> *mut c_void;
type Free = unsafe extern "C" fn(*mut c_void);
type FrameLength = unsafe extern "C" fn(*mut c_void) -> usize;
type Process = unsafe extern "C" fn(*mut c_void, *const f32, *mut f32) -> f32;

/// One DeepFilterNet3 state, driven through the upstream C ABI.
pub struct DfPack {
    /// Kept for the process lifetime: the state's code lives here, and the
    /// upstream API has no "unload".
    _library: libloading::Library,
    state: *mut c_void,
    free: Free,
    process: Process,
    /// Separate output buffer: `df_process_frame` does not work in place.
    enhanced: Vec<f32>,
}

// The pack is created on the caller's thread and published to the audio
// thread once, through `DF_ACTIVE`; after that only the audio thread calls
// `process`, so there is no shared mutation and no lock.
unsafe impl Send for DfPack {}

impl DfPack {
    /// Opens the pack of the directory the app passed, or returns `None` when
    /// it is absent or unusable. Runs on the caller's thread.
    pub fn open() -> Option<Self> {
        Self::open_in(&pack_directory()?)
    }

    /// Opens the pack in [dir] (`<dir>/libdf…` + `<dir>/DeepFilterNet3_onnx.tar.gz`).
    pub(crate) fn open_in(dir: &Path) -> Option<Self> {
        let library_path = dir.join(LIBRARY_NAME);
        let model_path = dir.join(MODEL_NAME);
        if !library_path.is_file() || !model_is_usable(&model_path) {
            return None;
        }
        let model = CString::new(model_path.to_str()?.as_bytes()).ok()?;
        // Safety: `dlopen` of a local file, without calling into it yet.
        let library = unsafe { libloading::Library::new(&library_path) }.ok()?;
        let create: Create = unsafe { *library.get(b"df_create\0").ok()? };
        let free: Free = unsafe { *library.get(b"df_free\0").ok()? };
        let frame_length: FrameLength = unsafe { *library.get(b"df_get_frame_length\0").ok()? };
        let process: Process = unsafe { *library.get(b"df_process_frame\0").ok()? };
        // Safety: the model was checked above; 100 dB is "no attenuation
        // limit", the upstream default. A model this library cannot read
        // panics inside the call, hence the validation before it.
        let state = unsafe { create(model.as_ptr(), 100.0, std::ptr::null()) };
        if state.is_null() {
            return None;
        }
        // Safety: the state was created here and is freed once, below, before
        // the library is dropped. A pack with another hop is not ours.
        if unsafe { frame_length(state) } != FRAME {
            unsafe { free(state) };
            return None;
        }
        Some(Self {
            _library: library,
            state,
            free,
            process,
            enhanced: vec![0.0; FRAME],
        })
    }

    /// Enhances exactly one 10 ms hop in place. The output is late by the
    /// model's look-ahead (30 ms for DFN3): the caller cannot take it back.
    pub fn process(&mut self, block: &mut [f32]) -> bool {
        if self.state.is_null() || block.len() != FRAME {
            return false;
        }
        // Safety: the state is valid, both buffers hold one hop, and the
        // output buffer is separate from the input.
        unsafe { (self.process)(self.state, block.as_ptr(), self.enhanced.as_mut_ptr()) };
        if self.enhanced.iter().any(|value| !value.is_finite()) {
            return false;
        }
        block.copy_from_slice(&self.enhanced);
        true
    }
}

impl Drop for DfPack {
    fn drop(&mut self) {
        if self.state.is_null() {
            return;
        }
        // Safety: the state came from this library and is freed once; the
        // library field drops after this method, so the code is still mapped.
        unsafe { (self.free)(self.state) };
        self.state = std::ptr::null_mut();
    }
}

/// Whether the pack is on disk right now: the library and a model of the
/// pinned size and magic.
pub(crate) fn pack_available() -> bool {
    let Some(dir) = pack_directory() else {
        return false;
    };
    dir.join(LIBRARY_NAME).is_file() && model_is_usable(&dir.join(MODEL_NAME))
}

/// Records the app data directory (`getApplicationSupportDirectory`).
pub(crate) fn set_data_directory(dir: &Path) {
    if let Ok(mut slot) = DATA_DIR.lock() {
        *slot = Some(dir.to_path_buf());
    }
}

/// `<app support>/audio/dfn`, or `$NOVYSE_DFN_DIR` when set (tests and
/// debugging a pack outside the app folder).
///
/// `None` when the app has not told the crate where its data lives: the crate
/// never guesses an application identity.
pub(crate) fn pack_directory() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("NOVYSE_DFN_DIR") {
        return Some(PathBuf::from(dir));
    }
    let base = DATA_DIR.lock().ok()?.clone()?;
    Some(base.join("audio").join("dfn"))
}

/// Refuses a missing, truncated or foreign model before the upstream loader
/// sees it: the pinned file is checked by exact size and gzip magic.
fn model_is_usable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() != MODEL_BYTES {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && magic == [0x1f, 0x8b]
}
