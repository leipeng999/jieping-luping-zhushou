// 录屏/录音采集：
// - 录屏：ffmpeg(gdigrab) 录屏幕视频；系统声音（WASAPI 回环）与麦克风（WASAPI 采集）都由后端采集，各自落 WAV
// - 录音转写：纯音频，按开关采集系统声音 / 麦克风，停止时在本地混成 16k 单声道 WAV 供转写
// - 停止记录时两路音频都已收尾，再合成带声 mp4（视频流直接复制）
// 全程本机；不复制任何 GPL 代码（ffmpeg 为独立子进程）
use serde::Serialize;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
    pub mic_path: Option<String>,
    pub started_at_ms: i64,
    pub system_audio_message: String,
    pub mic_message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStop {
    pub id: String,
    pub dir: String,
    pub video_path: String,
    pub system_audio_path: Option<String>,
    pub mic_path: Option<String>,
    pub duration_sec: f64,
    pub video_bytes: u64,
    pub message: String,
}

/// 录音转写（纯音频）开始结果
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AudioStart {
    pub id: String,
    pub dir: String,
    pub started_at_ms: i64,
    pub mic_path: Option<String>,
    pub system_audio_path: Option<String>,
    pub message: String,
}

/// 录音转写（纯音频）停止结果：wavPath 为系统声+麦克风混好的 16k 单声道 WAV
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AudioStop {
    pub id: String,
    pub dir: String,
    pub wav_path: String,
    pub duration_sec: f64,
    pub mic_path: Option<String>,
    pub system_audio_path: Option<String>,
    pub message: String,
}

#[derive(Debug, Serialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevel {
    pub mic: f32,
    pub system: f32,
}

pub struct ActiveRecording {
    id: String,
    dir: PathBuf,
    video_path: PathBuf,
    system_path: Option<PathBuf>,
    mic_path: Option<PathBuf>,
    child: Child,
    captures: Vec<ActiveCapture>,
    started: Instant,
    started_at_ms: i64,
}

pub struct RecordingState(pub Mutex<Option<ActiveRecording>>);

pub struct ActiveAudioRecording {
    id: String,
    dir: PathBuf,
    captures: Vec<ActiveCapture>,
    mic_path: Option<PathBuf>,
    system_path: Option<PathBuf>,
    started: Instant,
}

pub struct AudioRecordingState(pub Mutex<Option<ActiveAudioRecording>>);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CaptureKind {
    SystemLoopback,
    Mic,
}

impl CaptureKind {
    fn label(self) -> &'static str {
        match self {
            CaptureKind::SystemLoopback => "系统声音",
            CaptureKind::Mic => "麦克风",
        }
    }
}

/// 一路正在采集的音频（系统声回环或麦克风），带停止开关与实时电平
struct ActiveCapture {
    kind: CaptureKind,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    level: Arc<AtomicU32>,
}

impl ActiveCapture {
    fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.level.store(0, Ordering::SeqCst);
    }
}

struct StartedTracks {
    captures: Vec<ActiveCapture>,
    system_path: Option<PathBuf>,
    mic_path: Option<PathBuf>,
    system_msg: String,
    mic_msg: String,
    errors: Vec<String>,
}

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
            message: "ffmpeg 可用；系统声音（WASAPI 回环）与麦克风（WASAPI 采集）均由本机采集".into(),
        },
        None => RecordingEnv {
            ffmpeg_ok: false,
            ffmpeg_path: String::new(),
            system_audio_available: false,
            message: "未找到 ffmpeg.exe：请把 ffmpeg.exe 放到程序同目录，或打包时随包附带".into(),
        },
    }
}

fn wav_header_bytes(data_len: u32, fmt_tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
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
    h
}

fn write_wav_header(f: &mut File, data_len: u32, fmt_tag: u16, channels: u16, rate: u32, bits: u16) -> std::io::Result<()> {
    f.write_all(&wav_header_bytes(data_len, fmt_tag, channels, rate, bits))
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

/// 启动一路 WASAPI 采集（系统声回环 / 麦克风），等就绪后返回可停止的句柄；失败或超时返回人话原因
/// 首次打开录音设备（尤其蓝牙/USB 麦克风）可能要 1~3 秒，这里给足 6 秒
fn start_capture_with_timeout(kind: CaptureKind, path: PathBuf) -> Result<ActiveCapture, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let level = Arc::new(AtomicU32::new(0));
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let handle = spawn_capture(kind, path.clone(), stop.clone(), tx, level.clone());
    match rx.recv_timeout(Duration::from_millis(6000)) {
        Ok(Ok(())) => Ok(ActiveCapture {
            kind,
            path,
            stop,
            handle: Some(handle),
            level,
        }),
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            let _ = handle.join();
            Err(format!("{}初始化超时，已跳过", kind.label()))
        }
    }
}

