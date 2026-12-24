// 系统托盘 + 全局热键（多槽位：框选 / 整屏 / 延时 / 取字 / 录屏开关 / 打标记 / 长截图 / 固定区域预设）
// - 托盘：左键显示主窗口，菜单含「显示主窗口 / 打开或关闭小窗 / 截屏 / 固定区域预设 / 延时截图 / 开始或停止录屏 / 打标记 / 退出」
//   录屏两项按后端 RecordingState 真实状态动态显示，开始/停止后由 recording 模块刷新菜单
// - 热键：配置存 config.json（shortcuts + regionPresets），冲突/占用时明确报错并回滚
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use tauri::{
    menu::{IsMenuItem, Menu, MenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Wry,
};

/// 全软件所有 WebView 窗口共用的浏览器参数，必须一字不差。
/// WebView2 同一数据目录下，第一个窗口定下环境参数，后建窗口参数不一致
/// 直接报 0x8007139F（组或资源的状态不是执行请求操作的正确状态）。
/// 低内存流程小窗先建、主窗后建，曾因此打不开主窗（2026-12-24 真机）。
/// 新增任何窗口都必须带上这一串（已含 wry 默认三项 disable-features）。
pub const WEBVIEW_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,BackForwardCache,CalculateNativeWinOcclusion --enable-low-end-device-mode --disable-background-networking --disable-component-update --js-flags=--max-old-space-size=384";

static HOTKEY_OK: AtomicBool = AtomicBool::new(false);
static HOTKEY_TID: AtomicU32 = AtomicU32::new(0);
static HOTKEY_TEXT: Mutex<String> = Mutex::new(String::new());
static HOTKEY_MSG: Mutex<String> = Mutex::new(String::new());
static HOTKEY_PENDING: Mutex<Option<Option<Vec<(String, String)>>>> = Mutex::new(None);
type ReregisterSender = mpsc::Sender<Result<Vec<ActionHotkeyInfo>, String>>;
static HOTKEY_REPLY: Mutex<Option<ReregisterSender>> = Mutex::new(None);
static HOTKEY_CMD_LOCK: Mutex<()> = Mutex::new(());
static ACTION_STATUS: Mutex<Vec<ActionHotkeyInfo>> = Mutex::new(Vec::new());
// 低内存流程：主窗不存在时的待办意图队列（小窗/托盘动作先排队，主窗建好后自己取）
static MAIN_INTENTS: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());
// 程序主动关主窗时放行 CloseRequested（用户点 X 则先通知前端存草稿）
static ALLOW_MAIN_CLOSE: AtomicBool = AtomicBool::new(false);
// 小窗关闭看门狗代次：close_tray 记一代，show_tray 推进一代作废看门狗，
// 防关后 800ms 内用户又打开、看门狗误杀新建的同 label 窗口
static TRAY_CLOSE_GEN: AtomicU64 = AtomicU64::new(0);

#[tauri::command(async)]
pub fn queue_main_intent(intent: serde_json::Value) {
    if let Ok(mut g) = MAIN_INTENTS.lock() {
        g.push(intent);
        if g.len() > 20 { let excess = g.len() - 20; g.drain(0..excess); }
    }
}
#[tauri::command(async)]
pub fn take_main_intents() -> Vec<serde_json::Value> {
    MAIN_INTENTS.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
}
#[tauri::command(async)]
pub fn main_window_exists(app: AppHandle) -> bool {
    app.get_webview_window("main").is_some()
}
pub fn allow_main_close() -> bool {
    ALLOW_MAIN_CLOSE.swap(false, Ordering::SeqCst)
}
/// 关主窗真销毁：mode="tray" 回小窗；mode="icon" 主窗小窗都收只留托盘图标
#[tauri::command(async)]
pub fn close_main_window(app: AppHandle, mode: String) {
    ALLOW_MAIN_CLOSE.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        // 先藏后关：销毁 WebView 慢，先让主窗从屏幕消失，体感秒关
        let _ = w.hide();
        let _ = w.close();
    }
    if mode == "icon" {
        let _ = close_tray(app.clone());
    } else {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = show_tray(app2, Some(true)).await;
        });
    }
    refresh_tray_menu(&app);
}
fn editor_draft_path() -> std::path::PathBuf {
    crate::app_info::root_dir().join("editor-draft.json")
}
/// 未保存标注草稿存盘（主窗销毁前前端写入，下次建主窗读回；损坏降级为空）
#[tauri::command(async)]
pub fn save_editor_draft(draft: String) -> Result<(), String> {
    let path = editor_draft_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, draft).map_err(|e| e.to_string())
}
#[tauri::command(async)]
pub fn load_editor_draft() -> String {
    std::fs::read_to_string(editor_draft_path()).unwrap_or_default()
}
/// 动作事件广播：主窗在时主窗处理，主窗不在时常驻小窗处理；
/// 两个都不在（只剩托盘图标）先静默建小窗，等它挂载好再发，不丢动作。
pub fn emit_action<T: Serialize + Clone + Send + 'static>(app: &AppHandle, event: &str, payload: T) {
    let has_main = app.get_webview_window("main").is_some();
    let has_tray = app.get_webview_window("tray").is_some();
    if has_main || has_tray {
        let _ = app.emit(event, payload);
        return;
    }
    let app2 = app.clone();
    let event = event.to_string();
    tauri::async_runtime::spawn(async move {
        let _ = show_tray(app2.clone(), Some(false)).await;
        tokio_sleep_ms(700).await;
        let _ = app2.emit(&event, payload);
    });
}
async fn tokio_sleep_ms(ms: u64) {
    // 不引新依赖：用 std 线程睡眠包一层（只在无窗冷启动路径用）
    let _ = tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }).await;
}

