// 真实透明覆盖层选区：冻结光标所在显示器画面 → 全屏置顶 overlay 窗口 → 框选 → 直接从冻结原图裁剪
// 不二次截屏，避免覆盖层/主窗口被截进去、避免 DPI 二次换算误差
use base64::Engine;
use serde::Serialize;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

/// 覆盖层看门狗：每次打开记一代号，前端冻结图上屏后调 overlay_ready 确认；
/// 4 秒内没确认（图没上屏/前端卡死/事件丢失）就自动关覆盖层恢复主窗，
/// 绝不让全屏置顶窗把用户困住（Alt+Tab 都切不走）。
static OVERLAY_GEN: AtomicU64 = AtomicU64::new(0);
static OVERLAY_ACK: AtomicBool = AtomicBool::new(true);

/// 前端冻结图已上屏确认，停掉看门狗
#[tauri::command]
pub fn overlay_ready() {
    OVERLAY_ACK.store(true, Ordering::SeqCst);
}

/// 覆盖层失败统一恢复：关覆盖层、清冻结图、恢复主窗、提示用户
fn restore_after_failure(app: &AppHandle, msg: &str) {
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    OVERLAY_ACK.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.close();
    }
    if let Ok(mut g) = app.state::<OverlayState>().0.lock() {
        *g = None;
    }
    let _ = app.emit_to("overlay", "overlay-clear", ());
    // 低内存流程：失败不建主窗，回小窗并提示
    crate::aux_windows::show_record_bar_if_recording(app);
    crate::platform::emit_action(app, "tray-toast", msg.to_string());
}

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

/// 打开覆盖层：先抓冻结图成功才显示覆盖层；任何一步失败都恢复主窗并报错，
/// 不出覆盖层、也不把自身窗口藏没让用户找不到程序。
#[tauri::command]
pub async fn open_overlay(
    app: AppHandle,
    state: State<'_, OverlayState>,
    mode: Option<String>,
) -> Result<OverlayPayload, String> {
    match open_overlay_inner(&app, &state, mode).await {
        Ok(p) => Ok(p),
        Err(e) => {
            restore_after_failure(&app, &format!("截屏准备失败，已取消（{}）", e));
            Err(e)
        }
    }
}

/// 必须 async：Windows 上在同步 command 里调用 WebviewWindowBuilder::build() 会死锁主线程（Tauri v2 已知问题）。
async fn open_overlay_inner(
    app: &AppHandle,
    state: &State<'_, OverlayState>,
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
    // 重影根因（第4项）：旧流程先抓屏、后藏小窗，且主窗只靠前端 hide()+180ms，
    // DWM 未合成完 / DXGI 吐缓存帧时，冻结图里带着主窗/小窗的残影，覆盖层
    // 再把这张图铺满全屏，看起来就是中央背景有截图重影。这里与整屏截取
    // 同口径：先藏全部自身窗口（含旧覆盖层、录屏悬浮条）→ 轮询确认不可见
    // → 等合成落定 → 丢弃第一帧 → 再抓正式冻结帧。
    for label in ["overlay", "main", "tray", "countdown", "flash", "recordbar", "regionframe"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
    crate::platform::refresh_tray_menu(app);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(600);
    loop {
        let any_visible = ["overlay", "main", "tray", "countdown", "flash", "recordbar", "regionframe"]
            .iter()
            .any(|label| {
                app.get_webview_window(label)
                    .and_then(|w| w.is_visible().ok())
                    .unwrap_or(false)
            });
        if !any_visible || std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::thread::sleep(std::time::Duration::from_millis(220));
    let _ = monitor.capture_image();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let img = match monitor.capture_image() {
        Ok(img) => img,
        Err(e) => {
            crate::aux_windows::show_record_bar_if_recording(app);
            return Err(format!("截取显示器画面失败: {}", e));
        }
    };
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

    let win = match app.get_webview_window("overlay") {
        Some(w) => w,
        None => WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("index.html".into()))
            .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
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
    // 先发新冻结图再显示：前端收到后立刻换新图上屏，不闪上一张截图；
    // 显示后再发一次防事件丢失（前端按指纹去重，不会重置选区）
    let gen = OVERLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    OVERLAY_ACK.store(false, Ordering::SeqCst);
    let _ = app.emit_to("overlay", "overlay-show", payload.clone());
    win.show().map_err(|e| format!("显示覆盖层失败: {}", e))?;
    let _ = win.set_focus();
    let _ = app.emit_to("overlay", "overlay-show", payload.clone());
    // 看门狗：4 秒内前端没确认冻结图上屏，自动关覆盖层恢复主窗
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(4000));
        if OVERLAY_GEN.load(Ordering::SeqCst) == gen && !OVERLAY_ACK.load(Ordering::SeqCst) {
            let visible = app2
                .get_webview_window("overlay")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if visible {
                restore_after_failure(&app2, "截屏准备失败，已取消");
            }
        }
    });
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

/// 取消/完成选择后销毁覆盖层（内存优化：不常驻，下次框选重建；
/// 前端挂载时经 overlay_payload 拉冻结图，不依赖旧窗口状态），并释放冻结大图内存
#[tauri::command]
pub fn close_overlay(app: AppHandle, state: State<'_, OverlayState>) -> Result<(), String> {
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    OVERLAY_ACK.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.close();
    }
    if let Ok(mut g) = state.0.lock() {
        *g = None;
    }
    // 通知前端清掉冻结图/标注，下次打开不闪旧截图；录屏中则恢复悬浮条
    let _ = app.emit_to("overlay", "overlay-clear", ());
    crate::aux_windows::show_record_bar_if_recording(&app);
    Ok(())
}

/// 仅供测试/冒烟：读取当前冻结画面尺寸
#[tauri::command]
pub fn overlay_status(state: State<'_, OverlayState>) -> Result<Option<(u32, u32)>, String> {
    let guard = state.0.lock().map_err(|_| "覆盖层状态异常".to_string())?;
    Ok(guard.as_ref().map(|f| (f.width, f.height)))
}
