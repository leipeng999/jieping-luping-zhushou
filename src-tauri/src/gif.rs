// GIF 截图：ffmpeg gdigrab 录一小段 mp4 → 二次编码为循环 GIF（两阶段，结束自动清理临时文件）
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifEnv {
    pub ffmpeg_ok: bool,
    pub ffmpeg_path: String,
    pub message: String,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GifParams {
    pub duration_sec: u32,
    pub fps: u32,
    /// 0 = 原始宽度
    #[serde(default)]
    pub width: u32,
    /// 可选固定区域 [x, y, w, h]（主屏逻辑坐标）
    #[serde(default)]
    pub region: Option<[i32; 4]>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifResult {
    pub path: String,
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub fps: u32,
    pub duration_sec: u32,
}

/// 校验并规范参数（纯函数，便于单测）
pub fn normalize_gif_params(p: &GifParams) -> Result<(u32, u32, u32, Option<[i32; 4]>), String> {
    let dur = p.duration_sec.clamp(1, 15);
    let fps = p.fps.clamp(5, 20);
    let width = p.width;
    if width != 0 && !(160..=3840).contains(&width) {
        return Err("GIF 宽度需为 0（原始）或 160–3840".into());
    }
    let region = match p.region {
        Some([x, y, w, h]) => {
            if w < 16 || h < 16 {
                return Err("GIF 录制区域太小（宽高至少 16）".into());
            }
            if x < 0 || y < 0 {
                return Err("GIF 录制区域坐标不能为负".into());
            }
            Some([x, y, w, h])
        }
        None => None,
    };
    Ok((dur, fps, width, region))
}

/// 第一阶段：gdigrab 录制 mp4 的参数（不含 ffmpeg 可执行文件）
pub fn gif_record_args(fps: u32, dur: u32, region: Option<[i32; 4]>, mp4: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-y".into(),
        "-f".into(),
        "gdigrab".into(),
        "-framerate".into(),
        fps.to_string(),
        "-draw_mouse".into(),
        "0".into(),
    ];
    if let Some([x, y, w, h]) = region {
        a.extend([
            "-offset_x".into(),
            x.to_string(),
            "-offset_y".into(),
            y.to_string(),
            "-video_size".into(),
            format!("{}x{}", w, h),
        ]);
    }
    a.extend([
        "-i".into(),
        "desktop".into(),
        "-t".into(),
        dur.to_string(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "ultrafast".into(),
        "-crf".into(),
        "18".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        mp4.to_string_lossy().to_string(),
    ]);
    a
}

/// 第二阶段：mp4 → 循环 GIF（palettegen/paletteuse）
pub fn gif_encode_args(fps: u32, width: u32, mp4: &Path, gif: &Path) -> Vec<String> {
    let mut vf = format!("fps={},", fps);
    if width > 0 {
        vf.push_str(&format!("scale={}:-1:flags=lanczos,", width));
    }
    vf.push_str("split[a][b];[a]palettegen=max_colors=256:stats_mode=diff[p];[b][p]paletteuse=dither=sierra2_4a");
    vec![
        "-y".into(),
        "-i".into(),
        mp4.to_string_lossy().to_string(),
        "-vf".into(),
        vf,
        "-loop".into(),
        "0".into(),
        gif.to_string_lossy().to_string(),
    ]
}

#[cfg(windows)]
fn run_ffmpeg(ffmpeg: &Path, args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new(ffmpeg)
        .args(args)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("启动 ffmpeg 失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let tail: String = String::from_utf8_lossy(&out.stderr)
            .chars()
            .rev()
            .take(400)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        Err(format!("ffmpeg 执行失败（{}）：{}", out.status, tail.trim()))
    }
}

#[cfg(not(windows))]
fn run_ffmpeg(_ffmpeg: &Path, _args: &[String]) -> Result<(), String> {
    Err("GIF 录制仅支持 Windows".into())
}

#[tauri::command]
pub fn check_gif_env() -> GifEnv {
    match crate::recording::resolve_ffmpeg(None) {
        Some(p) => GifEnv {
            ffmpeg_ok: true,
            ffmpeg_path: p.to_string_lossy().to_string(),
            message: "ffmpeg 已就绪，可录制 GIF".into(),
        },
        None => GifEnv {
            ffmpeg_ok: false,
            ffmpeg_path: String::new(),
            message: "未找到 ffmpeg.exe：安装包已内置；便携版请把 ffmpeg.exe 放到程序同目录".into(),
        },
    }
}

#[tauri::command(async)]
pub fn start_gif_recording(params: GifParams) -> Result<GifResult, String> {
    let (dur, fps, width, region) = normalize_gif_params(&params)?;
    let ffmpeg = crate::recording::resolve_ffmpeg(None)
        .ok_or_else(|| "未找到 ffmpeg.exe：安装包应已内置，请检查安装是否完整".to_string())?;
    let cap_dir = crate::app_info::capture_dir();
    fs::create_dir_all(&cap_dir).map_err(|e| format!("创建保存目录失败: {e}"))?;
    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
    let tmp_dir = std::env::temp_dir().join(format!("annot_gif_{}", ts));
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时目录失败: {e}"))?;
    let mp4 = tmp_dir.join("raw.mp4");
    let gif_path = cap_dir.join(format!("gif_{}.gif", ts));

    let rec_res = run_ffmpeg(&ffmpeg, &gif_record_args(fps, dur, region, &mp4));
    if let Err(e) = rec_res {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }
    let enc_res = run_ffmpeg(&ffmpeg, &gif_encode_args(fps, width, &mp4, &gif_path));
    let _ = fs::remove_dir_all(&tmp_dir);
    enc_res?;

    let bytes = fs::metadata(&gif_path).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        let _ = fs::remove_file(&gif_path);
        return Err("GIF 生成失败：输出文件为空".into());
    }
    let (gw, gh) = image::image_dimensions(&gif_path)
        .map_err(|e| format!("读取 GIF 尺寸失败: {e}"))?;
    let raw = fs::read(&gif_path).map_err(|e| format!("读取 GIF 失败: {e}"))?;
    let data_url = format!(
        "data:image/gif;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&raw)
    );
    Ok(GifResult {
        path: gif_path.to_string_lossy().to_string(),
        data_url,
        width: gw,
        height: gh,
        bytes,
        fps,
        duration_sec: dur,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gif_params_are_clamped_and_validated() {
        let p = GifParams { duration_sec: 99, fps: 2, width: 720, region: None };
        let (d, f, w, r) = normalize_gif_params(&p).unwrap();
        assert_eq!((d, f, w, r), (15, 5, 720, None));
        assert!(normalize_gif_params(&GifParams { duration_sec: 3, fps: 10, width: 100, region: None }).is_err());
        assert!(normalize_gif_params(&GifParams { duration_sec: 3, fps: 10, width: 0, region: Some([0, 0, 8, 8]) }).is_err());
        let (_, _, _, r) = normalize_gif_params(&GifParams { duration_sec: 3, fps: 10, width: 0, region: Some([10, 20, 320, 240]) }).unwrap();
        assert_eq!(r, Some([10, 20, 320, 240]));
    }

    #[test]
    fn gif_ffmpeg_args_match_pipeline() {
        let mp4 = Path::new("F:/tmp/raw.mp4");
        let gif = Path::new("F:/out/a.gif");
        let rec = gif_record_args(10, 3, Some([10, 20, 320, 240]), mp4);
        let joined = rec.join(" ");
        assert!(joined.contains("-f gdigrab"));
        assert!(joined.contains("-framerate 10"));
        assert!(joined.contains("-offset_x 10 -offset_y 20 -video_size 320x240"));
        assert!(joined.contains("-t 3"));
        assert!(joined.ends_with("raw.mp4"));
        let enc = gif_encode_args(10, 720, mp4, gif).join(" ");
        assert!(enc.contains("fps=10,scale=720:-1:flags=lanczos"));
        assert!(enc.contains("palettegen=max_colors=256"));
        assert!(enc.contains("paletteuse=dither=sierra2_4a"));
        assert!(enc.contains("-loop 0"));
        let enc0 = gif_encode_args(10, 0, mp4, gif).join(" ");
        assert!(enc0.contains("fps=10,split[a][b]"), "宽度为 0 时不缩放: {enc0}");
    }
}
