// N8 转写：默认本地 whisper.cpp 子进程（离线）；asrEngine = "openai" 时走通用 OpenAI 兼容接口（openai_compat）
// 录音由前端 WebAudio 采集 PCM 编码为 WAV → save_audio_wav 落盘 → transcribe_audio 调 whisper-cli
use base64::Engine;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscribeResult {
    pub transcript: String,
    pub segments: Vec<Segment>,
    pub model: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperStatus {
    pub ready: bool,
    pub whisper_bin_ok: bool,
    pub model_ok: bool,
    pub message: String,
    /// 自动探测到的 whisper-cli.exe（未配置时供前端一键填入；没有则为空）
    pub suggested_bin: String,
    /// 自动探测到的 ggml 模型（同上）
    pub suggested_model: String,
}

/// 自动探测 whisper.cpp 的常见安装位置（只查有限候选目录，不做全盘扫描）
pub fn auto_detect_whisper() -> (Option<PathBuf>, Option<PathBuf>) {
    const MODEL_NAMES: [&str; 4] = ["ggml-base.bin", "ggml-small.bin", "ggml-base-q5_1.bin", "ggml-tiny.bin"];
    let mut bin_candidates: Vec<PathBuf> = Vec::new();
    let mut model_candidates: Vec<PathBuf> = Vec::new();
    fn add_bin(dir: &Path, bins: &mut Vec<PathBuf>) {
        for name in ["whisper-cli.exe", "whisper.exe", "main.exe"] {
            bins.push(dir.join(name));
        }
    }
    // 1) 可执行文件同目录 / whisper 子目录 / resources / bin / models
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let dir = dir.to_path_buf();
            for sub in ["", "whisper", "resources\\whisper", "bin", "whisper\\bin", "resources\\bin"] {
                let base = if sub.is_empty() { dir.clone() } else { dir.join(sub) };
                add_bin(&base, &mut bin_candidates);
                for m in MODEL_NAMES {
                    model_candidates.push(base.join(m));
                    model_candidates.push(base.join("models").join(m));
                }
            }
        }
    }
    // 2) 开发目录：<repo>/bin/whisper（手动放二进制的位置）
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        let base = PathBuf::from(&manifest).join("..").join("bin").join("whisper");
        add_bin(&base, &mut bin_candidates);
        for m in MODEL_NAMES {
            model_candidates.push(base.join("models").join(m));
            model_candidates.push(base.join(m));
        }
    }
    // 3) 用户目录常见位置：%USERPROFILE%\whisper.cpp\...
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let root = PathBuf::from(home).join("whisper.cpp");
        for sub in ["build\\bin\\Release", "build\\bin\\Debug", "build\\bin", "build", ""] {
            let base = if sub.is_empty() { root.clone() } else { root.join(sub) };
            add_bin(&base, &mut bin_candidates);
        }
        for m in MODEL_NAMES {
            model_candidates.push(root.join("models").join(m));
            model_candidates.push(root.join(m));
        }
    }
    let bin = bin_candidates.into_iter().find(|p| p.is_file());
    // 找到 exe 后优先找它旁边的模型
    if let Some(b) = &bin {
        if let Some(dir) = b.parent() {
            let mut front: Vec<PathBuf> = Vec::new();
            for m in MODEL_NAMES {
                front.push(dir.join("models").join(m));
                front.push(dir.join(m));
            }
            front.extend(model_candidates);
            model_candidates = front;
        }
    }
    let model = model_candidates.into_iter().find(|p| p.is_file());
    (bin, model)
}

