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
        DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, S_OK,
    };
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, FORMATETC,
        STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_HDROP,
        DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;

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

        fn EnumFormatEtc(&self, _dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
            Err(Error::from(E_NOTIMPL))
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

    /// 拖放源：按 Esc 取消；左键松开即放下；其余保持默认光标
    #[derive(Default)]
    #[implement(IDropSource)]
    struct FileDropSource;

    #[allow(non_snake_case)]
    impl IDropSource_Impl for FileDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            // 1 = MK_LBUTTON
            if (grfkeystate.0 & 0x0001) == 0 {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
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
            // DoDragDrop 要求 OLE 已初始化；失败（如已初始化）不致命
            let _ = OleInitialize(None);
            let h = alloc_hglobal(&blob)?;
            let data: IDataObject = FileDataObject {
                hglobal: h.0 as usize,
                size: blob.len(),
            }
            .into();
            let source: IDropSource = FileDropSource.into();
            let mut effect = DROPEFFECT_NONE;
            let hr = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
            // 先释放 COM 对象，再 OleUninitialize，避免卸载 OLE 后再 Release
            drop(source);
            drop(data);
            let _ = GlobalFree(Some(h));
            OleUninitialize();
            if hr.is_ok() && effect.0 != DROPEFFECT_NONE.0 {
                Ok(format!("已拖出 {} 个文件", paths.len()))
            } else if hr == DRAGDROP_S_CANCEL || hr == DRAGDROP_S_DROP || hr.is_ok() {
                Ok("已取消拖出".into())
            } else {
                Err(format!("拖出失败: {}", Error::from(hr).message()))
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
#[tauri::command]
pub async fn drag_out_batch(ids: Option<Vec<String>>) -> Result<String, String> {
    let sel = ids.filter(|v| !v.is_empty());
    let paths: Vec<PathBuf> = crate::store::batch::ordered_paths(sel)
        .into_iter()
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        return Err("批次为空，先截几张图再拖出".into());
    }
    tauri::async_runtime::spawn_blocking(move || drag_paths_blocking(paths))
        .await
        .map_err(|e| format!("拖出任务失败: {}", e))?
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