/// 按开关启动系统声/麦克风两路采集；返回已启动的与失败原因（不因一路失败丢弃另一路）
fn start_requested_tracks(dir: &Path, want_system: bool, want_mic: bool) -> StartedTracks {
    let mut r = StartedTracks {
        captures: Vec::new(),
        system_path: None,
        mic_path: None,
        system_msg: "按开关不录系统声音".into(),
        mic_msg: "按开关不录麦克风".into(),
        errors: Vec::new(),
    };
    if want_system {
        match start_capture_with_timeout(CaptureKind::SystemLoopback, dir.join("system.wav")) {
            Ok(c) => {
                r.system_path = Some(c.path.clone());
                r.system_msg = "系统声音录制中".into();
                r.captures.push(c);
            }
            Err(e) => {
                r.system_msg = format!("系统声音不可用：{}", e);
                r.errors.push(format!("系统声音：{}", e));
            }
        }
    }
    if want_mic {
        match start_capture_with_timeout(CaptureKind::Mic, dir.join("mic.wav")) {
            Ok(c) => {
                r.mic_path = Some(c.path.clone());
                r.mic_msg = "麦克风录制中".into();
                r.captures.push(c);
            }
            Err(e) => {
                r.mic_msg = format!("麦克风不可用：{}", e);
                r.errors.push(format!("麦克风：{}", e));
            }
        }
    }
    r
}

fn ensure_any_source(want_mic: bool, want_system: bool) -> Result<(), String> {
    if !want_mic && !want_system {
        return Err("至少打开一个声音来源（打开麦克风或打开系统声音）".into());
    }
    Ok(())
}

fn non_empty_audio(p: Option<PathBuf>) -> Option<PathBuf> {
    p.filter(|path| fs::metadata(path).map(|m| m.len() > 44).unwrap_or(false))
}

