//! `voice` routes: microphone dictation (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Deserialize)]
pub(crate) struct VoiceTranscribePayload {
    audio_base64: String,
    #[serde(default)]
    mime_type: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct VoiceTranscribeResponse {
    text: String,
    engine: String,
}

#[derive(Serialize)]
pub(crate) struct VoiceStatusResponse {
    supported: bool,
    recording: bool,
    duration_secs: u64,
}

#[derive(Serialize)]
pub(crate) struct VoiceStartResponse {
    ok: bool,
    recording: bool,
}

pub(crate) fn get_safe_temp_dir() -> std::path::PathBuf {
    let mut temp = std::env::temp_dir();
    if !temp.exists() {
        let _ = std::fs::create_dir_all(&temp);
    }
    if !temp.exists() {
        temp = std::path::PathBuf::from("/tmp");
    }
    temp
}

const MACOS_APP_BIN_DIR: &str = "/Applications/Bark.app/Contents/MacOS";

fn is_valid_helper_name(name: &str) -> bool {
    let mut components = std::path::Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

pub(crate) fn resolve_voice_helper_in_dirs(
    name: &str,
    trusted_dirs: &[std::path::PathBuf],
) -> Option<std::path::PathBuf> {
    if !is_valid_helper_name(name) {
        return None;
    }

    for dir in trusted_dirs {
        if !dir.is_absolute() {
            continue;
        }
        let Ok(canonical_dir) = std::fs::canonicalize(dir) else {
            continue;
        };
        if !canonical_dir.is_dir() {
            continue;
        }
        let candidate = canonical_dir.join(name);
        let Ok(resolved) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        if resolved.is_absolute() && resolved.is_file() && resolved.starts_with(&canonical_dir) {
            return Some(resolved);
        }
    }

    None
}

pub(crate) fn resolve_voice_helper(name: &str) -> Option<std::path::PathBuf> {
    let mut trusted_dirs = Vec::with_capacity(2);
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(canonical_exe) = std::fs::canonicalize(&exe) {
            if let Some(parent) = canonical_exe.parent() {
                if parent.is_absolute() {
                    trusted_dirs.push(parent.to_path_buf());
                }
            }
        }
    }
    trusted_dirs.push(std::path::PathBuf::from(MACOS_APP_BIN_DIR));

    resolve_voice_helper_in_dirs(name, &trusted_dirs)
}

fn transcribe_audio_file_with_bin(
    bin: &std::path::Path,
    target_path: &std::path::Path,
) -> Option<(String, String)> {
    let out = std::process::Command::new(bin)
        .arg(target_path)
        .output()
        .ok()?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !text.is_empty() {
            return Some((text, "macos-on-device".to_string()));
        }
    }
    None
}

pub(crate) fn transcribe_audio_file(target_path: &std::path::Path) -> Option<(String, String)> {
    if cfg!(not(target_os = "macos")) {
        return None;
    }
    let bin = resolve_voice_helper("bark-transcribe")?;
    transcribe_audio_file_with_bin(&bin, target_path)
}

pub(crate) async fn voice_status_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VoiceStatusResponse>, ServerError> {
    let supported = cfg!(target_os = "macos") && resolve_voice_helper("bark-record").is_some();

    let guard = state.voice_recording.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (recording, duration_secs) = match &*guard {
        Some(rec) => (true, rec.started_at.elapsed().as_secs()),
        None => (false, 0),
    };

    Ok(Json(VoiceStatusResponse {
        supported,
        recording,
        duration_secs,
    }))
}

