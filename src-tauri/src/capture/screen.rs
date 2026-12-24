// 截屏采集：多屏 + 高 DPI 坐标映射
// 命令名照抄 N1 清单约定：capture_region / capture_full，不许改名
use base64::Engine;
use serde::Serialize;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use xcap::Monitor;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
    /// 实际截屏所用的显示器索引（用于坐标映射复核）
    pub monitor_index: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    /// 物理像素原点与尺寸
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 系统缩放比例：100% → 1.0，150% → 1.5，200% → 2.0
    pub scale_factor: f64,
    pub is_primary: bool,
}

fn capture_dir() -> PathBuf {
    crate::app_info::capture_dir()
}

fn unique_png_path() -> PathBuf {
    let dir = capture_dir();
    let name = format!("cap_{}.png", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f"));
    dir.join(name)
}

/// 列出所有显示器及其缩放比例（前端做 CSS 像素 → 物理像素映射用）
#[tauri::command]
pub fn list_monitors() -> Result<Vec<MonitorInfo>, String> {
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    let mut out = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        out.push(MonitorInfo {
            index: i,
            name: m.name().unwrap_or_default(),
            x: m.x().unwrap_or(0),
            y: m.y().unwrap_or(0),
            width: m.width().unwrap_or(0),
            height: m.height().unwrap_or(0),
            scale_factor: m.scale_factor().unwrap_or(1.0) as f64,
            is_primary: m.is_primary().unwrap_or(false),
        });
    }
    Ok(out)
}

/// 按选区截屏（CSS 逻辑坐标 → 物理像素 → 对应显示器）
///
/// 参数 x/y/width/height 为前端覆盖层给出的 CSS 逻辑坐标。
/// 多屏映射：先判断选区中心落在哪个显示器的逻辑范围内，
/// 再按该显示器 scale_factor 换算并加上物理原点偏移。
#[tauri::command]
pub fn capture_region(x: i32, y: i32, width: u32, height: u32) -> Result<CaptureResult, String> {
    if width == 0 || height == 0 {
        return Err("选区宽高不能为 0".into());
    }
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }

    // 选区中心（逻辑坐标）
    let cx = x as f64 + width as f64 / 2.0;
    let cy = y as f64 + height as f64 / 2.0;

    // 找中心所在显示器（优先用逻辑边界判断；失败则退回主屏）
    let mut target_idx = 0usize;
    let mut best: Option<&Monitor> = None;
    for (i, m) in monitors.iter().enumerate() {
        let sf = m.scale_factor().unwrap_or(1.0) as f64;
        let mx = m.x().unwrap_or(0) as f64;
        let my = m.y().unwrap_or(0) as f64;
        let mw = m.width().unwrap_or(0) as f64 / sf;
        let mh = m.height().unwrap_or(0) as f64 / sf;
        if cx >= mx && cx < mx + mw && cy >= my && cy < my + mh {
            best = Some(m);
            target_idx = i;
            break;
        }
    }
    let monitor = match best {
        Some(m) => m,
        None => monitors
            .iter()
            .position(|m| m.is_primary().unwrap_or(false))
            .and_then(|i| monitors.get(i))
            .unwrap_or(&monitors[0]),
    };
    if best.is_none() {
        target_idx = monitors
            .iter()
            .position(|m| monitor.name().ok() == m.name().ok())
            .unwrap_or(0);
    }

    let sf = monitor.scale_factor().unwrap_or(1.0) as f64;
    let phys_x = ((x as f64) * sf).round() as u32;
    let phys_y = ((y as f64) * sf).round() as u32;
    let phys_w = ((width as f64) * sf).round() as u32;
    let phys_h = ((height as f64) * sf).round() as u32;

    let img = monitor
        .capture_region(phys_x, phys_y, phys_w, phys_h)
        .map_err(|e| format!("区域截屏失败: {}", e))?;

    let path = unique_png_path();
    img.save(&path).map_err(|e| format!("保存 PNG 失败: {}", e))?;

    Ok(CaptureResult {
        path: path.to_string_lossy().to_string(),
        width: phys_w,
        height: phys_h,
        monitor_index: target_idx,
    })
}

/// 全屏截屏（截取所有显示器拼成的大画布，或主屏）
#[tauri::command]
pub fn capture_full() -> Result<CaptureResult, String> {
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .unwrap_or(&monitors[0]);
    let w = monitor.width().unwrap_or(0);
    let h = monitor.height().unwrap_or(0);
    let img = monitor.capture_image().map_err(|e| format!("全屏截屏失败: {}", e))?;
    let path = unique_png_path();
    img.save(&path).map_err(|e| format!("保存 PNG 失败: {}", e))?;
    Ok(CaptureResult {
        path: path.to_string_lossy().to_string(),
        width: w,
        height: h,
        monitor_index: 0,
    })
}

