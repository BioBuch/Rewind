use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int, c_void};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{IUnknown, Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, HANDLE, HMODULE};
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpRecoResult, ISpRecognizer, SpInprocRecognizer,
    SpObjectToken, SpObjectTokenCategory, SPCAT_AUDIOIN, SPEI_RECOGNITION, SPEVENT, SPPHRASE,
    SPRAF_Active, SPRAF_TopLevel, SPRST_ACTIVE, SPRS_ACTIVE, SPSTATEHANDLE, SPWT_LEXICAL,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, CREATE_NO_WINDOW, INFINITE,
};

use crate::audio::WasapiTrackStream;
use crate::config::{AppConfig, AppLanguage};
use crate::win_ffi::{is_packaged, to_wide_null};

const SHERPA_RUNTIME_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts-lib.tar.bz2";
const SHERPA_RUNTIME_SHA256: &str = "9cc076103d8d9fbf2d6b50c1fbb084080efc076fc6a2cf45f54c5a02e9eab9a2";
const SHERPA_MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2";
const SHERPA_MODEL_SHA256: &str = "68447f4fbc67e70eee3a93961f36e81e98f47aef73ce7e7ca00885c6cd3616a6";
const SHERPA_RUNTIME_DIR: &str = "sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts";
const SHERPA_MODEL_DIR: &str = "sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20";
const OLD_SHERPA_MODEL_DIR: &str = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01-mobile";
const MODEL_ENCODER: &str = "encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx";
const MODEL_DECODER: &str = "decoder-epoch-13-avg-2-chunk-16-left-64.onnx";
const MODEL_JOINER: &str = "joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx";
const MODEL_FILES: [&str; 5] = [
    MODEL_ENCODER,
    MODEL_DECODER,
    MODEL_JOINER,
    "tokens.txt",
    "en.phone",
];

pub fn normalize_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn build_phrase_aliases(lang: AppLanguage) -> Vec<String> {
    let mut out = vec![
        "rewind clip that".to_owned(),
        "rewind clip it".to_owned(),
        "rewind clip dat".to_owned(),
        "rewind clip det".to_owned(),
        "rewind clipped that".to_owned(),
    ];
    match lang {
        AppLanguage::Deutsch => {
            out.push("rewind clip das".to_owned());
            out.push("rewind clip es".to_owned());
        }
        AppLanguage::Greek => {
            out.push("rewind kopse to".to_owned());
            out.push("rewind kopse afto".to_owned());
        }
        AppLanguage::English
        | AppLanguage::ArabicEgypt
        | AppLanguage::Russian
        | AppLanguage::French => {}
    }
    out
}

pub fn build_kws_keywords_buf_for_lang(lang: AppLanguage) -> String {
    let mut lines = vec![
        "R IY1 W AY0 N D K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY1 N D K L IH1 P DH AE1 T @rewind_clip_that",
        "R IH0 W AY1 N D K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY0 W AY1 N K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY1 N K L IH1 P DH AE1 T @rewind_clip_that",
        "R IH0 W AY1 N K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P D AE1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IH1 P D AE1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P D AE1 T @rewind_clip_that",
        "R IH0 W AY1 N K L IH1 P D AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P DH AH0 T @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P DH AH0 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P D AH0 T @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P D AH0 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P IH1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IH1 P IH1 T @rewind_clip_that",
        "R IY1 W AY1 N D K L IH1 P IH1 T @rewind_clip_that",
        "R IH0 W AY1 N D K L IH1 P IH1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P IH1 T @rewind_clip_that",
        "R IY0 W AY1 N K L IH1 P IH1 T @rewind_clip_that",
        "R IY1 W AY1 N K L IH1 P IH1 T @rewind_clip_that",
        "R IH0 W AY1 N K L IH1 P IH1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IY1 P DH AE1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IY1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY1 N D K L IY1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IY1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IY1 P D AE1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IY1 P D AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P DH AA1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P D AA1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IY1 P DH AA1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IY1 P D AA1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P Z AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P TH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P DH EH1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH0 P DH AE1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IH0 P DH AE1 T @rewind_clip_that",
        "R IH0 W AY1 N D K L IH0 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY1 N T K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 V AY1 N D K L IH1 P DH AE1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IY1 P IH1 T @rewind_clip_that",
        "R IY0 W AY1 N D K L IY1 P IH1 T @rewind_clip_that",
        "R IY1 W AY0 N K L IY1 P IH1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P IY1 T @rewind_clip_that",
        "R IY1 W AY0 N D K L IH1 P DH AE1 @rewind_clip_that",
        "R IY0 W AY1 N D K L IH1 P DH AE1 @rewind_clip_that",
        "R IH0 W AY1 N D K L IH1 P DH AE1 @rewind_clip_that",
        "R IY1 W AY0 N K L IH1 P DH AE1 @rewind_clip_that",
    ];
    match lang {
        AppLanguage::Deutsch => {
            lines.extend_from_slice(&[
                "R IY1 W AY0 N D K L IH1 P D AH0 S @rewind_clip_that",
                "R IY1 W AY0 N D K L IH1 P D AE1 S @rewind_clip_that",
                "R IY1 W AY0 N D K L IH1 P D AA1 S @rewind_clip_that",
                "R IY1 W AY0 N K L IH1 P D AH0 S @rewind_clip_that",
                "R IY1 W AY0 N K L IH1 P D AE1 S @rewind_clip_that",
                "R IY1 W AY0 N D K L IH1 P EH1 S @rewind_clip_that",
                "R IY1 W AY0 N K L IH1 P EH1 S @rewind_clip_that",
            ]);
        }
        AppLanguage::Greek => {
            lines.extend_from_slice(&[
                "R IY1 W AY0 N D K AO1 P S EH0 T OW1 @rewind_clip_that",
                "R IY1 W AY0 N D K OW1 P S EH0 T OW1 @rewind_clip_that",
                "R IY1 W AY0 N K AO1 P S EH0 T OW1 @rewind_clip_that",
                "R IY1 W AY0 N D K AO1 P S EH0 AA0 F T AO1 @rewind_clip_that",
                "R IY1 W AY0 N K AO1 P S EH0 AA0 F T AO1 @rewind_clip_that",
                "R IY1 W AY0 N D S AO1 S EH0 T OW1 @rewind_clip_that",
            ]);
        }
        AppLanguage::English
        | AppLanguage::ArabicEgypt
        | AppLanguage::Russian
        | AppLanguage::French => {}
    }
    lines.join("\n")
}

