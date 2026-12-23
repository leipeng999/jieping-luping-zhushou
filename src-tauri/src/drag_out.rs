// Q7 整批拖出：用 OLE DoDragDrop + CF_HDROP 把批次文件以真实文件形式拖到资源管理器/聊天窗口
// 仅在 Windows 下实现；非 Windows 返回错误提示。
use std::path::PathBuf;

/// 把若干文件路径打包成 CF_HDROP 所需的 DROPFILES + UTF-16 双 NUL 结尾路径表
#[cfg(windows)]
pub fn pack_hdrop(paths: &[PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::BOOL;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Shell::DROPFILES;

    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);

    let header_size = std::mem::size_of::<DROPFILES>();
    let mut buf = vec![0u8; header_size + wide.len() * 2];
    let hdr = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            &hdr as *const DROPFILES as *const u8,
            buf.as_mut_ptr(),
            header_size,
        );
    }
    for (i, w) in wide.iter().enumerate() {
        let off = header_size + i * 2;
        buf[off..off + 2].copy_from_slice(&w.to_le_bytes());
    }
    buf
}

#[cfg(windows)]
mod win {
    use super::pack_hdrop;
    use std::path::PathBuf;
    use windows::core::{implement, BOOL, Error, HRESULT};
    use windows::Win32::Foundation::{
        GlobalFree, HGLOBAL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
        DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, S_FALSE, S_OK,
    };
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl,
        IEnumSTATDATA, FORMATETC,
        STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, CF_HDROP, DROPEFFECT, DROPEFFECT_NONE,
    };

    // windows crate 的 OleInitialize 返回 Result<()>，S_FALSE（已初始化）被映射成 Ok，
    // 分不清「本次首次初始化 S_OK」与「别人已初始化 S_FALSE」；直接调 ole32 原始签名拿 HRESULT。
    #[link(name = "ole32")]
    extern "system" {
        #[link_name = "OleInitialize"]
        fn ole_initialize_raw(pvreserved: *mut core::ffi::c_void) -> HRESULT;
        #[link_name = "OleUninitialize"]
        fn ole_uninitialize_raw();
    }
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;

    // 剪贴板兜底用 user32 原始签名，避免新增 windows feature
    #[link(name = "user32")]
    extern "system" {
        #[link_name = "OpenClipboard"]
        fn open_clipboard_raw(hwnd: *mut core::ffi::c_void) -> i32;
        #[link_name = "EmptyClipboard"]
        fn empty_clipboard_raw() -> i32;
        #[link_name = "SetClipboardData"]
        fn set_clipboard_data_raw(format: u32, hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        #[link_name = "CloseClipboard"]
        fn close_clipboard_raw() -> i32;
    }

    /// 把 CF_HDROP 放进剪贴板：拖放目标不接受时，用户 Ctrl+V 也能把文件粘过去。
    /// 成功后 HGLOBAL 所有权归系统，不再释放。
    pub(super) unsafe fn copy_hdrop_to_clipboard(blob: &[u8]) -> bool {
        let h = match alloc_hglobal(blob) {
            Ok(h) => h,
            Err(_) => return false,
        };
        if open_clipboard_raw(std::ptr::null_mut()) == 0 {
            let _ = GlobalFree(Some(h));
            return false;
        }
        let _ = empty_clipboard_raw();
        let r = set_clipboard_data_raw(CF_HDROP.0 as u32, h.0);
        let _ = close_clipboard_raw();
        if r.is_null() {
            let _ = GlobalFree(Some(h));
            false
        } else {
            true
        }
    }

    unsafe fn alloc_hglobal(bytes: &[u8]) -> Result<HGLOBAL, String> {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())
            .map_err(|e| format!("GlobalAlloc 失败: {}", e))?;
        let p = GlobalLock(h);
        if p.is_null() {
            let _ = GlobalFree(Some(h));
            return Err("GlobalLock 失败".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }

    /// 复制一份 HGLOBAL：STGMEDIUM 的所有权归调用方（拖放目标），不能直接返回原始句柄
    unsafe fn dup_hglobal(src: HGLOBAL, size: usize) -> Result<HGLOBAL, String> {
        let p = GlobalLock(src);
        if p.is_null() {
            return Err("GlobalLock 源 HGLOBAL 失败".into());
        }
        let bytes = std::slice::from_raw_parts(p as *const u8, size);
        let out = alloc_hglobal(bytes);
        let _ = GlobalUnlock(src);
        out
    }

    /// 拖放数据对象：只提供 CF_HDROP（TYMED_HGLOBAL）
    #[implement(IDataObject)]
    struct FileDataObject {
        /// 原始 HGLOBAL 句柄数值（跨方法共享，不可由数据对象释放）
        hglobal: usize,
        size: usize,
    }

    #[allow(non_snake_case)]
    impl IDataObject_Impl for FileDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            unsafe {
                if pformatetcin.is_null() {
                    return Err(Error::from(windows::Win32::Foundation::E_INVALIDARG));
                }
                let fmt = &*pformatetcin;
                let want_hdrop = fmt.cfFormat == CF_HDROP.0;
                let want_hglobal = (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) != 0;
                if !(want_hdrop && want_hglobal) {
                    return Err(Error::from(DV_E_FORMATETC));
                }
                let dup = dup_hglobal(HGLOBAL(self.hglobal as *mut core::ffi::c_void), self.size)
                    .map_err(|_| Error::from(E_OUTOFMEMORY))?;
                Ok(STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: dup },
                    pUnkForRelease: core::mem::ManuallyDrop::new(None),
                })
            }
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            unsafe {
                if pformatetc.is_null() {
                    return windows::Win32::Foundation::E_INVALIDARG;
                }
                let fmt = &*pformatetc;
                if fmt.cfFormat == CF_HDROP.0 && (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) != 0 {
                    S_OK
                } else {
                    DV_E_FORMATETC
                }
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            _pformatectin: *const FORMATETC,
            _pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            E_NOTIMPL
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: BOOL,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
            // 1 = DATADIR_GET。以前返回 E_NOTIMPL：部分拖放目标（聊天窗口等）先枚举格式
            // 再决定是否接受，枚举不到 CF_HDROP 就直接拒绝，表现为「拖到哪都不行」。
            if dwdirection != 1 {
                return Err(Error::from(E_NOTIMPL));
            }
            Ok(EnumHdrop { index: std::sync::atomic::AtomicUsize::new(0) }.into())
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: windows::core::Ref<IAdviseSink>,
        ) -> windows::core::Result<u32> {
            Err(Error::from(E_NOTIMPL))
        }

        fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }

        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(Error::from(E_NOTIMPL))
        }
    }

    /// CF_HDROP 格式枚举器：只枚举一项（CF_HDROP / TYMED_HGLOBAL）
    #[implement(IEnumFORMATETC)]
    struct EnumHdrop {
        index: std::sync::atomic::AtomicUsize,
    }

    fn hdrop_formatetc() -> FORMATETC {
        FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: 1, // DVASPECT_CONTENT
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        }
    }

    #[allow(non_snake_case)]
    impl IEnumFORMATETC_Impl for EnumHdrop_Impl {
        fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
            use std::sync::atomic::Ordering;
            if rgelt.is_null() {
                return windows::Win32::Foundation::E_INVALIDARG;
            }
            let cur = self.index.load(Ordering::SeqCst);
            let mut fetched = 0u32;
            if cur == 0 && celt >= 1 {
                unsafe { *rgelt = hdrop_formatetc() };
                fetched = 1;
                self.index.store(1, Ordering::SeqCst);
            }
            if !pceltfetched.is_null() {
                unsafe { *pceltfetched = fetched };
            }
            if fetched == celt { S_OK } else { windows::Win32::Foundation::S_FALSE }
        }

        fn Skip(&self, celt: u32) -> windows::core::Result<()> {
            use std::sync::atomic::Ordering;
            let cur = self.index.load(Ordering::SeqCst);
            let next = cur.saturating_add(celt as usize).min(1);
            self.index.store(next, Ordering::SeqCst);
            // trait 返回 Result：跳不够用 Err(S_FALSE) 表达，implement 垫片会原样把
            // S_FALSE 作为 HRESULT 返回给调用方（与 Next 返回 S_FALSE 语义一致）
            if cur + celt as usize <= 1 { Ok(()) } else { Err(Error::from(S_FALSE)) }
        }

        fn Reset(&self) -> windows::core::Result<()> {
            self.index.store(0, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }

        fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
            Ok(EnumHdrop {
                index: std::sync::atomic::AtomicUsize::new(
                    self.index.load(std::sync::atomic::Ordering::SeqCst),
                ),
            }
            .into())
        }
    }

    /// 拖出隐藏：拖放开始时收集本进程可见的顶层窗口（主窗/小窗等）及其物理矩形。
    /// 鼠标拖出全部窗口框外后，用 ShowWindowAsync 异步隐藏它们（只做一次）：
    /// 异步投递不阻塞 DoDragDrop 模态循环，鼠标捕获在 OLE 手里，拖拽不中断，
    /// 落点（桌面/其它窗口）不再被工具窗口挡住。还在框内时绝不隐藏。
    #[derive(Clone, Copy)]
    struct OwnWindow {
        hwnd: isize,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    unsafe extern "system" fn collect_own_window(
        hwnd: windows::Win32::Foundation::HWND,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> BOOL {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        };
        let out = lparam.0 as *mut Vec<OwnWindow>;
        if out.is_null() {
            return BOOL(0);
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        if pid != GetCurrentProcessId() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return BOOL(1);
        }
        // 只收主窗/小窗这类真窗口，滤掉输入法候选、提示气泡等小窗
        if rect.right - rect.left < 100 || rect.bottom - rect.top < 60 {
            return BOOL(1);
        }
        (*out).push(OwnWindow {
            hwnd: hwnd.0 as isize,
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        });
        BOOL(1)
    }

    fn collect_own_windows() -> Vec<OwnWindow> {
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
        let mut windows: Vec<OwnWindow> = Vec::new();
        unsafe {
            let _ = EnumWindows(
                Some(collect_own_window),
                LPARAM(&mut windows as *mut Vec<OwnWindow> as isize),
            );
        }
        windows
    }

    /// 鼠标已越出全部自身窗口框外时，异步隐藏它们（只做一次）
    fn maybe_hide_own_windows(
        windows: &[OwnWindow],
        hidden: &std::sync::atomic::AtomicBool,
    ) {
        use std::sync::atomic::Ordering;
        use windows::Win32::Foundation::{HWND, POINT};
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, ShowWindowAsync, SW_HIDE};
        if windows.is_empty() || hidden.load(Ordering::SeqCst) {
            return;
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let inside = windows.iter().any(|w| {
            pt.x >= w.left && pt.x < w.right && pt.y >= w.top && pt.y < w.bottom
        });
        if inside {
            return;
        }
        hidden.store(true, Ordering::SeqCst);
        for w in windows {
            unsafe {
                let _ = ShowWindowAsync(HWND(w.hwnd as *mut core::ffi::c_void), SW_HIDE);
            }
        }
    }

    /// 拖放源：按 Esc 取消；左键松开即放下；其余保持默认光标。
    /// 启动宽限：拖放由前端 IPC 触发（不是鼠标消息里直接发起），DoDragDrop
    /// 头几次回调的 grfkeystate 可能还没带上 MK_LBUTTON，旧实现据此立刻返回
    /// DRAGDROP_S_DROP，表现为「有拖拽效果但拖不出来」。故前 300ms 不判放下，
    /// 之后以物理按键状态 GetAsyncKeyState 为准，不看 grfkeystate。
    #[implement(IDropSource)]
    struct FileDropSource {
        started: std::time::Instant,
        own_windows: Vec<OwnWindow>,
        hidden: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    #[allow(non_snake_case)]
    impl IDropSource_Impl for FileDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            _grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            if self.started.elapsed() < std::time::Duration::from_millis(300) {
                return S_OK;
            }
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
            if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 {
                // 还按着拖：越出程序框外就隐藏主窗/小窗，不挡落点；框内不隐藏
                maybe_hide_own_windows(&self.own_windows, &self.hidden);
                S_OK
            } else {
                DRAGDROP_S_DROP
            }
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            // 与 QueryContinueDrag 双保险：任一回调先发现越出框外就隐藏（只做一次）
            if self.started.elapsed() >= std::time::Duration::from_millis(300) {
                maybe_hide_own_windows(&self.own_windows, &self.hidden);
            }
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    /// 在独立线程内执行 DoDragDrop（阻塞直到放下或取消）
    pub fn drag_files_blocking(paths: &[PathBuf]) -> Result<String, String> {
        if paths.is_empty() {
            return Err("没有可拖出的文件".into());
        }
        let blob = pack_hdrop(paths);
        unsafe {
            // 关键修复：DoDragDrop 必须在拥有鼠标的 UI 主线程调用（命令已改同步、主线程执行）。
            // 以前 async + spawn_blocking 在线程池里拖：鼠标捕获在 WebView2 手里、
            // 拖放模态循环不在 UI 线程，真机表现为按住拖到桌面/聊天窗口毫无反应。
            // 先确认左键还按着（已松开就明确报错，不假装取消）。
            // 不再 ReleaseCapture：DoDragDrop 自己会 SetCapture；提前释放会让
            // WebView2 收到 WM_CAPTURECHANGED 并合成 pointerup，反而干扰拖放启动。
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
            if GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
                return Err("鼠标已松开，拖出未启动：按住图片拖动、到目标处再松手".into());
            }
            // 主线程上 WebView2 已 OleInitialize（返回 S_FALSE）；只有本次首次初始化（S_OK）
            // 才配对 OleUninitialize，否则会把 WebView2 的 OLE 一起卸载。
            let ole_hr = ole_initialize_raw(std::ptr::null_mut());
            if ole_hr.is_err() {
                return Err(format!("OleInitialize 失败: {}", Error::from(ole_hr).message()));
            }
            let h = match alloc_hglobal(&blob) {
                Ok(h) => h,
                Err(e) => {
                    if ole_hr == S_OK {
                        ole_uninitialize_raw();
                    }
                    return Err(e);
                }
            };
            let data: IDataObject = FileDataObject {
                hglobal: h.0 as usize,
                size: blob.len(),
            }
            .into();
            let hidden_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let source: IDropSource = FileDropSource {
                started: std::time::Instant::now(),
                // 拖放开始时记下主窗/小窗位置：拖出框外后隐藏，不挡落点
                own_windows: collect_own_windows(),
                hidden: hidden_flag.clone(),
            }
            .into();
            let mut effect = DROPEFFECT_NONE;
            let drag_started = std::time::Instant::now();
            // 只允许 COPY，绝不 MOVE：以前 COPY|MOVE 拖到桌面会把批次原文件移走，
            // 第二次拖同一项就报文件不存在。目标不接受 COPY 时走下方剪贴板兜底。
            let hr = DoDragDrop(&data, &source, DROPEFFECT(1), &mut effect);
            let drag_ms = drag_started.elapsed().as_millis();
            // 先释放 COM 对象，再 OleUninitialize，避免卸载 OLE 后再 Release
            drop(source);
            drop(data);
            let _ = GlobalFree(Some(h));
            if ole_hr == S_OK {
                ole_uninitialize_raw();
            }
            // 每次拖放结果记一行日志，真机再出问题能看卡在哪（hr/effect/时长）
            {
                use std::io::Write;
                let log_path = crate::app_info::root_dir().join("drag-out.log");
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                {
                    let _ = writeln!(
                        f,
                        "{} files={} hr=0x{:08X} effect={} ms={} hid={}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                        paths.len(),
                        hr.0 as u32,
                        effect.0,
                        drag_ms,
                        hidden_flag.load(std::sync::atomic::Ordering::SeqCst) as u8
                    );
                }
            }
            if hr.is_ok() && effect.0 != DROPEFFECT_NONE.0 {
                Ok(format!("已拖出 {} 个文件", paths.len()))
            } else if hr == DRAGDROP_S_CANCEL {
                Ok("已取消拖出".into())
            } else if hr == DRAGDROP_S_DROP || hr.is_ok() {
                // 放下了但目标没接受（effect=NONE）：兜底复制到剪贴板，Ctrl+V 可粘
                if copy_hdrop_to_clipboard(&blob) {
                    Ok(format!(
                        "目标没接受拖放，已把 {} 个文件复制到剪贴板，到聊天或文件夹按 Ctrl+V 粘贴",
                        paths.len()
                    ))
                } else {
                    Ok("目标没接受拖放，剪贴板兜底也失败".into())
                }
            } else {
                Err(format!(
                    "拖出失败: {}（hr=0x{:08X}，{}ms）",
                    Error::from(hr).message(),
                    hr.0 as u32,
                    drag_ms
                ))
            }
        }
    }
}