const HOTKEY_ID: i32 = 0x5A01;
const MSG_REREGISTER: u32 = 0x8001;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyInfo {
    /// 当前生效（或尝试设置）的快捷键文本，如 "Alt+A"
    pub hotkey: String,
    /// 是否真注册成功
    pub registered: bool,
    /// 说明（冲突/错误提示）
    pub message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ActionHotkeyInfo {
    /// overlay | fullShot | delayShot | directOcr | recordToggle | recordMark | longShot | pinClipboard | region:<id>
    pub action: String,
    pub hotkey: String,
    pub registered: bool,
    pub message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GlobalHotkeyAction {
    pub action: String,
    pub hotkey: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RegionCaptured {
    pub id: String,
    pub name: String,
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

/// 全局热键是否注册成功（供前端显示真实状态，不伪造）
#[tauri::command]
pub fn get_hotkey_status() -> bool {
    HOTKEY_OK.load(Ordering::SeqCst)
}

/// 返回当前热键配置 + 真实注册状态
#[tauri::command]
pub fn get_hotkey_info() -> HotkeyInfo {
    HotkeyInfo {
        hotkey: HOTKEY_TEXT.lock().map(|s| s.clone()).unwrap_or_else(|_| "Alt+A".into()),
        registered: HOTKEY_OK.load(Ordering::SeqCst),
        message: HOTKEY_MSG.lock().map(|s| s.clone()).unwrap_or_default(),
    }
}

#[tauri::command]
pub fn get_action_hotkeys() -> Vec<ActionHotkeyInfo> {
    let status = ACTION_STATUS.lock().map(|s| s.clone()).unwrap_or_default();
    if !status.is_empty() {
        return status;
    }
    let s = crate::settings::get_settings_in(&crate::app_info::config_path());
    slot_defs_from_settings(&s)
        .into_iter()
        .map(|(action, hotkey)| ActionHotkeyInfo {
            action,
            hotkey,
            registered: false,
            message: "热键监听线程尚未就绪".into(),
        })
        .collect()
}

/// 解析快捷键文本："Ctrl+Alt+S" / "Alt+A" / "Ctrl+Shift+F1"
/// 返回 (Win32 修饰键位, 虚拟键码, 规范文本)
pub fn parse_hotkey(input: &str) -> Result<(u32, u32, String), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("快捷键不能为空".into());
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut vk: Option<u32> = None;
    let mut key_name = String::new();
    for raw in trimmed.split('+') {
        let t = raw.trim();
        if t.is_empty() {
            return Err("快捷键格式错误（例如 Alt+A、Ctrl+Alt+S）".into());
        }
        let up = t.to_ascii_uppercase();
        match up.as_str() {
            "CTRL" | "CONTROL" => ctrl = true,
            "ALT" => alt = true,
            "SHIFT" => shift = true,
            "WIN" | "META" | "SUPER" | "CMD" => win = true,
            _ => {
                if vk.is_some() {
                    return Err("快捷键只能包含一个主键（例如 Ctrl+Alt+S）".into());
                }
                let v = if up.len() == 1 {
                    let c = up.chars().next().unwrap();
                    if c.is_ascii_alphanumeric() {
                        Some(c as u32)
                    } else {
                        None
                    }
                } else if let Some(n) = up.strip_prefix('F').and_then(|s| s.parse::<u32>().ok()) {
                    if (1..=12).contains(&n) {
                        Some(0x70 + n - 1)
                    } else {
                        None
                    }
                } else if up == "SPACE" {
                    Some(0x20)
                } else if up == "ESC" || up == "ESCAPE" {
                    Some(0x1B)
                } else if up == "ENTER" {
                    Some(0x0D)
                } else {
                    None
                };
                match v {
                    Some(code) => {
                        vk = Some(code);
                        key_name = up;
                    }
                    None => return Err(format!("不支持的按键：{}", t)),
                }
            }
        }
    }
    let code = vk.ok_or_else(|| "快捷键缺少主键（例如 Alt+A）".to_string())?;
    let mut mods = 0u32;
    let mut parts: Vec<&str> = Vec::new();
    if ctrl {
        mods |= 0x0002; // MOD_CONTROL
        parts.push("Ctrl");
    }
    if alt {
        mods |= 0x0001; // MOD_ALT
        parts.push("Alt");
    }
    if shift {
        mods |= 0x0004; // MOD_SHIFT
        parts.push("Shift");
    }
    if win {
        mods |= 0x0008; // MOD_WIN
        parts.push("Win");
    }
    let is_fkey = (0x70..=0x7B).contains(&code);
    if mods == 0 && !is_fkey {
        return Err("全局热键必须带 Ctrl / Alt / Shift / Win 中的至少一个修饰键".into());
    }
    parts.push(&key_name);
    Ok((mods, code, parts.join("+")))
}

fn config_path() -> std::path::PathBuf {
    crate::app_info::config_path()
}

fn slot_defs_from_settings(s: &crate::settings::AppSettings) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    v.push(("overlay".into(), s.shortcuts.overlay.clone()));
    if !s.shortcuts.delay_shot.trim().is_empty() {
        v.push(("delayShot".into(), s.shortcuts.delay_shot.clone()));
    }
    if !s.shortcuts.direct_ocr.trim().is_empty() {
        v.push(("directOcr".into(), s.shortcuts.direct_ocr.clone()));
    }
    if !s.shortcuts.record_mark.trim().is_empty() {
        v.push(("recordMark".into(), s.shortcuts.record_mark.clone()));
    }
    if !s.shortcuts.full_shot.trim().is_empty() {
        v.push(("fullShot".into(), s.shortcuts.full_shot.clone()));
    }
    if !s.shortcuts.record_toggle.trim().is_empty() {
        v.push(("recordToggle".into(), s.shortcuts.record_toggle.clone()));
    }
    if !s.shortcuts.long_shot.trim().is_empty() {
        v.push(("longShot".into(), s.shortcuts.long_shot.clone()));
    }
    if !s.shortcuts.pin_clipboard.trim().is_empty() {
        v.push(("pinClipboard".into(), s.shortcuts.pin_clipboard.clone()));
    }
    for p in &s.region_presets {
        if !p.hotkey.trim().is_empty() {
            v.push((format!("region:{}", p.id), p.hotkey.clone()));
        }
    }
    v
}

fn load_current_defs() -> Vec<(String, String)> {
    let s = crate::settings::get_settings_in(&config_path());
    slot_defs_from_settings(&s)
}

/// 向热键线程请求按给定 defs 重新注册（None = 读取 config.json 当前设置）
fn request_reregister(defs: Option<Vec<(String, String)>>) -> Result<Vec<ActionHotkeyInfo>, String> {
    let _guard = HOTKEY_CMD_LOCK.lock().map_err(|_| "热键锁异常".to_string())?;
    let tid = HOTKEY_TID.load(Ordering::SeqCst);
    if tid == 0 {
        return Err("热键监听线程尚未就绪".into());
    }
    let (tx, rx) = mpsc::channel::<Result<Vec<ActionHotkeyInfo>, String>>();
    *HOTKEY_PENDING.lock().map_err(|_| "热键状态异常".to_string())? = Some(defs);
    *HOTKEY_REPLY.lock().map_err(|_| "热键状态异常".to_string())? = Some(tx);
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;
        if let Err(e) = PostThreadMessageW(tid, MSG_REREGISTER, WPARAM(0), LPARAM(0)) {
            let _ = HOTKEY_PENDING.lock().map(|mut g| g.take());
            let _ = HOTKEY_REPLY.lock().map(|mut g| g.take());
            return Err(format!("通知热键线程失败: {}", e));
        }
    }
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(r) => r,
        Err(_) => Err("设置热键超时，请重试".into()),
    }
}

/// 保存热键相关设置并重新注册；任一槽位注册失败（被占用等）返回 HOTKEY_ROLLBACK 由调用方回滚
fn apply_settings_with_rollback(
    next: &crate::settings::AppSettings,
    focus_action: &str,
) -> Result<Vec<ActionHotkeyInfo>, String> {
    let patch = serde_json::json!({
        "shortcuts": next.shortcuts,
        "regionPresets": next.region_presets,
    });
    crate::settings::set_settings_in(&config_path(), &patch)?;
    let defs = slot_defs_from_settings(next);
    let statuses = request_reregister(Some(defs))?;
    // 只看本次要设置的槽位：其它槽位早先被占用不该连累这次设置一起回滚
    if statuses.iter().any(|s| s.action == focus_action && !s.registered) {
        return Err("HOTKEY_ROLLBACK".into());
    }
    Ok(statuses)
}

/// 修改全局框选截屏热键（兼容旧命令）：被占用/非法时保留旧快捷键并返回错误
#[tauri::command]
pub fn set_hotkey(hotkey: String) -> Result<HotkeyInfo, String> {
    let (_, _, canon) = parse_hotkey(&hotkey)?;
    let current = crate::settings::get_settings_in(&config_path());
    if canon.eq_ignore_ascii_case(&current.shortcuts.overlay) {
        return Ok(get_hotkey_info());
    }
    let old_patch = serde_json::json!({
        "shortcuts": current.shortcuts,
        "regionPresets": current.region_presets,
    });
    let mut next = current.clone();
    next.shortcuts.overlay = canon.clone();
    crate::settings::validate_settings(&mut next).map_err(|e| e.to_string())?;
    let statuses = match apply_settings_with_rollback(&next, "overlay") {
        Ok(s) => s,
        Err(e) if e == "HOTKEY_ROLLBACK" => {
            // 回滚
            let _ = crate::settings::set_settings_in(&config_path(), &old_patch);
            let _ = request_reregister(Some(slot_defs_from_settings(&current)));
            let msg = HOTKEY_MSG.lock().map(|s| s.clone()).unwrap_or_default();
            return Err(format!(
                "热键 {} 被其他程序占用或不可用，已保留原快捷键 {}（{}）",
                canon, current.shortcuts.overlay, msg
            ));
        }
        Err(e) => return Err(e),
    };
    let _ = statuses;
    refresh_tray_menu_handle(());
    Ok(get_hotkey_info())
}

/// 设置任意热键槽位：action = overlay | fullShot | delayShot | directOcr | recordToggle | recordMark | longShot | region:<id>；hotkey 为空表示清除（overlay 不允许清空）
#[tauri::command]
pub fn set_action_hotkey(action: String, hotkey: String) -> Result<Vec<ActionHotkeyInfo>, String> {
    let current = crate::settings::get_settings_in(&config_path());
    let old_patch = serde_json::json!({
        "shortcuts": current.shortcuts,
        "regionPresets": current.region_presets,
    });
    let mut next = current.clone();
    let canon = if hotkey.trim().is_empty() {
        String::new()
    } else {
        parse_hotkey(&hotkey)?.2
    };
    match action.as_str() {
        "overlay" => {
            if canon.is_empty() {
                return Err("框选截屏热键不能清空（可改为其他组合键）".into());
            }
            next.shortcuts.overlay = canon.clone();
        }
        "delayShot" => next.shortcuts.delay_shot = canon.clone(),
        "directOcr" => next.shortcuts.direct_ocr = canon.clone(),
        "recordMark" => next.shortcuts.record_mark = canon.clone(),
        "fullShot" => next.shortcuts.full_shot = canon.clone(),
        "recordToggle" => next.shortcuts.record_toggle = canon.clone(),
        "longShot" => next.shortcuts.long_shot = canon.clone(),
        "pinClipboard" => next.shortcuts.pin_clipboard = canon.clone(),
        other if other.starts_with("region:") => {
            let id = &other["region:".len()..];
            let p = next
                .region_presets
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| "未找到该固定区域预设".to_string())?;
            p.hotkey = canon.clone();
        }
        _ => return Err("未知的热键动作".into()),
    }
    crate::settings::validate_settings(&mut next).map_err(|e| e.to_string())?;
    match apply_settings_with_rollback(&next, &action) {
        Ok(s) => Ok(s),
        Err(e) if e == "HOTKEY_ROLLBACK" => {
            let _ = crate::settings::set_settings_in(&config_path(), &old_patch);
            let _ = request_reregister(Some(slot_defs_from_settings(&current)));
            let msg = ACTION_STATUS
                .lock()
                .ok()
                .and_then(|v| v.iter().find(|x| x.action == action).map(|x| x.message.clone()))
                .unwrap_or_default();
            Err(format!("热键 {} 注册失败（可能被占用）：{}", canon, msg))
        }
        Err(e) => Err(e),
    }
}

