// 媒体处理：ffmpeg 抽音频（16k 单声道 WAV）、录屏音轨合进 mp4、探测时长/音轨
// 借自「转录助手」的思路：任何视频/音频先抽成 16k 单声道，再交给本地 whisper 或云端 ASR
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn ffmpeg_exe() -> Result<PathBuf, String> {
    crate::recording::resolve_ffmpeg(None).ok_or_else(|| {
        "未找到 ffmpeg.exe：请把 ffmpeg.exe 放到程序同目录（录屏、抽音频、合轨都需要）".to_string()
    })
}

/// 媒体里是否含音轨（ffmpeg -i 的 stderr 里找 Audio 流）
pub fn has_audio(ff: &Path, media: &Path) -> bool {
    let mut cmd = Command::new(ff);
    cmd.arg("-hide_banner").arg("-i").arg(media);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    match cmd.output() {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stderr);
            s.contains("Stream #") && s.contains("Audio:")
        }
        Err(_) => false,
    }
}

pub fn parse_duration_str(s: &str) -> Option<f64> {
    let idx = s.find("Duration:")?;
    let rest = s[idx + "Duration:".len()..].trim_start();
    let token = rest.split(',').next()?.trim();
    let parts: Vec<&str> = token.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: f64 = parts[0].trim().parse().ok()?;
    let m: f64 = parts[1].trim().parse().ok()?;
    let sec: f64 = parts[2].trim().parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

pub fn probe_duration(ff: &Path, media: &Path) -> Option<f64> {
    let mut cmd = Command::new(ff);
    cmd.arg("-hide_banner").arg("-i").arg(media);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let out = cmd.output().ok()?;
    parse_duration_str(&String::from_utf8_lossy(&out.stderr))
}

/// 抽出 16kHz 单声道 16bit PCM WAV（peh-pcm s16le）
pub fn extract_audio16k(ff: &Path, input: &Path, out_wav: &Path) -> Result<(), String> {
    let mut cmd = Command::new(ff);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"])
        .arg("-i").arg(input)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
        .arg(out_wav);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let out = cmd
        .output()
        .map_err(|e| format!("启动 ffmpeg 失败: {}", e))?;
    if !out.status.success() || !out_wav.is_file() {
        return Err(format!("抽取音频失败: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

/// 把一条或多条音轨（system.wav / mic.wav）混音并封装进视频（视频流直接复制，不重编码）
pub fn mux_audio_into_video(ff: &Path, video: &Path, tracks: &[PathBuf], out: &Path) -> Result<(), String> {
    if tracks.is_empty() {
        return Err("没有可合并的音轨".into());
    }
    let mut cmd = Command::new(ff);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    cmd.arg("-i").arg(video);
    for t in tracks {
        cmd.arg("-i").arg(t);
    }
    if tracks.len() == 1 {
        // 单轨：补静音到视频长度，避免音轨比视频短时 -shortest 把画面提前截断
        cmd.args(["-map", "0:v:0", "-map", "1:a:0", "-af", "apad"]);
    } else {
        let mut chain = String::new();
        for i in 1..=tracks.len() {
            chain.push_str(&format!("[{}:a]", i));
        }
        chain.push_str(&format!(
            "amix=inputs={}:duration=longest:normalize=0[a];[a]apad[aout]",
            tracks.len()
        ));
        cmd.arg("-filter_complex").arg(chain);
        cmd.args(["-map", "0:v:0", "-map", "[aout]"]);
    }
    // 不加 +faststart：它会在合轨后把整个 mp4 再重写一遍移 moov，长录制停止时明显变慢；本机播放不需要
    cmd.args(["-c:v", "copy", "-c:a", "aac", "-b:a", "128k", "-shortest"]);
    cmd.arg(out);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let res = cmd.output().map_err(|e| format!("启动 ffmpeg 失败: {}", e))?;
    if !res.status.success() || !out.is_file() || fs::metadata(out).map(|m| m.len()).unwrap_or(0) == 0 {
        let _ = fs::remove_file(out);
        return Err(format!("合成带声视频失败: {}", String::from_utf8_lossy(&res.stderr).trim()));
    }
    Ok(())
}

/// 录屏停止后：把会话目录里的 system.wav / mic.wav 合进 video.mp4（原子替换，失败保留原无声视频）
pub fn mux_session_audio(dir: &Path, video: &Path) -> Result<String, String> {
    if !video.is_file() {
        return Err("视频文件不存在".into());
    }
    let ff = ffmpeg_exe()?;
    let mut tracks: Vec<PathBuf> = Vec::new();
    for name in ["system.wav", "mic.wav"] {
        let p = dir.join(name);
        if fs::metadata(&p).map(|m| m.len() > 44).unwrap_or(false) {
            tracks.push(p);
        }
    }
    if tracks.is_empty() {
        return Err("没有可合并的音轨".into());
    }
    let tmp = dir.join("video_mux_tmp.mp4");
    mux_audio_into_video(&ff, video, &tracks, &tmp)?;
    fs::rename(&tmp, video).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换视频文件失败: {}", e)
    })?;
    Ok(format!("已把 {} 条音轨合成进 mp4", tracks.len()))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTranscript {
    pub text: String,
    pub engine: String,
    pub duration_sec: f64,
    pub chunks: usize,
    pub message: String,
}

/// 任意本地视频/音频 → 文字（独立入口，不依赖会话）：ffmpeg 抽 16k 单声道 → 本地 whisper 或腾讯云 ASR
#[tauri::command(async)]
pub fn transcribe_media(
    path: String,
    engine: Option<String>,
    whisper_bin: Option<String>,
    model: Option<String>,
    language: Option<String>,
) -> Result<MediaTranscript, String> {
    let src = PathBuf::from(path.trim());
    if src.as_os_str().is_empty() || !src.is_file() {
        return Err("文件不存在：请填写本机视频/音频文件的完整路径".into());
    }
    let ff = ffmpeg_exe()?;
    if !has_audio(&ff, &src) {
        return Err("这个文件没有声音，转不出文字。如果是录屏，请确认录制时开了麦克风或系统声，或换一个带声音的视频文件".into());
    }
    let tmp = std::env::temp_dir().join(format!("annot_asr_{}.wav", std::process::id()));
    extract_audio16k(&ff, &src, &tmp)?;
    let duration_sec = probe_duration(&ff, &src).or_else(|| probe_duration(&ff, &tmp)).unwrap_or(0.0);
    let eng = crate::voice::cloud_asr::resolve_engine(engine);
    let result = (|| -> Result<(String, usize, String), String> {
        if eng == "cloud" {
            let bytes = fs::read(&tmp).map_err(|e| format!("读取临时音频失败: {}", e))?;
            let pcm = crate::voice::cloud_asr::parse_wav(&bytes)?;
            let cred = crate::voice::cloud_asr::cloud_cred()?;
            let (text, chunks) = crate::voice::cloud_asr::transcribe_wav_range(&pcm, 0.0, f64::MAX, &cred)?;
            Ok((text, chunks, "腾讯云 ASR（一句话识别）".to_string()))
        } else if eng == "openai" {
            let bytes = fs::read(&tmp).map_err(|e| format!("读取临时音频失败: {}", e))?;
            let pcm = crate::voice::cloud_asr::parse_wav(&bytes)?;
            let cfg = crate::voice::cloud_asr::openai_cfg();
            let (text, chunks) = crate::openai_compat::transcribe_wav_range(&cfg, &pcm, 0.0, f64::MAX, language.as_deref())?;
            Ok((text, chunks, "通用接口 ASR（OpenAI 兼容）".to_string()))
        } else {
            let mut bin = whisper_bin.unwrap_or_default().trim().to_string();
            let mut mdl = model.unwrap_or_default().trim().to_string();
            if bin.is_empty() || mdl.is_empty() {
                let (ab, am) = crate::voice::transcribe::auto_detect_whisper();
                if bin.is_empty() { bin = ab.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(); }
                if mdl.is_empty() { mdl = am.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(); }
            }
            let r = crate::voice::transcribe::transcribe_audio(
                bin, mdl, tmp.to_string_lossy().to_string(), language,
            )?;
            Ok((r.transcript, r.segments.len(), "本地 whisper.cpp".to_string()))
        }
    })();
    let _ = fs::remove_file(&tmp);
    let (text, chunks, engine_label) = result?;
    let chars = text.chars().count();
    if chars == 0 {
        return Err("识别结果为空：音频里可能只有静音或噪音".into());
    }
    Ok(MediaTranscript {
        text,
        engine: engine_label.clone(),
        duration_sec,
        chunks,
        message: format!("{} 识别完成：{:.1}s，{} 段，共 {} 字", engine_label, duration_sec, chunks, chars),
    })
}

#[cfg(test)]
mod tests {
    use super::parse_duration_str;

    #[test]
    fn parse_duration_from_ffmpeg_banner() {
        let s = "Input #0, mov,mp4\n  Duration: 00:01:02.50, start: 0.000000, bitrate: 300 kb/s\n";
        let d = parse_duration_str(s).unwrap();
        assert!((d - 62.5).abs() < 1e-6);
        assert!(parse_duration_str("no duration here").is_none());
    }
}
