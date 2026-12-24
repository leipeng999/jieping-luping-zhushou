// 辅助小窗：延时截图倒计时（置顶透明 240×240）与截图白闪
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Position, Size, WebviewUrl,
    WebviewWindowBuilder,
};

pub struct CountdownState(pub Mutex<Option<Arc<AtomicBool>>>);

fn primary_monitor_bounds() -> (i32, i32, u32, u32, f64) {
    if let Ok(ms) = xcap::Monitor::all() {
        if let Some(m) = ms
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or_else(|| ms.first())
        {
            return (
                m.x().unwrap_or(0),
                m.y().unwrap_or(0),
                m.width().unwrap_or(1920),
                m.height().unwrap_or(1080),
                m.scale_factor().unwrap_or(1.0) as f64,
            );
        }
    }
    (0, 0, 1920, 1080, 1.0)
}

fn ensure_aux_window(app: &AppHandle, label: &str, title: &str) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window(label) {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title(title)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .inner_size(240.0, 240.0)
        .build()
        .map_err(|e| format!("创建辅助窗口 {label} 失败: {e}"))
}

/// 打开倒计时浮窗：每秒向前端发 `countdown-tick`（剩余秒数），到 0 先隐藏窗口、等 150ms 再向主窗发 `countdown-fire`
///
/// 必须 async：Windows 上在同步 command 里调用 WebviewWindowBuilder::build() 会死锁主线程（Tauri v2 已知问题）。
#[tauri::command]
pub async fn open_countdown(app: AppHandle, state: tauri::State<'_, CountdownState>, seconds: u32) -> Result<(), String> {
    let secs = seconds.clamp(1, 60);
    // 取消上一次未结束的倒计时
    if let Ok(mut g) = state.0.lock() {
        if let Some(prev) = g.take() {
            prev.store(true, Ordering::SeqCst);
        }
    }
    let win = ensure_aux_window(&app, "countdown", "延时截图")?;
    let (mx, my, mw, _mh, sf) = primary_monitor_bounds();
    let w_px = 240.0 * sf;
    let x = mx + ((mw as f64 - w_px) / 2.0) as i32;
    let y = my + (84.0 * sf) as i32;
    let _ = win.set_size(Size::Physical(PhysicalSize::new(w_px as u32, w_px as u32)));
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    win.show().map_err(|e| format!("显示倒计时失败: {e}"))?;
    let _ = app.emit_to("countdown", "countdown-start", secs);

    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut g) = state.0.lock() {
        *g = Some(cancel.clone());
    }
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("countdown-timer".into())
        .spawn(move || {
            for rem in (1..=secs).rev() {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                let _ = app2.emit_to("countdown", "countdown-tick", rem);
                std::thread::sleep(Duration::from_secs(1));
            }
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            if let Some(w) = app2.get_webview_window("countdown") {
                // 内存优化：用完销毁而非隐藏，下次延时截图重建
                let _ = w.close();
            }
            // 等窗口真正消失再抓屏，避免把倒计时窗截进图
            std::thread::sleep(Duration::from_millis(160));
            if !cancel.load(Ordering::SeqCst) {
                crate::platform::emit_action(&app2, "countdown-fire", secs);
            }
        })
        .ok();
    Ok(())
}

#[tauri::command]
pub fn cancel_countdown(app: AppHandle, state: tauri::State<'_, CountdownState>) -> Result<(), String> {
    if let Ok(mut g) = state.0.lock() {
        if let Some(c) = g.take() {
            c.store(true, Ordering::SeqCst);
        }
    }
    if let Some(w) = app.get_webview_window("countdown") {
        let _ = w.close();
    }
    crate::platform::emit_action(&app, "countdown-cancelled", ());
    Ok(())
}

