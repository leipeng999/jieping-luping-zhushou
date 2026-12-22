// 辅助小窗：延时截图倒计时（置顶透明 240×240）与截图白闪
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size, WebviewUrl,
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
