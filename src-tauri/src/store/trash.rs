// 删除撤销暂存区：删除先把文件移到 <根目录>/.trash/<id>/ 并写 manifest，
// 60 秒内可撤销（文件移回原位 + 恢复批次/历史索引）；到期后台线程真删。
// 关闭撤销提示只隐藏提示，不真删——文件仍保留到 60 秒到期，防误点关闭丢撤销机会。
use crate::store::batch::BatchItem;
use crate::store::db::AssetRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const UNDO_WINDOW_SEC: u64 = 60;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashResult {
    pub ok: bool,
    pub message: String,
    pub trash_id: Option<String>,
    pub count: usize,
    pub expires_in_sec: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileEntry {
    orig: String,
    staged: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    id: String,
    expires_at_ms: i64,
    count: usize,
    files: Vec<FileEntry>,
    batch_items: Vec<BatchItem>,
    assets: Vec<AssetRecord>,
}

fn trash_root() -> PathBuf {
    let d = crate::app_info::root_dir().join(".trash");
    let _ = fs::create_dir_all(&d);
    d
}

fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

fn move_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    // 跨卷等 rename 失败时复制+删源
    fs::copy(src, dst).map_err(|e| format!("移动文件失败: {}", e))?;
    fs::remove_file(src).map_err(|e| format!("移动后删源失败: {}", e))?;
    Ok(())
}

/// 只暂存应用根目录内的真实文件；根目录外的文件不移动不删除（只删索引，撤销恢复索引）
fn stage(
    count: usize,
    paths: Vec<String>,
    batch_items: Vec<BatchItem>,
    assets: Vec<AssetRecord>,
) -> Result<String, String> {
    purge_expired();
    let root = crate::app_info::root_dir();
    let root_canon = fs::canonicalize(&root).unwrap_or(root);
    let id = format!(
        "t_{}_{}",
        now_ms(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0) % 1_000_000
    );
    let dir = trash_root().join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建暂存目录失败: {}", e))?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut files: Vec<FileEntry> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        if p.trim().is_empty() || !seen.insert(p.clone()) {
            continue;
        }
        let canon = match fs::canonicalize(p) {
            Ok(c) if c.is_file() && c.starts_with(&root_canon) => c,
            _ => continue,
        };
        let name = canon
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        let staged = dir.join(format!("{:03}_{}", i, name));
        move_file(&canon, &staged)?;
        files.push(FileEntry {
            orig: p.clone(),
            staged: staged.to_string_lossy().to_string(),
        });
    }
    let manifest = Manifest {
        id: id.clone(),
        expires_at_ms: now_ms() + (UNDO_WINDOW_SEC as i64) * 1000,
        count,
        files,
        batch_items,
        assets,
    };
    let txt = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    fs::write(dir.join("manifest.json"), txt).map_err(|e| format!("写暂存清单失败: {}", e))?;
    Ok(id)
}

fn result(ok: bool, message: String, trash_id: Option<String>, count: usize) -> TrashResult {
    TrashResult {
        ok,
        message,
        trash_id,
        count,
        expires_in_sec: UNDO_WINDOW_SEC,
    }
}

/// 小窗删除（单/多选）：批次副本+原文件+历史记录一起进暂存，60 秒可撤销
pub fn delete_batch(ids: &[String]) -> Result<TrashResult, String> {
    let items = crate::store::batch::items_by_ids(ids);
    if items.is_empty() {
        return Ok(result(false, "批次中未找到要删除的项".into(), None, 0));
    }
    let sources: Vec<String> = items
        .iter()
        .map(|i| i.source.clone())
        .filter(|s| !s.trim().is_empty())
        .collect();
    let assets = crate::store::db::assets_by_paths(&sources);
    let mut paths: Vec<String> = Vec::new();
    for it in &items {
        paths.push(it.path.clone());
        paths.push(it.thumb.clone());
        paths.push(it.source.clone());
    }
    for a in &assets {
        paths.push(a.path.clone());
        paths.push(a.thumb.clone());
    }
    let count = items.len();
    let trash_id = stage(count, paths, items.clone(), assets.clone())?;
    crate::store::batch::remove_items_from_index(ids);
    let asset_ids: Vec<String> = assets.iter().map(|a| a.id.clone()).collect();
    crate::store::db::delete_asset_records(&asset_ids);
    Ok(result(
        true,
        format!("已删除 {} 项，{} 秒内可撤销", count, UNDO_WINDOW_SEC),
        Some(trash_id),
        count,
    ))
}

/// 主窗删除历史截图（单/批量）：原文件+缩略图+记录+批次引用一起进暂存
pub fn delete_assets(ids: &[String]) -> Result<TrashResult, String> {
    let assets = crate::store::db::assets_by_ids(ids);
    if assets.is_empty() {
        return Ok(result(false, "未找到要删除的截图".into(), None, 0));
    }
    let asset_paths: Vec<String> = assets.iter().map(|a| a.path.clone()).collect();
    let batch_items = crate::store::batch::items_by_sources(&asset_paths);
    let mut paths: Vec<String> = Vec::new();
    for a in &assets {
        paths.push(a.path.clone());
        paths.push(a.thumb.clone());
    }
    for it in &batch_items {
        paths.push(it.path.clone());
        paths.push(it.thumb.clone());
        paths.push(it.source.clone());
    }
    let count = assets.len();
    let trash_id = stage(count, paths, batch_items.clone(), assets.clone())?;
    let asset_ids: Vec<String> = assets.iter().map(|a| a.id.clone()).collect();
    crate::store::db::delete_asset_records(&asset_ids);
    let batch_ids: Vec<String> = batch_items.iter().map(|i| i.id.clone()).collect();
    crate::store::batch::remove_items_from_index(&batch_ids);
    Ok(result(
        true,
        format!("已删除 {} 张，{} 秒内可撤销", count, UNDO_WINDOW_SEC),
        Some(trash_id),
        count,
    ))
}

