// 贴图置顶（SnipLite 借鉴第 4 项，F3 贴图到桌面）
// 每个贴图是一个独立置顶小窗（label = pin1..pin8）。
// 内容保护（WDA_EXCLUDEFROMCAPTURE）按设置「防截屏保护」开关建窗，默认开：
// 开=截屏录屏截不进贴图，但远程桌面（向日葵等）画面本身就是屏幕采集，
// 远程看不见（2026-12-23 真机证实）；关=远程能看见，但会被截进画面。
// 开关切换时 settings::apply_content_protection 立刻套到已存在的贴图/小锁。
// 图片以 dataUrl 存后端状态，贴图窗挂载时用 pin_payload 取（避开事件竞态）。
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub struct PinState(pub Mutex<HashMap<String, String>>);

const MAX_PINS: usize = 8;

fn next_label(app: &AppHandle) -> Option<String> {
    (1..=MAX_PINS)
        .map(|i| format!("pin{i}"))
        .find(|label| app.get_webview_window(label).is_none())
}

/// 把一张图（dataUrl）贴到桌面置顶小窗。必须 async：
/// 同步 command 里 WebviewWindowBuilder::build() 会死锁主线程（Tauri v2 已知问题）。
#[tauri::command]
pub async fn pin_image(
    app: AppHandle,
    state: tauri::State<'_, PinState>,
    data_url: String,
    width: u32,
    height: u32,
) -> Result<String, String> {
    if !data_url.starts_with("data:image/") {
        return Err("贴图内容不是图片".into());
    }
    let label = next_label(&app).ok_or_else(|| format!("贴图已达上限 {MAX_PINS} 张，先关掉几张"))?;
    // 调用方没给尺寸（小窗/历史 width=0）时从图片数据本身解析真实尺寸
    let (width, height) = if width == 0 || height == 0 {
        decode_data_url_size(&data_url).unwrap_or((width, height))
    } else {
        (width, height)
    };
    // 窗口适配图片大小。普通图：等比装进 720x560，小图放大到宽约 320
    // （最多 2 倍），保持原图比例。
    // 长图（高/宽 > 2.2，如长截图）：绝不能整张等比塞进 560 高——
    // 1200x6000 会缩成 112x560，字全糊（2026-12-24 真机）。长图按
    // 可读宽度显示：宽取原图逻辑宽（物理像素/缩放比，约 1:1）钳在
    // 360..860，高封顶到屏幕可用高，前端滚动看局部、Ctrl+滚轮缩放。
    // 取的始终是原图 dataUrl（各入口 read_image_base64/canvas 原图），
    // 糊只来自窗口尺寸，不来自缩略图。
    let (iw, ih) = (width.max(1) as f64, height.max(1) as f64);
    let is_long = ih / iw > 2.2;
    let sf0 = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor().max(0.5))
        .unwrap_or(1.0);
    let (mut w, mut h) = if is_long {
        let w = (iw / sf0).clamp(360.0, 860.0);
        // 高先按可读宽度等比算，再由下面屏幕钳制封顶（不再反过来压宽）
        (w, (ih * (w / (iw / sf0))).max(560.0))
    } else {
        let mut scale = (720.0 / iw).min(560.0 / ih);
        if scale > 1.0 {
            scale = scale.min((320.0 / iw).max(1.0)).min(2.0);
        }
        ((iw * scale).max(80.0), (ih * scale).max(40.0))
    };
    // 钳制到主显示器可见区内居中：远程桌面/多屏切换后坐标系会变，
    // 不用 .center() 猜，明确算主屏逻辑坐标，保证贴图落在当前看得见的屏上
    let (mut px, mut py) = (80.0, 80.0);
    if let Ok(Some(mon)) = app.primary_monitor() {
        let sf = mon.scale_factor().max(0.5);
        let mw = mon.size().width as f64 / sf;
        let mh = mon.size().height as f64 / sf;
        let mx = mon.position().x as f64 / sf;
        let my = mon.position().y as f64 / sf;
        if w > mw * 0.92 {
            if is_long {
                w = mw * 0.92; // 长图只钳宽，高保持封顶滚动看
            } else {
                h *= (mw * 0.92) / w;
                w = mw * 0.92;
            }
        }
        if h > mh * 0.88 {
            if is_long {
                h = mh * 0.88; // 长图高封顶，宽不跟着缩（缩宽=字糊根源）
            } else {
                w *= (mh * 0.88) / h;
                h = mh * 0.88;
            }
        }
        px = mx + ((mw - w) / 2.0).max(0.0);
        py = my + ((mh - h) / 2.0).max(0.0);
        // 多张贴图按编号错开 28px：全叠在同一坐标时拖走上面一张，
        // 下面还有一张一模一样的，看起来像拖不动（2026-12-23 真机）
        let idx = label.strip_prefix("pin").and_then(|n| n.parse::<f64>().ok()).unwrap_or(1.0) - 1.0;
        px = (px + idx * 28.0).min(mx + mw - w - 8.0).max(mx);
        py = (py + idx * 28.0).min(my + mh - h - 8.0).max(my);
    }
    if let Ok(mut g) = state.0.lock() {
        g.insert(label.clone(), data_url);
    }
    let win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title("贴图")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        // 关原生拖边：无边框透明窗的 Windows 原生 resize 重绘不跟手
        // （拉很久才变换），拖边改由前端自绘 8 向柄 + setSize 实时跟随
        .resizable(false)
        // 透明窗开系统阴影会在 Windows 上留一圈黑框边，必须关（无黑框白边）
        .shadow(false)
        .focused(true)
        .visible(false)
        .content_protected(crate::settings::content_protection_enabled())
        .inner_size(w, h)
        .position(px, py)
        .build()
        .map_err(|e| {
            crate::app_info::write_log("错误", "贴图", &format!("创建贴图窗口失败: {e}"));
            format!("创建贴图窗口失败: {e}")
        })?;
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    let _ = win.unminimize();
    win.show().map_err(|e| {
        crate::app_info::write_log("错误", "贴图", &format!("显示贴图失败: {e}"));
        format!("显示贴图失败: {e}")
    })?;
    let _ = win.set_always_on_top(true);
    let _ = win.set_focus();
    crate::app_info::write_log(
        "信息", "贴图",
        &format!("已贴图 {label} 原图 {width}x{height} 长图={is_long} 位置 {px:.0},{py:.0} 窗口 {w:.0}x{h:.0}"),
    );
    Ok(label)
}

