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
    /// 旧版段标记（有头有尾）兼容字段：新标记一律点标记 segment=false；旧数据 true 保留能看能切
    #[serde(default)]
    pub segment: bool,
    /// 旧版段标记的结尾（秒，录制时间轴）；点标记为 None，只标开头没结尾的旧段也为 None
    #[serde(default)]
    pub end_sec: Option<f64>,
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
    pub segment: bool,
    pub end_sec: Option<f64>,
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
            segment: m.segment,
            end_sec: m.end_sec,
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
    create_mark(&dir, started_at_ms, rect, text, true)
}

/// 新建一条点标记：按一次记一个时间点，不用再按结尾。
/// screenshot=false（纯录音）不截屏，图路径留空
fn create_mark(
    dir: &Path,
    started_at_ms: i64,
    rect: Option<[i32; 4]>,
    text: Option<String>,
    screenshot: bool,
) -> Result<MarkItem, String> {
    let now_ms = chrono::Local::now().timestamp_millis();
    let time_sec = ((now_ms - started_at_ms).max(0) as f64) / 1000.0;
    if !screenshot {
        let mut marks = load_marks_raw(dir);
        let seq = marks.len() + 1;
        let mut id = format!("m_{:03}", seq);
        let mut bump = 0;
        while marks.iter().any(|m| m.id == id) {
            bump += 1;
            id = format!("m_{:03}_{}", seq, bump);
        }
        marks.push(MarkRecord {
            id: id.clone(),
            time_sec,
            full_path: String::new(),
            thumb_path: String::new(),
            width: 0,
            height: 0,
            region: rect,
            text: text.unwrap_or_default(),
            created_at_ms: now_ms,
            segment: false,
            end_sec: None,
        });
        save_marks_raw(dir, &mut marks)?;
        return to_items(&marks)
            .into_iter()
            .find(|m| m.id == id)
            .ok_or_else(|| "标记保存后未找到".to_string());
    }

    let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| "未检测到显示器".to_string())?;
    let img = monitor.capture_image().map_err(|e| format!("截取标记画面失败: {}", e))?;
    let (w, h) = img.dimensions();

    let mut marks = load_marks_raw(dir);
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
        segment: false,
        end_sec: None,
    };
    marks.push(rec);
    save_marks_raw(dir, &mut marks)?;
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
/// kind: 0=已打标记（MB_OK），2=没录制/失败提醒（MB_ICONEXCLAMATION）
#[cfg(windows)]
fn mark_beep(kind: u32) {
    #[link(name = "user32")]
    extern "system" {
        #[link_name = "MessageBeep"]
        fn message_beep(u_type: u32) -> i32;
    }
    let t = match kind {
        1 => 0x0000_0040,
        2 => 0x0000_0030,
        _ => 0,
    };
    unsafe {
        let _ = message_beep(t);
    }
}
#[cfg(not(windows))]
fn mark_beep(_kind: u32) {}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MarkAdded {
    pub item: MarkItem,
    /// 第几处标记（全部标记按时间顺序数）
    pub index: usize,
    pub message: String,
}

/// 按一次标记 = 新增一个标记点（录屏带截图，纯录音不截），不用再按结尾。
fn add_point_mark(dir: &Path, started_at_ms: i64, screenshot: bool) -> Result<MarkAdded, String> {
    let item = create_mark(dir, started_at_ms, None, None, screenshot)?;
    let index = item.index;
    Ok(MarkAdded {
        message: format!("已标记第 {} 处 {}", index, fmt_mmss(item.time_sec)),
        item,
        index,
    })
}

/// 上次打标记时刻（毫秒）：300ms 内重复按下视为误触连按，忽略不重复记点
static LAST_MARK_MS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn add_mark_and_notify(app: &tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    let now_ms = chrono::Local::now().timestamp_millis();
    let prev = LAST_MARK_MS.swap(now_ms, std::sync::atomic::Ordering::SeqCst);
    if now_ms - prev < 300 {
        return;
    }
    // 录屏优先，其次纯录音；都没录就明确提示，不静默
    let ctx: Option<(PathBuf, i64, bool)> = app
        .try_state::<crate::recording::RecordingState>()
        .and_then(|s| crate::recording::active_ctx(&s).ok())
        .map(|(d, t)| (d, t, true))
        .or_else(|| {
            app.try_state::<crate::recording::AudioRecordingState>()
                .and_then(|s| crate::recording::active_audio_ctx(&s).ok())
                .map(|(d, t)| (d, t, false))
        });
    let Some((dir, started_at_ms, screenshot)) = ctx else {
        mark_beep(2);
        crate::platform::emit_action(app, "tray-toast", "还没开始录制，先录制再标记".to_string());
        return;
    };
    match add_point_mark(&dir, started_at_ms, screenshot) {
        Ok(t) => {
            mark_beep(0);
            let _ = app.emit("mark-added", &t.item);
            let _ = app.emit("mark-flash", &t);
            let _ = app.emit("tray-toast", t.message.clone());
        }
        Err(e) => {
            mark_beep(2);
            let _ = app.emit("tray-toast", format!("打标记失败：{}", e));
        }
    }
}

