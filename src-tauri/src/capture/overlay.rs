// 真实透明覆盖层选区：冻结光标所在显示器画面 → 全屏置顶 overlay 窗口 → 框选 → 直接从冻结原图裁剪
// 不二次截屏，避免覆盖层/主窗口被截进去、避免 DPI 二次换算误差
use base64::Engine;
use serde::Serialize;
use std::io::Cursor;
use std::sync::Mutex;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size, State,
    WebviewUrl, WebviewWindowBuilder,
};
use xcap::Monitor;

pub struct OverlayFrozen {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub mode: String,
    pub image: image::RgbaImage,
}

pub struct OverlayState(pub Mutex<Option<OverlayFrozen>>);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayPayload {
    pub data_url: String,
    /// 冻结画面物理像素尺寸（overlay 窗口也按这个物理尺寸铺满显示器）
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub monitor_x: i32,
    pub monitor_y: i32,
    /// crop（默认，快捷工具条标注）| ocr（框选取字）
    #[serde(default)]
    pub mode: String,
}

impl OverlayFrozen {
    fn payload(&self) -> OverlayPayload {
        OverlayPayload {
            data_url: self.data_url.clone(),
            width: self.width,
            height: self.height,
            scale_factor: self.scale_factor,
            monitor_x: self.monitor_x,
            monitor_y: self.monitor_y,
            mode: self.mode.clone(),
        }
    }
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    None
}

/// 打开覆盖层：冻结光标所在显示器画面，显示全屏透明置顶选区窗口，返回冻结画面数据
///
/// 必须 async：Windows 上在同步 command 里调用 WebviewWindowBuilder::build() 会死锁主线程（Tauri v2 已知问题）。
#[tauri::command]
pub async fn open_overlay(
    app: AppHandle,
    state: State<'_, OverlayState>,
    mode: Option<String>,
) -> Result<OverlayPayload, String> {
    let mode = match mode.as_deref() {
        Some("ocr") => "ocr".to_string(),
        // 区域长截图：选区后回传矩形给主窗，主窗逐屏抓该区域 + 区域中心滚动 + 拼接
        // 方向不在入口选：框选确认后点框边四箭头（上下左右）定滚动方向
        Some("long") | Some("long-vertical") | Some("long-horizontal") => "long".to_string(),
        // 固定区域鼠标画：选区后只回传矩形给主窗回填预设坐标，不截屏
        Some("preset") => "preset".to_string(),
        _ => "crop".to_string(),
    };
    let monitors = Monitor::all().map_err(|e| format!("枚举显示器失败: {}", e))?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }
    let (cx, cy) = cursor_position().unwrap_or((0, 0));
    let by_cursor = monitors.iter().find(|m| {
        let x = m.x().unwrap_or(0);
        let y = m.y().unwrap_or(0);
        let w = m.width().unwrap_or(0) as i32;
        let h = m.height().unwrap_or(0) as i32;
        cx >= x && cx < x + w && cy >= y && cy < y + h
    });
    let monitor = by_cursor
        .or_else(|| monitors.iter().find(|m| m.is_primary().unwrap_or(false)))
        .unwrap_or(&monitors[0]);

    let mx = monitor.x().unwrap_or(0);
    let my = monitor.y().unwrap_or(0);
    let img = monitor
        .capture_image()
        .map_err(|e| format!("截取显示器画面失败: {}", e))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("截取到的画面尺寸为 0".into());
    }
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("编码冻结画面失败: {}", e))?;
    let data_url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    );
    let sf = monitor.scale_factor().unwrap_or(1.0) as f64;

    let payload = {
        let mut guard = state.0.lock().map_err(|_| "覆盖层状态异常".to_string())?;
        *guard = Some(OverlayFrozen {
            data_url: data_url.clone(),
            width: w,
            height: h,
            scale_factor: sf,
            monitor_x: mx,
            monitor_y: my,
            mode: mode.clone(),
            image: img,
        });
        guard.as_ref().unwrap().payload()
    };

    // 冻结前隐藏批次托盘浮窗，避免把它截进图里
    if let Some(t) = app.get_webview_window("tray") {
        let _ = t.hide();
    }
    // 小窗被隐藏：托盘菜单文案同步切回「打开小窗」
    crate::platform::refresh_tray_menu(&app);
    let win = match app.get_webview_window("overlay") {
        Some(w) => w,
        None => WebviewWindowBuilder::new(&app, "overlay", WebviewUrl::App("index.html".into()))
            .title("框选截屏")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .focused(true)
            .build()
            .map_err(|e| format!("创建覆盖层窗口失败: {}", e))?,
    };
    win.set_position(Position::Physical(PhysicalPosition::new(mx, my)))
        .map_err(|e| format!("定位覆盖层失败: {}", e))?;
    win.set_size(Size::Physical(PhysicalSize::new(w, h)))
        .map_err(|e| format!("设置覆盖层尺寸失败: {}", e))?;
    win.show().map_err(|e| format!("显示覆盖层失败: {}", e))?;
    let _ = win.set_focus();
    let _ = app.emit_to("overlay", "overlay-show", payload.clone());
    Ok(payload)
}

/// overlay 加载完成后主动拉取当前冻结画面（窗口复用/热重载时可靠）
#[tauri::command]
pub fn overlay_payload(state: State<'_, OverlayState>) -> Result<OverlayPayload, String> {
    let guard = state.0.lock().map_err(|_| "覆盖层状态异常".to_string())?;
    guard
        .as_ref()
        .map(|f| f.payload())
        .ok_or_else(|| "没有待截取的画面".to_string())
}

/// 从冻结原图按物理像素裁剪，返回 PNG data URL（不落盘，交给主窗口画布）
#[tauri::command]
pub fn crop_frozen(
    state: State<'_, OverlayState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<String, String> {
    let guard = state.0.lock().map_err(|_| "覆盖层状态异常".to_string())?;
    let frozen = guard.as_ref().ok_or_else(|| "没有待截取的画面".to_string())?;
    if width == 0 || height == 0 {
        return Err("选区宽高不能为 0".into());
    }
    let x = x.min(frozen.width.saturating_sub(1));
    let y = y.min(frozen.height.saturating_sub(1));
    let w = width.min(frozen.width - x);
    let h = height.min(frozen.height - y);
    let cropped = image::imageops::crop_imm(&frozen.image, x, y, w, h).to_image();
    let mut buf = Cursor::new(Vec::new());
    cropped
        .write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("编码选区 PNG 失败: {}", e))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    ))
}

/// 取消/完成选择后隐藏覆盖层，并释放冻结大图内存
#[tauri::command]
pub fn close_overlay(app: AppHandle, state: State<'_, OverlayState>) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
    }
    if let Ok(mut g) = state.0.lock() {
        *g = None;
    }
    Ok(())
}

/// 仅供测试/冒烟：读取当前冻结画面尺寸
#[tauri::command]
pub fn overlay_status(state: State<'_, OverlayState>) -> Result<Option<(u32, u32)>, String> {
    let guard = state.0.lock().map_err(|_| "覆盖层状态异常".to_string())?;
    Ok(guard.as_ref().map(|f| (f.width, f.height)))
}