/// 主窗已存在才唤起（录屏停止等后台事件用，不为它新建主窗）
pub fn show_main_if_exists(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        show_main(app);
    }
}

/// 显示/唤起主窗口（供托盘小窗按钮调用）
#[tauri::command(async)]
pub fn show_main_window(app: AppHandle) {
    show_main(&app);
}

/// 小窗（批次托盘 TrayPanel）当前是否可见——托盘菜单文案以此为准
fn tray_panel_visible(app: &AppHandle) -> bool {
    app.get_webview_window("tray")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// 小窗位置持久化：完整小窗位置与悬浮标纵坐标分开记，互不污染。
/// 旧格式 {x,y} 兼容迁移：当作完整小窗位置，iconY 缺省时由完整位置中心推导。
#[derive(Debug, Clone, Default)]
struct TrayPos {
    full_x: Option<i32>,
    full_y: Option<i32>,
    icon_y: Option<i32>,
    monitor_id: Option<String>,
    scale: Option<f64>,
}
fn tray_pos_path() -> std::path::PathBuf {
    crate::app_info::root_dir().join("tray-pos.json")
}
fn load_tray_pos() -> TrayPos {
    let mut p = TrayPos::default();
    let Ok(text) = std::fs::read_to_string(tray_pos_path()) else { return p };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return p };
    let gi = |k: &str| v.get(k).and_then(|x| x.as_i64()).map(|x| x as i32);
    p.full_x = gi("fullX").or_else(|| gi("x"));
    p.full_y = gi("fullY").or_else(|| gi("y"));
    p.icon_y = gi("iconY");
    p.monitor_id = v.get("monitorId").and_then(|x| x.as_str()).map(|x| x.to_string());
    p.scale = v.get("scale").and_then(|x| x.as_f64());
    p
}
fn write_tray_pos(p: &TrayPos) {
    let v = serde_json::json!({
        "fullX": p.full_x, "fullY": p.full_y, "iconY": p.icon_y,
        "monitorId": p.monitor_id, "scale": p.scale,
    });
    let _ = std::fs::write(tray_pos_path(), v.to_string());
}
/// 窗口当前所在显示器（按窗口中心落在哪块屏判，不永远用主屏）：返回 (x,y,宽,高,id)
fn monitor_for_window(pos: tauri::PhysicalPosition<i32>, size: tauri::PhysicalSize<u32>) -> Option<(i32, i32, i32, i32, Option<String>)> {
    let ms = xcap::Monitor::all().ok()?;
    let cx = pos.x + size.width as i32 / 2;
    let cy = pos.y + size.height as i32 / 2;
    let pick = ms.iter().find(|m| {
        let mx = m.x().unwrap_or(0); let my = m.y().unwrap_or(0);
        let mw = m.width().unwrap_or(0) as i32; let mh = m.height().unwrap_or(0) as i32;
        cx >= mx && cx < mx + mw && cy >= my && cy < my + mh
    }).or_else(|| ms.iter().find(|m| m.is_primary().unwrap_or(false))).or_else(|| ms.first())?;
    Some((pick.x().unwrap_or(0), pick.y().unwrap_or(0),
        pick.width().unwrap_or(0) as i32, pick.height().unwrap_or(0) as i32,
        pick.id().ok().map(|id| id.to_string())))
}
fn save_tray_pos(app: &AppHandle) {
    let Some(w) = app.get_webview_window("tray") else { return };
    let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else { return };
    let scale = w.scale_factor().unwrap_or(1.0);
    let mut p = load_tray_pos();
    // 按尺寸判形态：悬浮标态只存 iconY，完整态只存 fullX/fullY，互不覆盖
    if (size.width as f64) <= 120.0 * scale {
        p.icon_y = Some(pos.y);
    } else {
        // 大半在屏外的位置不记，防下次只剩一条边找不回
        if let Ok(ms) = xcap::Monitor::all() {
            let visible_enough = ms.iter().any(|m| {
                let mx = m.x().unwrap_or(0); let my = m.y().unwrap_or(0);
                let mw = m.width().unwrap_or(0) as i32; let mh = m.height().unwrap_or(0) as i32;
                pos.x + size.width as i32 > mx + 24 && pos.x < mx + mw - 24
                    && pos.y + size.height as i32 > my + 24 && pos.y < my + mh - 24
            });
            if !visible_enough { return; }
        }
        p.full_x = Some(pos.x);
        p.full_y = Some(pos.y);
    }
    if let Some((_, _, _, _, mid)) = monitor_for_window(pos, size) {
        p.monitor_id = mid;
    }
    p.scale = Some(scale);
    write_tray_pos(&p);
}
/// 前端标题区拖动小窗结束后调用：记住当前位置
#[tauri::command(async)]
pub fn save_tray_position(app: AppHandle) {
    save_tray_pos(&app);
}

/// 预览小窗当前是否打开（主窗左侧「预览小窗」开关的初始状态；关闭=窗口已销毁）
#[tauri::command(async)]
pub fn tray_visible(app: AppHandle) -> bool {
    tray_panel_visible(&app)
}


/// 把小窗整个钳回它所在的那块屏幕内（完整尺寸），屏外旧位置自动拉回
fn clamp_tray_on_screen(win: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else { return };
    let Some((mx, my, mw, mh, _)) = monitor_for_window(pos, size) else { return };
    let x = pos.x.clamp(mx, (mx + mw - size.width as i32).max(mx));
    let y = pos.y.clamp(my, (my + mh - size.height as i32).max(my));
    if x != pos.x || y != pos.y {
        let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(x, y)));
    }
}

