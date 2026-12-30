pub mod session;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jboolean, jdouble, jint, jlong, jstring, JNI_FALSE, JNI_TRUE};

use crate::session::{
    AndroidSession, SessionInitConfig, decompress_gzip_atomic, detect_language_from_files,
    pack_for_lang_json, parse_korean_style, parse_profiles_summary_json, supported_languages_json,
    test_api_connection,
};

static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn set_last_error(msg: impl Into<String>) {
    if let Ok(mut guard) = LAST_ERROR.lock() {
        *guard = Some(msg.into());
    }
}

fn clear_last_error() {
    if let Ok(mut guard) = LAST_ERROR.lock() {
        *guard = None;
    }
}

fn get_string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(Into::into)
}

fn new_jstring(env: &mut JNIEnv, value: &str) -> jstring {
    match env.new_string(value) {
        Ok(js) => js.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn read_f32_array(env: &JNIEnv, arr: &JFloatArray) -> Vec<f32> {
    if arr.is_null() {
        return Vec::new();
    }
    let len = match env.get_array_length(arr) {
        Ok(l) if l > 0 => l as usize,
        _ => return Vec::new(),
    };
    let mut buf = vec![0f32; len];
    if env.get_float_array_region(arr, 0, &mut buf).is_err() {
        return Vec::new();
    }
    buf
}

fn with_panic_guard<T, F>(default: T, f: F) -> T
where
    F: FnOnce() -> T,
{
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic in snapsub_android".to_string()
            };
            set_last_error(msg);
            default
        }
    }
}

