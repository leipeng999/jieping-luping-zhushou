// 录屏标记与分段讲解：录制中打标记（全帧+缩略图+时间戳）→ 按标记时间切分 whisper 转写 → 导出《录屏说明》
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarkRecord {
    pub id: String,
    pub time_sec: f64,
    pub full_path: String,
    pub thumb_path: String,
    pub width: u32,
    pub height: u32,
    /// 标注区域（相对冻结/捕获画面物理像素的 [x,y,w,h]），可为空
    pub region: Option<[i32; 4]>,
    pub text: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarkItem {
    /// 1 起始编号（按 timeSec 顺序重排）
    pub index: usize,
    pub id: String,
    pub time_sec: f64,
    pub full_path: String,
    pub thumb_path: String,
    pub width: u32,
    pub height: u32,
    pub region: Option<[i32; 4]>,
    pub text: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarkNote {
    pub index: usize,
    pub id: String,
    pub time_sec: f64,
    pub end_sec: f64,
    pub thumb_path: String,
    pub full_path: String,
    pub region: Option<[i32; 4]>,
    pub text: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SessionTranscript {
    pub marks: Vec<MarkNote>,
    pub intro: String,
    pub transcript: String,
    pub withheld: usize,
    pub message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NotesExport {
    pub markdown: String,
    pub output_dir: String,
    pub path: String,
    pub image_count: usize,
    pub video_copied: bool,
    pub message: String,
}

fn marks_path(dir: &Path) -> PathBuf {
    dir.join("marks.json")
}

fn load_marks_raw(dir: &Path) -> Vec<MarkRecord> {
    fs::read_to_string(marks_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_marks_raw(dir: &Path, marks: &mut Vec<MarkRecord>) -> Result<(), String> {
    marks.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.created_at_ms.cmp(&b.created_at_ms))
    });
    let s = serde_json::to_string_pretty(marks).map_err(|e| e.to_string())?;
    fs::write(marks_path(dir), s).map_err(|e| format!("写入标记失败: {}", e))
}

fn to_items(marks: &[MarkRecord]) -> Vec<MarkItem> {
    let mut v: Vec<MarkRecord> = marks.to_vec();
    v.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.created_at_ms.cmp(&b.created_at_ms))
    });
    v.into_iter()
        .enumerate()
        .map(|(i, m)| MarkItem {
            index: i + 1,
            id: m.id,
            time_sec: m.time_sec,
            full_path: m.full_path,
            thumb_path: m.thumb_path,
            width: m.width,
            height: m.height,
            region: m.region,
            text: m.text,
        })
        .collect()
}

// ===== 命令：录制中打标记 =====

fn add_mark_impl(
    state: &crate::recording::RecordingState,
    rect: Option<[i32; 4]>,
    text: Option<String>,
) -> Result<MarkItem, String> {
    let (dir, started_at_ms) = crate::recording::active_ctx(state)?;
    let now_ms = chrono::Local::now().timestamp_millis();
    let time_sec = ((now_ms - started_at_ms).max(0) as f64) / 1000.0;

    let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| "未检测到显示器".to_string())?;
    let img = monitor.capture_image().map_err(|e| format!("截取标记画面失败: {}", e))?;
    let (w, h) = img.dimensions();

    let mut marks = load_marks_raw(&dir);
    let seq = marks.len() + 1;
    let mut id = format!("m_{:03}", seq);
    let mut bump = 0;
    while marks.iter().any(|m| m.id == id) {
        bump += 1;
        id = format!("m_{:03}_{}", seq, bump);
    }
    let marks_dir = dir.join("marks");
    fs::create_dir_all(&marks_dir).map_err(|e| format!("创建标记目录失败: {}", e))?;

    // 全帧 PNG
    let full_path = marks_dir.join(format!("{}.png", id));
    img.save(&full_path).map_err(|e| format!("保存标记全帧失败: {}", e))?;

    // 缩略图：有 region 时裁出 region 外扩 48px 的上下文，否则整帧等比缩到 320
    let thumb_src: image::RgbaImage = match rect {
        Some(r) => {
            let pad = 48i32;
            let x0 = (r[0] - pad).clamp(0, w as i32 - 1) as u32;
            let y0 = (r[1] - pad).clamp(0, h as i32 - 1) as u32;
            let x1 = (r[0] + r[2] + pad).clamp(x0 as i32 + 1, w as i32) as u32;
            let y1 = (r[1] + r[3] + pad).clamp(y0 as i32 + 1, h as i32) as u32;
            image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image()
        }
        None => img.clone(),
    };
    let tmp_src = marks_dir.join(format!("{}_thumb_src.png", id));
    thumb_src.save(&tmp_src).map_err(|e| e.to_string())?;
    let thumb_path = crate::store::db::make_thumb_for(&marks_dir, &id, &tmp_src);
    let _ = fs::remove_file(&tmp_src);

    let rec = MarkRecord {
        id: id.clone(),
        time_sec,
        full_path: full_path.to_string_lossy().to_string(),
        thumb_path,
        width: w,
        height: h,
        region: rect,
        text: text.unwrap_or_default(),
        created_at_ms: now_ms,
    };
    marks.push(rec);
    save_marks_raw(&dir, &mut marks)?;
    let item = to_items(&marks)
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| "标记保存后未找到".to_string())?;
    Ok(item)
}

