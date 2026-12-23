// 长截图自动滚动：用 SendInput 向鼠标所在窗口发送真实滚轮事件（不全局挂钩、不注入 DLL）
// 旧实现用 PostMessageW 投递 WM_MOUSEWHEEL，部分窗口（提权进程 / 浏览器 / 现代应用）会被系统
// 以「不支持访问」拒绝，或收到消息也忽略；SendInput 走系统输入队列，和真实鼠标滚轮一致。
// 前端负责“滚动 → 等待稳定 → 抓帧 → 去重 → 拼接”的节奏
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollStepResult {
    pub sent: bool,
    pub message: String,
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{GetLastError, POINT, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
        MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
        MOUSE_EVENT_FLAGS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

    /// 滚动档位 → SendInput 的 mouseData（一格滚轮 = WHEEL_DELTA = 120）。
    /// 约定：`notches` 为正表示「向下 / 向右」滚动（与长截图界面「竖向 ↓ / 横向 →」一致）。
    /// Windows 约定：竖向滚轮正增量 = 滚轮朝前 = 页面向**上**，所以向下要用负增量；
    /// 横向滚轮正增量 = 向右。
    pub fn wheel_data(horizontal: bool, notches: i32) -> u32 {
        let delta: i32 = if horizontal {
            notches * 120
        } else {
            -(notches * 120)
        };
        delta as u32
    }

    /// 把屏幕像素坐标换算成 SendInput 绝对坐标（0..=65535，映射整个虚拟桌面）。
    pub fn abs_norm(x: i32, y: i32, vx: i32, vy: i32, vw: i32, vh: i32) -> (i32, i32) {
        let span_x = (vw.max(1) - 1).max(1) as i64;
        let span_y = (vh.max(1) - 1).max(1) as i64;
        let nx = (((x - vx) as i64 * 65535) / span_x).clamp(0, 65535) as i32;
        let ny = (((y - vy) as i64 * 65535) / span_y).clamp(0, 65535) as i32;
        (nx, ny)
    }

    fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// 把光标移到 (cx, cy) → 发送滚轮 → 把光标移回原位；三条输入放进同一次 SendInput，
    /// 系统按顺序处理，保证滚轮落在 (cx, cy) 所在的窗口上，且用户的光标不会被留在别处。
    pub fn send_wheel_at(cx: i32, cy: i32, horizontal: bool, notches: i32) -> Result<(), String> {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
            let tx = cx.clamp(vx, vx + vw - 1);
            let ty = cy.clamp(vy, vy + vh - 1);
            let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

            let mut inputs: Vec<INPUT> = Vec::with_capacity(3);
            let (nx, ny) = abs_norm(tx, ty, vx, vy, vw, vh);
            inputs.push(mouse_input(nx, ny, 0, move_flags));

            let (flags, data) = if horizontal {
                (MOUSEEVENTF_HWHEEL, wheel_data(true, notches))
            } else {
                (MOUSEEVENTF_WHEEL, wheel_data(false, notches))
            };
            inputs.push(mouse_input(0, 0, data, flags));

            let mut old = POINT::default();
            if GetCursorPos(&mut old).is_ok() {
                let (ox, oy) = abs_norm(old.x, old.y, vx, vy, vw, vh);
                inputs.push(mouse_input(ox, oy, 0, move_flags));
            }

            let need = inputs.len();
            let sent = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            if sent as usize != need {
                let code = GetLastError().0;
                let hint = if code == 5 {
                    "：权限不足，目标窗口可能以管理员身份运行，请用相同权限运行本工具"
                } else {
                    "：可能被系统权限或安全软件拦截"
                };
                return Err(format!("发送滚轮输入失败（系统错误 {}）{}", code, hint));
            }
            Ok(())
        }
    }

    /// 前台窗口是不是本工具自己的窗口（长截图悬浮条被点击后会拿到焦点，
    /// 此时不能把滚轮发到悬浮条中心，要回退到主屏中心落到目标页面上）
    pub fn foreground_is_own() -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
            pid == std::process::id()
        }
    }

    /// 主屏中心（物理坐标），前台是自身窗口时的滚轮落点回退
    pub fn primary_center() -> (i32, i32) {
        if let Ok(ms) = xcap::Monitor::all() {
            if let Some(m) = ms.iter().find(|m| m.is_primary().unwrap_or(false)).or_else(|| ms.first()) {
                let x = m.x().unwrap_or(0);
                let y = m.y().unwrap_or(0);
                let w = m.width().unwrap_or(1920) as i32;
                let h = m.height().unwrap_or(1080) as i32;
                return (x + w / 2, y + h / 2);
            }
        }
        (960, 540)
    }

    /// 取前台窗口矩形。
    pub fn foreground_rect() -> Option<RECT> {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).ok()?;
            Some(rect)
        }
    }
}