/// 打开批次小窗：有记住的位置就回原位（并钳制在某块屏幕内），没有才默认右上角；
/// 不再每次打开都重置位置/尺寸（展开收起由前端管，拖动位置不被截屏冲掉）。
/// 用户点关闭后窗口已销毁，这里按原配置重建（必须 async，同步 command 里 build 会死锁）。
#[tauri::command]
pub async fn show_tray(app: AppHandle, expand: Option<bool>) -> Result<String, String> {
    // expand=true 手动打开完整小窗；false/缺省=截屏后静默唤起，只以右侧悬浮标形态出现更新徽标
    let expand = expand.unwrap_or(false);
    TRAY_CLOSE_GEN.fetch_add(1, Ordering::SeqCst);
    crate::app_info::write_log(
        "信息", "预览小窗",
        &format!(
            "show_tray expand={} existed={} visible={}",
            expand,
            app.get_webview_window("tray").is_some(),
            tray_panel_visible(&app),
        ),
    );
    use tauri::{LogicalSize, PhysicalPosition, Position, Size, WebviewUrl, WebviewWindowBuilder};
    let win = match app.get_webview_window("tray") {
        Some(w) => w,
        None => WebviewWindowBuilder::new(&app, "tray", WebviewUrl::App("index.html".into()))
            .additional_browser_args(WEBVIEW_BROWSER_ARGS)
            .title("批次托盘")
            .inner_size(340.0, 528.0)
            .resizable(false)
            .visible(false)
            .decorations(false)
            .transparent(true)
            .skip_taskbar(true)
            .always_on_top(true)
            .shadow(false)
            .build()
            .map_err(|e| format!("打开预览小窗失败: {e}"))?,
    };
    // 小窗是辅助浮窗，绝不能占任务栏：占了的话主窗隐藏后任务栏图标只剩
    // 小窗的，点它只聚焦小窗、主窗永远回不来（第3项根因）。
    let _ = win.set_skip_taskbar(true);
    // 已可见时只聚焦不重置位置/尺寸：截屏后 show_tray 若把用户刚拖好的
    // 位置重置回文件里的旧坐标，小窗看起来就是拖不动/弹回去。
    if win.is_visible().unwrap_or(false) {
        ensure_main_taskbar(&app);
        if expand {
            // 手动打开必须完整显示：尺寸拉回完整小窗、位置钳回屏幕内（只露一条边拉不回的根因）
            let _ = win.set_size(Size::Logical(LogicalSize::new(340.0, 528.0)));
            clamp_tray_on_screen(&win);
            let _ = win.set_focus();
        }
        let _ = app.emit_to("tray", "tray-summon", serde_json::json!({ "expand": expand }));
        let _ = app.emit("tray-visibility", true);
        refresh_tray_menu(&app);
        return Ok("预览小窗已打开".into());
    }
    let saved = load_tray_pos();
    let saved_full = match (saved.full_x, saved.full_y) { (Some(x), Some(y)) => Some((x, y)), _ => None };
    if expand || saved_full.is_none() {
        // 手动打开：无论记住什么位置/上次什么尺寸，都以完整小窗出现
        let _ = win.set_size(Size::Logical(LogicalSize::new(340.0, 528.0)));
    }
    if let Ok(ms) = xcap::Monitor::all() {
        let primary = ms.iter().find(|m| m.is_primary().unwrap_or(false)).or_else(|| ms.first());
        match saved_full {
            Some((x, y)) => {
                // 钳制：标题区至少留一部分在某块屏幕内，防显示器变化后找不回小窗
                let mut cx = x;
                let mut cy = y;
                let inside = ms.iter().any(|m| {
                    let mx = m.x().unwrap_or(0);
                    let my = m.y().unwrap_or(0);
                    let mw = m.width().unwrap_or(0) as i32;
                    let mh = m.height().unwrap_or(0) as i32;
                    let sf = m.scale_factor().unwrap_or(1.0) as f64;
                    let (ww, wh) = if expand { ((340.0 * sf) as i32, (528.0 * sf) as i32) } else { (56, 56) };
                    x >= mx && x + ww <= mx + mw && y >= my && y + wh <= my + mh
                });
                if !inside {
                    if let Some(m) = primary {
                        let sf = m.scale_factor().unwrap_or(1.0) as f64;
                        cx = m.x().unwrap_or(0) + m.width().unwrap_or(0) as i32 - (340.0 * sf) as i32 - 14;
                        cy = m.y().unwrap_or(0) + (56.0 * sf) as i32;
                    }
                }
                let _ = win.set_position(Position::Physical(PhysicalPosition::new(cx, cy)));
            }
            None => {
                if let Some(m) = primary {
                    let sf = m.scale_factor().unwrap_or(1.0) as f64;
                    let x = m.x().unwrap_or(0) + m.width().unwrap_or(0) as i32 - (340.0 * sf) as i32 - 14;
                    let y = m.y().unwrap_or(0) + (56.0 * sf) as i32;
                    let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
                }
            }
        }
    }
    if !expand {
        // 静默唤起：直接以 56×56 悬浮标形态贴右侧出现，不先闪完整小窗再缩
        if let Ok(ms) = xcap::Monitor::all() {
            if let Some(m) = ms.iter().find(|m| m.is_primary().unwrap_or(false)).or_else(|| ms.first()) {
                let sf = m.scale_factor().unwrap_or(1.0) as f64;
                let icon = (56.0 * sf) as i32;
                let margin = (6.0 * sf) as i32;
                let x = m.x().unwrap_or(0) + m.width().unwrap_or(0) as i32 - icon - margin;
                // 静默唤起用记住的悬浮标纵坐标；没有才由完整位置中心推导，再没有才默认
                let y = saved.icon_y
                    .or_else(|| saved_full.map(|(_, fy)| fy + ((528.0 - 56.0) / 2.0 * sf) as i32))
                    .unwrap_or_else(|| m.y().unwrap_or(0) + (200.0 * sf) as i32);
                let y = y.clamp(m.y().unwrap_or(0) + margin, m.y().unwrap_or(0) + m.height().unwrap_or(0) as i32 - icon - margin);
                let _ = win.set_size(Size::Logical(LogicalSize::new(56.0, 56.0)));
                let _ = win.set_position(Position::Physical(PhysicalPosition::new(x, y)));
            }
        }
    }
    win.show().map_err(|e| format!("打开预览小窗失败: {}", e))?;
    // 截屏后主窗处于隐藏态：转成最小化留在任务栏，点任务栏图标即可恢复
    ensure_main_taskbar(&app);
    if expand {
        let _ = win.set_focus();
    }
    let _ = app.emit_to("tray", "tray-summon", serde_json::json!({ "expand": expand }));
    let _ = app.emit("tray-visibility", true);
    // 小窗已打开：托盘菜单文案切到「关闭小窗」
    refresh_tray_menu(&app);
    Ok("预览小窗已打开".into())
}

/// 截屏等流程临时收起小窗让开画面（不销毁，截完 show_tray 重新打开；素材保留）
#[tauri::command(async)]
pub fn hide_tray(app: AppHandle) -> Result<(), String> {
    crate::app_info::write_log("信息", "预览小窗", "hide_tray 临时收起");
    save_tray_pos(&app);
    if let Some(w) = app.get_webview_window("tray") {
        let _ = w.hide();
    }
    let _ = app.emit("tray-visibility", false);
    refresh_tray_menu(&app);
    Ok(())
}

/// 用户关闭小窗（主窗开关 / 小窗 × / Esc / 托盘菜单）：真关闭、销毁窗口，
/// 不留悬浮标、不在后台启用；再点打开时 show_tray 按原配置重建，素材保留。
#[tauri::command(async)]
pub fn close_tray(app: AppHandle) -> Result<(), String> {
    crate::app_info::write_log(
        "信息", "预览小窗",
        &format!("close_tray 收到关闭 existed={}", app.get_webview_window("tray").is_some()),
    );
    // 先存位置再藏：藏了之后再读 outer_position/size 在部分状态下拿不到，
    // 旧版顺序是先 hide 后 save，位置可能存成旧值/存不上
    save_tray_pos(&app);
    if let Some(w) = app.get_webview_window("tray") {
        // 先藏后关：屏幕立刻消失、菜单文案立刻按不可见切「打开小窗」，
        // 不等 WebView 真销毁完（销毁完成事件里还会再刷一次菜单兜底）
        if let Err(e) = w.hide() {
            crate::app_info::write_log("错误", "预览小窗", &format!("close_tray hide 失败: {e}"));
        }
    }
    let _ = app.emit("tray-visibility", false);
    refresh_tray_menu(&app);
    if let Some(w) = app.get_webview_window("tray") {
        if let Err(e) = w.close() {
            crate::app_info::write_log("错误", "预览小窗", &format!("close_tray close 失败: {e}，强制 destroy"));
            let _ = w.destroy();
        }
    }
    // 看门狗：close() 返回成功但窗口还赖着（CloseRequested 被拦/WebView
    // 销毁卡住）时，800ms 后强制 destroy，不让用户点关闭没反应。
    // 若这期间用户又主动打开了小窗（show_tray），窗口是新建的同 label，
    // 靠关闭代次号区分，绝不误杀新窗。
    let gen = TRAY_CLOSE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        if TRAY_CLOSE_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        if let Some(w) = app2.get_webview_window("tray") {
            if w.is_visible().unwrap_or(false) {
                crate::app_info::write_log("警告", "预览小窗", "close_tray 后窗口仍可见，强制 destroy");
                let _ = w.destroy();
                refresh_tray_menu(&app2);
            }
        }
    });
    crate::app_info::write_log("信息", "预览小窗", "已关闭");
    Ok(())
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        // 主窗必须占任务栏（小窗/覆盖层等辅助窗才 skip），点图标才能恢复
        let _ = w.set_skip_taskbar(false);
        let _ = w.unminimize();
        let _ = w.show();
        // 短暂置顶再取消：从小窗/托盘唤起时确保主窗到最前，不被其它窗口盖住
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let _ = w.set_always_on_top(false);
        return;
    }
    // 低内存流程：主窗平时不存在，用时临时建（参数与原 tauri.conf 主窗一致）
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        if app2.get_webview_window("main").is_some() { return; }
        let built = tauri::WebviewWindowBuilder::new(&app2, "main", tauri::WebviewUrl::App("index.html".into()))
            .title("截屏助手")
            // 标题栏初始浅色与默认浅色内容一致（系统深色时不再黑标题栏）；
            // 前端 theme.ts 启动后按用户存的深浅 setTheme 同步标题栏。
            .theme(Some(tauri::Theme::Light))
            .inner_size(1400.0, 780.0)
            .min_inner_size(960.0, 600.0)
            .resizable(true)
            .center()
            .skip_taskbar(false)
            // 主窗不设防截屏保护（恢复旧版行为）：截取整屏要截当前画面原样含主窗，
            // 远程也要能看见主窗；防截屏开关只管贴图/小锁/录屏条/长截图条/区域预览。
            .additional_browser_args(WEBVIEW_BROWSER_ARGS)
            .build();
        match built {
            Ok(w) => {
                let _ = w.set_focus();
                refresh_tray_menu(&app2);
            }
            Err(e) => {
                crate::app_info::write_log("错误", "主窗", &format!("创建主窗口失败: {e}"));
                let _ = app2.emit("tray-toast", "打开主窗失败，请再点一次；还不行就托盘右键退出后重开".to_string());
            }
        }
    });
}