/// 删除一组应用根目录内文件（录音/录屏整会话）：进暂存，60 秒可撤销；
/// batch_items 一并从批次索引移除、撤销时恢复
pub fn delete_paths(
    paths: Vec<String>,
    batch_items: Vec<BatchItem>,
) -> Result<TrashResult, String> {
    let trash_id = stage(1, paths, batch_items.clone(), Vec::new())?;
    let batch_ids: Vec<String> = batch_items.iter().map(|i| i.id.clone()).collect();
    crate::store::batch::remove_items_from_index(&batch_ids);
    Ok(result(
        true,
        format!("已删除，{} 秒内可撤销", UNDO_WINDOW_SEC),
        Some(trash_id),
        1,
    ))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 撤销删除：文件移回原位，恢复批次与历史索引
pub fn undo(id: &str) -> Result<TrashResult, String> {
    if !valid_id(id) {
        return Err("撤销编号无效".into());
    }
    let dir = trash_root().join(id);
    let txt = fs::read_to_string(dir.join("manifest.json"))
        .map_err(|_| "撤销已过期或不存在（超过 60 秒已真删）".to_string())?;
    let manifest: Manifest = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    if now_ms() > manifest.expires_at_ms {
        let _ = fs::remove_dir_all(&dir);
        return Ok(result(false, "已超过 60 秒，无法撤销".into(), None, 0));
    }
    let mut remaining: Vec<FileEntry> = Vec::new();
    for f in &manifest.files {
        let orig = Path::new(&f.orig);
        if orig.exists() {
            // 原位已有新文件：不覆盖，保留暂存等到期清理，并如实报告
            remaining.push(FileEntry {
                orig: f.orig.clone(),
                staged: f.staged.clone(),
            });
            continue;
        }
        if move_file(Path::new(&f.staged), orig).is_err() {
            remaining.push(FileEntry {
                orig: f.orig.clone(),
                staged: f.staged.clone(),
            });
        }
    }
    crate::store::batch::restore_items(&manifest.batch_items);
    crate::store::db::restore_assets(&manifest.assets);
    if remaining.is_empty() {
        let _ = fs::remove_dir_all(&dir);
        Ok(result(
            true,
            format!("已撤销删除，恢复 {} 项", manifest.count),
            None,
            manifest.count,
        ))
    } else {
        // 部分文件原位被占：清单只留未恢复的，到期自动清理
        let m2 = Manifest {
            id: manifest.id.clone(),
            expires_at_ms: manifest.expires_at_ms,
            count: manifest.count,
            files: remaining,
            batch_items: Vec::new(),
            assets: Vec::new(),
        };
        if let Ok(t) = serde_json::to_string_pretty(&m2) {
            let _ = fs::write(dir.join("manifest.json"), t);
        }
        Ok(result(
            false,
            "已恢复列表，但有文件原位已被新文件占用，未覆盖".into(),
            None,
            manifest.count,
        ))
    }
}

/// 清理到期暂存（启动时+后台线程+每次删除前调用，重启后过期也清）
pub fn purge_expired() {
    let root = trash_root();
    let entries = match fs::read_dir(&root) {
        Ok(e) => e,
        Err(_) => return,
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let expired = fs::read_to_string(dir.join("manifest.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Manifest>(&t).ok())
            .map(|m| now_ms() > m.expires_at_ms)
            .unwrap_or(false);
        if expired {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// 后台清理线程：每 15 秒清到期暂存，60 秒到期真删不依赖界面
pub fn start_purge_thread() {
    purge_expired();
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(15));
        purge_expired();
    });
}

#[tauri::command]
pub fn undo_trash(app: tauri::AppHandle, trash_id: String) -> Result<TrashResult, String> {
    let r = undo(&trash_id)?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

#[tauri::command]
pub fn purge_expired_trash() -> Result<String, String> {
    purge_expired();
    Ok("已清理到期暂存".into())
}

/// 确认删除：不等倒计时，立刻真删暂存目录（文件彻底删除，不可撤销）
pub fn confirm(id: &str) -> Result<TrashResult, String> {
    if !valid_id(id) {
        return Err("删除编号无效".into());
    }
    let dir = trash_root().join(id);
    if !dir.is_dir() {
        return Ok(result(false, "已删除或已过期".into(), None, 0));
    }
    let count = fs::read_to_string(dir.join("manifest.json"))
        .ok()
        .and_then(|txt| serde_json::from_str::<Manifest>(&txt).ok())
        .map(|m| m.count)
        .unwrap_or(0);
    fs::remove_dir_all(&dir).map_err(|e| format!("确认删除失败: {}", e))?;
    Ok(result(true, "已确认删除".into(), None, count))
}

#[tauri::command]
pub fn confirm_trash(app: tauri::AppHandle, trash_id: String) -> Result<TrashResult, String> {
    let r = confirm(&trash_id)?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}