#[tauri::command]
pub fn add_mark(
    state: tauri::State<'_, crate::recording::RecordingState>,
    rect: Option<[i32; 4]>,
    text: Option<String>,
) -> Result<MarkItem, String> {
    add_mark_impl(&state, rect, text)
}

/// 轻提示音（不弹屏、不进录屏画面；注意开系统声录制时提示音会进系统声轨）
#[cfg(windows)]
fn mark_beep() {
    #[link(name = "user32")]
    extern "system" {
        #[link_name = "MessageBeep"]
        fn message_beep(u_type: u32) -> i32;
    }
    unsafe {
        let _ = message_beep(0); // MB_OK 系统默认提示音
    }
}
#[cfg(not(windows))]
fn mark_beep() {}

fn add_mark_and_notify(app: &tauri::AppHandle, beep: bool) {
    use tauri::{Emitter, Manager};
    let res = match app.try_state::<crate::recording::RecordingState>() {
        Some(s) => add_mark_impl(&s, None, None),
        None => Err("录屏状态不可用".to_string()),
    };
    match res {
        Ok(item) => {
            if beep {
                mark_beep();
            }
            let _ = app.emit("mark-added", &item);
            let _ = app.emit(
                "tray-toast",
                format!("已打标记 #{}（{:.1}s）", item.index, item.time_sec),
            );
        }
        Err(e) => {
            let _ = app.emit("tray-toast", format!("打标记失败：{}", e));
        }
    }
}

/// 托盘菜单「打标记」：给当前主屏画面打一个无文字标记，并广播给托盘/主窗
pub fn add_mark_from_tray(app: &tauri::AppHandle) {
    add_mark_and_notify(app, false);
}

/// 全局热键打标记（默认 Alt+M）：与托盘同一后端逻辑，成功响一声提示音；
/// 未录制时静默不做事（不弹窗、不报错，避免日常误按打扰）
pub fn add_mark_from_hotkey(app: &tauri::AppHandle) {
    if !crate::recording::is_recording(app) {
        return;
    }
    add_mark_and_notify(app, true);
}

#[tauri::command]
pub fn list_marks(dir: String) -> Result<Vec<MarkItem>, String> {
    Ok(to_items(&load_marks_raw(Path::new(&dir))))
}

#[tauri::command]
pub fn update_mark_text(dir: String, id: String, text: String) -> Result<Vec<MarkItem>, String> {
    let d = PathBuf::from(&dir);
    let mut marks = load_marks_raw(&d);
    if let Some(m) = marks.iter_mut().find(|m| m.id == id) {
        m.text = text;
    } else {
        return Err("未找到标记".into());
    }
    save_marks_raw(&d, &mut marks)?;
    Ok(to_items(&marks))
}