#[cfg(windows)]
#[tauri::command]
pub fn auto_scroll_step(
    direction: String,
    notches: i32,
    x: Option<i32>,
    y: Option<i32>,
) -> Result<ScrollStepResult, String> {
    if notches == 0 {
        return Err("滚动档位不能为 0".into());
    }
    let dir = direction.to_lowercase();
    let horizontal = match dir.as_str() {
        "vertical" | "v" => false,
        "horizontal" | "h" => true,
        _ => return Err(format!("不支持的滚动方向: {}", direction)),
    };
    // 区域长截图传选区中心（物理坐标），滚轮落在选区内；整屏长截图不传，用前台窗口中心
    let (cx, cy) = match (x, y) {
        (Some(px), Some(py)) => (px, py),
        _ if win::foreground_is_own() => win::primary_center(),
        _ => {
            let rect = win::foreground_rect()
                .ok_or_else(|| "没有可滚动的前台窗口，请切到目标页面".to_string())?;
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            if w <= 0 || h <= 0 {
                return Err("目标窗口尺寸无效".into());
            }
            (rect.left + w / 2, rect.top + h / 2)
        }
    };
    let n = notches.clamp(-12, 12);
    win::send_wheel_at(cx, cy, horizontal, n)?;
    Ok(ScrollStepResult {
        sent: true,
        message: format!(
            "已向目标窗口发送 {} 档{}滚动（SendInput 真实滚轮）",
            n.abs(),
            if horizontal { "横向" } else { "竖向" }
        ),
    })
}

