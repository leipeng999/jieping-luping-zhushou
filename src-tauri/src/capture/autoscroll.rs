// 长截图自动滚动：向前台目标窗口投递滚轮消息（不全局挂钩、不注入 DLL）
// 前端负责“滚动 → 等待稳定 → 抓帧 → 去重 → 拼接”的节奏
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollStepResult {
    pub sent: bool,
    pub message: String,
}

#[cfg(windows)]
#[tauri::command]
pub fn auto_scroll_step(direction: String, notches: i32) -> Result<ScrollStepResult, String> {
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, PostMessageW, WM_MOUSEHWHEEL, WM_MOUSEWHEEL,
    };
    if notches == 0 {
        return Err("滚动档位不能为 0".into());
    }
    let dir = direction.to_lowercase();
    let horizontal = match dir.as_str() {
        "vertical" | "v" => false,
        "horizontal" | "h" => true,
        _ => return Err(format!("不支持的滚动方向: {}", direction)),
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return Err("没有可滚动的前台窗口，请切到目标页面".into());
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).map_err(|e| format!("读取目标窗口位置失败: {}", e))?;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 {
            return Err("目标窗口尺寸无效".into());
        }
        let cx = rect.left + w / 2;
        let cy = rect.top + h / 2;
        // WM_MOUSEWHEEL / WM_MOUSEHWHEEL 的 lParam 是屏幕坐标；wParam 高 16 位为有符号滚动增量
        let lparam = LPARAM((((cy as u16 as u32) << 16) | (cx as u16 as u32)) as isize);
        let n = notches.clamp(-12, 12);
        let delta = (n * 120) as i16;
        let wparam = WPARAM(((delta as u16 as u32) << 16) as usize);
        let msg = if horizontal { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL };
        PostMessageW(Some(hwnd), msg, wparam, lparam)
            .map_err(|e| format!("发送滚动消息失败: {}", e))?;
        Ok(ScrollStepResult {
            sent: true,
            message: format!("已向目标窗口发送 {} 档{}滚动", n.abs(), if horizontal { "横向" } else { "竖向" }),
        })
    }
}

#[cfg(not(windows))]
#[tauri::command]
pub fn auto_scroll_step(_direction: String, _notches: i32) -> Result<ScrollStepResult, String> {
    Err("自动滚动仅支持 Windows".into())
}