/// 与上一条合并：讲解文字合并到上一条，删除当前标记（保留上一条截图）
#[tauri::command]
pub fn merge_mark(dir: String, id: String) -> Result<Vec<MarkItem>, String> {
    let d = PathBuf::from(&dir);
    let mut marks = load_marks_raw(&d);
    marks.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.created_at_ms.cmp(&b.created_at_ms))
    });
    let pos = marks.iter().position(|m| m.id == id).ok_or_else(|| "未找到标记".to_string())?;
    if pos == 0 {
        return Err("第一条标记没有上一条可合并".into());
    }
    let cur = marks.remove(pos);
    let prev = &mut marks[pos - 1];
    prev.text = join_texts(&[prev.text.clone(), cur.text.clone()]);
    let _ = fs::remove_file(&cur.full_path);
    let _ = fs::remove_file(&cur.thumb_path);
    save_marks_raw(&d, &mut marks)?;
    Ok(to_items(&marks))
}

#[tauri::command]
pub fn delete_mark(dir: String, id: String) -> Result<Vec<MarkItem>, String> {
    let d = PathBuf::from(&dir);
    let mut marks = load_marks_raw(&d);
    if let Some(pos) = marks.iter().position(|m| m.id == id) {
        let cur = marks.remove(pos);
        let _ = fs::remove_file(&cur.full_path);
        let _ = fs::remove_file(&cur.thumb_path);
        save_marks_raw(&d, &mut marks)?;
    }
    Ok(to_items(&marks))
}

// ===== 转写切分 =====

#[derive(Debug, Clone)]
pub struct AsrChunk {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

fn join_texts(parts: &[String]) -> String {
    let mut out = String::new();
    let mut prev_ascii_word = false;
    for raw in parts {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let first = t.chars().next().unwrap_or(' ');
        let first_ascii_word = first.is_ascii_alphanumeric();
        if !out.is_empty() && prev_ascii_word && first_ascii_word {
            out.push(' ');
        }
        out.push_str(t);
        let last = t.chars().last().unwrap_or(' ');
        prev_ascii_word = last.is_ascii_alphanumeric();
    }
    out
}

/// 按标记时间（录制时间轴）把转写片段分配到各标记；`lead_sec` 为麦克风比录屏提前的秒数
/// 返回 (开场说明, 每个标记对应文字)
pub fn split_chunks_by_marks(
    chunks: &[AsrChunk],
    mark_times: &[f64],
    lead_sec: f64,
    duration_sec: f64,
) -> (String, Vec<String>) {
    let mut intro: Vec<String> = Vec::new();
    let mut per_mark: Vec<Vec<String>> = vec![Vec::new(); mark_times.len()];
    let boundary = |t: f64| t + lead_sec;
    if mark_times.is_empty() {
        let all: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        return (join_texts(&all), Vec::new());
    }
    for c in chunks {
        let mid = (c.start + c.end) / 2.0;
        let _ = duration_sec;
        if mid < boundary(mark_times[0]) {
            intro.push(c.text.clone());
            continue;
        }
        let mut idx = 0usize;
        for (i, t) in mark_times.iter().enumerate() {
            if mid >= boundary(*t) {
                idx = i;
            } else {
                break;
            }
        }
        per_mark[idx].push(c.text.clone());
    }
    (join_texts(&intro), per_mark.into_iter().map(|v| join_texts(&v)).collect())
}

/// 解析 whisper.cpp `-ojf` 输出：优先 token 级 offsets（毫秒）；token 拼不回原文或缺失时退回整段
pub fn parse_chunks(raw: &str) -> Result<Vec<AsrChunk>, String> {
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("解析 whisper 输出失败: {}", e))?;
    let arr = v
        .get("transcription")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "whisper 输出缺少 transcription 字段".to_string())?;
    let mut out = Vec::new();
    for seg in arr {
        let seg_text = seg.get("text").and_then(|x| x.as_str()).unwrap_or("");
        let seg_start = seg
            .get("offsets")
            .and_then(|o| o.get("from"))
            .and_then(|x| x.as_f64())
            .map(|ms| ms / 1000.0)
            .unwrap_or(0.0);
        let seg_end = seg
            .get("offsets")
            .and_then(|o| o.get("to"))
            .and_then(|x| x.as_f64())
            .map(|ms| ms / 1000.0)
            .unwrap_or(seg_start);
        let tokens = seg.get("tokens").and_then(|x| x.as_array());
        let mut used_tokens = false;
        if let Some(toks) = tokens {
            let mut all_ok = !toks.is_empty();
            let mut joined = String::new();
            let mut temp: Vec<AsrChunk> = Vec::new();
            for t in toks {
                let txt = t.get("text").and_then(|x| x.as_str()).unwrap_or("");
                let from = t.get("offsets").and_then(|o| o.get("from")).and_then(|x| x.as_f64());
                let to = t.get("offsets").and_then(|o| o.get("to")).and_then(|x| x.as_f64());
                if let (Some(f), Some(e)) = (from, to) {
                    joined.push_str(txt);
                    temp.push(AsrChunk { start: f / 1000.0, end: (e / 1000.0).max(f / 1000.0), text: txt.to_string() });
                } else {
                    all_ok = false;
                    break;
                }
            }
            if all_ok && joined.trim() == seg_text.trim() && !temp.is_empty() {
                out.extend(temp);
                used_tokens = true;
            }
        }
        if !used_tokens && !seg_text.trim().is_empty() {
            out.push(AsrChunk { start: seg_start, end: seg_end.max(seg_start), text: seg_text.to_string() });
        }
    }
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