#[cfg(windows)]
fn spawn_capture(
    kind: CaptureKind,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    ready_tx: mpsc::Sender<Result<(), String>>,
    level: Arc<AtomicU32>,
) -> std::thread::JoinHandle<()> {
    use std::collections::VecDeque;
    let thread_name = match kind {
        CaptureKind::Mic => "wasapi-mic",
        CaptureKind::SystemLoopback => "wasapi-loopback",
    };
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            let label = kind.label();
            let setup = (|| -> Result<(), String> {
                let _ = wasapi::initialize_mta();
                let enumerator = wasapi::DeviceEnumerator::new()
                    .map_err(|e| format!("{}设备枚举失败: {}", label, e))?;
                // 关键：WASAPI 回环要「播放设备 + 采集流(Direction::Capture)」组合，
                // wasapi 0.24 只有在该组合下才会加上 LOOPBACK 标志；传 Render 会变成播放流导致取不到采集客户端。
                // 麦克风则是「录音设备 + 采集流」。
                let (device, stream_dir) = match kind {
                    CaptureKind::SystemLoopback => (
                        enumerator.get_default_device(&wasapi::Direction::Render),
                        wasapi::Direction::Capture,
                    ),
                    CaptureKind::Mic => (
                        enumerator.get_default_device(&wasapi::Direction::Capture),
                        wasapi::Direction::Capture,
                    ),
                };
                let device = device.map_err(|e| match kind {
                    CaptureKind::SystemLoopback => format!("没有默认播放设备，无法录系统声: {}", e),
                    CaptureKind::Mic => format!("没有可用麦克风设备: {}", e),
                })?;
                let mut client = device
                    .get_iaudioclient()
                    .map_err(|e| format!("打开{}设备失败: {}", label, e))?;
                let format = wasapi::WaveFormat::new(32, 32, &wasapi::SampleType::Float, 44100, 2, None);
                let (_def, min_time) = client.get_device_period().map_err(|e| e.to_string())?;
                let mode = wasapi::StreamMode::EventsShared {
                    autoconvert: true,
                    buffer_duration_hns: min_time,
                };
                client
                    .initialize_client(&format, &stream_dir, &mode)
                    .map_err(|e| format!("初始化{}采集失败: {}", label, e))?;
                let h_event = client.set_get_eventhandle().map_err(|e| e.to_string())?;
                let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
                client.start_stream().map_err(|e| format!("启动{}采集失败: {}", label, e))?;

                let mut file = File::create(&path).map_err(|e| format!("创建{}文件失败: {}", label, e))?;
                file.write_all(&[0u8; 44]).map_err(|e| e.to_string())?;
                let _ = ready_tx.send(Ok(()));
                let mut queue: VecDeque<u8> = VecDeque::new();
                let mut wrote_err: Option<String> = None;
                let mut last_progress = Instant::now();
                // 回环在系统完全没声音时不发数据包：按墙钟补静音，保证音轨时间轴与实际录制同步
                while !stop.load(Ordering::SeqCst) {
                    if let Err(e) = capture.read_from_device_to_deque(&mut queue) {
                        wrote_err = Some(format!("读取{}失败: {}", label, e));
                        break;
                    }
                    if queue.len() >= 4096 * 8 {
                        let buf: Vec<u8> = queue.drain(..).collect();
                        // 计算这段 PCM 的 RMS，供前端波形显示
                        let mut sum = 0f32;
                        let mut n = 0usize;
                        for ch in buf.chunks_exact(4) {
                            if let Ok(b) = <[u8; 4]>::try_from(ch) {
                                let s = f32::from_le_bytes(b);
                                if s.is_finite() {
                                    sum += s * s;
                                    n += 1;
                                }
                            }
                        }
                        let rms = if n > 0 { (sum / n as f32).sqrt() } else { 0.0 };
                        level.store(rms.to_bits(), Ordering::Relaxed);
                        if let Err(e) = file.write_all(&buf) {
                            wrote_err = Some(format!("写入{}失败: {}", label, e));
                            break;
                        }
                        last_progress = Instant::now();
                    } else if kind == CaptureKind::SystemLoopback && last_progress.elapsed() >= Duration::from_millis(150) {
                        let gap = last_progress.elapsed();
                        let frames = (gap.as_secs_f64() * 44100.0) as usize;
                        let zeros = vec![0u8; frames * 8];
                        if !zeros.is_empty() && file.write_all(&zeros).is_err() {
                            wrote_err = Some(format!("写入{}静音失败", label));
                            break;
                        }
                        level.store(0f32.to_bits(), Ordering::Relaxed);
                        last_progress = Instant::now();
                    }
                    let _ = h_event.wait_for_event(60);
                }
                let _ = client.stop_stream();
                let _ = capture.read_from_device_to_deque(&mut queue);
                if !queue.is_empty() {
                    let buf: Vec<u8> = queue.drain(..).collect();
                    let _ = file.write_all(&buf);
                }
                level.store(0, Ordering::SeqCst);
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
        .expect("启动音频采集线程失败")
}

#[cfg(not(windows))]
fn spawn_capture(
    _kind: CaptureKind,
    _path: PathBuf,
    _stop: Arc<AtomicBool>,
    ready_tx: mpsc::Sender<Result<(), String>>,
    _level: Arc<AtomicU32>,
) -> std::thread::JoinHandle<()> {
    let _ = ready_tx.send(Err("音频采集仅支持 Windows".into()));
    std::thread::spawn(|| {})
}

/// 读取本程序录出的 32 位浮点 WAV（44 字节头 + 交错浮点样本），转成单声道
fn read_float_wav_mono(path: &Path) -> Result<(u32, Vec<f32>), String> {
    let bytes = fs::read(path).map_err(|e| format!("读取 {} 失败: {}", path.display(), e))?;
    if bytes.len() <= 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{} 不是有效的 WAV 文件", path.display()));
    }
    let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap_or([0, 0])) as usize;
    let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or([0; 4]));
    let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap_or([0, 0])) as usize;
    if bits != 32 || channels == 0 || rate == 0 {
        return Err(format!("{} 音频格式不受支持（期望 32 位浮点 WAV）", path.display()));
    }
    let data = &bytes[44..];
    let frames = data.len() / (4 * channels);
    let mut mono = Vec::with_capacity(frames);
    for i in 0..frames {
        let mut s = 0f32;
        for c in 0..channels {
            let off = (i * channels + c) * 4;
            if let Ok(b) = <[u8; 4]>::try_from(&data[off..off + 4]) {
                let v = f32::from_le_bytes(b);
                if v.is_finite() {
                    s += v;
                }
            }
        }
        mono.push(s / channels as f32);
    }
    Ok((rate, mono))
}

