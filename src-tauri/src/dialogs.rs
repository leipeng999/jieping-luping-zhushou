// 原生文件对话框（Win32 comdlg32，无需额外插件依赖）
use std::path::PathBuf;

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 选择一个或多个图片文件（PNG/JPG/WebP/GIF），返回绝对路径列表；取消返回空
#[tauri::command(async)]
pub fn pick_image_files(multi: bool) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    {
        pick_files_win(multi, false)
    }
    #[cfg(not(windows))]
    {
        let _ = multi;
        Err("文件对话框仅支持 Windows".into())
    }
}

/// 选择任意单个文件（AI 链接包发大文件用）；取消返回 None
#[tauri::command(async)]
pub fn pick_any_file() -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        let files = pick_files_win(false, true)?;
        Ok(files.into_iter().next())
    }
    #[cfg(not(windows))]
    {
        Err("文件对话框仅支持 Windows".into())
    }
}

/// 选择保存路径；取消返回 None
#[tauri::command(async)]
pub fn pick_save_path(default_name: String, extension: String) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        pick_save_path_win(&default_name, &extension)
    }
    #[cfg(not(windows))]
    {
        let _ = (default_name, extension);
        Err("文件对话框仅支持 Windows".into())
    }
}

#[cfg(windows)]
fn pick_files_win(multi: bool, any_file: bool) -> Result<Vec<String>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, CommDlgExtendedError, OPENFILENAMEW, OFN_ALLOWMULTISELECT,
        OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    };

    let filter: Vec<u16> = if any_file {
        "所有文件\0*.*\0\0".encode_utf16().collect()
    } else {
        "图片文件\0*.png;*.jpg;*.jpeg;*.webp;*.gif\0所有文件\0*.*\0\0"
            .encode_utf16()
            .collect()
    };
    let title: Vec<u16> = if any_file { "选择要发给 AI 的文件\0" } else { "选择图片\0" }
        .encode_utf16()
        .collect();
    let mut buf = vec![0u16; 65536];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
            | if multi { OFN_ALLOWMULTISELECT } else { windows::Win32::UI::Controls::Dialogs::OPEN_FILENAME_FLAGS(0) },
        ..Default::default()
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !ok {
        let err = unsafe { CommDlgExtendedError() };
        if err.0 == 0 {
            return Ok(Vec::new()); // 用户取消
        }
        return Err(format!("打开文件对话框失败（错误码 {}）", err.0));
    }
    // 解析：多选时首段为目录，后续为文件名；单选时整个字符串就是完整路径
    let mut parts: Vec<String> = Vec::new();
    let mut cur: Vec<u16> = Vec::new();
    for &c in &buf {
        if c == 0 {
            if cur.is_empty() {
                break;
            }
            parts.push(String::from_utf16_lossy(&cur));
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    if parts.len() == 1 {
        return Ok(vec![parts[0].clone()]);
    }
    let dir = PathBuf::from(&parts[0]);
    Ok(parts[1..]
        .iter()
        .map(|name| dir.join(name).to_string_lossy().to_string())
        .collect())
}

#[cfg(windows)]
fn pick_save_path_win(default_name: &str, extension: &str) -> Result<Option<String>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetSaveFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_NOCHANGEDIR,
        OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    };

    let ext = extension.trim().trim_start_matches('.').to_lowercase();
    let filter: Vec<u16> = match ext.as_str() {
        "png" => "PNG 图片\0*.png\0所有文件\0*.*\0\0".encode_utf16().collect(),
        "jpg" | "jpeg" => "JPEG 图片\0*.jpg;*.jpeg\0所有文件\0*.*\0\0".encode_utf16().collect(),
        _ => "所有文件\0*.*\0\0".encode_utf16().collect(),
    };
    let title: Vec<u16> = "另存为\0".encode_utf16().collect();
    let def_ext: Vec<u16> = if ext.is_empty() { Vec::new() } else { wide(&ext) };
    let mut buf = vec![0u16; 2048];
    let init: Vec<u16> = default_name.encode_utf16().take(buf.len() - 1).collect();
    buf[..init.len()].copy_from_slice(&init);
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: if def_ext.is_empty() { PCWSTR::null() } else { PCWSTR(def_ext.as_ptr()) },
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let ok = unsafe { GetSaveFileNameW(&mut ofn).as_bool() };
    if !ok {
        let err = unsafe { CommDlgExtendedError() };
        if err.0 == 0 {
            return Ok(None);
        }
        return Err(format!("保存文件对话框失败（错误码 {}）", err.0));
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if end == 0 {
        return Ok(None);
    }
    Ok(Some(String::from_utf16_lossy(&buf[..end])))
}