#[tauri::command(async)]
pub fn transcribe_session(
    dir: String,
    whisper_bin: String,
    model: String,
    language: Option<String>,
    engine: Option<String>,
) -> Result<SessionTranscript, String> {
    let d = PathBuf::from(&dir);
    if !d.is_dir() {
        return Err("会话目录不存在".into());
    }
    let mut marks = load_marks_raw(&d);
    marks.sort_by(|a, b| {
        a.time_sec.partial_cmp(&b.time_sec).unwrap_or(std::cmp::Ordering::Equal)
    });
    let session: serde_json::Value = fs::read_to_string(d.join("session.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::json!({}));
    let duration = session.get("durationSec").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let lead_sec_mic = session.get("micLeadMs").and_then(|x| x.as_f64()).unwrap_or(0.0) / 1000.0;

    // 选音频源：优先带声 video.mp4 的音轨（与画面同起点，不再需要 micLeadMs 校正）；否则回退 mic.wav
    let (audio, lead_sec) = {
        let video = d.join("video.mp4");
        let mut chosen: Option<(PathBuf, f64)> = None;
        if video.is_file() {
            if let Ok(ff) = crate::voice::media::ffmpeg_exe() {
                if crate::voice::media::has_audio(&ff, &video) {
                    let wav = d.join("asr_media.wav");
                    crate::voice::media::extract_audio16k(&ff, &video, &wav)?;
                    chosen = Some((wav, 0.0));
                }
            }
        }
        if chosen.is_none() {
            let mic = d.join("mic.wav");
            if mic.is_file() && fs::metadata(&mic).map(|m| m.len() > 44).unwrap_or(false) {
                chosen = Some((mic, lead_sec_mic));
            }
        }
        chosen.ok_or_else(|| "会话目录缺少可转写的音频：既没有带声的 video.mp4 也没有 mic.wav（请确认录屏时开启了麦克风或系统声）".to_string())?
    };

    let eng = crate::voice::cloud_asr::resolve_engine(engine);
    let times: Vec<f64> = marks.iter().map(|m| m.time_sec).collect();
    let intro: String;
    let texts: Vec<String>;
    let transcript: String;

    if eng == "cloud" {
        // 云端引擎：按标记区间分别识别（每段内部再按 55 秒切分），时间轴直接用音轨时间
        let cred = crate::voice::cloud_asr::cloud_cred()?;
        let bytes = fs::read(&audio).map_err(|e| format!("读取音频失败: {}", e))?;
        let pcm = crate::voice::cloud_asr::parse_wav(&bytes)?;
        let audio_dur = {
            let block = (pcm.channels as f64) * (pcm.bits as f64 / 8.0);
            if pcm.sample_rate == 0 || block <= 0.0 { 0.0 } else { pcm.data.len() as f64 / (pcm.sample_rate as f64 * block) }
        };
        if times.is_empty() {
            let (full, _n) = crate::voice::cloud_asr::transcribe_wav_range(&pcm, 0.0, f64::MAX, &cred)?;
            intro = full.clone();
            texts = Vec::new();
            transcript = full;
        } else {
            let mut bounds: Vec<f64> = Vec::with_capacity(times.len());
            for t in &times {
                bounds.push((t + lead_sec).clamp(0.0, audio_dur));
            }
            let (i_text, _n) = crate::voice::cloud_asr::transcribe_wav_range(&pcm, 0.0, bounds[0], &cred)?;
            intro = i_text;
            let mut seg_texts: Vec<String> = Vec::with_capacity(times.len());
            for i in 0..times.len() {
                let st = bounds[i];
                let en = if i + 1 < times.len() { bounds[i + 1] } else { audio_dur };
                let (t, _n) = crate::voice::cloud_asr::transcribe_wav_range(&pcm, st, en.max(st), &cred)?;
                seg_texts.push(t);
            }
            let mut parts: Vec<String> = vec![intro.clone()];
            parts.extend(seg_texts.iter().cloned());
            transcript = join_texts(&parts);
            texts = seg_texts;
        }
    } else {
        // 本地 whisper.cpp：先校验可执行文件与模型（留空时自动探测常见位置）
        let mut bin = whisper_bin.trim().to_string();
        let mut mdl = model.trim().to_string();
        if bin.is_empty() || mdl.is_empty() {
            let (ab, am) = crate::voice::transcribe::auto_detect_whisper();
            if bin.is_empty() { bin = ab.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(); }
            if mdl.is_empty() { mdl = am.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(); }
        }
        if bin.is_empty() || !Path::new(&bin).is_file() {
            return Err("未找到 whisper-cli 可执行文件：请到「设置」填写 whisper-cli.exe 的完整路径（或改为腾讯云 ASR 引擎）".into());
        }
        if mdl.is_empty() || !Path::new(&mdl).is_file() {
            return Err("未找到 ggml 模型文件：请到「设置」填写 ggml-base.bin 的完整路径（或改为腾讯云 ASR 引擎）".into());
        }
        let lang = language.unwrap_or_else(|| "zh".into());
        let prefix = d.join("asr_notes");
        let mut cmd = Command::new(&bin);
        cmd.arg("-m").arg(&mdl)
            .arg("-f").arg(&audio)
            .arg("-l").arg(&lang)
            .arg("-t").arg("4")
            .arg("-bs").arg("4")
            .arg("-ojf")
            .arg("-of").arg(&prefix);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：转写时不弹黑窗口
        let out = cmd
            .output()
            .map_err(|e| format!("启动 whisper.cpp 失败: {}", e))?;
        let json_path = prefix.with_extension("json");
        if !out.status.success() || !json_path.is_file() {
            let err = String::from_utf8_lossy(&out.stderr);
            let _ = fs::remove_file(&json_path);
            return Err(format!("whisper.cpp 转写失败: {}", err.trim()));
        }
        let raw = fs::read_to_string(&json_path).unwrap_or_default();
        let _ = fs::remove_file(&json_path);
        let chunks = parse_chunks(&raw)?;
        let (i_text, seg_texts) = split_chunks_by_marks(&chunks, &times, lead_sec, duration);
        intro = i_text;
        texts = seg_texts;
        let full_parts: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        transcript = join_texts(&full_parts);
    }
    // 转写文字写回 marks.json：只填充原本为空的 text（保留用户手写内容），导出与后续编辑都读这里
    let mut changed = false;
    for (i, m) in marks.iter_mut().enumerate() {
        let t = texts.get(i).cloned().unwrap_or_default();
        if m.text.trim().is_empty() && !t.trim().is_empty() {
            m.text = t;
            changed = true;
        }
    }
    if changed {
        save_marks_raw(&d, &mut marks)?;
    }
    let mut notes = Vec::new();
    let mut withheld = 0usize;
    for (i, m) in marks.iter().enumerate() {
        let end = if i + 1 < marks.len() { marks[i + 1].time_sec } else { duration.max(m.time_sec) };
        let asr_text = texts.get(i).cloned().unwrap_or_default();
        let final_text = if m.text.trim().is_empty() { asr_text } else { m.text.clone() };
        if final_text.trim().is_empty() {
            withheld += 1;
        }
        notes.push(MarkNote {
            index: i + 1,
            id: m.id.clone(),
            time_sec: m.time_sec,
            end_sec: end,
            thumb_path: m.thumb_path.clone(),
            full_path: m.full_path.clone(),
            region: m.region,
            text: final_text,
        });
    }
    // 落盘开场/全文，供 export_recording_notes 读取
    let _ = fs::write(d.join("intro.txt"), &intro);
    let _ = fs::write(d.join("transcript.txt"), &transcript);
    let message = if marks.is_empty() {
        format!("没有标记：全文保存在「录屏口述」共 {} 字", transcript.chars().count())
    } else if withheld > 0 {
        format!("已按 {} 处标记切分；{} 处标记区间内未识别到语音，可手动补充文字", notes.len(), withheld)
    } else {
        format!("已按 {} 处标记切分转写文字", notes.len())
    };
    Ok(SessionTranscript { marks: notes, intro, transcript, withheld, message })
}

// ===== Q10：导出《录屏说明》 =====

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    pub id: String,
    pub dir: String,
    pub video_path: String,
    pub system_audio_path: Option<String>,
    pub duration_sec: f64,
    pub video_bytes: u64,
    #[serde(default)]
    pub started_at_ms: i64,
    #[serde(default)]
    pub mic_lead_ms: i64,
}

fn fmt_mmss(sec: f64) -> String {
    let s = sec.max(0.0).round() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// 导出《录屏说明.md》：按标记编号引用截图（相对路径），每段带起止时间与讲解文字；可选附视频
#[tauri::command(async)]
pub fn export_recording_notes(dir: String, include_video: Option<bool>) -> Result<NotesExport, String> {
    let d = PathBuf::from(&dir);
    let meta: SessionMeta = fs::read_to_string(d.join("session.json"))
        .map_err(|e| format!("读取会话信息失败: {}", e))
        .and_then(|s| serde_json::from_str(&s).map_err(|e| format!("解析会话信息失败: {}", e)))?;
    let mut marks = load_marks_raw(&d);
    marks.sort_by(|a, b| a.time_sec.partial_cmp(&b.time_sec).unwrap_or(std::cmp::Ordering::Equal));
    let intro = fs::read_to_string(d.join("intro.txt")).unwrap_or_default();
    let transcript = fs::read_to_string(d.join("transcript.txt")).unwrap_or_default();

    let export_root = crate::app_info::export_dir().join(format!("录屏说明_{}", meta.id));
    let shots = export_root.join("shots");
    fs::create_dir_all(&shots).map_err(|e| format!("创建导出目录失败: {}", e))?;

    let mut md = String::new();
    md.push_str(&format!("# 录屏说明 · {}\n\n", meta.id));
    md.push_str(&format!("- 录制时长：{:.1} 秒\n", meta.duration_sec));
    md.push_str(&format!("- 标记数量：{}\n", marks.len()));
    md.push_str(&format!("- 视频：{}\n\n", if meta.video_path.is_empty() { "无" } else { "见同目录 video.mp4（如随附）" }));

    if !intro.trim().is_empty() {
        md.push_str("## 开场说明\n\n");
        md.push_str(intro.trim());
        md.push_str("\n\n");
    }

    let mut image_count = 0usize;
    for (i, m) in marks.iter().enumerate() {
        let end = if i + 1 < marks.len() { marks[i + 1].time_sec } else { meta.duration_sec.max(m.time_sec) };
        md.push_str(&format!("## 标记 {}（{} – {}）\n\n", i + 1, fmt_mmss(m.time_sec), fmt_mmss(end)));
        // 优先引用缩略图（带 region 上下文），否则全帧
        let src = if Path::new(&m.thumb_path).is_file() { &m.thumb_path } else { &m.full_path };
        if Path::new(src).is_file() {
            let ext = Path::new(src).extension().and_then(|s| s.to_str()).unwrap_or("jpg");
            let name = format!("mark_{:02}.{}", i + 1, ext);
            fs::copy(src, shots.join(&name)).map_err(|e| format!("复制标记图失败: {}", e))?;
            image_count += 1;
            md.push_str(&format!("![标记 {}](shots/{})\n\n", i + 1, name));
        }
        if m.text.trim().is_empty() {
            md.push_str("（此区间未识别到讲解文字）\n\n");
        } else {
            md.push_str(m.text.trim());
            md.push_str("\n\n");
        }
    }

    if marks.is_empty() && !transcript.trim().is_empty() {
        md.push_str("## 录屏口述\n\n");
        md.push_str(transcript.trim());
        md.push_str("\n\n");
    }

    let mut video_copied = false;
    if include_video.unwrap_or(false) {
        let vp = Path::new(&meta.video_path);
        if vp.is_file() {
            fs::copy(vp, export_root.join("video.mp4")).map_err(|e| format!("复制视频失败: {}", e))?;
            video_copied = true;
        }
    }

    let md_path = export_root.join("录屏说明.md");
    fs::write(&md_path, &md).map_err(|e| format!("写入说明失败: {}", e))?;
    Ok(NotesExport {
        markdown: md,
        output_dir: export_root.to_string_lossy().to_string(),
        path: md_path.to_string_lossy().to_string(),
        image_count,
        video_copied,
        message: format!(
            "已导出《录屏说明.md》（{} 处标记、{} 张截图{}）",
            marks.len(),
            image_count,
            if video_copied { "、附视频" } else { "" }
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_by_marks_assigns_intro_and_segments() {
        let chunks = vec![
            AsrChunk { start: 0.0, end: 1.0, text: " 开场白".into() },
            AsrChunk { start: 2.0, end: 2.5, text: " 第一处问题".into() },
            AsrChunk { start: 5.0, end: 5.5, text: " 第二处问题".into() },
            AsrChunk { start: 7.0, end: 7.5, text: " 补充".into() },
        ];
        let (intro, per) = split_chunks_by_marks(&chunks, &[1.8, 4.0], 0.0, 8.0);
        assert_eq!(intro, "开场白");
        assert_eq!(per.len(), 2);
        assert_eq!(per[0], "第一处问题");
        assert_eq!(per[1], "第二处问题补充");
    }

    #[test]
    fn split_respects_mic_lead_and_no_marks() {
        let chunks = vec![
            AsrChunk { start: 0.0, end: 0.4, text: " 前置".into() },
            AsrChunk { start: 1.0, end: 1.2, text: " 命中".into() },
        ];
        // 麦克风提前 0.5s：标记 0.6s（录制）= 1.1s（麦克风轴）
        let (intro, per) = split_chunks_by_marks(&chunks, &[0.6], 0.5, 5.0);
        assert_eq!(intro, "前置");
        assert_eq!(per[0], "命中");

        let (all, none) = split_chunks_by_marks(&chunks, &[], 0.0, 5.0);
        assert!(none.is_empty());
        assert_eq!(all, "前置命中");
    }

    #[test]
    fn parse_chunks_uses_token_offsets_then_falls_back() {
        let raw = r#"{"transcription":[{"offsets":{"from":0,"to":2500},"text":" 你好世界","tokens":[
            {"text":"你","offsets":{"from":0,"to":600}},
            {"text":"好","offsets":{"from":600,"to":1200}},
            {"text":"世界","offsets":{"from":1200,"to":2500}}
        ]},{"offsets":{"from":2500,"to":4000},"text":" 回退段","tokens":[{"text":"回退","offsets":{"from":2500,"to":3000}}]}]}"#;
        let chunks = parse_chunks(raw).unwrap();
        assert_eq!(chunks.len(), 4, "前段拆 3 个 token，后段因拼不回原文退回整段");
        assert!((chunks[1].start - 0.6).abs() < 1e-6);
        assert_eq!(chunks[2].text, "世界");
        assert_eq!(chunks[3].text.trim(), "回退段");
        assert!((chunks[3].end - 4.0).abs() < 1e-6);
    }
}