fn resample_mono(input: &[f32], in_rate: u32, out_rate: u32) -> Vec<f32> {
    if in_rate == out_rate || input.is_empty() {
        return input.to_vec();
    }
    let ratio = in_rate as f64 / out_rate as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = vec![0f32; out_len];
    for (i, slot) in out.iter_mut().enumerate() {
        let pos = i as f64 * ratio;
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(input.len() - 1);
        let f = (pos - i0 as f64) as f32;
        *slot = input[i0] * (1.0 - f) + input[i1] * f;
    }
    out
}

/// 把一条或多条本程序录出的浮点 WAV 转成 16k 单声道 16bit PCM 并混音写出、返回时长（秒）
fn mix_tracks_to_16k_wav(tracks: &[PathBuf], out: &Path, out_rate: u32) -> Result<f64, String> {
    if tracks.is_empty() {
        return Err("没有可合并的音轨".into());
    }
    let mut mixed: Vec<f32> = Vec::new();
    for p in tracks {
        let (rate, mono) = read_float_wav_mono(p)?;
        if mono.is_empty() {
            continue;
        }
        let res = resample_mono(&mono, rate, out_rate);
        if mixed.len() < res.len() {
            mixed.resize(res.len(), 0.0);
        }
        for (i, s) in res.iter().enumerate() {
            mixed[i] += *s;
        }
    }
    if mixed.is_empty() {
        return Err("没有采到任何声音（录音内容为空）".into());
    }
    let data_len = (mixed.len() * 2) as u32;
    let mut buf = wav_header_bytes(data_len, 1, 1, out_rate, 16);
    buf.reserve(mixed.len() * 2);
    for s in &mixed {
        let v = s.clamp(-1.0, 1.0);
        let pcm = if v < 0.0 {
            (v * 32768.0) as i16
        } else {
            (v * 32767.0) as i16
        };
        buf.extend_from_slice(&pcm.to_le_bytes());
    }
    fs::write(out, &buf).map_err(|e| format!("写入混音文件失败: {}", e))?;
    Ok(mixed.len() as f64 / out_rate as f64)
}

#[tauri::command(async)]
pub fn start_recording(
    state: tauri::State<'_, RecordingState>,
    ffmpeg_path: Option<String>,
    system_audio: Option<bool>,
    mic: Option<bool>,
    fps: Option<u32>,
) -> Result<RecordingStart, String> {
    start_recording_impl(&state, ffmpeg_path.as_deref(), system_audio, mic, fps)
}

fn start_recording_impl(
    state: &RecordingState,
    ffmpeg_path: Option<&str>,
    system_audio: Option<bool>,
    mic: Option<bool>,
    fps: Option<u32>,
) -> Result<RecordingStart, String> {
    ensure_any_source(mic.unwrap_or(true), system_audio.unwrap_or(true))?;
    let mut guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
    if guard.is_some() {
        return Err("已有录屏正在进行，请先停止".into());
    }
    let ffmpeg = resolve_ffmpeg(ffmpeg_path)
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
    let want_mic = mic.unwrap_or(true);
    let tr = start_requested_tracks(&dir, want_system, want_mic);
    if tr.captures.is_empty() {
        // 要录的声音一路都没起来：不留无声录屏，直接报错让用户处理设备/开关
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("无法采集声音：{}", tr.errors.join("；")));
    }
    let system_path = tr.system_path.clone();
    let mic_path = tr.mic_path.clone();
    let started_at_ms = chrono::Local::now().timestamp_millis();
    let start = RecordingStart {
        id: id.clone(),
        dir: dir.to_string_lossy().to_string(),
        video_path: video_path.to_string_lossy().to_string(),
        system_audio_path: system_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        mic_path: mic_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        started_at_ms,
        system_audio_message: tr.system_msg.clone(),
        mic_message: tr.mic_msg.clone(),
    };
    *guard = Some(ActiveRecording {
        id,
        dir,
        video_path,
        system_path,
        mic_path,
        child,
        captures: tr.captures,
        started: Instant::now(),
        started_at_ms,
    });
    Ok(start)
}

#[tauri::command(async)]
pub fn stop_recording(state: tauri::State<'_, RecordingState>) -> Result<RecordingStop, String> {
    stop_recording_impl(&state)
}

