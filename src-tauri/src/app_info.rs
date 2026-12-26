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
        } else if !get_autostart() {
            // 注册表里确实没有这一项，才是原本就关闭
            Ok("开机自启原本就是关闭状态".into())
        } else {
            // 值还在却删不掉（权限等）是真失败，不冒充原本关闭
            let detail = String::from_utf8_lossy(&out.stderr);
            let detail = detail.trim();
            Err(if detail.is_empty() {
                format!("关闭开机自启失败（reg delete 退出码 {:?}）", out.status.code())
            } else {
                format!("关闭开机自启失败: {}", detail)
            })
        }
    }
}

// ===== 运行日志：落盘 <图片>/截屏标注工具/logs/app.log，滚动上限 =====
// 只记时间/级别/模块/错误信息；写入前脱敏，密钥/token 类长串绝不落盘。
pub fn log_dir() -> PathBuf { ensure(root_dir().join("logs")) }
fn log_path() -> PathBuf { log_dir().join("app.log") }
const LOG_MAX_BYTES: u64 = 512 * 1024;

fn sanitize_log(s: &str) -> String {
    // 脱敏：疑似密钥的长串（AKID 开头 / 32 位以上连续字母数字）打码；换行压成空格防伪造行
    let mut out = String::with_capacity(s.len());
    for token in s.split_whitespace() {
        let alnum = token.chars().filter(|c| c.is_ascii_alphanumeric()).count();
        if token.starts_with("AKID") || alnum >= 32 {
            out.push_str("*** ");
        } else {
            out.push_str(token);
            out.push(' ');
        }
    }
    out.trim().chars().take(500).collect()
}

pub fn write_log(level: &str, module: &str, message: &str) {
    // 多线程同时写日志（小窗轮询失败、后端命令失败、窗口建毁）必须串行：
    // 无锁时滚动截断与追加会互相踩，错误行可能被截掉或交错，正是
    // 2026-12-24 真机失败在 app.log 里查不到的原因之一。锁中毒也恢复继续写。
    static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = log_path();
    // 滚动：超上限保留后半段
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > LOG_MAX_BYTES {
            if let Ok(text) = fs::read_to_string(&path) {
                let keep: String = text.chars().skip(text.chars().count() / 2).collect();
                let _ = fs::write(&path, keep);
            }
        }
    }
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("[{}] [{}] [{}] {}\n", now, sanitize_log(level), sanitize_log(module), sanitize_log(message));
    use std::io::Write as _;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 限频日志：同一 key 在 interval_sec 内只写一次，防轮询失败刷屏把
/// 真正的第一条错误滚出日志。key 用固定字符串（如 "list_batch"）。
pub fn write_log_rate_limited(key: &str, interval_sec: u64, level: &str, module: &str, message: &str) {
    static LAST: std::sync::Mutex<Option<std::collections::HashMap<String, std::time::Instant>>> =
        std::sync::Mutex::new(None);
    let now = std::time::Instant::now();
    {
        let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(Default::default);
        if let Some(t) = map.get(key) {
            if now.duration_since(*t).as_secs() < interval_sec {
                return;
            }
        }
        map.insert(key.to_string(), now);
    }
    write_log(level, module, message);
}

// async：前端报错落日志不能再走主线程同步命令——主线程/窗口正出问题时
// 同步命令自己先失败，错误永远记不下来（2026-12-24 真机无记录）。
#[tauri::command(async)]
pub fn write_app_log(level: String, module: String, message: String) {
    write_log(&level, &module, &message);
}

#[tauri::command]
pub fn read_app_log() -> String {
    match fs::read_to_string(log_path()) {
        Ok(text) => {
            // 只回最近约 300 行，查看不卡
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(300);
            lines[start..].join("\n")
        }
        Err(_) => String::new(),
    }
}

#[tauri::command]
pub fn clear_app_log() -> Result<String, String> {
    fs::write(log_path(), "").map_err(|e| format!("清空日志失败: {}", e))?;
    Ok("日志已清空".into())
}

#[tauri::command]
pub fn open_app_log_dir() -> Result<String, String> {
    let dir = log_dir();
    std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("打开日志文件夹失败: {}", e))?;
    Ok(format!("已打开 {}", dir.to_string_lossy()))
}