/// 检查 whisper.cpp 可执行文件与模型是否就位（不伪造转写结果）；
/// 未填写的路径会自动去常见位置找，并把找到的路径放进 suggested* 供前端一键填入
#[tauri::command]
pub fn check_whisper(whisper_bin: String, model: String) -> WhisperStatus {
    let (auto_bin, auto_model) = auto_detect_whisper();
    let bin_in = whisper_bin.trim().to_string();
    let model_in = model.trim().to_string();
    // 输入为空时用自动探测结果（填了但无效则如实报错，不偷偷替换）
    let bin_eff = if bin_in.is_empty() {
        auto_bin.clone().unwrap_or_default()
    } else {
        PathBuf::from(&bin_in)
    };
    let model_eff = if model_in.is_empty() {
        auto_model.clone().unwrap_or_default()
    } else {
        PathBuf::from(&model_in)
    };
    let bin_ok = !bin_eff.as_os_str().is_empty() && bin_eff.is_file();
    let model_ok = !model_eff.as_os_str().is_empty() && model_eff.is_file();
    let auto_found = bin_in.is_empty() && model_in.is_empty() && (bin_ok || model_ok);
    let message = match (bin_ok, model_ok) {
        (true, true) => {
            if auto_found {
                "已自动找到 whisper.cpp 与模型（点下方按钮填入即可）".to_string()
            } else {
                "whisper.cpp 与模型已就位，可开始录音转写".to_string()
            }
        }
        (false, true) => "未找到 whisper-cli 可执行文件：请到「设置」填写 whisper-cli.exe 的完整路径（或点「自动查找」）".to_string(),
        (true, false) => "未找到 ggml 模型文件：请到「设置」填写 ggml-base.bin 的完整路径（或点「自动查找」）".to_string(),
        (false, false) => "尚未配置 whisper.cpp（仅「转写」功能需要，录屏/打标记/导出说明不需要）：到「设置」按说明填两个路径，或点「自动查找」".to_string(),
    };
    WhisperStatus {
        ready: bin_ok && model_ok,
        whisper_bin_ok: bin_ok,
        model_ok,
        message,
        suggested_bin: auto_bin
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
        suggested_model: auto_model
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
    }
}

/// 把前端录好的 WAV（data URL 或纯 base64）落盘，返回绝对路径
#[tauri::command]
pub fn save_audio_wav(data_url: String) -> Result<String, String> {
    save_audio_wav_in(data_url, None, None)
}

/// 把前端录好的 WAV 写入指定目录/文件名（录屏会话的 mic.wav 用）；缺省回落到录音目录
#[tauri::command]
pub fn save_audio_wav_in(
    data_url: String,
    dir: Option<String>,
    name: Option<String>,
) -> Result<String, String> {
    let b64 = data_url
        .split_once(',')
        .map(|(_, rest)| rest)
        .unwrap_or(&data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("WAV base64 解码失败: {}", e))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" {
        return Err("录音数据不是有效的 WAV 文件".into());
    }
    let target_dir = match dir.filter(|d| !d.trim().is_empty()) {
        Some(d) => {
            let p = std::path::PathBuf::from(d);
            fs::create_dir_all(&p).map_err(|e| format!("创建音频目录失败: {}", e))?;
            p
        }
        None => crate::app_info::recording_dir(),
    };
    let fname = match name.filter(|n| !n.trim().is_empty()) {
        Some(n) => {
            if n.contains('/') || n.contains('\\') || n.contains("..") {
                return Err("非法文件名".into());
            }
            n
        }
        None => format!("rec_{}.wav", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f")),
    };
    let path = target_dir.join(fname);
    fs::write(&path, &bytes).map_err(|e| format!("写入 WAV 失败: {}", e))?;
    Ok(path.to_string_lossy().to_string())
}

/// 通用 OpenAI 兼容接口转写（asrEngine = "openai" 时）：WAV 按段切分上传，非 WAV 整文件上传
fn transcribe_openai(audio: &str, language: Option<String>) -> Result<TranscribeResult, String> {
    if !Path::new(audio).is_file() {
        return Err(format!("录音文件不存在: {}", audio));
    }
    let cfg = crate::voice::cloud_asr::openai_cfg();
    let lang = language
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let bytes = fs::read(audio).map_err(|e| format!("读取音频失败: {}", e))?;
    if let Ok(pcm) = crate::voice::cloud_asr::parse_wav(&bytes) {
        let chunks = crate::openai_compat::transcribe_wav_chunks(
            &cfg,
            &pcm,
            0.0,
            f64::MAX,
            lang.as_deref(),
        )?;
        let mut segments: Vec<Segment> = Vec::new();
        let mut parts: Vec<String> = Vec::new();
        for c in chunks {
            if !c.text.trim().is_empty() {
                parts.push(c.text.clone());
                segments.push(Segment {
                    start: c.start,
                    end: c.end,
                    text: c.text,
                });
            }
        }
        let transcript = crate::voice::cloud_asr::join_pieces(&parts);
        if transcript.is_empty() {
            return Err("通用接口转写结果为空：音频里可能只有静音，或模型名不是语音转写模型".into());
        }
        return Ok(TranscribeResult {
            transcript,
            segments,
            model: cfg.model.trim().to_string(),
        });
    }
    // 非 WAV（mp3/m4a 等）：整文件上传，超大文件先拦下避免白等
    if bytes.len() > 100 * 1024 * 1024 {
        return Err("音频文件超过 100MB：请先压缩或截短后再转写".into());
    }
    let filename = Path::new(audio)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "audio.wav".to_string());
    let text = crate::openai_compat::transcribe_file(&cfg, &filename, &bytes, lang.as_deref())?;
    if text.is_empty() {
        return Err("通用接口转写结果为空：音频里可能只有静音，或模型名不是语音转写模型".into());
    }
    Ok(TranscribeResult {
        transcript: text.clone(),
        segments: vec![Segment {
            start: 0.0,
            end: 0.0,
            text,
        }],
        model: cfg.model.trim().to_string(),
    })
}

