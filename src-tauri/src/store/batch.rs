// 跨窗口批次：每张截图独立复制到 batch/items/，维护 batch.json 顺序与缩略图
use crate::store::db::StoreResult;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const BATCH_FILE: &str = "batch.json";

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
    pub id: String,
    /// 批次内的独立副本（删除批次项不影响历史库）
    pub path: String,
    pub thumb: String,
    /// image / recording（本期先用 image，后续录屏沿用）
    pub kind: String,
    pub created_at: String,
    pub width: u32,
    pub height: u32,
}

fn batch_dir() -> PathBuf {
    let d = crate::app_info::root_dir().join("batch");
    let _ = fs::create_dir_all(d.join("items"));
    let _ = fs::create_dir_all(d.join("thumbs"));
    d
}

fn items_dir(dir: &Path) -> PathBuf {
    let d = dir.join("items");
    let _ = fs::create_dir_all(&d);
    d
}

fn load_in(dir: &Path) -> Vec<BatchItem> {
    fs::read_to_string(dir.join(BATCH_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_in(dir: &Path, items: &[BatchItem]) -> Result<(), String> {
    let s = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    fs::write(dir.join(BATCH_FILE), s).map_err(|e| format!("写入批次索引失败: {}", e))
}

fn add_in(
    dir: &Path,
    src: &str,
    width: u32,
    height: u32,
    kind: &str,
) -> Result<BatchItem, String> {
    let src_path = Path::new(src);
    if !src_path.exists() {
        return Err(format!("源文件不存在: {}", src));
    }
    let mut items = load_in(dir);
    let ts = chrono::Local::now().timestamp_millis();
    let mut id = format!("b_{}", ts);
    let mut seq = 0;
    while items.iter().any(|x| x.id == id) {
        seq += 1;
        id = format!("b_{}_{}", ts, seq);
    }
    let dst = items_dir(dir).join(format!("{}.png", id));
    fs::copy(src_path, &dst).map_err(|e| format!("复制到批次失败: {}", e))?;
    let thumb = crate::store::db::make_thumb_for(dir, &id, &dst);
    let item = BatchItem {
        id,
        path: dst.to_string_lossy().to_string(),
        thumb,
        kind: kind.to_string(),
        created_at: chrono::Local::now().to_rfc3339(),
        width,
        height,
    };
    items.push(item.clone());
    save_in(dir, &items)?;
    Ok(item)
}

fn remove_in(dir: &Path, id: &str) -> Result<StoreResult, String> {
    let mut items = load_in(dir);
    if let Some(pos) = items.iter().position(|x| x.id == id) {
        let it = items.remove(pos);
        let _ = fs::remove_file(&it.path);
        if it.thumb != it.path {
            let _ = fs::remove_file(&it.thumb);
        }
        save_in(dir, &items)?;
        Ok(StoreResult { ok: true, message: "已从批次删除并删除本地副本".into() })
    } else {
        Ok(StoreResult { ok: false, message: "批次中未找到该项".into() })
    }
}

fn clear_in(dir: &Path) -> Result<StoreResult, String> {
    let items = load_in(dir);
    let n = items.len();
    for it in &items {
        let _ = fs::remove_file(&it.path);
        if it.thumb != it.path {
            let _ = fs::remove_file(&it.thumb);
        }
    }
    save_in(dir, &[])?;
    Ok(StoreResult { ok: true, message: format!("已清空批次（{} 项）", n) })
}

#[tauri::command]
pub fn list_batch() -> Result<Vec<BatchItem>, String> {
    Ok(load_in(&batch_dir()))
}

/// 供整批拖出使用：按批次顺序返回文件路径；`ids` 有值时只取这些项（顺序按批次）
pub fn ordered_paths(ids: Option<Vec<String>>) -> Vec<String> {
    let items = load_in(&batch_dir());
    match ids {
        None => items.into_iter().map(|x| x.path).collect(),
        Some(want) => {
            let mut out = Vec::new();
            for it in items.iter() {
                if want.iter().any(|w| w == &it.id) {
                    out.push(it.path.clone());
                }
            }
            out
        }
    }
}

#[tauri::command]
pub fn add_batch_item(
    app: tauri::AppHandle,
    path: String,
    width: u32,
    height: u32,
    kind: Option<String>,
) -> Result<BatchItem, String> {
    let item = add_in(&batch_dir(), &path, width, height, kind.as_deref().unwrap_or("image"))?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(item)
}

#[tauri::command]
pub fn remove_batch_item(app: tauri::AppHandle, id: String) -> Result<StoreResult, String> {
    let r = remove_in(&batch_dir(), &id)?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

#[tauri::command]
pub fn clear_batch(app: tauri::AppHandle) -> Result<StoreResult, String> {
    let r = clear_in(&batch_dir())?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "annot_batch_{}_{}_{}",
            tag,
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn batch_keeps_order_and_independent_copy() {
        let d = tmp("order");
        let src = crate::store::db::tests_support::write_png(&d, "src.png", 640, 480);
        let a = add_in(&d, &src, 640, 480, "image").unwrap();
        let b = add_in(&d, &src, 640, 480, "image").unwrap();
        assert_ne!(a.id, b.id, "同一毫秒内 id 不冲突");
        assert_ne!(a.path, src, "批次使用独立副本");
        assert_ne!(a.path, b.path);
        assert!(Path::new(&a.path).exists() && Path::new(&a.thumb).exists());
        let list = load_in(&d);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, a.id);
        assert_eq!(list[1].id, b.id);

        let r = remove_in(&d, &a.id).unwrap();
        assert!(r.ok);
        assert!(!Path::new(&a.path).exists(), "副本文件被删");
        assert!(Path::new(&src).exists(), "源文件不受影响");
        assert_eq!(load_in(&d).len(), 1);

        clear_in(&d).unwrap();
        assert!(load_in(&d).is_empty());
        assert!(!Path::new(&b.path).exists());
        let _ = fs::remove_dir_all(&d);
    }
}
