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
                let _ = w.hide();
            }
            // 等窗口真正隐藏再抓屏，避免把倒计时窗截进图
            std::thread::sleep(Duration::from_millis(160));
            if !cancel.load(Ordering::SeqCst) {
                let _ = app2.emit_to("main", "countdown-fire", secs);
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
        let _ = w.hide();
    }
    let _ = app.emit_to("main", "countdown-cancelled", ());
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
            let _ = w.hide();
        }
    });
    Ok(())
}

#[tauri::command]
pub fn close_flash(app: AppHandle) {
    if let Some(w) = app.get_webview_window("flash") {
        let _ = w.hide();
    }
}

// ===== 录屏控制悬浮条（第7项）=====
// 独立小窗 label="recordbar"：置顶、半透明（前端样式）、可拖动、skip_taskbar。
// 内容保护按设置「防截屏保护」开关（默认开）：开=录屏成品不带悬浮条，
// 但远程桌面看不见/黑框；关=远程能看见，录屏会把悬浮条录进去。远程用时关。
// 位置只在首次显示时放主屏底部居中；之后复用窗口，用户拖到哪就留在哪。

fn ensure_record_bar_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("recordbar") {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, "recordbar", WebviewUrl::App("index.html".into()))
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
pub fn show_record_bar(app: &AppHandle) -> Result<(), String> {
    let existed = app.get_webview_window("recordbar").is_some();
    let win = ensure_record_bar_window(app)?;
    let _ = win.set_size(Size::Logical(LogicalSize::new(124.0, 42.0)));
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    if !existed || !win.is_visible().unwrap_or(false) {
        // 首次/重新显示时若用户没拖过（窗口刚建）才定位；已存在且被藏起
        // 的窗口保留原位置，所以只在新建时设位置。
        if !existed {
            let (mx, my, mw, mh, sf) = primary_monitor_bounds();
            let w_px = 124.0 * sf;
            let x = mx + ((mw as f64 - w_px) / 2.0) as i32;
            let y = my + mh as i32 - (42.0 * sf) as i32 - (76.0 * sf) as i32;
            let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
        }
    }
    // 按开关显式套保护：复用旧窗时也与当前开关一致
    let _ = win.set_content_protected(crate::settings::content_protection_enabled());
    win.show().map_err(|e| format!("显示录屏悬浮条失败: {e}"))?;
    let _ = app.emit_to("recordbar", "recording-bar-show", ());
    Ok(())
}

/// 隐藏悬浮条（停止/异常收起；窗口不存在时无事发生）
pub fn hide_record_bar(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("recordbar") {
        let _ = w.hide();
    }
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
}

impl Default for LongBarStatus {
    fn default() -> Self {
        Self { count: 0, total: 0, paused: false, direction: "down".into(), message: String::new() }
    }
}

pub struct LongBarState(pub Mutex<LongBarStatus>);

fn ensure_long_bar_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window("longbar") {
        return Ok(w);
    }
    WebviewWindowBuilder::new(app, "longbar", WebviewUrl::App("index.html".into()))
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
        .inner_size(560.0, 48.0)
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
) -> LongBarStatus {
    let st = LongBarStatus { count, total, paused, direction, message };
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
) -> Result<(), String> {
    let st = set_long_bar_state(&state, count, total, paused, direction, message);
    let existed = app.get_webview_window("longbar").is_some();
    let win = ensure_long_bar_window(&app)?;
    let _ = win.set_size(Size::Logical(LogicalSize::new(560.0, 48.0)));
    let _ = win.set_content_protected(crate::settings::content_protection_enabled());
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    if !existed {
        // 首次显示放主屏底部居中；之后复用窗口，用户拖到哪就留在哪
        let (mx, my, mw, mh, sf) = primary_monitor_bounds();
        let w_px = 560.0 * sf;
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
) {
    let st = set_long_bar_state(&state, count, total, paused, direction, message);
    let _ = app.emit_to("longbar", "long-bar-state", st);
}

#[tauri::command]
pub fn hide_long_bar(app: AppHandle) {
    if let Some(w) = app.get_webview_window("longbar") {
        let _ = w.hide();
    }
}

#[tauri::command]
pub fn long_bar_status(state: tauri::State<'_, LongBarState>) -> LongBarStatus {
    state.0.lock().map(|g| g.clone()).unwrap_or_default()
}
