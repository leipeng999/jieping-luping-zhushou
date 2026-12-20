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
    }
}

/// 用资源管理器打开目录（目录不存在则先创建）
#[tauri::command]
pub fn open_folder(path: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    if p.as_os_str().is_empty() {
        return Err("目录为空".into());
    }
    fs::create_dir_all(&p).map_err(|e| format!("创建目录失败: {}", e))?;
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map_err(|e| format!("打开资源管理器失败: {}", e))?;
    Ok(format!("已打开 {}", p.to_string_lossy()))
}

const AUTOSTART_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_NAME: &str = "ScreenAnnotator";

/// 是否已写入开机自启（读注册表 HKCU Run，不伪造状态）
#[tauri::command]
pub fn get_autostart() -> bool {
    std::process::Command::new("reg")
        .args(["query", AUTOSTART_KEY, "/v", AUTOSTART_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 开启/关闭开机自启：写/删当前用户注册表 Run 项（无需管理员权限）
#[tauri::command]
pub fn set_autostart(enabled: bool) -> Result<String, String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("取程序路径失败: {}", e))?;
        let out = std::process::Command::new("reg")
            .args([
                "add",
                AUTOSTART_KEY,
                "/v",
                AUTOSTART_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\"", exe.to_string_lossy()),
                "/f",
            ])
            .output()
            .map_err(|e| format!("调用注册表失败: {}", e))?;
        if out.status.success() {
            Ok("已开启开机自启（当前用户）".into())
        } else {
            Err(format!("写入注册表失败: {}", String::from_utf8_lossy(&out.stderr).trim()))
        }
    } else {
        let out = std::process::Command::new("reg")
            .args(["delete", AUTOSTART_KEY, "/v", AUTOSTART_NAME, "/f"])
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