/// 贴图窗挂载时取自己的图片
#[tauri::command]
pub fn pin_payload(state: tauri::State<'_, PinState>, label: String) -> Option<String> {
    state.0.lock().ok().and_then(|g| g.get(&label).cloned())
}

fn decode_data_url_size(data_url: &str) -> Option<(u32, u32)> {
    use base64::Engine as _;
    let b64 = data_url.split_once(',').map(|(_, r)| r).unwrap_or(data_url);
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    Some((img.width(), img.height()))
}

/// 关闭一张贴图（关窗 + 清状态；锁定状态的小锁窗一并关掉）
#[tauri::command]
pub fn close_pin(app: AppHandle, state: tauri::State<'_, PinState>, label: String) {
    if let Ok(mut g) = state.0.lock() {
        g.remove(&label);
    }
    if let Some(badge) = lock_label(&label).and_then(|l| app.get_webview_window(&l)) {
        let _ = badge.close();
    }
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.close();
    }
}

/// 贴图 label（pin1..pin8）对应的小锁窗 label（pinlock1..pinlock8）
fn lock_label(label: &str) -> Option<String> {
    let n = label.strip_prefix("pin")?;
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("pinlock{n}"))
}

/// 锁定一张贴图：贴图像壁纸贴死桌面，鼠标穿透点到下面的东西，
/// 悬停不出工具条、不能移动/缩放/编辑。整窗穿透后窗内任何按钮都点不到，
/// 所以解锁入口是独立小锁窗（36x36、置顶、半透明图标）贴在贴图正中间，点它解锁。
/// 必须 async：同步 command 里建窗会死锁主线程（同 pin_image）。
#[tauri::command]
pub async fn lock_pin(app: AppHandle, label: String) -> Result<(), String> {
    let badge_label = lock_label(&label).ok_or_else(|| "贴图编号不正确".to_string())?;
    let win = app
        .get_webview_window(&label)
        .ok_or_else(|| "贴图窗口不存在".to_string())?;
    if let Some(old) = app.get_webview_window(&badge_label) {
        let _ = old.close();
    }
    // 小锁贴在贴图正中间（逻辑像素 36x36）：锁定时贴图穿透不动，
    // 小锁独立可点，点它解锁后才能移动；贴图本体其余区域照常穿透
    let sf = win.scale_factor().unwrap_or(1.0);
    let pos = win
        .outer_position()
        .map_err(|e| format!("读取贴图位置失败: {e}"))?;
    let size = win
        .outer_size()
        .map_err(|e| format!("读取贴图大小失败: {e}"))?;
    let bx = (pos.x as f64 + size.width as f64 / 2.0) / sf - 18.0;
    let by = (pos.y as f64 + size.height as f64 / 2.0) / sf - 18.0;
    let badge = WebviewWindowBuilder::new(&app, &badge_label, WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title("解锁贴图")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .content_protected(crate::settings::content_protection_enabled())
        .inner_size(36.0, 36.0)
        .position(bx, by)
        .build()
        .map_err(|e| format!("创建小锁窗口失败: {e}"))?;
    // 小锁建好后才穿透贴图；任一步失败都回滚，不留"穿透了却解不了锁"的贴图
    win.set_ignore_cursor_events(true).map_err(|e| {
        let _ = badge.close();
        format!("锁定贴图失败: {e}")
    })?;
    let _ = badge.set_skip_taskbar(true);
    let _ = badge.set_always_on_top(true);
    badge.show().map_err(|e| {
        let _ = win.set_ignore_cursor_events(false);
        let _ = badge.close();
        format!("显示小锁失败: {e}")
    })?;
    Ok(())
}

/// 解锁一张贴图：关小锁窗、贴图恢复接收鼠标，通知前端恢复工具条/拖动/缩放
#[tauri::command]
pub fn unlock_pin(app: AppHandle, label: String) -> Result<(), String> {
    let badge_label = lock_label(&label).ok_or_else(|| "贴图编号不正确".to_string())?;
    if let Some(badge) = app.get_webview_window(&badge_label) {
        let _ = badge.close();
    }
    if let Some(win) = app.get_webview_window(&label) {
        win.set_ignore_cursor_events(false)
            .map_err(|e| format!("解锁贴图失败: {e}"))?;
        let _ = win.set_always_on_top(true);
        let _ = app.emit_to(label.as_str(), "pin-unlocked", ());
        let _ = win.set_focus();
    }
    Ok(())
}

/// F3：把剪贴板里的图片贴到桌面。剪贴板没图时明确报错（前端 toast），不假装成功。
#[tauri::command]
pub async fn pin_clipboard_image(
    app: AppHandle,
    state: tauri::State<'_, PinState>,
) -> Result<String, String> {
    let (data_url, w, h) = read_clipboard_image()?;
    pin_image(app, state, data_url, w, h).await
}

fn png_data_url(img: &image::DynamicImage) -> Result<String, String> {
    use base64::Engine as _;
    let mut buf: Vec<u8> = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut buf),
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("图片编码失败: {e}"))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&buf)
    ))
}