/// 截图白闪：全屏透明置顶白窗，约 200ms 后自动隐藏（在抓屏之后调用，不会截进图里）
///
/// 必须 async：Windows 上在同步 command 里调用 WebviewWindowBuilder::build() 会死锁主线程（Tauri v2 已知问题）。
#[tauri::command]
pub async fn trigger_flash(app: AppHandle) -> Result<(), String> {
    let win = ensure_aux_window(&app, "flash", "截图闪光")?;
    let (mx, my, mw, mh, _sf) = primary_monitor_bounds();
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(mx, my)));
    let _ = win.set_size(Size::Physical(PhysicalSize::new(mw, mh)));
    let _ = win.set_ignore_cursor_events(true);
    win.show().map_err(|e| format!("显示闪光窗失败: {e}"))?;
    let _ = app.emit_to("flash", "flash-ping", ());
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(230));
        if let Some(w) = app2.get_webview_window("flash") {
            // 内存优化：白闪用完销毁，不常驻
            let _ = w.close();
        }
    });
    Ok(())
}

#[tauri::command]
pub fn close_flash(app: AppHandle) {
    if let Some(w) = app.get_webview_window("flash") {
        let _ = w.close();
    }
}

// ===== 录屏控制悬浮条（第7项）=====
// 独立小窗 label="recordbar"：置顶、半透明（前端样式）、可拖动、skip_taskbar。
// 内容保护按设置「防截屏保护」开关（默认开）：开=录屏成品不带悬浮条，
// 但远程桌面看不见/黑框；关=远程能看见，录屏会把悬浮条录进去。远程用时关。
// 位置只在首次显示时放主屏底部居中；之后复用窗口，用户拖到哪就留在哪。

/// 区域录屏的物理矩形（绝对坐标）+ 所在显示器边界，区域框定位与
/// 悬浮条对齐区域上边共用。坐标口径与 recording::phys_region 一致。
#[derive(Debug, Clone, Copy)]
pub struct RegionFrameRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub monitor_width: u32,
    pub monitor_height: u32,
}

fn ensure_record_bar_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("recordbar") {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, "recordbar", WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title("录屏控制")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .content_protected(crate::settings::content_protection_enabled())
        .inner_size(124.0, 42.0)
        .build()
        .map_err(|e| format!("创建录屏悬浮条失败: {e}"))
}

/// 显示悬浮条（不存在则创建）。只能在非主线程调用（start_recording 是
/// async command，在线程池执行；同步 command/托盘菜单里 build 会死锁，
/// 那些路径只用下面的 hide / show_if_recording，不创建窗口）。
pub fn show_record_bar(app: &AppHandle, region: Option<RegionFrameRect>) -> Result<(), String> {
    let existed = app.get_webview_window("recordbar").is_some();
    let win = ensure_record_bar_window(app)?;
    let _ = win.set_size(Size::Logical(LogicalSize::new(124.0, 42.0)));
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    if let Some(r) = region {
        // 区域录屏：悬浮条（时长/暂停/停止）对齐到区域上边外侧居中，
        // 与区域框成一套；上边没地方就贴区域内上沿。之后用户可拖走。
        let sf = if r.scale > 0.0 { r.scale } else { 1.0 };
        let bar_w = (124.0 * sf).round() as i32;
        let bar_h = (42.0 * sf).round() as i32;
        let gap = (10.0 * sf).round() as i32;
        let mut x = r.x + (r.width as i32 - bar_w) / 2;
        x = x.clamp(r.monitor_x, (r.monitor_x + r.monitor_width as i32 - bar_w).max(r.monitor_x));
        let mut y = r.y - bar_h - gap;
        if y < r.monitor_y {
            y = r.y + gap;
        }
        y = y.clamp(r.monitor_y, (r.monitor_y + r.monitor_height as i32 - bar_h).max(r.monitor_y));
        let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    } else if !existed {
        // 全屏录屏：首次显示放主屏底部居中；已存在窗口保留用户拖过的位置
        let (mx, my, mw, mh, sf) = primary_monitor_bounds();
        let w_px = 124.0 * sf;
        let x = mx + ((mw as f64 - w_px) / 2.0) as i32;
        let y = my + mh as i32 - (42.0 * sf) as i32 - (76.0 * sf) as i32;
        let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    }
    // 按开关显式套保护：复用旧窗时也与当前开关一致
    let _ = win.set_content_protected(crate::settings::content_protection_enabled());
    win.show().map_err(|e| format!("显示录屏悬浮条失败: {e}"))?;
    let _ = app.emit_to("recordbar", "recording-bar-show", ());
    Ok(())
}