/// 主窗被 hide() 后任务栏按钮随之消失，用户点任务栏图标只能碰到小窗
/// （小窗此前未 skipTaskbar）→ 主窗恢复不了。截屏完成/取消等「回到小窗」
/// 的时机调用本函数：主窗若处于隐藏态，转为最小化留在任务栏，
/// 点任务栏图标由系统原生恢复（unminimize+show+focus）；主窗本就可见
/// 或已最小化时什么都不做，不打断正在用的主窗。
pub fn ensure_main_taskbar(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_skip_taskbar(false);
        if w.is_minimized().unwrap_or(false) || w.is_visible().unwrap_or(false) {
            return;
        }
        // show 后立即 minimize：同线程顺序执行，DWM 一般来不及把主窗
        // 完整画出来就已收进任务栏；真机若见一闪，再改 Win32 SW_SHOWMINNOACTIVE。
        let _ = w.show();
        let _ = w.minimize();
    }
}

pub fn hide_own_windows(app: &AppHandle) {
    save_tray_pos(app);
    for label in ["main", "tray", "countdown", "flash", "recordbar", "longbar", "regionpreview", "regionframe"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
    // 小窗被一并隐藏：托盘菜单文案同步切回「打开小窗」
    refresh_tray_menu(app);
}

/// 整屏截取（藏自身窗口版）：主窗「截取整屏」与小窗「截取整屏」共用。
/// 旧流程只靠前端 hide()+固定等 180ms，真机仍截到主窗画布（套娃）：
/// 前端 hide 的 Promise 返回不等于 DWM 已合成出无窗画面，且 xcap/DXGI
/// 可能返回藏窗前的缓存帧。这里下沉后端：藏全部自身窗口 → 轮询确认
/// 全部不可见 → 等合成落定 → 丢弃第一帧（防缓存帧）→ 再抓正式帧。
/// 抓完不自动显示主窗，由前端 putImageToCanvas 后 showMainWindow 恢复。
#[tauri::command(async)]
pub fn capture_full_hidden(app: AppHandle, monitor: Option<i32>) -> Result<String, String> {
    hide_own_windows(&app);
    // 轮询确认 main/tray/countdown/flash/recordbar 全部不可见（最多等 2 秒，超时也继续抓，避免卡死）
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
    loop {
        let any_visible = ["main", "tray", "countdown", "flash", "recordbar", "longbar", "regionpreview", "regionframe"].iter().any(|label| {
            app.get_webview_window(label)
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false)
        });
        if !any_visible || std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    // 等 DWM 把无窗桌面合成出来（窗口消失动画/合成延迟都盖住）
    std::thread::sleep(std::time::Duration::from_millis(450));
    // 丢弃第一帧：DXGI 桌面复制可能先吐藏窗前的缓存帧
    let _ = crate::capture::capture_full_base64(monitor);
    std::thread::sleep(std::time::Duration::from_millis(180));
    let res = crate::capture::capture_full_base64(monitor);
    // 录屏中截整屏：悬浮条抓屏前被藏，抓完恢复（内容保护本就不进画面，双保险）
    crate::aux_windows::show_record_bar_if_recording(&app);
    res
}

pub fn trigger_shot(app: &AppHandle) {
    // 先把主窗口等自身窗口藏起来再截屏，避免把自己截进去
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    emit_action(app, "global-hotkey-shot", ());
}

/// 固定区域一键快截（后端链路：隐藏自身窗口 → 按预设截取 → 推送主窗）
pub fn capture_preset_and_emit(app: &AppHandle, id: &str) -> Result<RegionCaptured, String> {
    let _ = hide_region_preview(app.clone());
    let s = crate::settings::get_settings_in(&config_path());
    let p = s
        .region_presets
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "未找到该固定区域预设".to_string())?;
    hide_own_windows(app);
    std::thread::sleep(std::time::Duration::from_millis(120));
    let res = crate::capture::grab_region_base64(
        p.monitor,
        p.x1,
        p.y1,
        (p.x2 - p.x1).max(1) as u32,
        (p.y2 - p.y1).max(1) as u32,
    );
    crate::aux_windows::show_record_bar_if_recording(app);
    match res {
        Ok(shot) => {
            let payload = RegionCaptured {
                id: p.id.clone(),
                name: p.name.clone(),
                data_url: shot.data_url,
                width: shot.width,
                height: shot.height,
            };
            // 截完只进小窗不弹主窗：主窗在时主窗同步画布，不在时小窗落盘入批次
            emit_action(app, "region-captured", payload.clone());
            Ok(payload)
        }
        Err(e) => {
            emit_action(app, "tray-toast", format!("固定区域截取失败：{}", e));
            Err(e)
        }
    }
}

/// 供主窗按钮调用：一键截取固定区域预设（隐藏自身窗口后抓取并返回结果）
#[tauri::command]
pub fn capture_region_preset(app: AppHandle, id: String) -> Result<RegionCaptured, String> {
    capture_preset_and_emit(&app, &id)
}

/// 供设置/测试调用：只截不隐藏（主窗自己负责隐藏）
#[tauri::command]
pub fn refresh_hotkeys_and_tray(app: AppHandle) -> Vec<ActionHotkeyInfo> {
    refresh_after_settings(&app);
    get_action_hotkeys()
}

// ===== 固定区域悬停预览框 =====
// 独立透明置顶窗，只画框线+区域名标签；鼠标穿透不挡点击，内容保护不进截屏。
// 托盘原生菜单 Tauri 不提供悬停事件，托盘子菜单无法做悬停预览（小窗/主窗/设置三处可）。
static REGION_PREVIEW_LABEL: Mutex<Option<RegionPreviewInfo>> = Mutex::new(None);
// 预览代次：show 是 async 命令（建窗慢），hide 是同步命令。鼠标快速移开时
// hide 先跑完（当时窗还没建好、无窗可关），show 随后完成又把框显示出来，
// 蓝框就赖在桌面上不收（2026-12-24 真机）。每次 show/hide 都推进代次，
// show 完成前发现代次变了就放弃显示并关窗，旧 show 绝不复活。
static REGION_PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
// 悬停心跳：前端悬停期间每 400ms 报一次；心跳停超过 1.2 秒看门狗自动收框，
// 兜住 mouseleave 丢失、菜单收起无事件、悬停源窗口被销毁等所有漏隐藏路径。
static REGION_PREVIEW_HEARTBEAT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn region_preview_touch() {
    if let Ok(mut g) = REGION_PREVIEW_HEARTBEAT.lock() {
        *g = Some(std::time::Instant::now());
    }
}