#[cfg(not(windows))]
fn read_clipboard_image() -> Result<(String, u32, u32), String> {
    Err("剪贴板贴图只支持 Windows".into())
}

/// 读剪贴板图片：优先 CF_DIB（截图/复制图片的通用格式），
/// 其次 CF_HDROP（复制了一个图片文件时读该文件）。
#[cfg(windows)]
fn read_clipboard_image() -> Result<(String, u32, u32), String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;

    unsafe {
        OpenClipboard(None).map_err(|_| "打开剪贴板失败，请重试".to_string())?;
        let result = (|| -> Result<(String, u32, u32), String> {
            if IsClipboardFormatAvailable(CF_DIB).is_ok() {
                if let Ok(handle) = GetClipboardData(CF_DIB) {
                    let hglobal = HGLOBAL(handle.0);
                    let size = GlobalSize(hglobal);
                    let ptr = GlobalLock(hglobal) as *const u8;
                    if !ptr.is_null() && size > 40 {
                        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
                        let _ = GlobalUnlock(hglobal);
                        return dib_to_png(&bytes);
                    }
                    if !ptr.is_null() {
                        let _ = GlobalUnlock(hglobal);
                    }
                }
            }
            if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
                if let Ok(handle) = GetClipboardData(CF_HDROP) {
                    let hglobal = HGLOBAL(handle.0);
                    let size = GlobalSize(hglobal);
                    let ptr = GlobalLock(hglobal) as *const u8;
                    if !ptr.is_null() && size > 20 {
                        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
                        let _ = GlobalUnlock(hglobal);
                        if let Some(path) = first_hdrop_path(&bytes) {
                            let img = image::open(&path)
                                .map_err(|e| format!("剪贴板文件不是可读图片: {e}"))?;
                            let (w, h) = (img.width(), img.height());
                            return Ok((png_data_url(&img)?, w, h));
                        }
                    }
                    if !ptr.is_null() {
                        let _ = GlobalUnlock(hglobal);
                    }
                }
            }
            Err("剪贴板里没有图片：先复制一张图或截屏，再按贴图快捷键".into())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// CF_DIB = BITMAPINFOHEADER + 像素（通常 32bpp BGRA，自下而上）
#[cfg(windows)]
fn dib_to_png(bytes: &[u8]) -> Result<(String, u32, u32), String> {
    if bytes.len() < 40 {
        return Err("剪贴板图片数据不完整".into());
    }
    let header_size = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let width = i32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let height_raw = i32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let planes = u16::from_le_bytes(bytes[12..14].try_into().unwrap());
    let bpp = u16::from_le_bytes(bytes[14..16].try_into().unwrap());
    let compression = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    if planes != 1 || width <= 0 || height_raw == 0 {
        return Err("剪贴板图片格式不支持".into());
    }
    if compression != 0 {
        return Err("剪贴板图片是压缩格式，暂不支持贴图".into());
    }
    let top_down = height_raw < 0;
    let height = height_raw.unsigned_abs();
    let width = width as u32;
    // 颜色表：bpp<=8 时有调色板；这里只处理常见的 24/32bpp 直写像素
    if bpp != 24 && bpp != 32 {
        return Err(format!("剪贴板图片位深 {bpp} 暂不支持贴图"));
    }
    let bytes_per_px = (bpp / 8) as usize;
    let stride = ((width as usize * bytes_per_px) + 3) & !3;
    let offset = header_size.max(40);
    if bytes.len() < offset + stride * height as usize {
        return Err("剪贴板图片像素数据不完整".into());
    }
    let mut rgba = image::RgbaImage::new(width, height);
    for row in 0..height {
        let src_row = if top_down { row } else { height - 1 - row } as usize;
        let base = offset + src_row * stride;
        for col in 0..width {
            let p = base + col as usize * bytes_per_px;
            let (b, g, r) = (bytes[p], bytes[p + 1], bytes[p + 2]);
            let a = if bytes_per_px == 4 {
                // 很多来源 alpha 全 0 却是不透明图；全透明时按不透明处理
                bytes[p + 3]
            } else {
                255
            };
            rgba.put_pixel(col, row, image::Rgba([r, g, b, a]));
        }
    }
    if rgba.pixels().all(|p| p[3] == 0) {
        for p in rgba.pixels_mut() {
            p[3] = 255;
        }
    }
    let img = image::DynamicImage::ImageRgba8(rgba);
    Ok((png_data_url(&img)?, width, height))
}

/// DROPFILES 结构：20 字节头（pFiles 偏移 + fWide），之后是双零结尾的路径列表
#[cfg(windows)]
fn first_hdrop_path(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 20 {
        return None;
    }
    let offset = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
    let wide = u32::from_le_bytes(bytes[16..20].try_into().ok()?) != 0;
    if offset >= bytes.len() {
        return None;
    }
    let rest = &bytes[offset..];
    if wide {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        if units.is_empty() {
            return None;
        }
        Some(String::from_utf16_lossy(&units))
    } else {
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
}

/// 通知某张贴图换图（预留：当前每张贴图独立建窗，暂未使用）
#[allow(dead_code)]
pub fn emit_pin_image(app: &AppHandle, label: &str, data_url: &str) {
    let _ = app.emit_to(label, "pin-image", data_url.to_string());
}