pub(crate) async fn voice_start_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VoiceStartResponse>, ServerError> {
    if cfg!(not(target_os = "macos")) {
        return Err(ServerError::bad("Voice dictation is only supported on macOS"));
    }

    let record_bin = resolve_voice_helper("bark-record")
        .ok_or_else(|| ServerError::bad("Voice recording utility not found"))?;

    let temp_dir = get_safe_temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let wav_path = temp_dir.join(format!("bark_voice_dictate_{}.wav", nanos));

    let child = std::process::Command::new(record_bin)
        .arg(&wav_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| ServerError::internal(format!("failed to start audio recorder: {e}")))?;

    let mut guard = state.voice_recording.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(mut prev) = guard.take() {
        let _ = prev.child.kill();
        let _ = std::fs::remove_file(&prev.wav_path);
    }

    *guard = Some(ActiveVoiceRecording {
        child,
        wav_path,
        started_at: Instant::now(),
    });

    Ok(Json(VoiceStartResponse {
        ok: true,
        recording: true,
    }))
}

pub(crate) async fn voice_stop_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VoiceTranscribeResponse>, ServerError> {
    let rec = {
        let mut guard = state.voice_recording.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    };

    let mut rec = match rec {
        Some(r) => r,
        None => {
            return Ok(Json(VoiceTranscribeResponse {
                text: String::new(),
                engine: "none".to_string(),
            }));
        }
    };

    if let Some(mut stdin) = rec.child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(b"\n");
        let _ = stdin.flush();
    }

    let _ = rec.child.wait();

    let (text, engine) = transcribe_audio_file(&rec.wav_path).unwrap_or_else(|| {
        (String::new(), "macos-on-device".to_string())
    });

    let _ = std::fs::remove_file(&rec.wav_path);

    Ok(Json(VoiceTranscribeResponse {
        text,
        engine,
    }))
}

pub(crate) async fn voice_cancel_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let mut guard = state.voice_recording.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(mut rec) = guard.take() {
        let _ = rec.child.kill();
        let _ = std::fs::remove_file(&rec.wav_path);
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub(crate) async fn voice_transcribe_handler(
    Json(payload): Json<VoiceTranscribePayload>,
) -> Result<Json<VoiceTranscribeResponse>, ServerError> {
    if cfg!(not(target_os = "macos")) {
        return Err(ServerError::bad("Voice transcription is only supported on macOS"));
    }

    let transcribe_bin = resolve_voice_helper("bark-transcribe")
        .ok_or_else(|| ServerError::bad("Voice transcription utility not found"))?;

    use base64::Engine;
    if payload.audio_base64.trim().is_empty() {
        return Err(ServerError::bad("empty audio payload"));
    }

    let audio_bytes = base64::prelude::BASE64_STANDARD
        .decode(payload.audio_base64.trim())
        .map_err(|e| ServerError::bad(format!("invalid base64: {e}")))?;

    if audio_bytes.is_empty() {
        return Err(ServerError::bad("empty audio bytes"));
    }

    let mime = payload.mime_type.unwrap_or_else(|| "audio/webm".to_string());
    let ext = if mime.contains("mp4") || mime.contains("m4a") {
        "m4a"
    } else if mime.contains("wav") {
        "wav"
    } else {
        "webm"
    };

    let temp_dir = get_safe_temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let raw_path = temp_dir.join(format!("bark_voice_in_{}.{}", nanos, ext));
    let wav_path = temp_dir.join(format!("bark_voice_out_{}.wav", nanos));

    std::fs::write(&raw_path, &audio_bytes)
        .map_err(|e| ServerError::internal(format!("failed to write audio file: {e}")))?;

    let target_path = if ext == "wav" {
        raw_path.clone()
    } else {
        let ffmpeg_out = std::process::Command::new("ffmpeg")
            .args(["-y", "-i", raw_path.to_str().unwrap_or(""), "-ar", "16000", "-ac", "1", wav_path.to_str().unwrap_or("")])
            .output();
        match ffmpeg_out {
            Ok(out) if out.status.success() => wav_path.clone(),
            _ => raw_path.clone(),
        }
    };

    let (text, engine) = transcribe_audio_file_with_bin(&transcribe_bin, &target_path)
        .unwrap_or_else(|| (String::new(), "macos-on-device".to_string()));

    let _ = std::fs::remove_file(&raw_path);
    let _ = std::fs::remove_file(&wav_path);

    Ok(Json(VoiceTranscribeResponse {
        text,
        engine,
    }))
}

// ── Thread and transcript endpoints ──