fn stop_recording_impl(state: &RecordingState) -> Result<RecordingStop, String> {
    let active = {
        let mut guard = state.0.lock().map_err(|_| "录屏状态异常".to_string())?;
        guard.take().ok_or_else(|| "当前没有正在进行的录屏".to_string())?
    };
    let ActiveRecording {
        id,
        dir,
        video_path,
        system_path,
        mic_path,
        mut child,
        captures,
        started,
        started_at_ms,
    } = active;
    for c in captures {
        c.stop_and_join();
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
    let sys_ok_path = non_empty_audio(system_path);
    let mic_ok_path = non_empty_audio(mic_path);
    let sys_ok = sys_ok_path.is_some();
    let mic_ok = mic_ok_path.is_some();
    // 两路音频都已收尾（后端采集，mic.wav 此时已写好），把系统声+麦克风混进 mp4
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
        "systemAudioPath": sys_ok_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "micPath": mic_ok_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "durationSec": duration_sec,
        "videoBytes": video_bytes,
        "startedAtMs": started_at_ms,
        "micLeadMs": 0,
    });
    let _ = fs::write(dir.join("session.json"), serde_json::to_string_pretty(&meta).unwrap_or_default());
    let tracks_desc = match (sys_ok, mic_ok) {
        (true, true) => "系统声音+麦克风",
        (true, false) => "系统声音",
        (false, true) => "麦克风",
        (false, false) => "无",
    };
    let message = if video_bytes == 0 {
        "录屏已停止，但视频文件为空（ffmpeg 未产出画面，请检查 ffmpeg 与显卡驱动）".to_string()
    } else if sys_ok || mic_ok {
        format!("录屏已保存：{:.1}s，音轨（{}）已合入视频{}", duration_sec, tracks_desc, mux_note)
    } else {
        format!("录屏已保存：{:.1}s（没有采到任何声音：请检查「打开麦克风 / 打开系统声音」开关与设备）", duration_sec)
    };
    Ok(RecordingStop {
        id,
        dir: dir.to_string_lossy().to_string(),
        video_path: video_path.to_string_lossy().to_string(),
        system_audio_path: sys_ok_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        mic_path: mic_ok_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        duration_sec,
        video_bytes,
        message,
    })
}

/// 录音转写：开始纯音频录制（系统声音与/或麦克风，按开关）
#[tauri::command(async)]
pub fn start_audio_recording(
    state: tauri::State<'_, AudioRecordingState>,
    mic: Option<bool>,
    system_audio: Option<bool>,
) -> Result<AudioStart, String> {
    start_audio_recording_impl(&state, mic, system_audio)
}

fn start_audio_recording_impl(
    state: &AudioRecordingState,
    mic: Option<bool>,
    system_audio: Option<bool>,
) -> Result<AudioStart, String> {
    let want_mic = mic.unwrap_or(true);
    let want_system = system_audio.unwrap_or(true);
    ensure_any_source(want_mic, want_system)?;
    let mut guard = state.0.lock().map_err(|_| "录音状态异常".to_string())?;
    if guard.is_some() {
        return Err("已有录音正在进行，请先停止".into());
    }
    let id = format!("audio_{}", chrono::Local::now().format("%Y%m%d_%H%M%S"));
    let dir = crate::app_info::recording_dir().join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建录音目录失败: {}", e))?;
    let tr = start_requested_tracks(&dir, want_system, want_mic);
    if tr.captures.is_empty() {
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("无法采集声音：{}", tr.errors.join("；")));
    }
    let started_at_ms = chrono::Local::now().timestamp_millis();
    let mut parts = Vec::new();
    if tr.mic_path.is_some() {
        parts.push("麦克风");
    }
    if tr.system_path.is_some() {
        parts.push("系统声音");
    }
    let mut message = format!("{}录制中", parts.join(" + "));
    if !tr.errors.is_empty() {
        message.push_str(&format!("（{}）", tr.errors.join("；")));
    }
    let start = AudioStart {
        id: id.clone(),
        dir: dir.to_string_lossy().to_string(),
        started_at_ms,
        mic_path: tr.mic_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        system_audio_path: tr.system_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        message,
    };
    *guard = Some(ActiveAudioRecording {
        id,
        dir,
        captures: tr.captures,
        mic_path: tr.mic_path,
        system_path: tr.system_path,
        started: Instant::now(),
    });
    Ok(start)
}

/// 录音转写：停止并把已录到的各轨混成 16k 单声道 WAV
#[tauri::command(async)]
pub fn stop_audio_recording(state: tauri::State<'_, AudioRecordingState>) -> Result<AudioStop, String> {
    stop_audio_recording_impl(&state)
}