/// 阻塞式入口：把给定文件以 CF_HDROP 拖出（供命令与测试调用）
pub fn drag_paths_blocking(paths: Vec<PathBuf>) -> Result<String, String> {
    let existing: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
    if existing.is_empty() {
        return Err("批次里没有可拖出的文件（可能已被清空或删除）".into());
    }
    #[cfg(windows)]
    {
        win::drag_files_blocking(&existing)
    }
    #[cfg(not(windows))]
    {
        let _ = existing;
        Err("整批拖出目前仅支持 Windows".into())
    }
}

/// 命令：拖出整批或指定项（ids 为空/缺省 → 整批，按批次顺序）
/// 同步命令在 Tauri 主线程执行：DoDragDrop 的模态循环必须跑在拥有鼠标的 UI 线程，
/// 不能 spawn_blocking 到线程池（那正是真机拖不动的根因）。模态期间消息泵照常转。
#[tauri::command]
pub fn drag_out_batch(
    window: tauri::WebviewWindow,
    ids: Option<Vec<String>>,
) -> Result<String, String> {
    let sel = ids.filter(|v| !v.is_empty());
    let paths: Vec<PathBuf> = crate::store::batch::ordered_paths(sel)
        .into_iter()
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        return Err("批次为空，先截几张图再拖出".into());
    }
    let _ = window.set_focus();
    drag_paths_blocking(paths)
}