pub struct VoiceTriggerGate {
    target_norm: String,
    aliases: Vec<String>,
    cooldown: Duration,
    last_fired: Option<Instant>,
}

impl VoiceTriggerGate {
    pub fn new(_phrase: &str) -> Self {
        Self::new_for_lang(AppLanguage::English)
    }

    pub fn new_for_lang(lang: AppLanguage) -> Self {
        let target_norm = "rewind clip that".to_owned();
        let aliases = build_phrase_aliases(lang);
        Self {
            target_norm,
            aliases,
            cooldown: Duration::from_secs(5),
            last_fired: None,
        }
    }

    pub fn should_fire(&mut self, heard: &str, confidence: i8, now: Instant) -> bool {
        let eng = if confidence < 0 { 0.0 } else { 1.0 };
        self.should_fire_with_score(heard, confidence, eng, now)
    }

    pub fn should_fire_with_score(
        &mut self,
        heard: &str,
        confidence: i8,
        engine_conf: f32,
        now: Instant,
    ) -> bool {
        if confidence < -1 || (confidence < 0 && engine_conf < 0.15) {
            return false;
        }
        let heard_norm = normalize_phrase(heard);
        if heard_norm != self.target_norm && !self.aliases.iter().any(|a| a == &heard_norm) {
            return false;
        }
        if let Some(prev) = self.last_fired {
            if now.duration_since(prev) < self.cooldown {
                return false;
            }
        }
        self.last_fired = Some(now);
        true
    }
}

pub struct VoiceTriggerManager {
    enabled: bool,
    phrase: String,
    mic_device: String,
    language: AppLanguage,
    worker: Option<(JoinHandle<()>, Arc<AtomicBool>, isize)>,
    status: Arc<Mutex<Option<String>>>,
}

impl Default for VoiceTriggerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceTriggerManager {
    pub fn new() -> Self {
        Self {
            enabled: false,
            phrase: String::new(),
            mic_device: String::new(),
            language: AppLanguage::English,
            worker: None,
            status: Arc::new(Mutex::new(None)),
        }
    }

    pub fn status(&self) -> Option<String> {
        self.status.lock().ok().and_then(|g| g.clone())
    }

    pub fn status_slot(&self) -> Arc<Mutex<Option<String>>> {
        self.status.clone()
    }

    pub fn stop(&mut self) {
        if let Some((handle, stop_flag, wake_raw)) = self.worker.take() {
            stop_flag.store(true, Ordering::Release);
            if wake_raw != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(wake_raw as *mut _));
                }
            }
            let _ = handle.join();
            if wake_raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(wake_raw as *mut _));
                }
            }
        }
        self.enabled = false;
        self.phrase.clear();
        self.phrase.shrink_to_fit();
        self.mic_device.clear();
        self.mic_device.shrink_to_fit();
        if let Ok(mut g) = self.status.lock() {
            *g = None;
        }
    }

    pub fn sync(&mut self, enabled: bool, phrase: &str, on_trigger: Arc<dyn Fn() + Send + Sync>) {
        self.sync_with_lang(enabled, phrase, "", AppLanguage::English, on_trigger);
    }

    pub fn sync_with_lang(
        &mut self,
        enabled: bool,
        phrase: &str,
        mic_device: &str,
        language: AppLanguage,
        on_trigger: Arc<dyn Fn() + Send + Sync>,
    ) {
        if !enabled {
            self.stop();
            return;
        }
        let cleaned: String = phrase
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let target = if cleaned.is_empty() {
            "rewind clip that".to_owned()
        } else {
            cleaned
        };
        if self.enabled
            && self.phrase == target
            && self.mic_device == mic_device
            && self.language == language
            && self.worker.is_some()
        {
            return;
        }
        self.stop();
        let stop_event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(h) => h,
            Err(_) => {
                if let Ok(mut g) = self.status.lock() {
                    *g = Some("Voice trigger event unavailable".to_owned());
                }
                return;
            }
        };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_w = stop_flag.clone();
        let status_w = self.status.clone();
        let wake_raw = stop_event.0 as isize;
        let target_w = target.clone();
        let mic_w = mic_device.to_owned();
        let Ok(handle) = thread::Builder::new()
            .name("rewind-voice-trigger".to_owned())
            .spawn(move || {
                run_voice_worker(target_w, mic_w, language, stop_w, wake_raw, status_w, on_trigger);
            })
        else {
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            return;
        };
        self.enabled = true;
        self.phrase = target;
        self.mic_device = mic_device.to_owned();
        self.language = language;
        self.worker = Some((handle, stop_flag, wake_raw));
    }
}

impl Drop for VoiceTriggerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_status(slot: &Arc<Mutex<Option<String>>>, msg: impl Into<String>) {
    if let Ok(mut g) = slot.lock() {
        *g = Some(msg.into());
    }
}

#[repr(C)]
struct SherpaOnnxOnlineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineParaformerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineNemoCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineToneCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineModelConfig {
    transducer: SherpaOnnxOnlineTransducerModelConfig,
    paraformer: SherpaOnnxOnlineParaformerModelConfig,
    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
}

