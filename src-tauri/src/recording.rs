// 录屏采集：ffmpeg(gdigrab) 录屏幕视频 + WASAPI loopback 单独录系统声（WAV），麦克风由前端单独录
// 全程本机；不复制任何 GPL 代码（ffmpeg 为独立子进程）
use serde::Serialize;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingEnv {
    pub ffmpeg_ok: bool,
    pub ffmpeg_path: String,
    pub system_audio_available: bool,
    pub message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStart {
    pub id: String,
    pub dir: String,
    pub video_path: String,
    pub system_audio_path: Option<String>,
    pub started_at_ms: i64,
    pub system_audio_message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStop {
    pub id: String,
    pub dir: String,
    pub video_path: String,
    pub system_audio_path: Option<String>,
    pub duration_sec: f64,
    pub video_bytes: u64,
    pub message: String,
}

pub struct ActiveRecording {
    id: String,
    dir: PathBuf,
    video_path: PathBuf,
    system_path: Option<PathBuf>,
    child: Child,
    stop_audio: Arc<AtomicBool>,
    audio_handle: Option<std::thread::JoinHandle<()>>,
    started: Instant,
    started_at_ms: i64,
}

pub struct RecordingState(pub Mutex<Option<ActiveRecording>>);

/// 取当前录制会话目录与开始时间（毫秒时间戳）；未在录屏返回 Err
pub fn active_ctx(state: &RecordingState) -> Result<(PathBuf, i64), String> {
    let guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
    let active = guard
        .as_ref()
        .ok_or_else(|| "当前没有正在录屏，无法按录制时间打标记".to_string())?;
    Ok((active.dir.clone(), active.started_at_ms))
}

/// 从配置读取 ffmpeg 路径（config.json: ffmpegPath）
fn config_ffmpeg() -> Option<String> {
    let p = crate::app_info::config_path();
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("ffmpegPath").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .filter(|s| !s.trim().is_empty())
}

/// 按优先级查找 ffmpeg：显式参数 → 配置 → exe 同目录 → 资源目录 → 开发依赖目录
pub fn resolve_ffmpeg(hint: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(h) = hint {
        if !h.trim().is_empty() {
            candidates.push(PathBuf::from(h.trim()));
        }
    }
    if let Some(c) = config_ffmpeg() {
        candidates.push(PathBuf::from(c));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ffmpeg.exe"));
            candidates.push(dir.join("resources").join("ffmpeg.exe"));
            candidates.push(dir.join("bin").join("ffmpeg.exe"));
        }
    }
    // 开发环境（cargo 构建时仓库根目录）
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("node_modules")
        .join("ffmpeg-static")
        .join("ffmpeg.exe");
    candidates.push(dev);
    candidates.into_iter().find(|p| p.is_file())
}

#[tauri::command]
pub fn check_recording_env(ffmpeg_path: Option<String>) -> RecordingEnv {
    match resolve_ffmpeg(ffmpeg_path.as_deref()) {
        Some(p) => RecordingEnv {
            ffmpeg_ok: true,
            ffmpeg_path: p.to_string_lossy().to_string(),
            system_audio_available: true,
            message: "ffmpeg 与系统声回环采集可用；麦克风由浏览器采集".into(),
        },
        None => RecordingEnv {
            ffmpeg_ok: false,
            ffmpeg_path: String::new(),
            system_audio_available: false,
            message: "未找到 ffmpeg.exe：请把 ffmpeg.exe 放到程序同目录，或打包时随包附带".into(),
        },
    }
}

fn write_wav_header(f: &mut File, data_len: u32, fmt_tag: u16, channels: u16, rate: u32, bits: u16) -> std::io::Result<()> {
    let block_align = channels * bits / 8;
    let byte_rate = rate * block_align as u32;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    h.extend_from_slice(b"WAVE");
    h.extend_from_slice(b"fmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&fmt_tag.to_le_bytes());
    h.extend_from_slice(&channels.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&byte_rate.to_le_bytes());
    h.extend_from_slice(&block_align.to_le_bytes());
    h.extend_from_slice(&bits.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    f.write_all(&h)
}

fn finalize_wav(path: &Path, fmt_tag: u16, channels: u16, rate: u32, bits: u16) -> Result<(), String> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("打开 WAV 失败: {}", e))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(44);
    let data_len = len.saturating_sub(44) as u32;
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    write_wav_header(&mut f, data_len, fmt_tag, channels, rate, bits).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(windows)]
fn spawn_loopback(path: PathBuf, stop: Arc<AtomicBool>, ready_tx: mpsc::Sender<Result<(), String>>) -> std::thread::JoinHandle<()> {
    use std::collections::VecDeque;
    std::thread::Builder::new()
        .name("wasapi-loopback".into())
        .spawn(move || {
            let setup = (|| -> Result<(), String> {
                let _ = wasapi::initialize_mta();
                let enumerator = wasapi::DeviceEnumerator::new().map_err(|e| format!("音频设备枚举失败: {}", e))?;
                let device = enumerator
                    .get_default_device(&wasapi::Direction::Render)
                    .map_err(|e| format!("没有默认播放设备，无法录系统声: {}", e))?;
                let mut client = device.get_iaudioclient().map_err(|e| format!("打开播放设备失败: {}", e))?;
                let format = wasapi::WaveFormat::new(32, 32, &wasapi::SampleType::Float, 44100, 2, None);
                let (_def, min_time) = client.get_device_period().map_err(|e| e.to_string())?;
                let mode = wasapi::StreamMode::EventsShared {
                    autoconvert: true,
                    buffer_duration_hns: min_time,
                };
                client
                    .initialize_client(&format, &wasapi::Direction::Render, &mode)
                    .map_err(|e| format!("初始化系统声回环失败: {}", e))?;
                let h_event = client.set_get_eventhandle().map_err(|e| e.to_string())?;
                let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
                client.start_stream().map_err(|e| format!("启动系统声采集失败: {}", e))?;

                let mut file = File::create(&path).map_err(|e| format!("创建系统声文件失败: {}", e))?;
                file.write_all(&[0u8; 44]).map_err(|e| e.to_string())?;
                let _ = ready_tx.send(Ok(()));
                let mut queue: VecDeque<u8> = VecDeque::new();
                let mut wrote_err: Option<String> = None;
                while !stop.load(Ordering::SeqCst) {
                    if let Err(e) = capture.read_from_device_to_deque(&mut queue) {
                        wrote_err = Some(format!("读取系统声失败: {}", e));
                        break;
                    }
                    if queue.len() >= 4096 * 8 {
                        let buf: Vec<u8> = queue.drain(..).collect();
                        if let Err(e) = file.write_all(&buf) {
                            wrote_err = Some(format!("写入系统声失败: {}", e));
                            break;
                        }
                    }
                    let _ = h_event.wait_for_event(60);
                }
                let _ = client.stop_stream();
                let _ = capture.read_from_device_to_deque(&mut queue);
                if !queue.is_empty() {
                    let buf: Vec<u8> = queue.drain(..).collect();
                    let _ = file.write_all(&buf);
                }
                drop(file);
                finalize_wav(&path, 3, 2, 44100, 32)?;
                if let Some(e) = wrote_err {
                    return Err(e);
                }
                Ok(())
            })();
            if let Err(e) = setup {
                let _ = ready_tx.send(Err(e));
            }
        })
        .expect("启动系统声采集线程失败")
}

#[cfg(not(windows))]
fn spawn_loopback(_path: PathBuf, _stop: Arc<AtomicBool>, ready_tx: mpsc::Sender<Result<(), String>>) -> std::thread::JoinHandle<()> {
    let _ = ready_tx.send(Err("系统声采集仅支持 Windows".into()));
    std::thread::spawn(|| {})
}

#[tauri::command]
pub fn start_recording(
    state: tauri::State<'_, RecordingState>,
    ffmpeg_path: Option<String>,
    system_audio: Option<bool>,
    fps: Option<u32>,
) -> Result<RecordingStart, String> {
    let mut guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
    if guard.is_some() {
        return Err("已有录屏正在进行，请先停止".into());
    }
    let ffmpeg = resolve_ffmpeg(ffmpeg_path.as_deref())
        .ok_or_else(|| "未找到 ffmpeg.exe：请把 ffmpeg.exe 放到程序同目录后重试".to_string())?;
    let id = format!("rec_{}", chrono::Local::now().format("%Y%m%d_%H%M%S"));
    let dir = crate::app_info::recording_dir().join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建录屏目录失败: {}", e))?;
    let video_path = dir.join("video.mp4");
    let fps = fps.unwrap_or(12).clamp(5, 30);

    let mut cmd = Command::new(&ffmpeg);
    cmd.args([
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "gdigrab",
        "-framerate",
        &fps.to_string(),
        "-draw_mouse",
        "1",
        "-i",
        "desktop",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "26",
        "-pix_fmt",
        "yuv420p",
        "-r",
        &fps.to_string(),
        "-movflags",
        "+faststart",
    ])
    .arg(&video_path)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动 ffmpeg 失败: {}", e))?;

    // 给 ffmpeg 一点启动时间；若立即退出（如 gdigrab 初始化失败）立刻报错
    std::thread::sleep(Duration::from_millis(350));
    if let Ok(Some(status)) = child.try_wait() {
        let mut err = String::new();
        if let Some(stderr) = child.stderr.take() {
            let mut s = String::new();
            let mut r = stderr;
            let _ = r.read_to_string(&mut s);
            err = s.lines().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ");
        }
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("ffmpeg 启动后立即退出（{}）{}", status, if err.is_empty() { String::new() } else { format!("：{}", err) }));
    }

    let want_system = system_audio.unwrap_or(true);
    let mut system_path: Option<PathBuf> = None;
    let mut audio_handle: Option<std::thread::JoinHandle<()>> = None;
    let mut system_msg = "按设置不录系统声".to_string();
    let stop_audio = Arc::new(AtomicBool::new(false));
    if want_system {
        let sp = dir.join("system.wav");
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let h = spawn_loopback(sp.clone(), stop_audio.clone(), tx);
        match rx.recv_timeout(Duration::from_millis(1800)) {
            Ok(Ok(())) => {
                system_path = Some(sp);
                system_msg = "系统声（WASAPI 回环）录制中".into();
                audio_handle = Some(h);
            }
            Ok(Err(e)) => {
                let _ = h.join();
                system_msg = format!("系统声不可用：{}（视频与麦克风继续录）", e);
            }
            Err(_) => {
                let _ = tx; // 超时：线程仍在初始化或被阻塞，停止采集线程避免泄漏
                stop_audio.store(true, Ordering::SeqCst);
                let _ = h.join();
                system_msg = "系统声初始化超时，已跳过（视频与麦克风继续录）".into();
            }
        }
    }

    let started_at_ms = chrono::Local::now().timestamp_millis();
    let start = RecordingStart {
        id: id.clone(),
        dir: dir.to_string_lossy().to_string(),
        video_path: video_path.to_string_lossy().to_string(),
        system_audio_path: system_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        started_at_ms,
        system_audio_message: system_msg,
    };
    *guard = Some(ActiveRecording {
        id,
        dir,
        video_path,
        system_path,
        child,
        stop_audio,
        audio_handle,
        started: Instant::now(),
        started_at_ms,
    });
    Ok(start)
}