/// 命令：把勾选截图文件复制到剪贴板（CF_HDROP 多文件），
/// 用户去微信/QQ/文件夹 Ctrl+V 直接粘贴。返回实际复制的文件数。
#[tauri::command]
pub fn copy_files_to_clipboard(paths: Vec<String>) -> Result<usize, String> {
    let existing: Vec<PathBuf> = paths
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    if existing.is_empty() {
        return Err("没有可复制的文件，先勾选截图".into());
    }
    #[cfg(windows)]
    {
        let blob = pack_hdrop(&existing);
        // 剪贴板可能被别的程序短暂占用，重试几次
        for attempt in 0..5 {
            if unsafe { win::copy_hdrop_to_clipboard(&blob) } {
                return Ok(existing.len());
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
        Err("复制失败：剪贴板被别的程序占用，稍后再试".into())
    }
    #[cfg(not(windows))]
    {
        let _ = existing;
        Err("复制文件到剪贴板目前仅支持 Windows".into())
    }
}

/// 命令：按文件路径拖出（主窗右侧预览/历史库勾选多张一次拖出全部原文件）。
/// 与 drag_out_batch 共用 drag_paths_blocking，拖出隐藏逻辑自动生效。
#[tauri::command]
pub fn drag_out_paths(
    window: tauri::WebviewWindow,
    paths: Vec<String>,
) -> Result<String, String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if paths.is_empty() {
        return Err("没有可拖出的文件，先勾选截图".into());
    }
    let _ = window.set_focus();
    drag_paths_blocking(paths)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    #[test]
    fn pack_hdrop_is_readable_by_shell_dragqueryfile() {
        let p1 = PathBuf::from(r"C:\tmp\a b.png");
        let p2 = PathBuf::from(r"D:\批次\二.jpg");
        let blob = pack_hdrop(&[p1.clone(), p2.clone()]);
        assert_eq!(&blob[0..4], &20u32.to_le_bytes(), "pFiles 偏移应为 20");
        assert_eq!(&blob[16..20], &1u32.to_le_bytes(), "fWide 应为 1");

        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, blob.len()).unwrap();
            let p = GlobalLock(h);
            std::ptr::copy_nonoverlapping(blob.as_ptr(), p as *mut u8, blob.len());
            let _ = GlobalUnlock(h);
            let drop = HDROP(h.0);
            assert_eq!(DragQueryFileW(drop, 0xFFFF_FFFF, None), 2, "文件数应为 2");
            let mut buf = [0u16; 64];
            let n = DragQueryFileW(drop, 0, Some(&mut buf));
            let got = String::from_utf16_lossy(&buf[..n as usize]);
            assert_eq!(got, r"C:\tmp\a b.png");
            let mut buf2 = [0u16; 64];
            let n2 = DragQueryFileW(drop, 1, Some(&mut buf2));
            let got2 = String::from_utf16_lossy(&buf2[..n2 as usize]);
            assert_eq!(got2, r"D:\批次\二.jpg");
            let _ = GlobalFree(Some(HGLOBAL(h.0)));
        }
    }
}