#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct SherpaOnnxKeywordSpotterConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    max_active_paths: i32,
    num_trailing_blanks: i32,
    keywords_score: c_float,
    keywords_threshold: c_float,
    keywords_file: *const c_char,
    keywords_buf: *const c_char,
    keywords_buf_size: i32,
}

#[repr(C)]
struct SherpaOnnxKeywordResult {
    keyword: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    count: i32,
    timestamps: *mut c_float,
    start_time: c_float,
    json: *const c_char,
}

type FnCreateKws = unsafe extern "C" fn(*const SherpaOnnxKeywordSpotterConfig) -> *const c_void;
type FnDestroyKws = unsafe extern "C" fn(*const c_void);
type FnCreateStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnDestroyStream = unsafe extern "C" fn(*const c_void);
type FnAcceptWaveform = unsafe extern "C" fn(*const c_void, c_int, *const c_float, c_int);
type FnIsReady = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type FnDecodeStream = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetResult = unsafe extern "C" fn(*const c_void, *const c_void) -> *const SherpaOnnxKeywordResult;
type FnDestroyResult = unsafe extern "C" fn(*const SherpaOnnxKeywordResult);
type FnResetStream = unsafe extern "C" fn(*const c_void, *const c_void);

struct SherpaKwsApi {
    module: HMODULE,
    create_kws: FnCreateKws,
    destroy_kws: FnDestroyKws,
    create_stream: FnCreateStream,
    destroy_stream: FnDestroyStream,
    accept_waveform: FnAcceptWaveform,
    is_ready: FnIsReady,
    decode_stream: FnDecodeStream,
    get_result: FnGetResult,
    destroy_result: FnDestroyResult,
    reset_stream: FnResetStream,
}

impl SherpaKwsApi {
    unsafe fn load(dll_path: &Path) -> Option<Self> {
        let w = to_wide_null(&dll_path.to_string_lossy());
        let module = LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH).ok()?;
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let p = GetProcAddress(module, windows::core::PCSTR($name.as_ptr()));
                let Some(f) = p else {
                    let _ = FreeLibrary(module);
                    return None;
                };
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(f)
            }};
        }
        Some(Self {
            module,
            create_kws: sym!(b"SherpaOnnxCreateKeywordSpotter\0", FnCreateKws),
            destroy_kws: sym!(b"SherpaOnnxDestroyKeywordSpotter\0", FnDestroyKws),
            create_stream: sym!(b"SherpaOnnxCreateKeywordStream\0", FnCreateStream),
            destroy_stream: sym!(b"SherpaOnnxDestroyOnlineStream\0", FnDestroyStream),
            accept_waveform: sym!(b"SherpaOnnxOnlineStreamAcceptWaveform\0", FnAcceptWaveform),
            is_ready: sym!(b"SherpaOnnxIsKeywordStreamReady\0", FnIsReady),
            decode_stream: sym!(b"SherpaOnnxDecodeKeywordStream\0", FnDecodeStream),
            get_result: sym!(b"SherpaOnnxGetKeywordResult\0", FnGetResult),
            destroy_result: sym!(b"SherpaOnnxDestroyKeywordResult\0", FnDestroyResult),
            reset_stream: sym!(b"SherpaOnnxResetKeywordStream\0", FnResetStream),
        })
    }
}