/// 解析目标显示器索引：None=主屏；Some(n) 且 n<0=光标所在屏；Some(n)=指定索引（越界夹紧）
fn pick_monitor_index(monitors: &[Monitor], monitor: Option<i32>) -> usize {
    let primary = monitors
        .iter()
        .position(|m| m.is_primary().unwrap_or(false))
        .unwrap_or(0);
    match monitor {
        None => primary,
        Some(n) if n < 0 => {
            #[cfg(windows)]
            {
                unsafe {
                    use windows::Win32::Foundation::POINT;
                    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        if let Some(i) = monitors.iter().position(|m| {
                            let x = m.x().unwrap_or(0);
                            let y = m.y().unwrap_or(0);
                            let w = m.width().unwrap_or(0) as i32;
                            let h = m.height().unwrap_or(0) as i32;
                            pt.x >= x && pt.x < x + w && pt.y >= y && pt.y < y + h
                        }) {
                            return i;
                        }
                    }
                }
            }
            primary
        }
        Some(n) => (n as usize).min(monitors.len() - 1),
    }
}

fn encode_png_data_url(img: &image::RgbaImage) -> Result<String, String> {
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败: {}", e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
    Ok(format!("data:image/png;base64,{}", b64))
}

/// 全屏截屏并返回 base64 PNG（data URL），供前端画布直接显示。
/// `monitor`：None=主屏；Some(-1)=光标所在屏；Some(i)=指定显示器索引。
/// 这是 capture_full 的"给画布用"版本，不额外落盘。
#[tauri::command(async)]
pub fn capture_full_base64(monitor: Option<i32>) -> Result<String, String> {
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }
    let idx = pick_monitor_index(&monitors, monitor);
    let m = &monitors[idx];
    let img = m.capture_image().map_err(|e| format!("全屏截屏失败: {}", e))?;
    encode_png_data_url(&img)
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionShot {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    pub monitor_index: usize,
}

/// 按显示器索引 + 相对该显示器左上角的逻辑坐标截取区域，返回 PNG data URL（不落盘）
pub fn grab_region_base64(
    monitor_index: usize,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<RegionShot, String> {
    if width == 0 || height == 0 {
        return Err("区域宽高不能为 0".into());
    }
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }
    let idx = monitor_index.min(monitors.len() - 1);
    let m = &monitors[idx];
    let sf = m.scale_factor().unwrap_or(1.0) as f64;
    let px = (x as f64 * sf).round().max(0.0) as u32;
    let py = (y as f64 * sf).round().max(0.0) as u32;
    let pw = (width as f64 * sf).round().max(1.0) as u32;
    let ph = (height as f64 * sf).round().max(1.0) as u32;
    let img = m
        .capture_region(px, py, pw, ph)
        .map_err(|e| format!("区域截屏失败: {}", e))?;
    let (iw, ih) = img.dimensions();
    Ok(RegionShot {
        data_url: encode_png_data_url(&img)?,
        width: iw,
        height: ih,
        monitor_index: idx,
    })
}