/// 转写音频：asrEngine = "openai" 时走通用 OpenAI 兼容接口（忽略 whisper_bin/model）；
/// 否则调用 whisper.cpp（子进程，离线）。whisper_bin: whisper-cli.exe 路径；model: ggml 模型路径；audio: wav 文件
#[tauri::command(async)]
pub fn transcribe_audio(
    whisper_bin: String,
    model: String,
    audio: String,
    language: Option<String>,
) -> Result<TranscribeResult, String> {
    if crate::voice::cloud_asr::resolve_engine(None) == "openai" {
        return transcribe_openai(&audio, language);
    }
    let bin = whisper_bin.trim().to_string();
    let mdl = model.trim().to_string();
    if bin.is_empty() || !Path::new(&bin).is_file() {
        return Err("未找到 whisper-cli 可执行文件，请到「设置」填写正确路径".into());
    }
    if mdl.is_empty() || !Path::new(&mdl).is_file() {
        return Err("未找到 ggml 模型文件，请到「设置」填写正确路径".into());
    }
    if !Path::new(&audio).is_file() {
        return Err(format!("录音文件不存在: {}", audio));
    }
    let lang = language.unwrap_or_else(|| "zh".into());
    // whisper.cpp 的 -oj 会把 JSON 写到 -of 指定的前缀文件（<prefix>.json）
    let prefix: PathBuf = crate::app_info::recording_dir().join(format!(
        "asr_{}",
        chrono::Local::now().format("%Y%m%d_%H%M%S_%3f")
    ));
    let mut cmd = Command::new(&bin);
    cmd.arg("-m").arg(&mdl)
        .arg("-f").arg(&audio)
        .arg("-l").arg(&lang)
        .arg("-oj")
        .arg("-of").arg(&prefix);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：转写时不弹黑窗口
    let output = cmd
        .output()
        .map_err(|e| format!("启动 whisper.cpp 失败: {}（请检查可执行文件路径）", e))?;

    let json_path = prefix.with_extension("json");
    if output.status.success() && json_path.is_file() {
        let raw = fs::read_to_string(&json_path).unwrap_or_default();
        let _ = fs::remove_file(&json_path);
        if let Ok(r) = parse_whisper_json(&raw, &mdl) {
            return Ok(r);
        }
    } else {
        let _ = fs::remove_file(&json_path);
    }

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("whisper.cpp 转写失败: {}", err.trim()));
    }

    // 兜底 1：stdout 直接是 JSON（部分版本/包装脚本）
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if stdout.starts_with('{') {
        if let Ok(r) = parse_whisper_json(&stdout, &mdl) {
            return Ok(r);
        }
    }
    // 兜底 2：stdout 是纯文本分段（没有时间戳）：整段返回，明确不编造分段
    if stdout.is_empty() {
        return Err("whisper.cpp 运行成功但没有返回任何文字".into());
    }
    Ok(TranscribeResult {
        transcript: stdout.clone(),
        segments: vec![Segment { start: 0.0, end: 0.0, text: stdout }],
        model: mdl,
    })
}