/// 托盘菜单「打标记」：与热键同一逻辑（记一个标记点+提示音）
pub fn add_mark_from_tray(app: &tauri::AppHandle) {
    add_mark_and_notify(app);
}

/// 全局热键打标记（默认 Alt+M）：录制中按一次记一个标记点并提示；
/// 没在录制时明确弹一句「还没开始录制」，不静默
pub fn add_mark_from_hotkey(app: &tauri::AppHandle) {
    add_mark_and_notify(app);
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

    if eng == "cloud" || eng == "openai" {
        // 云端/通用接口引擎：按标记区间分别识别，时间轴直接用音轨时间
        let cred = if eng == "cloud" { Some(crate::voice::cloud_asr::cloud_cred()?) } else { None };
        let ocfg = crate::voice::cloud_asr::openai_cfg();
        let lang_ref = language.as_deref();
        let bytes = fs::read(&audio).map_err(|e| format!("读取音频失败: {}", e))?;
        let pcm = crate::voice::cloud_asr::parse_wav(&bytes)?;
        let audio_dur = {
            let block = (pcm.channels as f64) * (pcm.bits as f64 / 8.0);
            if pcm.sample_rate == 0 || block <= 0.0 { 0.0 } else { pcm.data.len() as f64 / (pcm.sample_rate as f64 * block) }
        };
        if times.is_empty() {
            let (full, _n) = match &cred { Some(c) => crate::voice::cloud_asr::transcribe_wav_range(&pcm, 0.0, f64::MAX, c)?, None => crate::openai_compat::transcribe_wav_range(&ocfg, &pcm, 0.0, f64::MAX, lang_ref)? };
            intro = full.clone();
            texts = Vec::new();
            transcript = full;
        } else {
            let mut bounds: Vec<f64> = Vec::with_capacity(times.len());
            for t in &times {
                bounds.push((t + lead_sec).clamp(0.0, audio_dur));
            }
            let (i_text, _n) = match &cred { Some(c) => crate::voice::cloud_asr::transcribe_wav_range(&pcm, 0.0, bounds[0], c)?, None => crate::openai_compat::transcribe_wav_range(&ocfg, &pcm, 0.0, bounds[0], lang_ref)? };
            intro = i_text;
            let mut seg_texts: Vec<String> = Vec::with_capacity(times.len());
            for i in 0..times.len() {
                let st = bounds[i];
                let en = match marks[i].end_sec {
                    Some(e) if marks[i].segment => (e + lead_sec).clamp(st, audio_dur.max(st)),
                    _ if i + 1 < times.len() => bounds[i + 1],
                    _ => audio_dur,
                };
                let (t, _n) = match &cred { Some(c) => crate::voice::cloud_asr::transcribe_wav_range(&pcm, st, en.max(st), c)?, None => crate::openai_compat::transcribe_wav_range(&ocfg, &pcm, st, en.max(st), lang_ref)? };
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
        let end = match m.end_sec {
            Some(e) if m.segment => e,
            _ if i + 1 < marks.len() => marks[i + 1].time_sec,
            _ => duration.max(m.time_sec),
        };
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
        let end = match m.end_sec {
            Some(e) if m.segment => e,
            _ if i + 1 < marks.len() => marks[i + 1].time_sec,
            _ => meta.duration_sec.max(m.time_sec),
        };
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

// ===== 按标记切重点 =====

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CutSegmentFile {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub media_path: String,
    pub text_path: String,
    pub has_text: bool,
    /// 标记讲解文字（切段时带出）
    #[serde(default)]
    pub text: String,
    /// 用户给整段起的名字（备注，跟着段存）
    #[serde(default)]
    pub name: String,
    /// 用户给整段写的简介（备注，跟着段存）
    #[serde(default)]
    pub desc: String,
    /// 这一段单独转写的文字
    #[serde(default)]
    pub transcript: String,
    /// 已删除（60 秒撤销期内文件回来会自动恢复显示）
    #[serde(default)]
    pub deleted: bool,
}

/// 切段清单存会话目录 cut-segments.json：下次打开页面照样列出每段，备注不丢
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CutManifest {
    output_dir: String,
    highlight_path: String,
    segments: Vec<CutSegmentFile>,
}

fn cut_manifest_path(dir: &Path) -> PathBuf {
    dir.join("cut-segments.json")
}
fn load_cut_manifest(dir: &Path) -> Option<CutManifest> {
    fs::read_to_string(cut_manifest_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<CutManifest>(&t).ok())
}
fn save_cut_manifest(dir: &Path, m: &CutManifest) -> Result<(), String> {
    let txt = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    fs::write(cut_manifest_path(dir), txt).map_err(|e| format!("保存切段清单失败：{}", e))
}
fn write_segment_text_file(seg: &CutSegmentFile) {
    let mut body = format!(
        "第 {} 段（{} – {}，共 {:.0} 秒）\n",
        seg.index,
        fmt_mmss(seg.start_sec),
        fmt_mmss(seg.end_sec),
        (seg.end_sec - seg.start_sec).max(0.0)
    );
    if !seg.name.trim().is_empty() {
        body += &format!("名字：{}\n", seg.name.trim());
    }
    if !seg.desc.trim().is_empty() {
        body += &format!("简介：{}\n", seg.desc.trim());
    }
    let text = if !seg.transcript.trim().is_empty() {
        seg.transcript.trim()
    } else {
        seg.text.trim()
    };
    if !text.is_empty() {
        body += &format!("\n{}\n", text);
    }
    let _ = fs::write(&seg.text_path, body);
}

/// 列出某条录音/录屏已切出的段（页面打开时恢复显示）；没切过返回 None。
/// 删除撤销后文件回来了的段自动恢复；文件真没了的段不再列。
#[tauri::command(async)]
pub fn list_cut_segments(dir: String) -> Result<Option<CutResult>, String> {
    let d = PathBuf::from(&dir);
    let Some(mut m) = load_cut_manifest(&d) else {
        return Ok(None);
    };
    let mut changed = false;
    let mut segs: Vec<CutSegmentFile> = Vec::new();
    for seg in m.segments.iter_mut() {
        let exists = Path::new(&seg.media_path).is_file();
        if seg.deleted && exists {
            seg.deleted = false;
            changed = true;
        }
        if exists && !seg.deleted {
            segs.push(seg.clone());
        }
    }
    if changed {
        let _ = save_cut_manifest(&d, &m);
    }
    if segs.is_empty() {
        return Ok(None);
    }
    Ok(Some(CutResult {
        output_dir: m.output_dir,
        segments: segs,
        highlight_path: m.highlight_path,
        message: String::new(),
    }))
}

/// 保存整段备注（名字+简介）和单独转写结果，跟着段存，下次打开还在
#[tauri::command(async)]
pub fn update_cut_segment(
    dir: String,
    media_path: String,
    name: String,
    desc: String,
    transcript: String,
) -> Result<CutSegmentFile, String> {
    let d = PathBuf::from(&dir);
    let mut m = load_cut_manifest(&d).ok_or_else(|| "切段清单不存在".to_string())?;
    let seg = m
        .segments
        .iter_mut()
        .find(|s| s.media_path == media_path)
        .ok_or_else(|| "这一段不在清单里".to_string())?;
    seg.name = name;
    seg.desc = desc;
    if !transcript.trim().is_empty() {
        seg.transcript = transcript;
        seg.has_text = true;
    }
    let out = seg.clone();
    save_cut_manifest(&d, &m)?;
    write_segment_text_file(&out);
    Ok(out)
}

/// 删除不要的一段（媒体+文字进 60 秒撤销暂存）
#[tauri::command(async)]
pub fn delete_cut_segment(
    dir: String,
    media_path: String,
) -> Result<crate::store::trash::TrashResult, String> {
    let d = PathBuf::from(&dir);
    let mut m = load_cut_manifest(&d).ok_or_else(|| "切段清单不存在".to_string())?;
    let seg = m
        .segments
        .iter_mut()
        .find(|s| s.media_path == media_path)
        .ok_or_else(|| "这一段不在清单里".to_string())?;
    let paths = vec![seg.media_path.clone(), seg.text_path.clone()];
    let res = crate::store::trash::delete_paths(paths, Vec::new())?;
    seg.deleted = true;
    save_cut_manifest(&d, &m)?;
    Ok(res)
}

/// 单段另存为（复制到用户选的位置）
#[tauri::command(async)]
pub fn copy_cut_segment(media_path: String, dest: String) -> Result<String, String> {
    let src = PathBuf::from(&media_path);
    if !src.is_file() {
        return Err("这一段文件不存在".into());
    }
    if dest.trim().is_empty() {
        return Err("没选保存位置".into());
    }
    fs::copy(&src, &dest).map_err(|e| format!("另存失败：{}", e))?;
    Ok(format!("已另存到 {}", dest))
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CutResult {
    pub output_dir: String,
    pub segments: Vec<CutSegmentFile>,
    pub highlight_path: String,
    pub message: String,
}

fn media_duration_sec(dir: &Path, media: &Path) -> f64 {
    if let Some(d) = fs::read_to_string(dir.join("session.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("durationSec").and_then(|x| x.as_f64()))
    {
        if d > 0.0 {
            return d;
        }
    }
    // WAV 头估时长（纯录音旧会话没有 session.json 时）
    if let Ok(bytes) = fs::read(media) {
        if bytes.len() > 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
            let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as f64;
            let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]) as f64;
            let bits = u16::from_le_bytes([bytes[34], bytes[35]]) as f64;
            let data_len = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]) as f64;
            let byte_rate = rate * channels * bits / 8.0;
            if byte_rate > 0.0 {
                return data_len / byte_rate;
            }
        }
    }
    0.0
}

fn run_ffmpeg_hidden(ffmpeg: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：切段不闪黑窗口
    let out = cmd.output().map_err(|e| format!("启动 ffmpeg 失败：{}", e))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: String = err.chars().rev().take(400).collect::<String>().chars().rev().collect();
        Err(format!("ffmpeg 切段失败：{}", tail.trim()))
    }
}

/// 组装切段区间（起, 止, 标记下标）：点标记到下一个标记点、最后到录制结束；
/// 旧段标记按自己的起止；只标开头没结尾的旧段需确认后按录制结束算。
/// marks 须已按 time_sec 排序。太短的区间（<=0.05s）跳过。
fn cut_ranges(
    marks: &[MarkRecord],
    duration: f64,
    confirm_open_end: bool,
) -> Result<Vec<(f64, f64, usize)>, String> {
    let mut ranges: Vec<(f64, f64, usize)> = Vec::new();
    for (i, m) in marks.iter().enumerate() {
        let start = m.time_sec.max(0.0);
        let end = if m.segment {
            match m.end_sec {
                Some(e) => e,
                None => {
                    if !confirm_open_end {
                        return Err(format!(
                            "OPEN_SEGMENT:第 {} 处旧标记只标了开头、没标结尾。按录制结束（{}）当结尾切吗？",
                            i + 1,
                            fmt_mmss(duration.max(start))
                        ));
                    }
                    if duration > start {
                        duration
                    } else {
                        return Err("读不到这条录制的总时长，无法给未结尾的旧标记定结尾".into());
                    }
                }
            }
        } else if i + 1 < marks.len() {
            marks[i + 1].time_sec
        } else if duration > start {
            duration
        } else {
            return Err("读不到这条录制的总时长，无法给最后一个标记点定结尾".into());
        };
        if end > start + 0.05 {
            ranges.push((start, end, i));
        }
    }
    Ok(ranges)
}

/// 按标记切出每段媒体 + 文字，再拼重点合集。
/// 点标记：一个标记点到下一个标记点算一段，最后一段到录制结束，第一个标记点之前不切。
/// 旧版段标记（segment+endSec）照旧按起止切；只标开头没结尾的旧段：
/// confirm_open_end=false 时返回 OPEN_SEGMENT: 前缀错误，前端确认后带 true 再调，
/// 结尾按录制结束算。点标记和旧段标记混合也能切。没有标记不导空文件。
#[tauri::command(async)]
pub fn cut_mark_segments(
    dir: String,
    media_path: String,
    confirm_open_end: Option<bool>,
) -> Result<CutResult, String> {
    let d = PathBuf::from(&dir);
    if !d.is_dir() {
        return Err("会话目录不存在".into());
    }
    let media = PathBuf::from(&media_path);
    if !media.is_file() {
        return Err("原文件不存在，无法切段".into());
    }
    let mut marks = load_marks_raw(&d);
    marks.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.created_at_ms.cmp(&b.created_at_ms))
    });
    if marks.is_empty() {
        return Err("还没有标记：录制时按 Alt+M 打标记点，标好后再来切".into());
    }
    let duration = media_duration_sec(&d, &media);
    let ranges: Vec<(f64, f64, &MarkRecord)> =
        cut_ranges(&marks, duration, confirm_open_end.unwrap_or(false))?
            .into_iter()
            .map(|(st, en, i)| (st, en, &marks[i]))
            .collect();
    if ranges.is_empty() {
        return Err("标记间隔太短，没有可切的内容".into());
    }
    let ffmpeg = crate::recording::resolve_ffmpeg(None)
        .ok_or_else(|| "未找到 ffmpeg.exe：请把 ffmpeg.exe 放到程序同目录后重试".to_string())?;
    let is_video = media
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| matches!(s.to_ascii_lowercase().as_str(), "mp4" | "mov" | "mkv" | "avi" | "webm"))
        .unwrap_or(false);
    let ext = if is_video { "mp4" } else { "wav" };
    let id = d
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "session".into());
    let mut out_dir = crate::app_info::export_dir().join(format!("重点段_{}", id));
    let mut n = 1u32;
    while out_dir.exists() {
        out_dir = crate::app_info::export_dir().join(format!("重点段_{}_{}", id, n));
        n += 1;
    }
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建导出目录失败：{}", e))?;

    // 重新切段时把旧备注/转写按段号带过来，不丢用户写的东西
    let old_manifest = load_cut_manifest(&d);
    let mut files: Vec<CutSegmentFile> = Vec::new();
    let mut list_lines: Vec<String> = Vec::new();
    for (i, (start, end, m)) in ranges.iter().enumerate() {
        let idx = i + 1;
        let name = format!(
            "第{}段_{}-{}.{}",
            idx,
            fmt_mmss(*start).replace(':', "-"),
            fmt_mmss(*end).replace(':', "-"),
            ext
        );
        let dst = out_dir.join(&name);
        let dur = end - start;
        let mut args: Vec<String> = vec![
            "-y".into(),
            "-ss".into(),
            format!("{:.3}", start),
            "-i".into(),
            media.to_string_lossy().to_string(),
            "-t".into(),
            format!("{:.3}", dur),
        ];
        if is_video {
            // 重编码保证开头帧准确（流复制会从关键帧起、开头多带几秒）
            args.extend([
                "-c:v".into(), "libx264".into(),
                "-preset".into(), "veryfast".into(),
                "-crf".into(), "20".into(),
                "-c:a".into(), "aac".into(),
                "-movflags".into(), "+faststart".into(),
            ]);
        } else {
            args.extend(["-c:a".into(), "pcm_s16le".into()]);
        }
        args.push(dst.to_string_lossy().to_string());
        run_ffmpeg_hidden(&ffmpeg, &args)?;
        if !dst.is_file() || fs::metadata(&dst).map(|x| x.len()).unwrap_or(0) == 0 {
            return Err(format!("第 {} 段切出来是空文件，已停下", idx));
        }
        let text_name = format!("第{}段.txt", idx);
        let text_path = out_dir.join(&text_name);
        let has_text = !m.text.trim().is_empty();
        let body = if has_text {
            format!(
                "第 {} 段（{} – {}，共 {:.0} 秒）\n\n{}\n",
                idx,
                fmt_mmss(*start),
                fmt_mmss(*end),
                dur,
                m.text.trim()
            )
        } else {
            format!(
                "第 {} 段（{} – {}，共 {:.0} 秒）\n\n（未转写：先在历史里点「重新转写」或录屏讲解里点「分段转写」，再切段就会带上文字）\n",
                idx,
                fmt_mmss(*start),
                fmt_mmss(*end),
                dur
            )
        };
        fs::write(&text_path, body).map_err(|e| format!("写入段文字失败：{}", e))?;
        list_lines.push(format!(
            "file '{}'",
            dst.to_string_lossy().replace('\\', "/").replace('\'', "'\\''")
        ));
        let old = old_manifest
            .as_ref()
            .and_then(|m| m.segments.iter().find(|s| s.index == idx));
        files.push(CutSegmentFile {
            index: idx,
            start_sec: *start,
            end_sec: *end,
            media_path: dst.to_string_lossy().to_string(),
            text_path: text_path.to_string_lossy().to_string(),
            has_text,
            text: m.text.clone(),
            name: old.map(|s| s.name.clone()).unwrap_or_default(),
            desc: old.map(|s| s.desc.clone()).unwrap_or_default(),
            transcript: old.map(|s| s.transcript.clone()).unwrap_or_default(),
            deleted: false,
        });
    }
    // 重点合集：各段同编码参数，concat 流复制拼接
    let highlight = out_dir.join(format!("重点合集.{}", ext));
    if files.len() == 1 {
        fs::copy(&files[0].media_path, &highlight).map_err(|e| format!("生成重点合集失败：{}", e))?;
    } else {
        let list_path = out_dir.join("concat.txt");
        fs::write(&list_path, list_lines.join("\n")).map_err(|e| e.to_string())?;
        let args: Vec<String> = vec![
            "-y".into(),
            "-f".into(), "concat".into(),
            "-safe".into(), "0".into(),
            "-i".into(), list_path.to_string_lossy().to_string(),
            "-c".into(), "copy".into(),
            highlight.to_string_lossy().to_string(),
        ];
        let r = run_ffmpeg_hidden(&ffmpeg, &args);
        let _ = fs::remove_file(&list_path);
        r?;
    }
    if !highlight.is_file() || fs::metadata(&highlight).map(|x| x.len()).unwrap_or(0) == 0 {
        return Err("重点合集生成失败（空文件）".into());
    }
    let with_text = files.iter().filter(|f| f.has_text).count();
    // 清单存会话目录：页面下次打开照样列出每段（此前只弹提示+塞小窗，页面啥都不显示）
    let _ = save_cut_manifest(
        &d,
        &CutManifest {
            output_dir: out_dir.to_string_lossy().to_string(),
            highlight_path: highlight.to_string_lossy().to_string(),
            segments: files.clone(),
        },
    );
    Ok(CutResult {
        output_dir: out_dir.to_string_lossy().to_string(),
        message: format!(
            "已切 {} 段 + 重点合集（{} 段带文字），在导出目录「{}」",
            files.len(),
            with_text,
            out_dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        ),
        segments: files,
        highlight_path: highlight.to_string_lossy().to_string(),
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
    fn mk(time_sec: f64, segment: bool, end_sec: Option<f64>) -> MarkRecord {
        MarkRecord {
            id: format!("m_{}", time_sec),
            time_sec,
            full_path: String::new(),
            thumb_path: String::new(),
            width: 0,
            height: 0,
            region: None,
            text: String::new(),
            created_at_ms: 0,
            segment,
            end_sec,
        }
    }

    #[test]
    fn cut_ranges_points_to_next_and_end() {
        let marks = vec![mk(5.0, false, None), mk(12.0, false, None), mk(20.0, false, None)];
        let r = cut_ranges(&marks, 30.0, false).unwrap();
        assert_eq!(r, vec![(5.0, 12.0, 0), (12.0, 20.0, 1), (20.0, 30.0, 2)]);
    }

    #[test]
    fn cut_ranges_mixed_old_segment_and_points() {
        // 旧段 3-8、点 10、点 15，总长 25：旧段按起止，点到下一点/结尾
        let marks = vec![mk(3.0, true, Some(8.0)), mk(10.0, false, None), mk(15.0, false, None)];
        let r = cut_ranges(&marks, 25.0, false).unwrap();
        assert_eq!(r, vec![(3.0, 8.0, 0), (10.0, 15.0, 1), (15.0, 25.0, 2)]);
        // 只标开头没结尾的旧段：未确认报错带 OPEN_SEGMENT 前缀，确认后到录制结束
        let open = vec![mk(4.0, true, None)];
        assert!(cut_ranges(&open, 25.0, false).unwrap_err().starts_with("OPEN_SEGMENT:"));
        assert_eq!(cut_ranges(&open, 25.0, true).unwrap(), vec![(4.0, 25.0, 0)]);
    }

}