fn stop_audio_recording_impl(state: &AudioRecordingState) -> Result<AudioStop, String> {
    let active = {
        let mut guard = state.0.lock().map_err(|_| "录音状态异常".to_string())?;
        guard.take().ok_or_else(|| "当前没有正在进行的录音".to_string())?
    };
    let ActiveAudioRecording {
        id,
        dir,
        captures,
        mic_path,
        system_path,
        started,
    } = active;
    for c in captures {
        c.stop_and_join();
    }
    let elapsed = started.elapsed().as_secs_f64();
    let sys_ok = non_empty_audio(system_path);
    let mic_ok = non_empty_audio(mic_path);
    let mut tracks: Vec<PathBuf> = Vec::new();
    if let Some(p) = &sys_ok {
        tracks.push(p.clone());
    }
    if let Some(p) = &mic_ok {
        tracks.push(p.clone());
    }
    if tracks.is_empty() {
        return Err("没有采到任何声音（请检查「打开麦克风 / 打开系统声音」开关与设备）".into());
    }
    let mix_path = dir.join("mix.wav");
    let duration_sec = mix_tracks_to_16k_wav(&tracks, &mix_path, 16000)?;
    let tracks_desc = match (sys_ok.is_some(), mic_ok.is_some()) {
        (true, true) => "系统声音+麦克风",
        (true, false) => "系统声音",
        (false, true) => "麦克风",
        (false, false) => "无",
    };
    let message = format!(
        "录音已保存（{}，{:.1} 秒）",
        tracks_desc,
        if duration_sec > 0.0 { duration_sec } else { elapsed }
    );
    Ok(AudioStop {
        id,
        dir: dir.to_string_lossy().to_string(),
        wav_path: mix_path.to_string_lossy().to_string(),
        duration_sec,
        mic_path: mic_ok.as_ref().map(|p| p.to_string_lossy().to_string()),
        system_audio_path: sys_ok.as_ref().map(|p| p.to_string_lossy().to_string()),
        message,
    })
}

/// 录音转写期间前端轮询实时电平（0~1 左右），用于画波形
#[tauri::command]
pub fn audio_input_level(state: tauri::State<'_, AudioRecordingState>) -> Result<AudioLevel, String> {
    let guard = state.0.lock().map_err(|_| "录音状态异常".to_string())?;
    let mut lv = AudioLevel { mic: 0.0, system: 0.0 };
    if let Some(a) = guard.as_ref() {
        for c in &a.captures {
            let v = f32::from_bits(c.level.load(Ordering::Relaxed));
            match c.kind {
                CaptureKind::Mic => lv.mic = v,
                CaptureKind::SystemLoopback => lv.system = v,
            }
        }
    }
    Ok(lv)
}