/// 解析 "00:00:02,500" / "00:00:02.500" 形式时间戳为秒
fn parse_clock(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: f64 = parts[0].parse().ok()?;
    let m: f64 = parts[1].parse().ok()?;
    let sec: f64 = parts[2].replace(',', ".").parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// 解析 whisper.cpp JSON：兼容 offsets(毫秒) / t0,t1(厘秒) / timestamps(时:分:秒,毫秒)
fn seg_times(seg: &serde_json::Value) -> (f64, f64) {
    if let Some(off) = seg.get("offsets") {
        let f = off.get("from").and_then(|x| x.as_f64());
        let t = off.get("to").and_then(|x| x.as_f64());
        if let (Some(f), Some(t)) = (f, t) {
            return (f / 1000.0, t / 1000.0);
        }
    }
    if let Some(ts) = seg.get("timestamps") {
        let f = ts.get("from").and_then(|x| x.as_str()).and_then(parse_clock);
        let t = ts.get("to").and_then(|x| x.as_str()).and_then(parse_clock);
        if let (Some(f), Some(t)) = (f, t) {
            return (f, t);
        }
    }
    let t0 = seg.get("t0").and_then(|x| x.as_str()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let t1 = seg.get("t1").and_then(|x| x.as_str()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    (t0 as f64 / 100.0, t1 as f64 / 100.0)
}

fn parse_whisper_json(raw: &str, model: &str) -> Result<TranscribeResult, String> {
    let v: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| format!("解析 whisper 输出失败: {}", e))?;
    let arr = v
        .get("transcription")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "whisper 输出缺少 transcription 字段".to_string())?;
    let mut segments = Vec::new();
    let mut full = String::new();
    for seg in arr {
        let (start, end) = seg_times(seg);
        let text = seg.get("text").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        if !text.is_empty() {
            full.push_str(&text);
            segments.push(Segment { start, end, text });
        }
    }
    Ok(TranscribeResult { transcript: full, segments, model: model.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_whisper_json_legacy_centiseconds() {
        let raw = r#"{"transcription":[{"t0":"0","t1":"150","text":" 你好 "},{"t0":"150","t1":"300","text":"世界"}]}"#;
        let r = parse_whisper_json(raw, "ggml-base.bin").unwrap();
        assert_eq!(r.segments.len(), 2);
        assert_eq!(r.segments[0].start, 0.0);
        assert_eq!(r.segments[0].end, 1.5);
        assert_eq!(r.segments[0].text, "你好");
        assert_eq!(r.transcript, "你好世界");
    }

    #[test]
    fn test_parse_whisper_json_offsets_ms() {
        // 新版 whisper.cpp -oj 输出：offsets 毫秒 + timestamps 字符串
        let raw = r#"{"transcription":[
            {"timestamps":{"from":"00:00:00,000","to":"00:00:02,500"},"offsets":{"from":0,"to":2500},"text":" 第一段"},
            {"timestamps":{"from":"00:00:02,500","to":"00:00:04,200"},"offsets":{"from":2500,"to":4200},"text":" 第二段"}
        ]}"#;
        let r = parse_whisper_json(raw, "ggml-base.bin").unwrap();
        assert_eq!(r.segments.len(), 2);
        assert_eq!(r.segments[0].end, 2.5);
        assert_eq!(r.segments[1].start, 2.5);
        assert!((r.segments[1].end - 4.2).abs() < 1e-9);
        assert_eq!(r.transcript, "第一段第二段");
    }

    #[test]
    fn test_parse_clock() {
        assert_eq!(parse_clock("00:01:02,500"), Some(62.5));
        assert_eq!(parse_clock("bad"), None);
    }

    #[test]
    fn test_save_audio_wav_rejects_non_wav() {
        assert!(save_audio_wav("data:audio/wav;base64,AAAA".into()).is_err());
    }

    #[test]
    fn test_check_whisper_missing() {
        let s = check_whisper("C:\\nope\\whisper-cli.exe".into(), "C:\\nope\\ggml.bin".into());
        assert!(!s.ready);
        assert!(!s.whisper_bin_ok);
        assert!(!s.model_ok);
    }

    #[test]
    fn test_check_whisper_explicit_path_and_auto_detect() {
        // 显式填了错误路径时不允许被自动探测“覆盖”成可用
        let s = check_whisper("C://nope//whisper-cli.exe".into(), "".into());
        assert!(!s.whisper_bin_ok);
        assert!(!s.ready);
        // 自动探测只返回真实存在的文件
        let (b, m) = auto_detect_whisper();
        if let Some(p) = b { assert!(p.is_file()); }
        if let Some(p) = m { assert!(p.is_file()); }
    }
}