unsafe fn session_ref<'a>(handle: jlong) -> Option<&'a AndroidSession> {
    if handle == 0 {
        None
    } else {
        Some(unsafe { &*(handle as *const AndroidSession) })
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeGetSupportedLanguagesJson(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let json = supported_languages_json();
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativePackForLangJson(
    mut env: JNIEnv,
    _class: JClass,
    lang: JString,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let lang_str = get_string(&mut env, &lang).unwrap_or_default();
        let json = pack_for_lang_json(&lang_str);
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeDecompressGzip(
    mut env: JNIEnv,
    _class: JClass,
    src_path: JString,
    dst_path: JString,
) -> jboolean {
    with_panic_guard(JNI_FALSE, || {
        clear_last_error();
        let (Some(src), Some(dst)) = (
            get_string(&mut env, &src_path),
            get_string(&mut env, &dst_path),
        ) else {
            set_last_error("invalid path argument to nativeDecompressGzip");
            return JNI_FALSE;
        };
        match decompress_gzip_atomic(Path::new(&src), Path::new(&dst)) {
            Ok(()) => JNI_TRUE,
            Err(err) => {
                set_last_error(format!("{err:#}"));
                JNI_FALSE
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeDetectLanguage(
    mut env: JNIEnv,
    _class: JClass,
    tinylid_path: JString,
    vad_path: JString,
    pcm: JFloatArray,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let (Some(lid), Some(vad)) = (
            get_string(&mut env, &tinylid_path),
            get_string(&mut env, &vad_path),
        ) else {
            set_last_error("invalid model path in nativeDetectLanguage");
            return new_jstring(&mut env, r#"{"ok":false,"confidence":0.0,"error":"invalid path"}"#);
        };
        let samples = read_f32_array(&env, &pcm);
        let res = detect_language_from_files(Path::new(&lid), Path::new(&vad), &samples);
        if let Some(err) = &res.error {
            set_last_error(err.clone());
        }
        let json = serde_json::to_string(&res).unwrap_or_else(|_| r#"{"ok":false}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeTestApiConnection(
    mut env: JNIEnv,
    _class: JClass,
    api_url: JString,
    api_key: JString,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let url = get_string(&mut env, &api_url).unwrap_or_default();
        let key = get_string(&mut env, &api_key);
        let res = test_api_connection(&url, key.as_deref());
        let json = serde_json::to_string(&res).unwrap_or_else(|_| r#"{"ok":false}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeCreateSession(
    mut env: JNIEnv,
    _class: JClass,
    config_json: JString,
) -> jlong {
    with_panic_guard(0, || {
        clear_last_error();
        let Some(raw) = get_string(&mut env, &config_json) else {
            set_last_error("config_json was null");
            return 0;
        };
        let cfg: SessionInitConfig = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(err) => {
                set_last_error(format!("invalid session config JSON: {err}"));
                return 0;
            }
        };
        match AndroidSession::create(cfg) {
            Ok(session) => Box::into_raw(Box::new(session)) as jlong,
            Err(err) => {
                set_last_error(format!("{err:#}"));
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeLoadSrtContent(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    translated_srt: JString,
    original_srt: JString,
) -> jint {
    with_panic_guard(0, || {
        clear_last_error();
        let Some(session) = (unsafe { session_ref(handle) }) else {
            set_last_error("session handle is null");
            return 0;
        };
        let tr = get_string(&mut env, &translated_srt);
        let orig = get_string(&mut env, &original_srt);
        session.load_srts(tr.as_deref(), orig.as_deref()) as jint
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeLoadPartialCache(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    translated_srt: JString,
    original_srt: JString,
    covered_json: JString,
) -> jint {
    with_panic_guard(0, || {
        clear_last_error();
        let Some(session) = (unsafe { session_ref(handle) }) else {
            set_last_error("session handle is null");
            return 0;
        };
        let tr = get_string(&mut env, &translated_srt);
        let orig = get_string(&mut env, &original_srt);
        let covered_raw = get_string(&mut env, &covered_json).unwrap_or_else(|| "[]".to_string());
        let covered: Vec<(f64, f64)> = serde_json::from_str::<Vec<[f64; 2]>>(&covered_raw)
            .unwrap_or_default()
            .into_iter()
            .map(|[s, e]| (s, e))
            .collect();
        session.load_partial_cache(tr.as_deref(), orig.as_deref(), &covered) as jint
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeExportSrtJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let Some(session) = (unsafe { session_ref(handle) }) else {
            set_last_error("session handle is null");
            return new_jstring(&mut env, r#"{"ok":false}"#);
        };
        let res = session.export_srt_data();
        let json = serde_json::to_string(&res).unwrap_or_else(|_| r#"{"ok":false}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeTranscribeWindow(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    pcm: JFloatArray,
    offset_s: jdouble,
    window_end_s: jdouble,
    expected_gen: jlong,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let Some(session) = (unsafe { session_ref(handle) }) else {
            set_last_error("session handle is null");
            return new_jstring(&mut env, r#"{"ok":false,"inserted":0,"translated":0,"cancelled":false,"error":"null session"}"#);
        };
        let samples = read_f32_array(&env, &pcm);
        let res = session.transcribe_and_translate_window(
            &samples,
            offset_s,
            window_end_s,
            expected_gen.max(0) as u64,
        );
        if let Some(err) = &res.error {
            set_last_error(err.clone());
        }
        let json = serde_json::to_string(&res).unwrap_or_else(|_| r#"{"ok":false}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeTranslateRange(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    start_s: jdouble,
    end_s: jdouble,
    expected_gen: jlong,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let Some(session) = (unsafe { session_ref(handle) }) else {
            set_last_error("session handle is null");
            return new_jstring(&mut env, r#"{"ok":false,"inserted":0,"translated":0,"cancelled":false,"error":"null session"}"#);
        };
        let res = session.translate_untranslated_range(
            start_s,
            end_s,
            expected_gen.max(0) as u64,
        );
        if let Some(err) = &res.error {
            set_last_error(err.clone());
        }
        let json = serde_json::to_string(&res).unwrap_or_else(|_| r#"{"ok":false}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeBumpGeneration(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jlong {
    with_panic_guard(0, || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return 0;
        };
        session.bump_generation() as jlong
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeIsRangeCovered(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    start_s: jdouble,
    end_s: jdouble,
) -> jboolean {
    with_panic_guard(JNI_FALSE, || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return JNI_FALSE;
        };
        if session.is_range_covered(start_s, end_s) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeNextUncoveredFrom(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    t: jdouble,
) -> jdouble {
    with_panic_guard(t, || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return t;
        };
        session.next_uncovered_from(t)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeCoveredAheadOf(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    t: jdouble,
) -> jdouble {
    with_panic_guard(0.0, || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return 0.0;
        };
        session.covered_ahead_of(t)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeGetActiveSubtitleJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    pos_s: jdouble,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return new_jstring(&mut env, r#"{"visible":false,"id":null,"original":"","translated":null}"#);
        };
        let dto = session.active_subtitle_at(pos_s);
        let json = serde_json::to_string(&dto)
            .unwrap_or_else(|_| r#"{"visible":false,"id":null,"original":"","translated":null}"#.to_string());
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeUpdateStyle(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    style: JString,
) {
    with_panic_guard((), || {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let style_str = get_string(&mut env, &style).unwrap_or_default();
        session.set_style(parse_korean_style(&style_str));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeDestroySession(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    with_panic_guard((), || {
        if handle != 0 {
            let _ = unsafe { Box::from_raw(handle as *mut AndroidSession) };
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeParseProfilesSummaryJson(
    mut env: JNIEnv,
    _class: JClass,
    raw_json: JString,
) -> jstring {
    with_panic_guard(std::ptr::null_mut(), || {
        clear_last_error();
        let raw = get_string(&mut env, &raw_json).unwrap_or_default();
        let json = parse_profiles_summary_json(&raw);
        new_jstring(&mut env, &json)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_snapsub_android_nativebridge_SnapSubNative_nativeLastError(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let msg = LAST_ERROR
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    new_jstring(&mut env, &msg)
}