#[cfg(not(windows))]
#[tauri::command]
pub fn auto_scroll_step(
    _direction: String,
    _notches: i32,
    _x: Option<i32>,
    _y: Option<i32>,
) -> Result<ScrollStepResult, String> {
    Err("自动滚动仅支持 Windows".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::win::{abs_norm, send_wheel_at, wheel_data};
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetCursorPos, HC_ACTION, LLMHF_INJECTED, MSG,
        MSLLHOOKSTRUCT, PM_REMOVE, PeekMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_MOUSE_LL, WM_MOUSEHWHEEL, WM_MOUSEWHEEL,
    };

    #[test]
    fn wheel_delta_sign_matches_ui_direction() {
        // 竖向：正档位 = 向下滚 = 负增量；横向：正档位 = 向右滚 = 正增量
        assert_eq!(wheel_data(false, 3) as i32, -360);
        assert_eq!(wheel_data(false, -2) as i32, 240);
        assert_eq!(wheel_data(true, 3) as i32, 360);
        assert_eq!(wheel_data(true, -1) as i32, -120);
    }

    #[test]
    fn abs_norm_covers_virtual_screen() {
        // 单屏 0,0,1920,1080
        assert_eq!(abs_norm(0, 0, 0, 0, 1920, 1080), (0, 0));
        assert_eq!(abs_norm(1919, 1079, 0, 0, 1920, 1080), (65535, 65535));
        let (nx, ny) = abs_norm(960, 540, 0, 0, 1920, 1080);
        assert_eq!((nx, ny), ((960i64 * 65535 / 1919) as i32, (540i64 * 65535 / 1079) as i32));
        // 副屏在左侧（负坐标虚拟桌面）
        assert_eq!(abs_norm(-1920, 0, -1920, 0, 3840, 1080), (0, 0));
        assert_eq!(abs_norm(1919, 1079, -1920, 0, 3840, 1080), (65535, 65535));
    }

    #[test]
    fn auto_scroll_step_rejects_bad_args() {
        let e = super::auto_scroll_step("vertical".into(), 0, None, None).unwrap_err();
        assert!(e.contains("滚动档位不能为 0"), "{e}");
        let e = super::auto_scroll_step("diagonal".into(), 1, None, None).unwrap_err();
        assert!(e.contains("不支持的滚动方向"), "{e}");
    }

    static HK_V: AtomicI32 = AtomicI32::new(0);
    static HK_H: AtomicI32 = AtomicI32::new(0);
    static HK_VN: AtomicU32 = AtomicU32::new(0);
    static HK_HN: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn ll_mouse_proc(ncode: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if ncode as u32 == HC_ACTION && lparam.0 != 0 {
            let ms = *(lparam.0 as *const MSLLHOOKSTRUCT);
            let msg = wparam.0 as u32;
            // 只统计 SendInput 注入的滚轮事件（不把真实鼠标的移动算进来）
            if ms.flags & LLMHF_INJECTED != 0 {
                let delta = (((ms.mouseData >> 16) & 0xFFFF) as u16 as i16) as i32;
                if msg == WM_MOUSEWHEEL {
                    HK_V.store(delta, Ordering::SeqCst);
                    HK_VN.fetch_add(1, Ordering::SeqCst);
                } else if msg == WM_MOUSEHWHEEL {
                    HK_H.store(delta, Ordering::SeqCst);
                    HK_HN.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        CallNextHookEx(None, ncode, wparam, lparam)
    }

    fn pump_for(counter: &AtomicU32, want: u32, ms: u64) -> bool {
        let start = Instant::now();
        loop {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if counter.load(Ordering::SeqCst) >= want {
                return true;
            }
            if start.elapsed() >= Duration::from_millis(ms) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 不依赖窗口/锁屏状态：用低级鼠标钩子确认 SendInput 真的向系统注入了
    /// WM_MOUSEWHEEL(-120) 与 WM_MOUSEHWHEEL(+240)，且光标被移回原处。
    /// （滚轮落点坐标在不同 DPI 感知下是物理/逻辑像素，这里不硬编码比较；绝对坐标换算见 abs_norm 测试）
    #[test]
    fn send_input_emits_injected_wheel_events_and_restores_cursor() {
        unsafe {
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), None, 0)
                .expect("SetWindowsHookExW(WH_MOUSE_LL) 失败");
            let mut before = POINT::default();
            let _ = GetCursorPos(&mut before);

            let r1 = send_wheel_at(200, 200, false, 1);
            let got_v = r1.is_ok() && pump_for(&HK_VN, 1, 1500);
            let r2 = send_wheel_at(200, 200, true, 2);
            let got_h = r2.is_ok() && pump_for(&HK_HN, 1, 1500);
            // 抽一会儿消息，让「光标移回原处」那条输入生效
            let _ = pump_for(&HK_HN, HK_HN.load(Ordering::SeqCst) + 1, 120);
            let mut after = POINT::default();
            let _ = GetCursorPos(&mut after);
            let _ = UnhookWindowsHookEx(hook);

            assert!(got_v, "没收到注入的竖向滚轮: {:?}", r1.err());
            assert!(got_h, "没收到注入的横向滚轮: {:?}", r2.err());
            assert_eq!(HK_V.load(Ordering::SeqCst), -120, "竖向向下应为 -120");
            assert_eq!(HK_H.load(Ordering::SeqCst), 240, "横向向右应为 +240");
            assert!(
                (after.x - before.x).abs() <= 1 && (after.y - before.y).abs() <= 1,
                "光标应被还原: before=({},{}), after=({},{})",
                before.x, before.y, after.x, after.y
            );
        }
    }

    // ===== 以下测试需要未锁屏的交互桌面：验证滚轮被“光标所在窗口”真实收到 =====
    // 默认忽略（本机自动化时段桌面可能锁屏，锁屏时最上层是锁屏界面，任何窗口都会被它遮住）。
    // 解锁桌面后运行：cargo test --lib capture::autoscroll -- --ignored --nocapture
    mod unlocked_desktop {
        use super::super::win::send_wheel_at;
        use super::*;
        use windows::core::w;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowRect,
            LoadCursorW, RegisterClassW, SetForegroundWindow, SetWindowPos, ShowWindow,
            UnregisterClassW, WindowFromPoint, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW,
            SM_CXSCREEN, SM_CYSCREEN, SWP_SHOWWINDOW, SW_SHOW, WNDCLASSW, WS_EX_TOPMOST, WS_POPUP,
            WS_VISIBLE,
        };

        static W_LAST_V: AtomicI32 = AtomicI32::new(0);
        static W_LAST_H: AtomicI32 = AtomicI32::new(0);
        static W_V_COUNT: AtomicU32 = AtomicU32::new(0);
        static W_H_COUNT: AtomicU32 = AtomicU32::new(0);

        unsafe extern "system" fn win_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            match msg {
                WM_MOUSEWHEEL => {
                    let delta = (((wparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
                    W_LAST_V.store(delta, Ordering::SeqCst);
                    W_V_COUNT.fetch_add(1, Ordering::SeqCst);
                    LRESULT(0)
                }
                WM_MOUSEHWHEEL => {
                    let delta = (((wparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
                    W_LAST_H.store(delta, Ordering::SeqCst);
                    W_H_COUNT.fetch_add(1, Ordering::SeqCst);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }

        #[test]
        #[ignore = "需要未锁屏的交互桌面（真机/解锁后运行）"]
        fn send_input_wheel_reaches_window_under_cursor() {
            unsafe {
                let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
                let class_name = w!("ScreenAnnotatorAutoScrollTestWnd");
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(win_proc),
                    hInstance: hinst.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                assert!(RegisterClassW(&wc) != 0, "RegisterClassW 失败");
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST,
                    class_name,
                    w!("auto scroll self test"),
                    WS_POPUP | WS_VISIBLE,
                    120,
                    120,
                    420,
                    260,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
                .expect("CreateWindowExW");
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 120, 120, 420, 260, SWP_SHOWWINDOW);
                let _ = SetForegroundWindow(hwnd);
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                let mut hit = WindowFromPoint(POINT {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                });
                if hit != hwnd {
                    let sx = GetSystemMetrics(SM_CXSCREEN);
                    let sy = GetSystemMetrics(SM_CYSCREEN);
                    let (nx, ny) = ((sx - 460).max(0), (sy - 300).max(0));
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), nx, ny, 420, 260, SWP_SHOWWINDOW);
                    let _ = GetWindowRect(hwnd, &mut r);
                    hit = WindowFromPoint(POINT {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    });
                }
                let ok_visible = hit == hwnd;

                let res_v = if ok_visible {
                    let cx = (r.left + r.right) / 2;
                    let cy = (r.top + r.bottom) / 2;
                    let r1 = send_wheel_at(cx, cy, false, 1);
                    let g1 = r1.is_ok() && pump_for(&W_V_COUNT, 1, 1500);
                    let r2 = send_wheel_at(cx, cy, true, 2);
                    let g2 = r2.is_ok() && pump_for(&W_H_COUNT, 1, 1500);
                    Some((g1, g2, r1.err(), r2.err()))
                } else {
                    None
                };

                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(class_name, Some(hinst.into()));

                match res_v {
                    Some((g1, g2, e1, e2)) => {
                        assert!(g1, "测试窗口没收到竖向滚轮: {:?}", e1);
                        assert!(g2, "测试窗口没收到横向滚轮: {:?}", e2);
                        assert_eq!(W_LAST_V.load(Ordering::SeqCst), -120, "竖向向下应为 -120");
                        assert_eq!(W_LAST_H.load(Ordering::SeqCst), 240, "横向向右应为 +240");
                    }
                    None => panic!("桌面锁屏或被其它置顶窗口遮挡，无法验证窗口收到滚轮；请解锁桌面后重跑"),
                }
            }
        }
    }
}
