// 应用目录与真实路径信息：所有落盘位置统一由这里给出，前端设置页展示真实值
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    /// 根目录：<图片>/截屏标注工具
    pub root: String,
    /// 截屏与保存的 PNG
    pub capture_dir: String,
    /// 历史库缩略图/索引
    pub history_dir: String,
    /// 导出《录屏说明.md》目录
    pub export_dir: String,
    /// 录音 WAV 目录
    pub recording_dir: String,
    /// 自定义贴纸目录
    pub sticker_dir: String,
}

pub fn root_dir() -> PathBuf {
    dirs::picture_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("截屏标注工具")
}

fn ensure(dir: PathBuf) -> PathBuf {
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn capture_dir() -> PathBuf { ensure(root_dir().join("captures")) }
pub fn history_dir() -> PathBuf { ensure(root_dir().join("history")) }
pub fn export_dir() -> PathBuf { ensure(root_dir().join("exports")) }
pub fn recording_dir() -> PathBuf { ensure(root_dir().join("recordings")) }
pub fn sticker_dir() -> PathBuf { ensure(root_dir().join("stickers")) }

/// 应用配置文件（热键等设置）：<根目录>/config.json
pub fn config_path() -> PathBuf {
    let root = ensure(root_dir());
    root.join("config.json")
}

#[tauri::command]
pub fn get_app_paths() -> AppPaths {
    let root = ensure(root_dir());
    AppPaths {
        root: root.to_string_lossy().to_string(),
        capture_dir: capture_dir().to_string_lossy().to_string(),
        history_dir: history_dir().to_string_lossy().to_string(),
        export_dir: export_dir().to_string_lossy().to_string(),
        recording_dir: recording_dir().to_string_lossy().to_string(),
        sticker_dir: sticker_dir().to_string_lossy().to_string(),
    }
}

/// 用资源管理器打开目录（不存在则先创建）；传文件路径则打开所在目录并选中该文件
#[tauri::command]
pub fn open_folder(path: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    if p.as_os_str().is_empty() {
        return Err("目录为空".into());
    }
    if p.is_file() {
        // /select, 后紧跟完整路径作为单个参数，中文/空格由 Command 参数传递处理
        let arg = format!("/select,{}", p.to_string_lossy());
        std::process::Command::new("explorer")
            .arg(arg)
            .spawn()
            .map_err(|e| format!("打开资源管理器失败: {}", e))?;
        return Ok(format!("已定位 {}", p.to_string_lossy()));
    }
    fs::create_dir_all(&p).map_err(|e| format!("创建目录失败: {}", e))?;
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map_err(|e| format!("打开资源管理器失败: {}", e))?;
    Ok(format!("已打开 {}", p.to_string_lossy()))
}

/// 用系统默认程序打开文件（播放录音/录屏）；只接受已存在的普通文件
#[tauri::command]
pub fn open_file(path: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    if !p.is_file() {
        return Err(format!("文件不存在: {}", p.to_string_lossy()));
    }
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map_err(|e| format!("打开文件失败: {}", e))?;
    Ok(format!("已用默认程序打开 {}", p.to_string_lossy()))
}


/// 用系统默认浏览器打开外部链接（设置页控制台/下载页）；只允许 https 且无空白/引号，防注入
#[tauri::command]
pub fn open_url(url: String) -> Result<String, String> {
    let u = url.trim();
    if !u.starts_with("https://") || u.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("链接不合法".into());
    }
    let mut cmd = std::process::Command::new("explorer");
    cmd.arg(u);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：不闪进程窗口
    }
    cmd.spawn().map_err(|e| format!("打开浏览器失败: {}", e))?;
    Ok("已在浏览器打开".into())
}

const AUTOSTART_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_NAME: &str = "ScreenAnnotator";

/// 是否已写入开机自启（读注册表 HKCU Run，不伪造状态）
#[tauri::command]
pub fn get_autostart() -> bool {
    let mut cmd = std::process::Command::new("reg");
    cmd.args(["query", AUTOSTART_KEY, "/v", AUTOSTART_NAME]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：查注册表不弹黑窗口
    }
    cmd.output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 开启/关闭开机自启：写/删当前用户注册表 Run 项（无需管理员权限）
#[tauri::command]
pub fn set_autostart(enabled: bool) -> Result<String, String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("取程序路径失败: {}", e))?;
        let mut cmd = std::process::Command::new("reg");
        cmd.args([
            "add",
            AUTOSTART_KEY,
            "/v",
            AUTOSTART_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &format!("\"{}\"", exe.to_string_lossy()),
            "/f",
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：写注册表不弹黑窗口
        }
        let out = cmd
            .output()
            .map_err(|e| format!("调用注册表失败: {}", e))?;
        if out.status.success() {
            Ok("已开启开机自启（当前用户）".into())
        } else {
            Err(format!("写入注册表失败: {}", String::from_utf8_lossy(&out.stderr).trim()))
        }
    } else {
        let mut cmd = std::process::Command::new("reg");
        cmd.args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW：删注册表不弹黑窗口
        }
        let out = cmd
            .output()
            .map_err(|e| format!("调用注册表失败: {}", e))?;
        if out.status.success() {
            Ok("已关闭开机自启".into())
        } else {
            // 本来就不存在也算成功
            Ok("开机自启原本就是关闭状态".into())
        }
    }
}