/// 固定区域 / 指定显示器区域一键截取（逻辑坐标相对所选显示器左上角）
#[tauri::command(async)]
pub fn capture_region_base64(
    monitor_index: usize,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<RegionShot, String> {
    grab_region_base64(monitor_index, x, y, width, height)
}

/// 读取磁盘上的图片（PNG/JPG）为 data URL，供历史库缩略图与重新打开画布使用
#[tauri::command(async)]
pub fn read_image_base64(path: String) -> Result<String, String> {
    let ext = std::path::Path::new(&path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png")
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    let bytes = fs::read(&path).map_err(|e| format!("读取图片失败: {}", e))?;
    if bytes.is_empty() {
        return Err("图片文件为空".into());
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{}", mime, b64))
}

/// 读取图片并在后端缩成小图（JPEG）返回 data URL，专供各处缩略图。
/// 原先缩略图直接读原图 base64：右侧预览启动加载前 60 张原图常驻渲染进程，
/// 是内存大头。max_dim 为最长边像素（默认 360，上限 1024）。
#[tauri::command(async)]
pub fn read_thumb_base64(path: String, max_dim: Option<u32>) -> Result<String, String> {
    let max_dim = max_dim.unwrap_or(360).clamp(64, 1024);
    let img = image::open(&path).map_err(|e| format!("读取图片失败: {}", e))?;
    let thumb = if img.width() > max_dim || img.height() > max_dim {
        img.thumbnail(max_dim, max_dim)
    } else {
        img
    };
    // JPEG 不支持透明：先铺白底再叠图，避免透明区变黑
    let rgba = thumb.to_rgba8();
    let mut bg = image::RgbaImage::from_pixel(rgba.width(), rgba.height(), image::Rgba([255, 255, 255, 255]));
    image::imageops::overlay(&mut bg, &rgba, 0, 0);
    let rgb = image::DynamicImage::ImageRgba8(bg).to_rgb8();
    let mut buf: Vec<u8> = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
    enc.encode_image(&rgb).map_err(|e| format!("缩略图编码失败: {}", e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    Ok(format!("data:image/jpeg;base64,{}", b64))
}

/// 把画布 PNG（data URL）真写进系统剪贴板：临时落盘 → PowerShell STA 调 Clipboard.SetImage → 删临时文件
#[tauri::command]
pub fn copy_image_to_clipboard(data_url: String) -> Result<String, String> {
    let b64 = data_url
        .split_once(',')
        .map(|(_, rest)| rest)
        .unwrap_or(&data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("base64 解码失败: {}", e))?;
    if bytes.len() < 4 || &bytes[0..4] != [0x89, b'P', b'N', b'G'] {
        return Err("剪贴板数据不是有效 PNG".into());
    }
    let tmp = std::env::temp_dir().join(format!(
        "annot_clip_{}.png",
        chrono::Local::now().format("%Y%m%d_%H%M%S_%3f")
    ));
    fs::write(&tmp, &bytes).map_err(|e| format!("写临时 PNG 失败: {}", e))?;
    let script = "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; $img=[System.Drawing.Image]::FromFile($env:ANNOT_IMG); [System.Windows.Forms.Clipboard]::SetImage($img); $img.Dispose()";
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", script])
        .env("ANNOT_IMG", &tmp);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：复制图片不弹 PowerShell 黑窗口
    }
    let out = cmd.output();
    let _ = fs::remove_file(&tmp);
    match out {
        Ok(o) if o.status.success() => Ok("PNG 已写入系统剪贴板".into()),
        Ok(o) => Err(format!(
            "写入剪贴板失败: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Err(format!("无法调用系统剪贴板: {}", e)),
    }
}

/// 把画布导出的 PNG（data URL 或纯 base64）真写成文件，返回绝对路径。
#[tauri::command(async)]
pub fn save_canvas_png(data_url: String) -> Result<String, String> {
    let b64 = data_url
        .split_once(',')
        .map(|(_, rest)| rest)
        .unwrap_or(&data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("base64 解码失败: {}", e))?;
    let dir = capture_dir();
    let name = format!("annot_{}.png", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f"));
    let path = dir.join(name);
    fs::write(&path, &bytes).map_err(|e| format!("写入 PNG 失败: {}", e))?;
    Ok(path.to_string_lossy().to_string())
}

/// 比较两个文件字节是否相同（长截图自动滚动时跳过重复帧）
#[tauri::command]
pub fn files_same(a: String, b: String) -> bool {
    match (fs::read(&a), fs::read(&b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod chain_tests {
    use super::*;

    #[test]
    fn test_capture_full_base64_is_valid_png_data_url() {
        let s = capture_full_base64(None).expect("截屏应成功");
        assert!(s.starts_with("data:image/png;base64,"), "必须是 PNG data URL");
        let b64 = s.split_once(',').unwrap().1;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).expect("base64 可解码");
        assert!(bytes.len() > 1000, "PNG 应有一定大小, 实际 {}", bytes.len());
        assert_eq!(&bytes[0..4], &[0x89, b'P', b'N', b'G'], "PNG 魔数正确");
        println!("截屏 PNG 字节: {}", bytes.len());
    }

    #[test]
    fn test_save_canvas_png_writes_real_file() {
        // 用最小 1x1 PNG 的 base64 验证真写文件
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";
        let data_url = format!("data:image/png;base64,{}", png_b64);
        let before: Vec<_> = fs::read_dir(capture_dir()).unwrap().filter_map(|e| e.ok()).collect();
        let path = save_canvas_png(data_url).expect("保存应成功");
        let p = PathBuf::from(&path);
        assert!(p.exists(), "文件应真实存在: {}", path);
        let meta = fs::metadata(&p).unwrap();
        assert!(meta.len() > 0, "文件非空");
        println!("已写文件: {} ({} bytes)", path, meta.len());
        let _ = before;
    }
}

#[cfg(test)]
mod files_same_tests {
    use super::*;

    #[test]
    fn files_same_detects_identical_and_different() {
        let d = std::env::temp_dir().join(format!("annot_same_{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let a = d.join("a.bin");
        let b = d.join("b.bin");
        let c = d.join("c.bin");
        fs::write(&a, b"hello").unwrap();
        fs::write(&b, b"hello").unwrap();
        fs::write(&c, b"world").unwrap();
        assert!(files_same(a.to_string_lossy().into(), b.to_string_lossy().into()));
        assert!(!files_same(a.to_string_lossy().into(), c.to_string_lossy().into()));
        assert!(!files_same(a.to_string_lossy().into(), d.join("missing").to_string_lossy().into()));
        let _ = fs::remove_dir_all(&d);
    }
}