impl Drop for SherpaKwsApi {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

fn runtime_dll(exe_dir: &Path, kws_root: &Path, packaged: bool) -> PathBuf {
    let bundled = exe_dir.join("sherpa-onnx").join("sherpa-onnx-c-api.dll");
    if packaged || bundled.is_file() {
        return bundled;
    }
    let rt = kws_root.join(SHERPA_RUNTIME_DIR);
    let lib_dll = rt.join("lib").join("sherpa-onnx-c-api.dll");
    if lib_dll.is_file() {
        lib_dll
    } else {
        let bin_dll = rt.join("bin").join("sherpa-onnx-c-api.dll");
        if bin_dll.is_file() {
            bin_dll
        } else {
            lib_dll
        }
    }
}

fn kws_paths() -> (PathBuf, PathBuf) {
    let base = AppConfig::app_data_dir().join("kws");
    let exe = std::env::current_exe().unwrap_or_default();
    let exe_dir = exe.parent().unwrap_or(Path::new(""));
    let model_dir = base.join(SHERPA_MODEL_DIR);
    (runtime_dll(exe_dir, &base, is_packaged()), model_dir)
}

fn model_files_ready(model_dir: &Path) -> bool {
    MODEL_FILES.iter().all(|name| model_dir.join(name).is_file())
}

fn remove_unused_kws_files(kws_root: &Path) {
    let runtime = kws_root.join(SHERPA_RUNTIME_DIR);
    let model = kws_root.join(SHERPA_MODEL_DIR);
    for archive in ["runtime.tar.bz2", "model.tar.bz2"] {
        let _ = std::fs::remove_file(kws_root.join(archive));
    }
    let _ = std::fs::remove_dir_all(kws_root.join(OLD_SHERPA_MODEL_DIR));
    let _ = std::fs::remove_dir_all(model.join("test_wavs"));
    if runtime.join("lib").join("sherpa-onnx-c-api.dll").is_file() {
        let _ = std::fs::remove_dir_all(runtime.join("bin"));
    }
    for entry in std::fs::read_dir(&model).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".onnx") && !MODEL_FILES.contains(&&*name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn archive_paths_are_safe(tar_path: &Path) -> bool {
    let Ok(out) = Command::new(crate::win_ffi::system_exe("tar.exe"))
        .args(["-tjf", &tar_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let listing = String::from_utf8_lossy(&out.stdout);
    let mut saw_entry = false;
    for raw_line in listing.lines() {
        let entry = raw_line.trim();
        if entry.is_empty() {
            continue;
        }
        saw_entry = true;
        if entry.starts_with('/') || entry.starts_with('\\') || entry.contains(':') {
            crate::log::error(
                "voice_trigger",
                &format!("rejected unsafe archive path: {entry}"),
            );
            return false;
        }
        for comp in entry.split(['/', '\\']) {
            if comp == ".." {
                crate::log::error(
                    "voice_trigger",
                    &format!("rejected traversal archive path: {entry}"),
                );
                return false;
            }
        }
    }
    saw_entry
}

fn download_and_extract_tar_bz2(
    url: &str,
    expected_sha256: &str,
    tar_path: &Path,
    dest_dir: &Path,
    status: &Arc<Mutex<Option<String>>>,
    stop: &AtomicBool,
) -> bool {
    let mut child = match Command::new(crate::win_ffi::system_exe("curl.exe"))
        .args([
            "-fSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "-A",
            "Rewind-VoiceTrigger",
            "-o",
            &tar_path.to_string_lossy(),
        ])
        .args(crate::updater::CURL_STOP_WHEN_STALLED)
        .args(["--", url])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let dl_ok = loop {
        if stop.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    };
    if !dl_ok {
        return false;
    }
    match crate::updater::sha256_file_hex(tar_path) {
        Ok(actual) if actual.eq_ignore_ascii_case(expected_sha256) => {}
        Ok(actual) => {
            crate::log::error(
                "voice_trigger",
                &format!("SHA-256 mismatch for {url}: expected {expected_sha256}, got {actual}"),
            );
            set_status(status, "Voice model verification failed (SHA-256 mismatch)");
            return false;
        }
        Err(e) => {
            crate::log::error("voice_trigger", &format!("SHA-256 check failed: {e}"));
            set_status(status, "Voice model verification failed");
            return false;
        }
    }
    if !archive_paths_are_safe(tar_path) {
        set_status(status, "Voice model archive rejected (unsafe path)");
        return false;
    }
    Command::new(crate::win_ffi::system_exe("tar.exe"))
        .args([
            "-xjf",
            &tar_path.to_string_lossy(),
            "-C",
            &dest_dir.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .is_ok_and(|s| s.success())
}

fn ensure_sherpa_kws_assets(
    stop: &Arc<AtomicBool>,
    status: &Arc<Mutex<Option<String>>>,
) -> Option<(PathBuf, PathBuf)> {
    let (dll, model_dir) = kws_paths();
    let kws_root = AppConfig::app_data_dir().join("kws");
    if dll.is_file() && model_files_ready(&model_dir) {
        remove_unused_kws_files(&kws_root);
        return Some((dll, model_dir));
    }
    if stop.load(Ordering::Acquire) {
        return None;
    }
    if is_packaged() && !dll.is_file() {
        crate::log::error("voice_trigger", &format!("bundled speech engine missing: {}", dll.display()));
        set_status(status, "The speech engine is missing from this copy of Rewind. Reinstall Rewind from the Microsoft Store.");
        return None;
    }

    let _ = std::fs::create_dir_all(&kws_root);
    set_status(status, "Downloading neural speech model (~40 MB)...");

    if !is_packaged() && !dll.is_file() {
        let rt_tar = kws_root.join("runtime.tar.bz2");
        if !stop.load(Ordering::Acquire) {
            let _ = download_and_extract_tar_bz2(
                SHERPA_RUNTIME_URL,
                SHERPA_RUNTIME_SHA256,
                &rt_tar,
                &kws_root,
                status,
                stop,
            );
        }
        let _ = std::fs::remove_file(&rt_tar);
    }

    if !model_files_ready(&model_dir) && !stop.load(Ordering::Acquire) {
        let md_tar = kws_root.join("model.tar.bz2");
        let _ = download_and_extract_tar_bz2(
            SHERPA_MODEL_URL,
            SHERPA_MODEL_SHA256,
            &md_tar,
            &kws_root,
            status,
            stop,
        );
        let _ = std::fs::remove_file(&md_tar);
    }

    if dll.is_file() && model_files_ready(&model_dir) {
        remove_unused_kws_files(&kws_root);
        Some((dll, model_dir))
    } else {
        None
    }
}

fn run_voice_worker(
    phrase: String,
    mic_device: String,
    language: AppLanguage,
    stop: Arc<AtomicBool>,
    stop_event_raw: isize,
    status: Arc<Mutex<Option<String>>>,
    on_trigger: Arc<dyn Fn() + Send + Sync>,
) {
    if let Some((dll_path, model_dir)) = ensure_sherpa_kws_assets(&stop, &status) {
        if !stop.load(Ordering::Acquire)
            && run_sherpa_kws_loop(
                &dll_path,
                &model_dir,
                &phrase,
                &mic_device,
                language,
                &stop,
                &status,
                &on_trigger,
            )
        {
            return;
        }
    }
    if !stop.load(Ordering::Acquire) {
        run_sapi_worker(phrase, language, stop, stop_event_raw, status, on_trigger);
    }
}

const LOUD_ENOUGH_FOR_SPEECH: f32 = 0.002;
const PRE_ROLL_SAMPLES: usize = 8000;

struct VoiceFrontEnd {
    prev_x: f32,
    prev_y: f32,
    noise_floor: f32,
    agc_env: f32,
    noise_peak: f32,
    recent_loud: u16,
}

impl VoiceFrontEnd {
    fn new() -> Self {
        Self {
            prev_x: 0.0,
            prev_y: 0.0,
            noise_floor: 0.0005,
            agc_env: 0.05,
            noise_peak: 0.0005,
            recent_loud: 0,
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn process_chunk(&mut self, samples: &mut [f32]) -> (bool, f32) {
        if samples.is_empty() {
            return (false, 1.0);
        }
        let mut sum_sq = 0.0_f32;
        for x in samples.iter_mut() {
            let y = 0.969 * (self.prev_y + *x - self.prev_x);
            self.prev_x = *x;
            self.prev_y = y;
            *x = y;
            sum_sq += y * y;
        }
        let rms = (sum_sq / samples.len() as f32).sqrt();
        if rms < self.noise_floor * 2.5 {
            self.noise_floor = (self.noise_floor * 0.985 + rms * 0.015).clamp(0.00015, 0.025);
        }
        let active = rms >= (self.noise_floor * 2.2).max(0.00035);
        if active && rms > 0.0005 {
            if rms > self.agc_env {
                self.agc_env = self.agc_env * 0.65 + rms * 0.35;
            } else {
                self.agc_env = self.agc_env * 0.96 + rms * 0.04;
            }
        }
        let gain = (0.14 / self.agc_env.max(0.004)).clamp(1.0, 14.0);
        self.noise_peak *= if rms > self.noise_peak { 1.03 } else { 0.9997 };
        self.noise_peak = self.noise_peak.clamp(0.0001, LOUD_ENOUGH_FOR_SPEECH);
        let loud = active && rms >= (self.noise_peak * 1.25).min(LOUD_ENOUGH_FOR_SPEECH);
        self.recent_loud = ((self.recent_loud << 1) | u16::from(loud)) & 0x3FF;
        (self.recent_loud.count_ones() >= 3, gain)
    }
}

fn listening_status_msg(language: AppLanguage) -> &'static str {
    match language {
        AppLanguage::Deutsch => {
            "Bereit für \"Rewind, clip das\" / \"Rewind, clip that\" (Neural KWS)"
        }
        AppLanguage::Greek => {
            "Έτοιμο για \"Rewind, κόψε το\" / \"Rewind, clip that\" (Neural KWS)"
        }
        AppLanguage::English
        | AppLanguage::ArabicEgypt
        | AppLanguage::Russian
        | AppLanguage::French => {
            "Listening for \"Rewind, clip that\" / \"Rewind, clip it\" (Neural KWS)"
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_sherpa_kws_loop(
    dll_path: &Path,
    model_dir: &Path,
    phrase: &str,
    mic_device: &str,
    language: AppLanguage,
    stop: &Arc<AtomicBool>,
    status: &Arc<Mutex<Option<String>>>,
    on_trigger: &Arc<dyn Fn() + Send + Sync>,
) -> bool {
    let kw_buf_str = build_kws_keywords_buf_for_lang(language);
    if kw_buf_str.is_empty() {
        return false;
    }

    let Some(api) = (unsafe { SherpaKwsApi::load(dll_path) }) else {
        crate::log::warn(
            "voice_trigger",
            &format!("failed to load Sherpa KWS DLL: {}", dll_path.display()),
        );
        return false;
    };

    let enc = CString::new(
        model_dir
            .join(MODEL_ENCODER)
            .to_string_lossy()
            .as_ref(),
    )
    .ok();
    let dec = CString::new(
        model_dir
            .join(MODEL_DECODER)
            .to_string_lossy()
            .as_ref(),
    )
    .ok();
    let joi = CString::new(
        model_dir
            .join(MODEL_JOINER)
            .to_string_lossy()
            .as_ref(),
    )
    .ok();
    let tok = CString::new(model_dir.join("tokens.txt").to_string_lossy().as_ref()).ok();
    let prov = CString::new("cpu").ok();
    let unit = CString::new("cjkchar").ok();
    let empty = CString::new("").ok();
    let kw_c = CString::new(kw_buf_str.as_str()).ok();

    let (
        Some(enc),
        Some(dec),
        Some(joi),
        Some(tok),
        Some(prov),
        Some(unit),
        Some(empty),
        Some(kw_c),
    ) = (enc, dec, joi, tok, prov, unit, empty, kw_c)
    else {
        return false;
    };

    let cfg = SherpaOnnxKeywordSpotterConfig {
        feat_config: SherpaOnnxFeatureConfig {
            sample_rate: 16_000,
            feature_dim: 80,
        },
        model_config: SherpaOnnxOnlineModelConfig {
            transducer: SherpaOnnxOnlineTransducerModelConfig {
                encoder: enc.as_ptr(),
                decoder: dec.as_ptr(),
                joiner: joi.as_ptr(),
            },
            paraformer: SherpaOnnxOnlineParaformerModelConfig {
                encoder: empty.as_ptr(),
                decoder: empty.as_ptr(),
            },
            zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig {
                model: empty.as_ptr(),
            },
            tokens: tok.as_ptr(),
            num_threads: 1,
            provider: prov.as_ptr(),
            debug: 0,
            model_type: empty.as_ptr(),
            modeling_unit: unit.as_ptr(),
            bpe_vocab: empty.as_ptr(),
            tokens_buf: std::ptr::null(),
            tokens_buf_size: 0,
            nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig {
                model: empty.as_ptr(),
            },
            t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig {
                model: empty.as_ptr(),
            },
        },
        max_active_paths: 8,
        num_trailing_blanks: 1,
        keywords_score: 3.2,
        keywords_threshold: 0.02,
        keywords_file: std::ptr::null(),
        keywords_buf: kw_c.as_ptr(),
        keywords_buf_size: kw_c.as_bytes().len() as i32,
    };

    let kws = unsafe { (api.create_kws)(&cfg) };
    if kws.is_null() {
        crate::log::warn("voice_trigger", "SherpaOnnxCreateKeywordSpotter returned null");
        return false;
    }
    let stream = unsafe { (api.create_stream)(kws) };
    if stream.is_null() {
        crate::log::warn("voice_trigger", "SherpaOnnxCreateKeywordStream returned null");
        unsafe { (api.destroy_kws)(kws) };
        return false;
    }

    let mut mic_opt = WasapiTrackStream::open_microphone(mic_device);
    if mic_opt.is_none() {
        crate::log::warn(
            "voice_trigger",
            &format!("microphone unavailable on start (hint={mic_device:?}); retrying"),
        );
        set_status(status, "Microphone busy or unavailable — retrying");
    } else {
        crate::log::info(
            "voice_trigger",
            &format!("Neural KWS active (mic={mic_device:?}, lang={language:?})"),
        );
        set_status(status, listening_status_msg(language));
    }
    let _ = phrase;
    let mut gate = VoiceTriggerGate::new_for_lang(language);
    let mut frontend = VoiceFrontEnd::new();
    let mut mono_16k: Vec<f32> = Vec::with_capacity(2048);
    let mut gained_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut pre_roll: Vec<f32> = Vec::with_capacity(PRE_ROLL_SAMPLES);
    let mut decim_acc = 0.0_f32;
    let mut decim_cnt = 0_usize;
    let mut hangover_chunks = 0_u32;

    while !stop.load(Ordering::Acquire) {
        let Some(mic) = mic_opt.as_mut() else {
            thread::sleep(Duration::from_millis(250));
            mic_opt = WasapiTrackStream::open_microphone(mic_device);
            if mic_opt.is_some() {
                frontend.reset();
                pre_roll.clear();
                decim_acc = 0.0;
                decim_cnt = 0;
                hangover_chunks = 0;
                unsafe {
                    (api.reset_stream)(kws, stream);
                }
                crate::log::info(
                    "voice_trigger",
                    &format!("microphone reconnected (mic={mic_device:?})"),
                );
                set_status(status, listening_status_msg(language));
            }
            continue;
        };
        if mic.device_lost {
            mic_opt = None;
            crate::log::warn("voice_trigger", "microphone device lost; retrying");
            set_status(status, "Microphone busy or unavailable — retrying");
            continue;
        }
        let pcm = mic.drain_pcm_raw(100, false);
        if !pcm.is_empty() {
            mono_16k.clear();
            for frame in pcm.as_chunks::<4>().0 {
                let l = i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0;
                let r = i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768.0;
                let m = if r.abs() < 1e-4 && l.abs() > 1e-4 {
                    l
                } else if l.abs() < 1e-4 && r.abs() > 1e-4 {
                    r
                } else {
                    0.5 * (l + r)
                };
                decim_acc += m;
                decim_cnt += 1;
                if decim_cnt == 3 {
                    mono_16k.push(decim_acc / 3.0);
                    decim_acc = 0.0;
                    decim_cnt = 0;
                }
            }
            let (speech_active, agc_gain) = frontend.process_chunk(&mut mono_16k);
            let prev_hangover = hangover_chunks;
            if speech_active {
                hangover_chunks = 85;
            } else {
                hangover_chunks = hangover_chunks.saturating_sub(1);
            }
            if prev_hangover > 0 && hangover_chunks == 0 {
                unsafe {
                    (api.reset_stream)(kws, stream);
                }
            }

            if hangover_chunks > 0 && !mono_16k.is_empty() {
                unsafe {
                    if prev_hangover == 0 && !pre_roll.is_empty() {
                        gained_buf.clear();
                        gained_buf.extend(
                            pre_roll.iter().map(|&v| (v * agc_gain).clamp(-0.98, 0.98)),
                        );
                        (api.accept_waveform)(
                            stream,
                            16_000,
                            gained_buf.as_ptr(),
                            gained_buf.len() as i32,
                        );
                        pre_roll.clear();
                    }
                    gained_buf.clear();
                    gained_buf
                        .extend(mono_16k.iter().map(|&v| (v * agc_gain).clamp(-0.98, 0.98)));
                    (api.accept_waveform)(
                        stream,
                        16_000,
                        gained_buf.as_ptr(),
                        gained_buf.len() as i32,
                    );
                    while (api.is_ready)(kws, stream) != 0 {
                        (api.decode_stream)(kws, stream);
                    }
                    let res = (api.get_result)(kws, stream);
                    if !res.is_null() {
                        let kw_ptr = (*res).keyword;
                        if !kw_ptr.is_null() {
                            let kw_str = CStr::from_ptr(kw_ptr).to_string_lossy().into_owned();
                            if !kw_str.is_empty() {
                                (api.reset_stream)(kws, stream);
                                if gate.should_fire(&kw_str, 1, Instant::now()) {
                                    crate::log::info(
                                        "voice_trigger",
                                        &format!("KWS detected {kw_str:?}; triggering clip save"),
                                    );
                                    on_trigger();
                                }
                            }
                        }
                        (api.destroy_result)(res);
                    }
                }
            } else if !mono_16k.is_empty() {
                pre_roll.extend_from_slice(&mono_16k);
                if pre_roll.len() > PRE_ROLL_SAMPLES {
                    let drop_n = pre_roll.len() - PRE_ROLL_SAMPLES;
                    pre_roll.drain(..drop_n);
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }

    unsafe {
        (api.destroy_stream)(stream);
        (api.destroy_kws)(kws);
    }
    true
}

fn run_sapi_worker(
    phrase: String,
    language: AppLanguage,
    stop: Arc<AtomicBool>,
    stop_event_raw: isize,
    status: Arc<Mutex<Option<String>>>,
    on_trigger: Arc<dyn Fn() + Send + Sync>,
) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        struct ComUninit(bool);
        impl Drop for ComUninit {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _com_guard = ComUninit(com_ok);

        let Ok(recognizer) =
            CoCreateInstance::<_, ISpRecognizer>(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER)
        else {
            set_status(&status, "Windows Speech Runtime unavailable");
            return;
        };

        let Ok(cat) = CoCreateInstance::<_, ISpObjectTokenCategory>(
            &SpObjectTokenCategory,
            None,
            CLSCTX_INPROC_SERVER,
        ) else {
            set_status(&status, "Audio input category unavailable");
            return;
        };
        if cat.SetId(SPCAT_AUDIOIN, false).is_err() {
            set_status(&status, "No speech input device");
            return;
        }
        let Ok(def_id_pw) = cat.GetDefaultTokenId() else {
            set_status(&status, "No default microphone for speech");
            return;
        };
        let mut len = 0_usize;
        while *def_id_pw.0.add(len) != 0 {
            len += 1;
        }
        let mut def_id_w = Vec::with_capacity(len + 1);
        def_id_w.extend_from_slice(std::slice::from_raw_parts(def_id_pw.0, len));
        def_id_w.push(0);
        CoTaskMemFree(Some(def_id_pw.0.cast()));

        let Ok(tok) =
            CoCreateInstance::<_, ISpObjectToken>(&SpObjectToken, None, CLSCTX_INPROC_SERVER)
        else {
            set_status(&status, "Speech audio token unavailable");
            return;
        };
        if tok
            .SetId(PCWSTR::null(), PCWSTR(def_id_w.as_ptr()), false)
            .is_err()
        {
            set_status(&status, "Failed to open default speech mic");
            return;
        }
        if recognizer.SetInput(&tok, true).is_err() {
            set_status(&status, "Microphone busy or unavailable");
            return;
        }

        let Ok(reco_ctx) = recognizer.CreateRecoContext() else {
            set_status(&status, "Speech context unavailable");
            return;
        };
        if reco_ctx.SetNotifyWin32Event().is_err() {
            set_status(&status, "Speech event setup failed");
            return;
        }
        let sapi_event = reco_ctx.GetNotifyEventHandle();
        let interest = (1_u64 << (SPEI_RECOGNITION.0 as u64)) | (1_u64 << 30) | (1_u64 << 33);
        if reco_ctx.SetInterest(interest, interest).is_err() {
            set_status(&status, "Speech interest setup failed");
            return;
        }
        let resp_speed_w = to_wide_null("ResponseSpeed");
        let complex_speed_w = to_wide_null("ComplexResponseSpeed");
        let _ = recognizer.SetPropertyNum(PCWSTR(resp_speed_w.as_ptr()), 150);
        let _ = recognizer.SetPropertyNum(PCWSTR(complex_speed_w.as_ptr()), 250);

        let Ok(grammar) = reco_ctx.CreateGrammar(1) else {
            set_status(&status, "Speech grammar unavailable");
            return;
        };
        let rule_w = to_wide_null("clip_trigger");
        let space_w = to_wide_null(" ");
        let mut root = SPSTATEHANDLE::default();
        if grammar
            .GetRule(
                PCWSTR(rule_w.as_ptr()),
                0,
                (SPRAF_TopLevel.0 | SPRAF_Active.0) as u32,
                true,
                &mut root,
            )
            .is_err()
        {
            set_status(&status, "Failed to activate speech phrase");
            return;
        }
        let aliases = build_phrase_aliases(language);
        let mut added_any = false;
        for alias in &aliases {
            let alias_w = to_wide_null(alias);
            if grammar
                .AddWordTransition(
                    root,
                    SPSTATEHANDLE::default(),
                    PCWSTR(alias_w.as_ptr()),
                    PCWSTR(space_w.as_ptr()),
                    SPWT_LEXICAL,
                    1.0,
                    std::ptr::null(),
                )
                .is_ok()
            {
                added_any = true;
            }
        }
        if !added_any
            || grammar.Commit(0).is_err()
            || grammar
                .SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE)
                .is_err()
            || recognizer.SetRecoState(SPRST_ACTIVE).is_err()
        {
            set_status(&status, "Failed to activate speech phrase");
            return;
        }

        let _ = phrase;
        if sapi_event.is_invalid() {
            set_status(&status, "Speech event handle unavailable");
            return;
        }
        set_status(&status, "Listening for \"Rewind, clip that\" / \"Rewind, clip it\"");
        let mut gate = VoiceTriggerGate::new_for_lang(language);
        let handles = [HANDLE(stop_event_raw as *mut _), sapi_event];

        while !stop.load(Ordering::Acquire) {
            let wait = WaitForMultipleObjects(&handles, false, INFINITE);
            if stop.load(Ordering::Acquire) || (wait.0 != 0 && wait.0 != 1) {
                break;
            }
            let mut events = [SPEVENT::default(); 8];
            let mut fetched = 0_u32;
            while reco_ctx
                .GetEvents(events.len() as u32, events.as_mut_ptr(), &mut fetched)
                .is_ok()
                && fetched > 0
            {
                for ev in events.iter().take(fetched as usize) {
                    let ev_id = (ev._bitfield as u32) & 0xFFFF;
                    let el_type = ((ev._bitfield as u32) >> 16) & 0xFFFF;
                    if ev.lParam.0 == 0 {
                        continue;
                    }
                    let raw_ptr = ev.lParam.0 as *mut core::ffi::c_void;
                    if el_type == 2 {
                        let unk = IUnknown::from_raw(raw_ptr);
                        if ev_id == SPEI_RECOGNITION.0 as u32 {
                            if let Ok(reco_res) = unk.cast::<ISpRecoResult>() {
                                if let Ok(phrase_ptr) = reco_res.GetPhrase() {
                                    if !phrase_ptr.is_null() {
                                        let sp: &SPPHRASE = &*phrase_ptr;
                                        let conf = sp.Base.Rule.SREngineConfidence;
                                        let actual_conf = sp.Base.Rule.Confidence;
                                        let cnt = sp.Base.Rule.ulCountOfElements as usize;
                                        let mut heard = String::new();
                                        if !sp.Base.pElements.is_null() && cnt > 0 {
                                            let elems =
                                                std::slice::from_raw_parts(sp.Base.pElements, cnt);
                                            for el in elems {
                                                if !el.pszDisplayText.0.is_null() {
                                                    let mut l = 0_usize;
                                                    while *el.pszDisplayText.0.add(l) != 0 {
                                                        l += 1;
                                                    }
                                                    if !heard.is_empty() {
                                                        heard.push(' ');
                                                    }
                                                    heard.push_str(&String::from_utf16_lossy(
                                                        std::slice::from_raw_parts(
                                                            el.pszDisplayText.0,
                                                            l,
                                                        ),
                                                    ));
                                                }
                                            }
                                        }
                                        CoTaskMemFree(Some(phrase_ptr.cast()));
                                        if gate.should_fire_with_score(
                                            &heard,
                                            actual_conf,
                                            conf,
                                            Instant::now(),
                                        ) {
                                            on_trigger();
                                        }
                                    }
                                }
                            }
                        }
                    } else if el_type == 1 || el_type == 3 {
                        CoTaskMemFree(Some(raw_ptr));
                    }
                }
                fetched = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_frontend_removes_dc_and_boosts_quiet_speech() {
        let mut fe = VoiceFrontEnd::new();
        let mut silence = vec![0.02_f32; 320];
        for _ in 0..40 {
            silence.fill(0.02);
            let _ = fe.process_chunk(&mut silence);
        }
        silence.fill(0.02);
        let (active_dc, _) = fe.process_chunk(&mut silence);
        assert!(!active_dc, "pure DC offset must not trigger VAD");

        let mut speech = Vec::with_capacity(320);
        for i in 0..320 {
            let s = (i as f32 * 0.25).sin() * 0.02 + 0.02;
            speech.push(s);
        }
        for _ in 0..2 {
            let _ = fe.process_chunk(&mut speech.clone());
        }
        let (active_sp, gain) = fe.process_chunk(&mut speech);
        assert!(active_sp, "quiet 0.02 speech must trigger VAD");
        assert!(gain > 2.0 && gain <= 14.0, "AGC should boost quiet speech, got {gain}");
    }

    #[test]
    fn kws_keywords_include_accent_variants_and_gate_accepts() {
        let buf = build_kws_keywords_buf_for_lang(AppLanguage::English);
        assert!(buf.contains("K L IY1 P DH AE1 T @rewind_clip_that"));
        assert!(buf.contains("K L IH1 P DH AA1 T @rewind_clip_that"));
        assert!(buf.contains("K L IH1 P DH AE1 @rewind_clip_that"));
        let mut gate = VoiceTriggerGate::new_for_lang(AppLanguage::English);
        assert!(gate.should_fire("rewind_clip_that", 1, Instant::now()));
    }

    fn feed_level(frontend: &mut VoiceFrontEnd, rms: f32) -> bool {
        let mut chunk: Vec<f32> = (0..320).map(|i| if i % 4 < 2 { rms } else { -rms }).collect();
        frontend.process_chunk(&mut chunk).0
    }

    #[test]
    fn room_hiss_does_not_wake_the_speech_model() {
        let mut frontend = VoiceFrontEnd::new();
        let opened = (0..3000)
            .filter(|i| feed_level(&mut frontend, if i % 12 == 0 { 0.0017 } else { 0.0005 }))
            .count();
        assert_eq!(opened, 0);
        assert!((0..10).any(|_| feed_level(&mut frontend, 0.004)));
    }

    #[test]
    fn quiet_microphones_still_wake_the_speech_model() {
        let mut frontend = VoiceFrontEnd::new();
        for _ in 0..250 {
            feed_level(&mut frontend, 0.0001);
        }
        assert!((0..10).any(|_| feed_level(&mut frontend, 0.001)));
    }

    #[test]
    fn unused_voice_files_are_removed_and_used_ones_kept() {
        let root = std::env::temp_dir().join(format!("rewind_kws_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let model = root.join(SHERPA_MODEL_DIR);
        let runtime = root.join(SHERPA_RUNTIME_DIR);
        let old_model = root.join(OLD_SHERPA_MODEL_DIR);
        let used: Vec<_> = MODEL_FILES
            .iter()
            .map(|n| model.join(n))
            .chain(["sherpa-onnx-c-api.dll", "onnxruntime.dll"].map(|n| runtime.join("lib").join(n)))
            .chain([root.join("my notes.txt")])
            .collect();
        let unused = [
            root.join("model.tar.bz2"),
            root.join("runtime.tar.bz2"),
            old_model.join("tokens.txt"),
            runtime.join("bin").join("onnxruntime.dll"),
            model.join("encoder-epoch-13-avg-2-chunk-8-left-64.onnx"),
            model.join("test_wavs").join("en_0.wav"),
        ];
        for path in used.iter().chain(&unused) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        remove_unused_kws_files(&root);
        for path in &used {
            assert!(path.exists(), "{} is needed", path.display());
        }
        for path in &unused {
            assert!(!path.exists(), "{} is not used", path.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_bundled_speech_engine_wins_and_a_store_build_uses_nothing_else() {
        let root = std::env::temp_dir().join(format!("rewind_kws_bundled_{}", std::process::id()));
        let (exe_dir, kws_root) = (root.join("app"), root.join("kws"));
        let bundled = exe_dir.join("sherpa-onnx").join("sherpa-onnx-c-api.dll");
        let downloaded = kws_root.join(SHERPA_RUNTIME_DIR).join("lib").join("sherpa-onnx-c-api.dll");
        for dll in [&bundled, &downloaded] {
            std::fs::create_dir_all(dll.parent().unwrap()).unwrap();
        }
        std::fs::write(&downloaded, b"x").unwrap();
        assert_eq!(runtime_dll(&exe_dir, &kws_root, false), downloaded);
        assert_eq!(runtime_dll(&exe_dir, &kws_root, true), bundled);
        std::fs::write(&bundled, b"x").unwrap();
        assert_eq!(runtime_dll(&exe_dir, &kws_root, false), bundled);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