/// 前端悬停心跳（TrayPanel/Workbench 悬停固定区域条目期间定时调用）
#[tauri::command(async)]
pub fn region_preview_heartbeat() {
    region_preview_touch();
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RegionPreviewInfo {
    pub name: String,
    pub width: i32,
    pub height: i32,
}

/// 悬停固定区域条目时在桌面实时展示该区域框线。
/// 坐标为逻辑像素、相对所选显示器左上角（与预设存储/截取口径一致），
/// 这里按该显示器物理原点+缩放换算到物理坐标定位预览窗。
#[tauri::command(async)]
pub async fn show_region_preview(
    app: AppHandle,
    name: String,
    monitor: usize,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
) -> Result<(), String> {
    let gen = REGION_PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    region_preview_touch();
    crate::app_info::write_log_rate_limited("region-preview-show", 5, "信息", "固定区域预览", &format!("show 收到 gen={gen} name={name} monitor={monitor} x1={x1} y1={y1} x2={x2} y2={y2}"));
    let (x1, x2) = (x1.min(x2), x1.max(x2));
    let (y1, y2) = (y1.min(y2), y1.max(y2));
    let lw = (x2 - x1).max(1);
    let lh = (y2 - y1).max(1);
    let monitors = crate::capture::list_monitors()?;
    if monitors.is_empty() {
        return Err("未检测到可用显示器".into());
    }
    let m = &monitors[monitor.min(monitors.len() - 1)];
    let sf = if m.scale_factor > 0.0 { m.scale_factor } else { 1.0 };
    let px = (m.x as f64 + x1 as f64 * sf).round() as i32;
    let py = (m.y as f64 + y1 as f64 * sf).round() as i32;
    let pw = ((lw as f64 * sf).round() as u32).max(2).min(m.width.max(2));
    let ph = ((lh as f64 * sf).round() as u32).max(2).min(m.height.max(2));
    let px = px.clamp(m.x, m.x + m.width as i32 - pw as i32);
    let py = py.clamp(m.y, m.y + m.height as i32 - ph as i32);
    crate::app_info::write_log_rate_limited("region-preview-calc", 5, "信息", "固定区域预览", &format!("show 换算 gen={gen} 显示器原点=({},{}) 尺寸={}x{} sf={sf} 物理位置=({px},{py}) 物理尺寸={pw}x{ph}", m.x, m.y, m.width, m.height));
    let info = RegionPreviewInfo { name, width: lw, height: lh };
    if let Ok(mut g) = REGION_PREVIEW_LABEL.lock() {
        *g = Some(info.clone());
    }
    let win = match app.get_webview_window("regionpreview") {
        Some(w) => w,
        None => tauri::WebviewWindowBuilder::new(
            &app,
            "regionpreview",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .additional_browser_args(WEBVIEW_BROWSER_ARGS)
        .title("固定区域预览")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        // 不设 focusable(false)：与能正常显示的区域录屏框保持一致；
        // 源窗已不监听 blur 收框，菜单也不因失焦收起，不怕 show 抢焦点
        .visible(false)
        // 内容保护按设置「防截屏保护」开关（默认开）：开=截不进框线但远程看不见，关=远程能看见
        .content_protected(crate::settings::content_protection_enabled())
        .inner_size(200.0, 120.0)
        .build()
        .map_err(|e| {
            crate::app_info::write_log("错误", "固定区域预览", &format!("创建区域预览窗失败: {e}"));
            format!("创建区域预览窗失败: {e}")
        })?,
    };
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_always_on_top(true);
    let _ = win.set_content_protected(crate::settings::content_protection_enabled());
    if let Err(e) = win.set_ignore_cursor_events(true) {
        crate::app_info::write_log("错误", "固定区域预览", &format!("set_ignore_cursor_events 失败: {e}"));
    }
    if let Err(e) = win.set_size(tauri::PhysicalSize::new(pw, ph)) {
        crate::app_info::write_log("错误", "固定区域预览", &format!("set_size 失败: {e}"));
    }
    if let Err(e) = win.set_position(tauri::PhysicalPosition::new(px, py)) {
        crate::app_info::write_log("错误", "固定区域预览", &format!("set_position 失败: {e}"));
    }
    if REGION_PREVIEW_GEN.load(Ordering::SeqCst) != gen {
        crate::app_info::write_log("信息", "固定区域预览", &format!("show 放弃 gen={gen} 已被 hide 推进代次"));
        let _ = win.hide();
        return Ok(());
    }
    let _ = app.emit_to("regionpreview", "region-preview-info", info);
    win.show().map_err(|e| {
        crate::app_info::write_log("错误", "固定区域预览", &format!("显示区域预览失败: {e}"));
        format!("显示区域预览失败: {e}")
    })?;
    // 显示后再对齐一次位置/尺寸并校验真可见：隐藏态 set_size/set_position
    // 在个别缩放下不生效时靠这步纠正；不可见就再 show 一次。
    let _ = win.set_size(tauri::PhysicalSize::new(pw, ph));
    let _ = win.set_position(tauri::PhysicalPosition::new(px, py));
    let _ = win.set_always_on_top(true);
    if !win.is_visible().unwrap_or(false) {
        crate::app_info::write_log("错误", "固定区域预览", &format!("show 后仍不可见 gen={gen}，再 show 一次"));
        let _ = win.show();
    }
    crate::app_info::write_log_rate_limited("region-preview-done", 5, "信息", "固定区域预览", &format!(
        "show 完成 gen={gen} visible={:?} outer_pos={:?} outer_size={:?}",
        win.is_visible(), win.outer_position(), win.outer_size()
    ));
    if REGION_PREVIEW_GEN.load(Ordering::SeqCst) != gen {
        crate::app_info::write_log("信息", "固定区域预览", &format!("show 后代次已变 gen={gen}，收起"));
        let _ = win.hide();
        return Ok(());
    }
    // 看门狗：心跳停了就自动收框（只认自己这一代，新悬停会推进代次让旧狗退出）
    let app2 = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if REGION_PREVIEW_GEN.load(Ordering::SeqCst) != gen {
            break;
        }
        let stale = REGION_PREVIEW_HEARTBEAT
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed() > std::time::Duration::from_millis(1200))
            .unwrap_or(true);
        if stale {
            crate::app_info::write_log("信息", "固定区域预览", &format!("看门狗收框 gen={gen} 心跳已停超过 1.2 秒"));
            let _ = hide_region_preview(app2);
            break;
        }
    });
    Ok(())
}

#[tauri::command(async)]
pub fn hide_region_preview(app: AppHandle) -> Result<(), String> {
    // 先推进代次：还在途中的 async show 完成时会发现代次变了、放弃显示
    let gen = REGION_PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    crate::app_info::write_log("信息", "固定区域预览", &format!("hide 收到 gen={gen} existed={}", app.get_webview_window("regionpreview").is_some()));
    if let Ok(mut g) = REGION_PREVIEW_LABEL.lock() {
        *g = None;
    }
    if let Ok(mut g) = REGION_PREVIEW_HEARTBEAT.lock() {
        *g = None;
    }
    // 只隐藏不销毁：每次悬停重建 WebView 要重新加载页面，慢且容易错过悬停；
    // 复用同一窗，下次 show 直接定位显示（标签经事件+payload 双路更新）
    if let Some(w) = app.get_webview_window("regionpreview") {
        let _ = w.hide();
    }
    Ok(())
}

/// 预览窗挂载时取当前标签（避开事件竞态）
#[tauri::command(async)]
pub fn region_preview_payload() -> Option<RegionPreviewInfo> {
    REGION_PREVIEW_LABEL.lock().ok().and_then(|g| g.clone())
}

// ===== 托盘菜单 =====

fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let s = crate::settings::get_settings_in(&config_path());
    let hk_text = if s.shortcuts.overlay.trim().is_empty() {
        "Alt+A".to_string()
    } else {
        s.shortcuts.overlay.clone()
    };
    let show_i = MenuItem::with_id(app, "show", "显示截屏助手", true, None::<&str>)?;
    // 小窗开关：文案随小窗真实打开状态切换（打开/关闭后各路径都会刷新菜单）
    let tray_panel_i = MenuItem::with_id(
        app,
        "traypanel",
        if tray_panel_visible(app) { "关闭小窗" } else { "打开小窗" },
        true,
        None::<&str>,
    )?;
    let shot_i = MenuItem::with_id(app, "shot", format!("框选截屏（{}）", hk_text), true, None::<&str>)?;
    // 整屏/长截图：绑了才在菜单文案里显示键，没绑不显示假键
    let full_i = MenuItem::with_id(
        app,
        "full",
        format!(
            "截取整屏{}",
            if s.shortcuts.full_shot.trim().is_empty() {
                String::new()
            } else {
                format!("（{}）", s.shortcuts.full_shot)
            }
        ),
        true,
        None::<&str>,
    )?;
    let long_i = MenuItem::with_id(
        app,
        "long",
        format!(
            "长截图{}",
            if s.shortcuts.long_shot.trim().is_empty() {
                String::new()
            } else {
                format!("（{}）", s.shortcuts.long_shot)
            }
        ),
        true,
        None::<&str>,
    )?;
    let delay_i = MenuItem::with_id(
        app,
        "delay",
        format!(
            "延时截图{}",
            if s.shortcuts.delay_shot.trim().is_empty() {
                String::new()
            } else {
                format!("（{}）", s.shortcuts.delay_shot)
            }
        ),
        true,
        None::<&str>,
    )?;
    // 录屏状态以唯一数据源 RecordingState 为准（is_recording），不写死：
    // 未录制显示「开始录屏」且打标记禁用；录制中显示「停止录屏」且打标记可用
    let recording = crate::recording::is_recording(app);
    let rec_hk = s.shortcuts.record_toggle.trim();
    let rec_label = format!(
        "{}{}",
        if recording { "停止录屏" } else { "开始录屏" },
        if rec_hk.is_empty() {
            String::new()
        } else {
            format!("（{}）", rec_hk)
        }
    );
    let rec_i = MenuItem::with_id(app, "rec", rec_label, true, None::<&str>)?;
    let mark_hk = s.shortcuts.record_mark.trim();
    let mark_label = if recording {
        if mark_hk.is_empty() {
            "打标记（录制中）".to_string()
        } else {
            format!("打标记（{}）", mark_hk)
        }
    } else if mark_hk.is_empty() {
        "打标记（未录制）".to_string()
    } else {
        format!("打标记 {}（未录制）", mark_hk)
    };
    let mark_i = MenuItem::with_id(app, "mark", mark_label, recording, None::<&str>)?;
    let pin_i = MenuItem::with_id(
        app,
        "pin",
        format!(
            "贴图置顶（剪贴板）{}",
            if s.shortcuts.pin_clipboard.trim().is_empty() {
                String::new()
            } else {
                format!("（{}）", s.shortcuts.pin_clipboard)
            }
        ),
        true,
        None::<&str>,
    )?;
    let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    let mut top: Vec<&dyn IsMenuItem<Wry>> = vec![&show_i, &tray_panel_i, &shot_i, &full_i, &delay_i, &long_i];
    let mut region_items: Vec<MenuItem<Wry>> = Vec::new();
    for p in &s.region_presets {
        let text = if p.hotkey.trim().is_empty() {
            format!("截取：{}（{}×{}）", p.name, p.x2 - p.x1, p.y2 - p.y1)
        } else {
            format!("截取：{}（{}）", p.name, p.hotkey)
        };
        region_items.push(MenuItem::with_id(app, format!("region:{}", p.id), text, true, None::<&str>)?);
        region_items.push(MenuItem::with_id(
            app,
            format!("region-rec:{}", p.id),
            if recording {
                format!("区域录屏：{}（录制中）", p.name)
            } else {
                format!("● 区域录屏：{}", p.name)
            },
            !recording,
            None::<&str>,
        )?);
    }
    let region_refs: Vec<&dyn IsMenuItem<Wry>> = region_items.iter().map(|m| m as &dyn IsMenuItem<Wry>).collect();
    let region_sub = if region_refs.is_empty() {
        None
    } else {
        Some(Submenu::with_items(app, "固定区域", true, &region_refs)?)
    };
    if let Some(sub) = &region_sub {
        top.push(sub);
    }
    top.push(&pin_i);
    top.push(&rec_i);
    top.push(&mark_i);
    top.push(&quit_i);
    Menu::with_items(app, &top)
}

fn handle_menu_event(app: &AppHandle, id: &str) {
    match id {
        "show" => show_main(app),
        "traypanel" => {
            // 打开/关闭小窗：关闭=真销毁（close_tray），打开=show_tray 重建/唤起；
            // 两者内部都会刷新菜单文案。show_tray 是 async（可能建窗），菜单回调里 spawn。
            if tray_panel_visible(app) {
                let _ = close_tray(app.clone());
            } else {
                let app2 = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = show_tray(app2, Some(true)).await;
                });
            }
        }
        "shot" => trigger_shot(app),
        "full" | "long" => {
            // 整屏截当前画面原样（不藏窗）；长截图走主窗框选区域流程
            let s = crate::settings::get_settings_in(&config_path());
            let (action, hotkey) = if id == "full" {
                ("fullShot", s.shortcuts.full_shot)
            } else {
                ("longShot", s.shortcuts.long_shot)
            };
            emit_action(app, "global-hotkey-action",
                GlobalHotkeyAction {
                    action: action.into(),
                    hotkey,
                },
            );
        }
        "delay" => {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.hide();
            }
            if let Some(w) = app.get_webview_window("tray") {
                let _ = w.hide();
            }
            refresh_tray_menu(app);
            let s = crate::settings::get_settings_in(&config_path());
            emit_action(app, "global-hotkey-action",
                GlobalHotkeyAction {
                    action: "delayShot".into(),
                    hotkey: s.shortcuts.delay_shot,
                },
            );
        }
        "rec" => {
            if crate::recording::is_recording(app) {
                crate::recording::stop_recording_and_emit(app);
            } else {
                // 开始录屏走前端原有流程（带用户音频开关设置、隐藏主窗、计时与状态同步）
                emit_action(app, "tray-start-recording", ());
            }
        }
        "pin" => {
            let s = crate::settings::get_settings_in(&config_path());
            emit_action(app, "global-hotkey-action",
                GlobalHotkeyAction {
                    action: "pinClipboard".into(),
                    hotkey: s.shortcuts.pin_clipboard,
                },
            );
        }
        "mark" => crate::session_notes::add_mark_from_tray(app),
        "quit" => app.exit(0),
        other if other.starts_with("region-rec:") => {
            // 区域录屏走主窗流程（音频开关/计时/停止保存与整屏录屏一致）
            let id = other["region-rec:".len()..].to_string();
            emit_action(app, "tray-start-region-recording", id);
        }
        other if other.starts_with("region:") => {
            let id = other["region:".len()..].to_string();
            let app2 = app.clone();
            std::thread::spawn(move || {
                let _ = capture_preset_and_emit(&app2, &id);
            });
        }
        _ => {}
    }
}

/// 设置变化后刷新托盘菜单（预设/热键文案）
pub fn refresh_tray_menu(app: &AppHandle) {
    match build_tray_menu(app) {
        Ok(menu) => {
            if let Some(tray) = app.tray_by_id("main-tray") {
                if let Err(e) = tray.set_menu(Some(menu)) {
                    crate::app_info::write_log_rate_limited(
                        "tray-menu", 60, "错误", "托盘", &format!("set_menu 失败: {e}"),
                    );
                }
            }
        }
        Err(e) => {
            crate::app_info::write_log_rate_limited(
                "tray-menu", 60, "错误", "托盘", &format!("build_tray_menu 失败: {e}"),
            );
        }
    }
}

// set_hotkey 中的托盘刷新需要 AppHandle —— 通过全局记录最近一次 setup 的 handle 实现
static TRAY_APP: Mutex<Option<AppHandle>> = Mutex::new(None);

fn refresh_tray_menu_handle(_: ()) {
    if let Ok(g) = TRAY_APP.lock() {
        if let Some(app) = g.as_ref() {
            refresh_tray_menu(app);
        }
    }
}

/// 设置保存后调用：重建托盘菜单 + 按最新配置重新注册全部热键
pub fn refresh_after_settings(app: &AppHandle) {
    refresh_tray_menu(app);
    let _ = request_reregister(None);
}

/// 初始化系统托盘（在主线程 setup 里调用）
pub fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    if let Ok(mut g) = TRAY_APP.lock() {
        *g = Some(app.handle().clone());
    }
    let menu = build_tray_menu(app.handle())?;
    let builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("截屏助手")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle_menu_event(app, event.id.as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // 低内存流程：左键点托盘开预览小窗，主窗从菜单/小窗「主窗」进
                let app = tray.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = show_tray(app, Some(true)).await;
                });
            }
        });
    let builder = if let Some(icon) = app.default_window_icon() {
        builder.icon(icon.clone())
    } else {
        builder
    };
    builder.build(app)?;
    Ok(())
}