/// 收起悬浮条（停止/异常时调用）：内存优化改为真销毁，下次录屏重建。
/// 截屏时临时藏起走 hide_own_windows 的 hide()，不经这里，恢复逻辑不受影响。
pub fn hide_record_bar(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("recordbar") {
        let _ = w.close();
    }
    // 区域框与悬浮条同生共死：所有停止/异常路径都经这里收条，框一并消失
    hide_region_frame(app);
}

/// 截屏等流程临时藏起悬浮条后恢复：仅当仍在录屏且窗口已存在时显示，
/// 绝不在这里创建窗口（调用方有同步 command，build 会死锁主线程）。
pub fn show_record_bar_if_recording(app: &AppHandle) {
    if !crate::recording::is_recording(app) {
        return;
    }
    if let Some(w) = app.get_webview_window("recordbar") {
        let _ = w.set_skip_taskbar(true);
        let _ = w.set_always_on_top(true);
        let _ = w.set_content_protected(crate::settings::content_protection_enabled());
        let _ = w.show();
        let _ = app.emit_to("recordbar", "recording-bar-show", ());
    }
    // 截屏流程临时藏起的区域框一并恢复（只恢复已存在的窗，不创建）
    if crate::recording::active_region_frame(app).is_some() {
        if let Some(w) = app.get_webview_window("regionframe") {
            let _ = w.set_skip_taskbar(true);
            let _ = w.set_always_on_top(true);
            let _ = w.set_content_protected(true);
            let _ = w.set_ignore_cursor_events(true);
            let _ = w.show();
            let _ = app.emit_to("regionframe", "region-frame-show", ());
        }
    }
}

// ===== 区域录屏边框框 =====
// 独立小窗 label="regionframe"：透明置顶、鼠标穿透、skip_taskbar，只画
// 红框+四角标+状态小牌（录制中红框、暂停橙黄虚线框，见 RegionFrame.vue）。
// 内容保护强制开（不跟设置开关）：框绝不能录进视频；代价是远程桌面看不见框。
// 窗口按录制区域外扩 6 逻辑像素，边框画在区域外沿，不遮挡录制内容边缘。
// 控制复用录屏悬浮条（对齐区域上边），本窗纯穿透不放按钮。

fn ensure_region_frame_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("regionframe") {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, "regionframe", WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title("区域录屏范围")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .content_protected(true)
        .inner_size(200.0, 120.0)
        .build()
        .map_err(|e| format!("创建区域录屏框失败: {e}"))
}

/// 显示区域框（不存在则创建）。只能在非主线程调用（start_recording 是
/// async command；同步路径只用 hide / show_record_bar_if_recording 恢复）。
pub fn show_region_frame(app: &AppHandle, r: RegionFrameRect) -> Result<(), String> {
    let win = ensure_region_frame_window(app)?;
    let sf = if r.scale > 0.0 { r.scale } else { 1.0 };
    // 外扩 6 逻辑像素：前端边框占外侧 3~6px，内沿贴录制区域边缘。
    // 区域贴显示器边缘时框会伸出屏外被系统裁掉一截，坐标仍严丝合缝，
    // 不钳制位置（钳了框就对不上实际录制区域）。
    let pad = (6.0 * sf).round() as i32;
    let _ = win.set_size(Size::Physical(PhysicalSize::new(
        r.width + (pad * 2) as u32,
        r.height + (pad * 2) as u32,
    )));
    let _ = win.set_position(Position::Physical(PhysicalPosition::new(r.x - pad, r.y - pad)));
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    let _ = win.set_content_protected(true);
    let _ = win.set_ignore_cursor_events(true);
    win.show().map_err(|e| format!("显示区域录屏框失败: {e}"))?;
    let _ = app.emit_to("regionframe", "region-frame-show", ());
    Ok(())
}

/// 收起区域框（停止/异常/全屏录屏时调用）：真销毁，下次区域录屏重建。
pub fn hide_region_frame(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("regionframe") {
        let _ = w.close();
    }
}