/// 托盘菜单「停止录屏」调用：停止并广播事件给前端
pub fn stop_recording_and_emit(app: &tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    let state = match app.try_state::<RecordingState>() {
        Some(s) => s,
        None => return,
    };
    match stop_recording_impl(&state) {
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

    #[test]
    fn rejects_when_both_audio_sources_off() {
        let err = ensure_any_source(false, false).unwrap_err();
        assert!(err.contains("至少打开一个声音来源"));
        assert!(ensure_any_source(true, false).is_ok());
        assert!(ensure_any_source(false, true).is_ok());
    }

    fn write_test_float_wav(path: &Path, samples: &[f32], rate: u32) {
        // 立体声交错：左右声道都写同一值
        let mut data: Vec<u8> = Vec::with_capacity(samples.len() * 8);
        for s in samples {
            data.extend_from_slice(&s.to_le_bytes());
            data.extend_from_slice(&s.to_le_bytes());
        }
        let mut buf = wav_header_bytes(data.len() as u32, 3, 2, rate, 32);
        buf.extend_from_slice(&data);
        fs::write(path, buf).unwrap();
    }

    #[test]
    fn mix_two_tracks_resamples_and_sums() {
        let dir = std::env::temp_dir().join(format!("annot_mix_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        // A：1 秒 0.2；B：0.5 秒 0.3（44.1k 浮点立体声）
        write_test_float_wav(&a, &vec![0.2f32; 44100], 44100);
        write_test_float_wav(&b, &vec![0.3f32; 22050], 44100);
        let out = dir.join("mix.wav");
        let dur = mix_tracks_to_16k_wav(&[a, b], &out, 16000).unwrap();
        assert!((dur - 1.0).abs() < 0.01, "时长应按最长轨 1 秒，实际 {}", dur);
        let bytes = fs::read(&out).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 1, "PCM");
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 1, "单声道");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16000);
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
        let data_len = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        assert_eq!(data_len, 16000 * 2);
        let sample = |i: usize| -> f32 {
            let off = 44 + i * 2;
            i16::from_le_bytes(bytes[off..off + 2].try_into().unwrap()) as f32 / 32767.0
        };
        // 前 0.5 秒 = 0.2 + 0.3 = 0.5；后 0.5 秒只剩 A = 0.2
        assert!((sample(100) - 0.5).abs() < 0.02, "前段应叠加为 0.5，实际 {}", sample(100));
        assert!((sample(15000) - 0.2).abs() < 0.02, "后段应只剩 0.2，实际 {}", sample(15000));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mix_single_track_clips_and_keeps_duration() {
        let dir = std::env::temp_dir().join(format!("annot_mix1_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("loud.wav");
        write_test_float_wav(&a, &vec![1.0f32; 22050], 44100);
        let out = dir.join("mix.wav");
        let dur = mix_tracks_to_16k_wav(&[a.clone()], &out, 16000).unwrap();
        assert!((dur - 0.5).abs() < 0.01);
        let bytes = fs::read(&out).unwrap();
        let off = 44 + 100 * 2;
        let v = i16::from_le_bytes(bytes[off..off + 2].try_into().unwrap());
        assert_eq!(v, 32767, "满幅应夹到 32767");
        // 双轨相同满幅输入时也要夹住
        let out2 = dir.join("mix2.wav");
        mix_tracks_to_16k_wav(&[a.clone(), a], &out2, 16000).unwrap();
        let bytes2 = fs::read(&out2).unwrap();
        let off2 = 44 + 100 * 2;
        let v2 = i16::from_le_bytes(bytes2[off2..off2 + 2].try_into().unwrap());
        assert_eq!(v2, 32767);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mix_rejects_empty_wav_data() {
        let dir = std::env::temp_dir().join(format!("annot_mix_empty_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("empty.wav");
        write_test_float_wav(&a, &[], 44100);
        let out = dir.join("mix.wav");
        assert!(mix_tracks_to_16k_wav(&[a], &out, 16000).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 真机音频采集验证（需未锁屏且有播放设备/麦克风）：
    /// cargo test --lib recording::tests::unlocked_audio_capture -- --ignored --nocapture
    #[test]
    #[ignore = "需要真实音频设备（真机/解锁后运行）"]
    fn unlocked_audio_capture() {
        let dir = std::env::temp_dir().join(format!("annot_cap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let system_path = dir.join("system.wav");
        let mic_path = dir.join("mic.wav");
        let t0 = Instant::now();
        let sys = start_capture_with_timeout(CaptureKind::SystemLoopback, system_path.clone());
        println!("sys init {}ms ok={}", t0.elapsed().as_millis(), sys.is_ok());
        let t1 = Instant::now();
        let mic = start_capture_with_timeout(CaptureKind::Mic, mic_path.clone());
        println!("mic init {}ms ok={}", t1.elapsed().as_millis(), mic.is_ok());
        if let Err(e) = &sys {
            println!("sys err: {}", e);
        }
        if let Err(e) = &mic {
            println!("mic err: {}", e);
        }
        // 播放系统提示音制造系统声，同时环境声进入麦克风
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Ding.wav').PlaySync()",
            ])
            .status();
        std::thread::sleep(Duration::from_millis(600));
        let sys_lv = sys.as_ref().map(|c| f32::from_bits(c.level.load(Ordering::Relaxed))).unwrap_or(0.0);
        let mic_lv = mic.as_ref().map(|c| f32::from_bits(c.level.load(Ordering::Relaxed))).unwrap_or(0.0);
        println!("levels sys={} mic={}", sys_lv, mic_lv);
        if let Ok(c) = sys {
            c.stop_and_join();
        }
        if let Ok(c) = mic {
            c.stop_and_join();
        }
        let sys_len = fs::metadata(&system_path).map(|m| m.len()).unwrap_or(0);
        let mic_len = fs::metadata(&mic_path).map(|m| m.len()).unwrap_or(0);
        println!("sizes sys={} mic={}", sys_len, mic_len);
        let mixed = dir.join("mix.wav");
        let mut tracks = Vec::new();
        if sys_len > 44 {
            let (_, mono) = read_float_wav_mono(&system_path).unwrap();
            let peak = mono.iter().fold(0f32, |a, &b| a.max(b.abs()));
            println!("system peak={} frames={}", peak, mono.len());
            assert!(peak > 0.0005, "系统声文件全是静音（peak={}），回环没采到声音", peak);
            tracks.push(system_path.clone());
        }
        if mic_len > 44 {
            let (_, mono) = read_float_wav_mono(&mic_path).unwrap();
            let peak = mono.iter().fold(0f32, |a, &b| a.max(b.abs()));
            println!("mic peak={} frames={}", peak, mono.len());
            tracks.push(mic_path.clone());
        }
        assert!(!tracks.is_empty(), "系统声与麦克风都没有采集到数据");
        let dur = mix_tracks_to_16k_wav(&tracks, &mixed, 16000).unwrap();
        println!("mixed duration={} bytes={}", dur, fs::metadata(&mixed).map(|m| m.len()).unwrap_or(0));
        assert!(dur > 0.2, "混音结果时长为 0");
        let _ = fs::remove_dir_all(&dir);
    }

    fn pcm16_peak(path: &Path) -> f32 {
        let bytes = fs::read(path).unwrap_or_default();
        if bytes.len() <= 44 {
            return 0.0;
        }
        let mut peak = 0f32;
        for ch in bytes[44..].chunks_exact(2) {
            let v = i16::from_le_bytes([ch[0], ch[1]]) as f32 / 32768.0;
            peak = peak.max(v.abs());
        }
        peak
    }

    /// 真机端到端：录音转写（系统声+麦克风双开）→ 混音 WAV 有声音；录屏双开 → mp4 内有音轨
    /// cargo test --lib recording::tests::unlocked_end_to_end -- --ignored --nocapture
    #[test]
    #[ignore = "需要真实音频/桌面环境（真机/解锁后运行）"]
    fn unlocked_end_to_end() {
        let play_ding = || {
            std::thread::spawn(|| {
                let _ = Command::new("powershell")
                    .args([
                        "-NoProfile",
                        "-Command",
                        "(New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Ding.wav').PlaySync()",
                    ])
                    .status();
            })
        };

        // 1) 录音转写（双路）
        let astate = AudioRecordingState(Mutex::new(None));
        let a_start = start_audio_recording_impl(&astate, Some(true), Some(true)).expect("开始录音失败");
        println!("audio start: {}", a_start.message);
        let player = play_ding();
        std::thread::sleep(Duration::from_millis(1600));
        let a_stop = stop_audio_recording_impl(&astate).expect("停止录音失败");
        let _ = player.join();
        println!("audio stop: {} wav={}", a_stop.message, a_stop.wav_path);
        assert!(Path::new(&a_stop.wav_path).is_file(), "混音 WAV 不存在");
        assert!(a_stop.duration_sec > 0.8, "录音时长过短：{}", a_stop.duration_sec);
        let peak = pcm16_peak(Path::new(&a_stop.wav_path));
        println!("audio mix peak={}", peak);
        assert!(peak > 0.001, "混音 WAV 是静音，peak={}", peak);
        let _ = fs::remove_dir_all(&a_start.dir);

        // 2) 录屏（双路）：需要 ffmpeg 与可用的桌面会议画面
        if resolve_ffmpeg(None).is_none() {
            println!("skip video: ffmpeg not found");
            return;
        }
        let rstate = RecordingState(Mutex::new(None));
        let r_start = start_recording_impl(&rstate, None, Some(true), Some(true), Some(10))
            .expect("开始录屏失败");
        println!("video start: {}；{}", r_start.system_audio_message, r_start.mic_message);
        let player = play_ding();
        std::thread::sleep(Duration::from_millis(1600));
        let r_stop = stop_recording_impl(&rstate).expect("停止录屏失败");
        let _ = player.join();
        println!("video stop: {}", r_stop.message);
        assert!(r_stop.video_bytes > 0, "视频文件为空");
        assert!(r_stop.mic_path.is_some(), "麦克风轨未产出");
        assert!(r_stop.system_audio_path.is_some(), "系统声轨未产出");
        let ff = resolve_ffmpeg(None).unwrap();
        assert!(
            crate::voice::media::has_audio(&ff, Path::new(&r_stop.video_path)),
            "mp4 里没有音轨：{}",
            r_stop.message
        );
        let _ = fs::remove_dir_all(&r_start.dir);
    }
}