/// 启动全局热键监听线程（读取 config.json：Alt+A/D/Q/M 默认槽位 + 一键设置后绑定的整屏/录屏/长截图 + 各预设）
#[cfg(windows)]
pub fn start_hotkey_listener(app: AppHandle) {
    std::thread::Builder::new()
        .name("global-hotkey".into())
        .spawn(move || unsafe {
            use windows::Win32::System::Threading::GetCurrentThreadId;
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
            };
            use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

            let tid = GetCurrentThreadId();
            HOTKEY_TID.store(tid, Ordering::SeqCst);

            let mut current_ids: Vec<i32> = Vec::new();
            let mut current_defs: Vec<(String, String)> = Vec::new();

            let register_all = |_app: &AppHandle,
                                defs: &[(String, String)],
                                current_ids: &mut Vec<i32>,
                                current_defs: &mut Vec<(String, String)>|
             -> Vec<ActionHotkeyInfo> {
                for id in current_ids.drain(..) {
                    let _ = UnregisterHotKey(None, id);
                }
                current_defs.clear();
                let mut statuses: Vec<ActionHotkeyInfo> = Vec::new();
                for (i, (action, combo)) in defs.iter().enumerate() {
                    let id = HOTKEY_ID + i as i32;
                    let (registered, canon, message) = match parse_hotkey(combo) {
                        Ok((mods, vk, canon)) => {
                            let r = RegisterHotKey(
                                None,
                                id,
                                HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT.0),
                                vk,
                            );
                            if r.is_ok() {
                                current_ids.push(id);
                                (true, canon.clone(), format!("已注册 {}", canon))
                            } else {
                                (
                                    false,
                                    canon.clone(),
                                    format!("热键 {} 未能注册（可能被其他程序占用）", canon),
                                )
                            }
                        }
                        Err(e) => (false, combo.clone(), format!("热键 {} 无效：{}", combo, e)),
                    };
                    if action == "overlay" {
                        HOTKEY_OK.store(registered, Ordering::SeqCst);
                        *HOTKEY_TEXT.lock().unwrap_or_else(|e| e.into_inner()) = canon.clone();
                        *HOTKEY_MSG.lock().unwrap_or_else(|e| e.into_inner()) = message.clone();
                    }
                    statuses.push(ActionHotkeyInfo {
                        action: action.clone(),
                        hotkey: canon,
                        registered,
                        message,
                    });
                }
                current_defs.extend(defs.iter().cloned());
                if let Ok(mut g) = ACTION_STATUS.lock() {
                    *g = statuses.clone();
                }
                statuses
            };

            let defs = load_current_defs();
            let _ = register_all(&app, &defs, &mut current_ids, &mut current_defs);

            let mut msg = MSG::default();
            loop {
                let r = GetMessageW(&mut msg, None, 0, 0);
                if r.0 <= 0 {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    let id = msg.wParam.0 as i32;
                    let idx = id - HOTKEY_ID;
                    if idx >= 0 && (idx as usize) < current_defs.len() {
                        let action = current_defs[idx as usize].0.clone();
                        if action == "overlay" {
                            trigger_shot(&app);
                        } else if action == "fullShot" || action == "recordToggle" || action == "longShot" || action == "pinClipboard" {
                            // 整屏不藏窗（截当前画面原样）；录屏开关/长截图由主窗流程自己藏窗
                            emit_action(&app, "global-hotkey-action",
                                GlobalHotkeyAction {
                                    action: action.clone(),
                                    hotkey: current_defs[idx as usize].1.clone(),
                                },
                            );
                        } else if action == "delayShot" || action == "directOcr" {
                            if let Some(w) = app.get_webview_window("main") {
                                let _ = w.hide();
                            }
                            if let Some(w) = app.get_webview_window("tray") {
                                let _ = w.hide();
                            }
                            refresh_tray_menu(&app);
                            emit_action(&app, "global-hotkey-action",
                                GlobalHotkeyAction {
                                    action: action.clone(),
                                    hotkey: current_defs[idx as usize].1.clone(),
                                },
                            );
                        } else if action == "recordMark" {
                            // 打标记要截帧存图，放子线程免得堵热键消息循环（改绑重注册也要走这里）
                            let app2 = app.clone();
                            std::thread::spawn(move || {
                                crate::session_notes::add_mark_from_hotkey(&app2);
                            });
                        } else if let Some(rid) = action.strip_prefix("region:") {
                            let rid = rid.to_string();
                            let app2 = app.clone();
                            std::thread::spawn(move || {
                                let _ = capture_preset_and_emit(&app2, &rid);
                            });
                        }
                    }
                } else if msg.message == MSG_REREGISTER {
                    let pending = HOTKEY_PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let reply = HOTKEY_REPLY.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let defs = match pending {
                        Some(Some(d)) => d,
                        _ => load_current_defs(),
                    };
                    let statuses = register_all(&app, &defs, &mut current_ids, &mut current_defs);
                    if let Some(tx) = reply {
                        let _ = tx.send(Ok(statuses));
                    }
                }
            }
            for id in current_ids.drain(..) {
                let _ = UnregisterHotKey(None, id);
            }
            HOTKEY_OK.store(false, Ordering::SeqCst);
        })
        .ok();
}

#[cfg(not(windows))]
pub fn start_hotkey_listener(_app: AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hotkey_variants() {
        let (m, vk, canon) = parse_hotkey("Alt+A").unwrap();
        assert_eq!(m, 0x0001);
        assert_eq!(vk, 'A' as u32);
        assert_eq!(canon, "Alt+A");

        let (m, vk, canon) = parse_hotkey(" ctrl + shift + s ").unwrap();
        assert_eq!(m, 0x0002 | 0x0004);
        assert_eq!(vk, 'S' as u32);
        assert_eq!(canon, "Ctrl+Shift+S");

        let (m, vk, _) = parse_hotkey("Alt+F12").unwrap();
        assert_eq!(m, 0x0001);
        assert_eq!(vk, 0x7B);

        let (m, vk, _) = parse_hotkey("F5").unwrap();
        assert_eq!(m, 0);
        assert_eq!(vk, 0x74);

        assert!(parse_hotkey("A").is_err(), "无修饰键的普通字母不允许");
        assert!(parse_hotkey("Alt+").is_err());
        assert!(parse_hotkey("Alt+F13").is_err());
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("Alt+A+B").is_err());
    }

    #[test]
    fn slot_defs_include_enabled_actions_and_presets() {
        let mut s = crate::settings::AppSettings::default();
        s.shortcuts.delay_shot = "Alt+D".into();
        s.shortcuts.direct_ocr = "".into();
        s.shortcuts.full_shot = "Alt+S".into();
        s.shortcuts.record_toggle = "Alt+R".into();
        s.shortcuts.long_shot = "Alt+L".into();
        s.region_presets.push(crate::settings::RegionPreset {
            id: "r1".into(),
            name: "左上".into(),
            monitor: 0,
            x1: 0,
            y1: 0,
            x2: 300,
            y2: 200,
            hotkey: "Ctrl+Alt+1".into(),
        });
        s.region_presets.push(crate::settings::RegionPreset {
            id: "r2".into(),
            name: "无热键".into(),
            monitor: 0,
            x1: 0,
            y1: 0,
            x2: 100,
            y2: 100,
            hotkey: "".into(),
        });
        let defs = slot_defs_from_settings(&s);
        assert_eq!(
            defs,
            vec![
                ("overlay".to_string(), "Alt+A".to_string()),
                ("delayShot".to_string(), "Alt+D".to_string()),
                ("recordMark".to_string(), "Alt+M".to_string()),
                ("fullShot".to_string(), "Alt+S".to_string()),
                ("recordToggle".to_string(), "Alt+R".to_string()),
                ("longShot".to_string(), "Alt+L".to_string()),
                ("pinClipboard".to_string(), "F3".to_string()),
                ("region:r1".to_string(), "Ctrl+Alt+1".to_string()),
            ]
        );
    }
}

#[cfg(test)]
mod capability_tests {
    /// Tauri v2 的窗口/事件 API 走 ACL 插件命令，缺一条前端调用就会静默失败（仅 catch 吞掉）。
    /// 这里锁住前端实际用到的权限，避免重写界面时漏配。
    const CAPABILITIES: &str = include_str!("../capabilities/default.json");

    #[test]
    fn frontend_used_window_permissions_are_granted() {
        let required = [
            "core:default",
            "core:window:allow-show",       // 框选截屏回主窗 / 录屏结束回主窗 / 长截图还原
            "core:window:allow-hide",       // 框选截屏前隐藏主窗 / 录屏前隐藏主窗 / 托盘隐藏
            "core:window:allow-close",      // 主窗口隐藏到托盘
            "core:window:allow-minimize",   // 最小化按钮 / 长截图自动滚动
            "core:window:allow-unminimize", // 长截图结束还原
            "core:window:allow-set-focus",  // 还原后聚焦
            "core:window:allow-toggle-maximize",
            "core:window:allow-set-size",       // 小窗展开/收起改窗口尺寸
            "core:window:allow-current-monitor", // 小窗贴边隐藏算最近的屏幕边缘
            "core:window:allow-cursor-position", // 小窗贴边隐藏检测鼠标是否在小窗上
            "core:window:allow-outer-size",      // 小窗贴边隐藏算露出把手的位置
            "core:window:allow-is-visible",      // 小窗贴边隐藏只在显示时计时
            "core:webview:allow-set-webview-zoom",
            "core:event:allow-listen",
            "core:event:allow-unlisten",
            "core:event:allow-emit",
            "core:event:allow-emit-to",
        ];
        for perm in required {
            assert!(
                CAPABILITIES.contains(&format!("\"{perm}\"")),
                "capabilities/default.json 缺少权限 {perm}（前端调用会被 ACL 拒绝）"
            );
        }
    }
}