#[tauri::command]
pub fn stop_recording(state: tauri::State<'_, RecordingState>) -> Result<RecordingStop, String> {
    let active = {
        let mut guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
        guard.take().ok_or_else(|| "当前没有正在进行的录屏".to_string())?
    };
    let ActiveRecording {
        id,
        dir,
        video_path,
        system_path,
        mut child,
        stop_audio,
        audio_handle,
        started,
        started_at_ms,
    } = active;
    stop_audio.store(true, Ordering::SeqCst);
    if let Some(h) = audio_handle {
        let _ = h.join();
    }
    // 向 ffmpeg 发 q 正常收尾，超时后强杀
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"q\n");
        let _ = stdin.flush();
    }
    let mut exited = false;
    for _ in 0..80 {
        match child.try_wait() {
            Ok(Some(_)) => {
                exited = true;
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    let duration_sec = started.elapsed().as_secs_f64();
    let video_bytes = fs::metadata(&video_path).map(|m| m.len()).unwrap_or(0);
    let sys_ok = system_path
        .as_ref()
        .map(|p| fs::metadata(p).map(|m| m.len() > 44).unwrap_or(false))
        .unwrap_or(false);
    let sys_path_str = if sys_ok {
        system_path.as_ref().map(|p| p.to_string_lossy().to_string())
    } else {
        None
    };
    // 把系统声/麦克风合进 mp4（借自转录助手「合成带声 mp4」）；失败保留原无声视频，不影响录屏
    let mic_ok = fs::metadata(dir.join("mic.wav")).map(|m| m.len() > 44).unwrap_or(false);
    let mut mux_note = String::new();
    if video_bytes > 0 && (sys_ok || mic_ok) {
        match crate::voice::media::mux_session_audio(&dir, &video_path) {
            Ok(m) => mux_note = format!("，{}", m),
            Err(e) => mux_note = format!("（带声视频未合成：{}）", e),
        }
    }
    // 会话元数据（供标记时间对齐与《录屏说明》导出）
    let meta = serde_json::json!({
        "id": id,
        "dir": dir.to_string_lossy().to_string(),
        "videoPath": video_path.to_string_lossy().to_string(),
        "systemAudioPath": sys_path_str,
        "durationSec": duration_sec,
        "videoBytes": video_bytes,
        "startedAtMs": started_at_ms,
        "micLeadMs": 0,
    });
    let _ = fs::write(dir.join("session.json"), serde_json::to_string_pretty(&meta).unwrap_or_default());
    let message = if video_bytes == 0 {
        "录屏已停止，但视频文件为空（ffmpeg 未产出画面，请检查 ffmpeg 与显卡驱动）".to_string()
    } else if sys_ok {
        format!("录屏已保存：{:.1}s，系统声轨已单独保存{}", duration_sec, mux_note)
    } else {
        format!("录屏已保存：{:.1}s（系统声轨未产出）{}", duration_sec, mux_note)
    };
    Ok(RecordingStop {
        id,
        dir: dir.to_string_lossy().to_string(),
        video_path: video_path.to_string_lossy().to_string(),
        system_audio_path: sys_path_str,
        duration_sec,
        video_bytes,
        message,
    })
}

/// 托盘菜单「停止录屏」调用：停止并广播事件给前端
pub fn stop_recording_and_emit(app: &tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    let state = match app.try_state::<RecordingState>() {
        Some(s) => s,
        None => return,
    };
    match stop_recording(state) {
        Ok(res) => {
            let _ = app.emit("recording-stopped", res.clone());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }
        Err(e) => {
            let _ = app.emit("recording-stop-error", e);
        }
    }
}

#[tauri::command]
pub fn recording_status(state: tauri::State<'_, RecordingState>) -> Result<bool, String> {
    let guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
    Ok(guard.is_some())
}

/// 当前是否正在录屏（不需要 state 时给托盘用）
pub fn is_recording(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    app.try_state::<RecordingState>()
        .and_then(|s| s.0.lock().ok().map(|g| g.is_some()))
        .unwrap_or(false)
}

/// 记录麦克风相对录屏起点的提前量（毫秒，正值=麦克风更早开始），用于按标记时间对齐转写
#[tauri::command]
pub fn set_mic_offset(dir: String, offset_ms: i64) -> Result<(), String> {
    let p = PathBuf::from(&dir).join("session.json");
    let txt = fs::read_to_string(&p).map_err(|e| format!("读取会话信息失败: {}", e))?;
    let mut v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("micLeadMs".into(), serde_json::json!(offset_ms));
    }
    fs::write(&p, serde_json::to_string_pretty(&v).unwrap_or_default()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_finalize_are_correct() {
        let dir = std::env::temp_dir().join(format!("annot_wav_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        let mut f = File::create(&p).unwrap();
        f.write_all(&[0u8; 44]).unwrap();
        f.write_all(&[1u8; 1764]).unwrap();
        drop(f);
        finalize_wav(&p, 3, 2, 44100, 32).unwrap();
        let mut f = File::open(&p).unwrap();
        let mut buf = [0u8; 44];
        f.read_exact(&mut buf).unwrap();
        assert_eq!(&buf[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(buf[4..8].try_into().unwrap()), 36 + 1764);
        assert_eq!(&buf[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes(buf[20..22].try_into().unwrap()), 3, "float PCM 标记");
        assert_eq!(u16::from_le_bytes(buf[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(buf[24..28].try_into().unwrap()), 44100);
        assert_eq!(u16::from_le_bytes(buf[34..36].try_into().unwrap()), 32);
        assert_eq!(u32::from_le_bytes(buf[40..44].try_into().unwrap()), 1764);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_ffmpeg_prefers_hint_and_ignores_missing() {
        let dir = std::env::temp_dir().join(format!("annot_ff_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("ffmpeg.exe");
        fs::write(&fake, b"MZ").unwrap();
        // 显式存在的 hint 必须优先返回
        let got = resolve_ffmpeg(Some(fake.to_string_lossy().as_ref())).expect("显式存在的路径应命中");
        assert_eq!(got, fake);
        // 不存在的 hint 不报错，继续走回退链（开发机有 node_modules 时会回退到开发版，否则 None）
        let fallback = resolve_ffmpeg(Some("Z:/definitely/not/ffmpeg.exe"));
        if let Some(p) = fallback {
            assert!(p.is_file());
            assert_ne!(p, PathBuf::from("Z:/definitely/not/ffmpeg.exe"));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