// ===== 长截图控制悬浮条 =====
// 独立小窗 label="longbar"：置顶、半透明（前端样式）、可拖动、skip_taskbar。
// 内容保护按设置「防截屏保护」开关（默认开）：开=抓帧不带悬浮条，但远程
// 看不见/黑框；关=远程能看见，长截图抓帧可能把悬浮条截进去（悬浮条在底部居中， 
// 一般不在滚动区域内）。状态存后端供悬浮条轮询（窗口刚建可能错过事件），
// update 时另发 long-bar-state 事件即时刷新。按钮动作由悬浮条前端 emit 给主窗处理。

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LongBarStatus {
    pub count: u32,
    pub total: u32,
    pub paused: bool,
    /// 当前滚动方向：up / down / left / right
    pub direction: String,
    pub message: String,
    /// 当前拼好高度 px（前端实测回填，控制条显示）
    pub height: u32,
}

impl Default for LongBarStatus {
    fn default() -> Self {
        Self { count: 0, total: 0, paused: false, direction: "down".into(), message: String::new(), height: 0 }
    }
}

pub struct LongBarState(pub Mutex<LongBarStatus>);

fn ensure_long_bar_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("longbar") {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, "longbar", WebviewUrl::App("index.html".into()))
        .additional_browser_args(crate::platform::WEBVIEW_BROWSER_ARGS)
        .title("长截图控制")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .content_protected(crate::settings::content_protection_enabled())
        .inner_size(780.0, 48.0)
        .build()
        .map_err(|e| format!("创建长截图悬浮条失败: {e}"))
}

fn set_long_bar_state(
    state: &tauri::State<'_, LongBarState>,
    count: u32,
    total: u32,
    paused: bool,
    direction: String,
    message: String,
    height: Option<u32>,
) -> LongBarStatus {
    let st = LongBarStatus { count, total, paused, direction, message, height: height.unwrap_or(0) };
    if let Ok(mut g) = state.0.lock() {
        *g = st.clone();
    }
    st
}

/// 显示长截图悬浮条（不存在则创建）。必须 async：同步 command 里 build 会死锁主线程。
#[tauri::command]
pub async fn show_long_bar(
    app: AppHandle,
    state: tauri::State<'_, LongBarState>,
    count: u32,
    total: u32,
    paused: bool,
    direction: String,
    message: String,
    height: Option<u32>,
) -> Result<(), String> {
    let st = set_long_bar_state(&state, count, total, paused, direction, message, height);
    let existed = app.get_webview_window("longbar").is_some();
    let win = ensure_long_bar_window(&app)?;
    let _ = win.set_size(Size::Logical(LogicalSize::new(780.0, 48.0)));
    let _ = win.set_content_protected(crate::settings::content_protection_enabled());
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    if !existed {
        // 首次显示放主屏底部居中；之后复用窗口，用户拖到哪就留在哪
        let (mx, my, mw, mh, sf) = primary_monitor_bounds();
        let w_px = 780.0 * sf;
        let x = mx + ((mw as f64 - w_px) / 2.0) as i32;
        let y = my + mh as i32 - (42.0 * sf) as i32 - (76.0 * sf) as i32;
        let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    }
    win.show().map_err(|e| format!("显示长截图悬浮条失败: {e}"))?;
    let _ = app.emit_to("longbar", "long-bar-state", st);
    Ok(())
}

/// 更新悬浮条状态（已抓屏数/暂停/方向/提示），不创建窗口
#[tauri::command]
pub fn update_long_bar(
    app: AppHandle,
    state: tauri::State<'_, LongBarState>,
    count: u32,
    total: u32,
    paused: bool,
    direction: String,
    message: String,
    height: Option<u32>,
) {
    let st = set_long_bar_state(&state, count, total, paused, direction, message, height);
    let _ = app.emit_to("longbar", "long-bar-state", st);
}

#[tauri::command]
pub fn hide_long_bar(app: AppHandle) {
    // 内存优化：长截图结束真销毁悬浮条，下次重建（状态在后端 LongBarState）
    if let Some(w) = app.get_webview_window("longbar") {
        let _ = w.close();
    }
}

#[tauri::command]
pub fn long_bar_status(state: tauri::State<'_, LongBarState>) -> LongBarStatus {
    state.0.lock().map(|g| g.clone()).unwrap_or_default()
}
