// SQLite 历史库：复制 / 单删 / 清空 / 超500张淘汰 / 真实缩略图
// 删记录同时删文件；启动跑孤儿清理；自动迁移旧版 index.json
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_ASSETS: usize = 500;
const THUMB_MAX: u32 = 320;
const THUMB_QUALITY: u8 = 80;
const DB_FILE: &str = "history.db";
const THUMBS_DIR: &str = "thumbs";

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AssetRecord {
    pub id: String,
    pub path: String,
    /// 真实缩略图文件路径（history/thumbs/<id>.jpg）
    pub thumb: String,
    pub created_at: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// 是否置顶（置顶项排最前）
    #[serde(default)]
    pub pinned: bool,
    /// 来源：shot/delay/long/region/gif/import/ocr 等，空串表示旧记录
    #[serde(default)]
    pub source: String,
    /// 附加 JSON 元信息（delaySec / preset / fps 等）
    #[serde(default)]
    pub meta: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreResult {
    pub ok: bool,
    pub message: String,
}

fn store_dir() -> PathBuf {
    crate::app_info::history_dir()
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join(DB_FILE)
}

fn thumbs_dir(dir: &Path) -> PathBuf {
    let d = dir.join(THUMBS_DIR);
    let _ = fs::create_dir_all(&d);
    d
}

fn open_db(dir: &Path) -> Result<rusqlite::Connection, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建历史目录失败: {}", e))?;
    let conn = rusqlite::Connection::open(db_path(dir))
        .map_err(|e| format!("打开历史库失败: {}", e))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS assets (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL,
            thumb TEXT NOT NULL,
            created_at TEXT NOT NULL,
            width INTEGER NOT NULL,
            height INTEGER NOT NULL,
            bytes INTEGER NOT NULL,
            pinned INTEGER NOT NULL DEFAULT 0,
            source TEXT NOT NULL DEFAULT '',
            meta TEXT NOT NULL DEFAULT '{}'
         );
         CREATE INDEX IF NOT EXISTS idx_assets_created ON assets(created_at);",
    )
    .map_err(|e| format!("初始化历史库失败: {}", e))?;
    migrate_schema(&conn)?;
    migrate_legacy_json(dir, &conn)?;
    Ok(conn)
}

/// 幂等迁移：v1 → v2 增加 pinned/source/meta 三列（旧库无损升级），user_version=2
fn migrate_schema(conn: &rusqlite::Connection) -> Result<(), String> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(assets)")
        .map_err(|e| format!("读取表结构失败: {}", e))?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let has = |name: &str| cols.iter().any(|c| c.eq_ignore_ascii_case(name));
    if !has("pinned") {
        conn.execute("ALTER TABLE assets ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0", [])
            .map_err(|e| format!("迁移 pinned 列失败: {}", e))?;
    }
    if !has("source") {
        conn.execute("ALTER TABLE assets ADD COLUMN source TEXT NOT NULL DEFAULT ''", [])
            .map_err(|e| format!("迁移 source 列失败: {}", e))?;
    }
    if !has("meta") {
        conn.execute("ALTER TABLE assets ADD COLUMN meta TEXT NOT NULL DEFAULT '{}'", [])
            .map_err(|e| format!("迁移 meta 列失败: {}", e))?;
    }
    let _ = conn.pragma_update(None, "user_version", 2);
    Ok(())
}

/// 旧版 `index.json` 首次打开时导入 SQLite；成功后把文件改名为 index.json.migrated
fn migrate_legacy_json(dir: &Path, conn: &rusqlite::Connection) -> Result<(), String> {
    let legacy = dir.join("index.json");
    if !legacy.exists() {
        return Ok(());
    }
    let txt = match fs::read_to_string(&legacy) {
        Ok(t) => t,
        Err(_) => return Ok(()),
    };
    let items: Vec<AssetRecord> = serde_json::from_str(&txt).unwrap_or_default();
    if !items.is_empty() {
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0))
            .unwrap_or(0);
        if count == 0 {
            let mut stmt = conn
                .prepare(
                    "INSERT OR IGNORE INTO assets(id,path,thumb,created_at,width,height,bytes)
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                )
                .map_err(|e| e.to_string())?;
            for a in &items {
                let _ = stmt.execute(rusqlite::params![
                    a.id, a.path, a.thumb, a.created_at, a.width, a.height, a.bytes
                ]);
            }
        }
    }
    let _ = fs::rename(&legacy, dir.join("index.json.migrated"));
    Ok(())
}

/// 生成 320px 缩略图（JPEG）；失败时退回原图路径，保证记录仍可用
pub(crate) fn make_thumb_for(dir: &Path, id: &str, src: &Path) -> String {
    let out = thumbs_dir(dir).join(format!("{}.jpg", id));
    let res = (|| -> Result<(), String> {
        let img = image::open(src).map_err(|e| format!("打开原图失败: {}", e))?;
        let (w, h) = (img.width(), img.height());
        if w == 0 || h == 0 {
            return Err("图片尺寸为 0".into());
        }
        let scale = (THUMB_MAX as f64 / w as f64).min(THUMB_MAX as f64 / h as f64).min(1.0);
        let tw = ((w as f64 * scale).round() as u32).max(1);
        let th = ((h as f64 * scale).round() as u32).max(1);
        let small = if scale < 1.0 {
            img.resize_exact(tw, th, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let file = fs::File::create(&out).map_err(|e| format!("写缩略图失败: {}", e))?;
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
            std::io::BufWriter::new(file),
            THUMB_QUALITY,
        );
        enc.encode_image(&small.to_rgb8())
            .map_err(|e| format!("编码缩略图失败: {}", e))?;
        Ok(())
    })();
    match res {
        Ok(()) => out.to_string_lossy().to_string(),
        Err(e) => {
            eprintln!("[history] 缩略图生成失败（保留原图路径）: {e}");
            src.to_string_lossy().to_string()
        }
    }
}

/// 安全删文件：canonicalize 后必须落在历史目录或应用根目录内才删，
/// 防数据库路径被改/导入异常路径时误删任意文件。根目录外的原文件只删记录不删文件。
fn safe_remove_in(dir: &Path, path: &str) {
    if path.trim().is_empty() {
        return;
    }
    let canon = match fs::canonicalize(path) {
        Ok(c) => c,
        Err(_) => return,
    };
    let roots = [dir.to_path_buf(), crate::app_info::root_dir()];
    let inside = roots.iter().any(|root| {
        fs::canonicalize(root)
            .map(|r| canon.starts_with(&r))
            .unwrap_or(false)
    });
    if inside {
        let _ = fs::remove_file(&canon);
    }
}

fn remove_files(dir: &Path, path: &str, thumb: &str) {
    safe_remove_in(dir, path);
    if thumb != path {
        safe_remove_in(dir, thumb);
    }
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetRecord> {
    Ok(AssetRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        thumb: row.get(2)?,
        created_at: row.get(3)?,
        width: row.get::<_, i64>(4)? as u32,
        height: row.get::<_, i64>(5)? as u32,
        bytes: row.get::<_, i64>(6)? as u64,
        pinned: row.get::<_, i64>(7)? != 0,
        source: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        meta: row.get::<_, Option<String>>(9)?.unwrap_or_else(|| "{}".into()),
    })
}

// ===== 目录参数化的内部实现（便于单测使用临时目录） =====

fn list_assets_in(dir: &Path) -> Result<Vec<AssetRecord>, String> {
    let conn = open_db(dir)?;
    let mut stmt = conn
        .prepare("SELECT id,path,thumb,created_at,width,height,bytes,pinned,source,meta FROM assets ORDER BY pinned DESC, created_at DESC, rowid DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], row_to_record)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

#[allow(dead_code)]
fn save_asset_in(dir: &Path, path: &str, width: u32, height: u32) -> Result<AssetRecord, String> {
    save_asset_full_in(dir, path, width, height, "", "{}")
}

fn save_asset_full_in(
    dir: &Path,
    path: &str,
    width: u32,
    height: u32,
    source: &str,
    meta: &str,
) -> Result<AssetRecord, String> {
    let conn = open_db(dir)?;
    let src = Path::new(path);
    let bytes = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let ts = chrono::Local::now().timestamp_millis();
    let mut id = format!("a_{}", ts);
    // 同一毫秒内多次保存时避免主键冲突
    let mut seq = 0u32;
    loop {
        let exists: i64 = conn
            .query_row("SELECT COUNT(*) FROM assets WHERE id=?1", [&id], |r| r.get(0))
            .unwrap_or(0);
        if exists == 0 {
            break;
        }
        seq += 1;
        id = format!("a_{}_{}", ts, seq);
    }
    let thumb = make_thumb_for(dir, &id, src);
    let meta_text = if meta.trim().is_empty() { "{}" } else { meta.trim() };
    let rec = AssetRecord {
        id: id.clone(),
        path: path.to_string(),
        thumb,
        created_at: chrono::Local::now().to_rfc3339(),
        width,
        height,
        bytes,
        pinned: false,
        source: source.trim().to_string(),
        meta: meta_text.to_string(),
    };
    conn.execute(
        "INSERT INTO assets(id,path,thumb,created_at,width,height,bytes,pinned,source,meta) VALUES (?1,?2,?3,?4,?5,?6,?7,0,?8,?9)",
        rusqlite::params![
            rec.id, rec.path, rec.thumb, rec.created_at, rec.width as i64, rec.height as i64, rec.bytes as i64,
            rec.source, rec.meta
        ],
    )
    .map_err(|e| format!("写入历史库失败: {}", e))?;

    // 超过 500 条淘汰最旧，同时删文件
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0))
        .unwrap_or(0);
    if count > MAX_ASSETS as i64 {
        let overflow = count - MAX_ASSETS as i64;
        let mut stmt = conn
            .prepare("SELECT id,path,thumb FROM assets ORDER BY created_at ASC, rowid ASC LIMIT ?1")
            .map_err(|e| e.to_string())?;
        let olds: Vec<(String, String, String)> = stmt
            .query_map([overflow], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        for (oid, opath, othumb) in olds {
            remove_files(dir, &opath, &othumb);
            let _ = conn.execute("DELETE FROM assets WHERE id=?1", [&oid]);
        }
    }
    Ok(rec)
}

fn delete_asset_in(dir: &Path, id: &str) -> Result<StoreResult, String> {
    let conn = open_db(dir)?;
    let rec: Option<(String, String)> = conn
        .query_row(
            "SELECT path,thumb FROM assets WHERE id=?1",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .ok();
    match rec {
        Some((path, thumb)) => {
            remove_files(dir, &path, &thumb);
            conn.execute("DELETE FROM assets WHERE id=?1", [id])
                .map_err(|e| e.to_string())?;
            Ok(StoreResult { ok: true, message: "已删除记录及文件".into() })
        }
        None => Ok(StoreResult { ok: false, message: "未找到记录".into() }),
    }
}

fn clear_assets_in(dir: &Path) -> Result<StoreResult, String> {
    let conn = open_db(dir)?;
    let mut stmt = conn
        .prepare("SELECT path,thumb FROM assets")
        .map_err(|e| e.to_string())?;
    let items: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    for (path, thumb) in &items {
        remove_files(dir, path, thumb);
    }
    conn.execute("DELETE FROM assets", []).map_err(|e| e.to_string())?;
    Ok(StoreResult { ok: true, message: format!("已清空 {} 条记录", items.len()) })
}

fn clean_orphans_in(dir: &Path) -> Result<StoreResult, String> {
    let conn = open_db(dir)?;
    let mut stmt = conn
        .prepare("SELECT path,thumb FROM assets")
        .map_err(|e| e.to_string())?;
    let keep: Vec<String> = stmt
        .query_map([], |r| {
            Ok(vec![r.get::<_, String>(0)?, r.get::<_, String>(1)?])
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .flatten()
        .collect();
    let is_image = |p: &Path| {
        p.extension()
            .and_then(|s| s.to_str())
            .map(|s| matches!(s.to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
            .unwrap_or(false)
    };
    let mut removed = 0usize;
    // 清理 history 根目录与 thumbs 目录
    let mut scan_dirs = vec![dir.to_path_buf()];
    let td = dir.join(THUMBS_DIR);
    if td.is_dir() {
        scan_dirs.push(td);
    }
    for d in scan_dirs {
        if let Ok(entries) = fs::read_dir(&d) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file()
                    && is_image(&p)
                    && !keep.iter().any(|k| Path::new(k) == p)
                    && fs::remove_file(&p).is_ok()
                {
                    removed += 1;
                }
            }
        }
    }
    Ok(StoreResult { ok: true, message: format!("已清理 {} 个孤儿文件", removed) })
}

fn set_asset_pinned_in(dir: &Path, id: &str, pinned: bool) -> Result<StoreResult, String> {
    let conn = open_db(dir)?;
    let n = conn
        .execute(
            "UPDATE assets SET pinned=?1 WHERE id=?2",
            rusqlite::params![if pinned { 1i64 } else { 0i64 }, id],
        )
        .map_err(|e| format!("更新置顶失败: {}", e))?;
    if n == 0 {
        return Ok(StoreResult { ok: false, message: "未找到记录".into() });
    }
    Ok(StoreResult {
        ok: true,
        message: if pinned { "已置顶".into() } else { "已取消置顶".into() },
    })
}

fn delete_assets_in(dir: &Path, ids: &[String]) -> Result<StoreResult, String> {
    let conn = open_db(dir)?;
    let mut removed = 0usize;
    for id in ids {
        let rec: Option<(String, String)> = conn
            .query_row(
                "SELECT path,thumb FROM assets WHERE id=?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .ok();
        if let Some((path, thumb)) = rec {
            remove_files(dir, &path, &thumb);
            conn.execute("DELETE FROM assets WHERE id=?1", [id])
                .map_err(|e| e.to_string())?;
            removed += 1;
        }
    }
    Ok(StoreResult {
        ok: true,
        message: format!("已删除 {} 条记录及文件", removed),
    })
}

/// 取若干记录的原文件路径（保留备用）
#[allow(dead_code)]
fn asset_paths_in(dir: &Path, ids: &[String]) -> Vec<String> {
    let conn = match open_db(dir) {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for id in ids {
        if let Ok(p) = conn.query_row(
            "SELECT path FROM assets WHERE id=?1",
            [id],
            |r| r.get::<_, String>(0),
        ) {
            out.push(p);
        }
    }
    out
}

/// 按原文件路径删历史记录（含缩略图）：小窗删原文件后同步清历史库
pub(crate) fn delete_assets_by_path(path: &str) -> Result<StoreResult, String> {
    let dir = store_dir();
    let conn = open_db(&dir)?;
    let mut stmt = conn
        .prepare("SELECT id,thumb FROM assets WHERE path=?1")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String)> = stmt
        .query_map([path], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    let mut removed = 0usize;
    for (id, thumb) in &rows {
        if thumb != path {
            safe_remove_in(&dir, thumb);
        }
        conn.execute("DELETE FROM assets WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        removed += 1;
    }
    Ok(StoreResult {
        ok: true,
        message: format!("已清 {} 条历史记录", removed),
    })
}

/// 按 id 取完整记录（删除进暂存前留底，撤销时恢复）
pub(crate) fn assets_by_ids(ids: &[String]) -> Vec<AssetRecord> {
    let dir = store_dir();
    let all = list_assets_in(&dir).unwrap_or_default();
    all.into_iter().filter(|a| ids.iter().any(|i| i == &a.id)).collect()
}

/// 按原文件路径取完整记录
pub(crate) fn assets_by_paths(paths: &[String]) -> Vec<AssetRecord> {
    if paths.is_empty() { return Vec::new(); }
    let dir = store_dir();
    let all = list_assets_in(&dir).unwrap_or_default();
    all.into_iter().filter(|a| paths.iter().any(|p| p == &a.path)).collect()
}

/// 只删记录不动文件（文件已进暂存区）
pub(crate) fn delete_asset_records(ids: &[String]) {
    if ids.is_empty() { return; }
    let dir = store_dir();
    if let Ok(conn) = open_db(&dir) {
        for id in ids {
            let _ = conn.execute("DELETE FROM assets WHERE id=?1", [id]);
        }
    }
}

/// 撤销删除：恢复历史记录（已存在则忽略）
pub(crate) fn restore_assets(records: &[AssetRecord]) {
    if records.is_empty() { return; }
    let dir = store_dir();
    if let Ok(conn) = open_db(&dir) {
        for a in records {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO assets(id,path,thumb,created_at,width,height,bytes,pinned,source,meta) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                rusqlite::params![a.id, a.path, a.thumb, a.created_at, a.width as i64, a.height as i64, a.bytes as i64, if a.pinned { 1i64 } else { 0i64 }, a.source, a.meta],
            );
        }
    }
}

fn save_asset_as_in(dir: &Path, id: &str, dest: &str) -> Result<String, String> {
    let conn = open_db(dir)?;
    let path: String = conn
        .query_row("SELECT path FROM assets WHERE id=?1", [id], |r| r.get(0))
        .map_err(|_| "未找到历史记录".to_string())?;
    let dest = dest.trim();
    if dest.is_empty() {
        return Err("另存路径为空".into());
    }
    let src = fs::read(&path).map_err(|e| format!("读取原图失败（文件可能已被移动）: {}", e))?;
    if let Some(parent) = Path::new(dest).parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(dest, &src).map_err(|e| format!("另存失败: {}", e))?;
    Ok(dest.to_string())
}

fn import_asset_in(dir: &Path, src: &str) -> Result<AssetRecord, String> {
    let p = Path::new(src);
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif") {
        return Err("只支持导入 PNG / JPG / WebP / BMP / GIF 图片".into());
    }
    let (w, h) = image::image_dimensions(p).map_err(|e| format!("不是有效图片: {}", e))?;
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    let cap_dir = crate::app_info::capture_dir();
    fs::create_dir_all(&cap_dir).map_err(|e| format!("创建目录失败: {}", e))?;
    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
    // 重名避让：同一毫秒连导多张也不能互相覆盖
    let mut dest = cap_dir.join(format!("import_{}.{}", ts, ext));
    let mut n = 1;
    while dest.exists() {
        dest = cap_dir.join(format!("import_{}_{}.{}", ts, n, ext));
        n += 1;
    }
    fs::copy(p, &dest).map_err(|e| format!("复制导入文件失败: {}", e))?;
    // 导入的是未编辑原图，和第一次截屏一样标「原」
    save_asset_full_in(
        dir,
        &dest.to_string_lossy(),
        w,
        h,
        "import",
        "{\"original\":true}",
    )
}

// ===== Tauri 命令 =====

#[tauri::command(async)]
pub fn clean_orphans() -> Result<StoreResult, String> {
    clean_orphans_in(&store_dir())
}

#[tauri::command(async)]
pub fn list_assets() -> Result<Vec<AssetRecord>, String> {
    list_assets_in(&store_dir())
}

/// 保存历史记录：`thumb` 参数为兼容旧前端保留但忽略，后端始终生成真实缩略图；
/// `source` / `meta` 可选（旧调用不传也能用）
#[tauri::command(async)]
pub fn save_asset(
    path: String,
    _thumb: Option<String>,
    width: u32,
    height: u32,
    source: Option<String>,
    meta: Option<String>,
) -> Result<AssetRecord, String> {
    save_asset_full_in(
        &store_dir(),
        &path,
        width,
        height,
        source.as_deref().unwrap_or(""),
        meta.as_deref().unwrap_or("{}"),
    )
}

#[tauri::command(async)]
pub fn set_asset_pinned(id: String, pinned: bool) -> Result<StoreResult, String> {
    set_asset_pinned_in(&store_dir(), &id, pinned)
}

/// 批量删除历史截图：先进暂存区，60 秒内可撤销（到期真删原文件）
#[tauri::command(async)]
pub fn delete_assets(
    app: tauri::AppHandle,
    ids: Vec<String>,
) -> Result<crate::store::trash::TrashResult, String> {
    if ids.is_empty() {
        return Ok(crate::store::trash::TrashResult {
            ok: false,
            message: "先勾选要删除的截图".into(),
            trash_id: None,
            count: 0,
            expires_in_sec: crate::store::trash::UNDO_WINDOW_SEC,
        });
    }
    let r = crate::store::trash::delete_assets(&ids)?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

/// 画布文件名改名：只改主名、保留扩展名、只在原目录内改；
/// 同步历史库 path（thumb 若指向原文件一并改）与小窗批次 source，返回新完整路径。
#[tauri::command(async)]
pub fn rename_history_file(
    app: tauri::AppHandle,
    path: String,
    new_name: String,
) -> Result<String, String> {
    let stem = new_name.trim();
    if stem.is_empty() {
        return Err("文件名不能为空".into());
    }
    if stem == "." || stem == ".." || stem.ends_with('.') || stem.ends_with(' ') {
        return Err("文件名不能是 . 或 ..，也不能以点或空格结尾".into());
    }
    if stem
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20)
    {
        return Err("文件名不能包含 \\ / : * ? \" < > |".into());
    }
    let upper = stem.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    );
    if reserved {
        return Err("这个名字是 Windows 保留名，换一个".into());
    }
    let old = Path::new(path.trim());
    let canon = fs::canonicalize(old).map_err(|_| "原文件不存在，可能已被移动或删除".to_string())?;
    if !canon.is_file() {
        return Err("原文件不存在，可能已被移动或删除".into());
    }
    let root = crate::app_info::root_dir();
    let root_canon = fs::canonicalize(&root).unwrap_or(root);
    if !canon.starts_with(&root_canon) {
        return Err("只能改应用保存目录里的图片名".into());
    }
    // 目标目录用前端传的原路径形式拼，避免 canonicalize 的 \\?\ 前缀带进新路径
    let parent = match old.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => canon
            .parent()
            .ok_or_else(|| "找不到原文件所在目录".to_string())?
            .to_path_buf(),
    };
    let ext = canon
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();
    let file_name = if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{}.{}", stem, ext)
    };
    let dest = parent.join(&file_name);
    if dest == canon {
        return Ok(canon.to_string_lossy().to_string());
    }
    // 只改大小写时目标就是自己，Windows 允许，不当同名冲突
    let case_only = canon
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase() == file_name.to_lowercase())
        .unwrap_or(false);
    if dest.exists() && !case_only {
        return Err(format!("已有同名文件「{}」，换个名字", file_name));
    }
    fs::rename(&canon, &dest).map_err(|e| format!("改名失败: {}", e))?;
    let old_s = path.trim().to_string();
    let canon_s = canon.to_string_lossy().to_string();
    let new_s = dest.to_string_lossy().to_string();
    // 同步历史库：path 与原文件相同的记录改到新路径（前端传的路径与 canonical 形式都认）
    let dir = store_dir();
    if let Ok(conn) = open_db(&dir) {
        let _ = conn.execute(
            "UPDATE assets SET path=?1 WHERE path=?2 OR path=?3",
            rusqlite::params![new_s, old_s, canon_s],
        );
        let _ = conn.execute(
            "UPDATE assets SET thumb=?1 WHERE thumb=?2 OR thumb=?3",
            rusqlite::params![new_s, old_s, canon_s],
        );
    }
    crate::store::batch::rename_source(&old_s, &new_s);
    if canon_s != old_s {
        crate::store::batch::rename_source(&canon_s, &new_s);
    }
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(new_s)
}

#[tauri::command(async)]
pub fn save_asset_as(id: String, dest: String) -> Result<String, String> {
    save_asset_as_in(&store_dir(), &id, &dest)
}

#[tauri::command(async)]
pub fn import_asset(src: String) -> Result<AssetRecord, String> {
    import_asset_in(&store_dir(), &src)
}

#[tauri::command(async)]
pub fn delete_asset(
    app: tauri::AppHandle,
    id: String,
) -> Result<crate::store::trash::TrashResult, String> {
    let r = crate::store::trash::delete_assets(std::slice::from_ref(&id))?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

#[tauri::command(async)]
pub fn clear_assets() -> Result<StoreResult, String> {
    clear_assets_in(&store_dir())
}

#[cfg(test)]
pub(crate) mod tests_support {
    use std::path::Path;

    pub fn write_png(dir: &Path, name: &str, w: u32, h: u32) -> String {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]));
        let p = dir.join(name);
        img.save(&p).unwrap();
        p.to_string_lossy().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "annot_db_{}_{}_{}",
            tag,
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_png(dir: &Path, name: &str, w: u32, h: u32) -> String {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]));
        let p = dir.join(name);
        img.save(&p).unwrap();
        p.to_string_lossy().to_string()
    }

    #[test]
    fn sqlite_crud_and_real_thumbnail() {
        let d = tmp_dir("crud");
        let src = write_png(&d, "shot.png", 1280, 800);
        let rec = save_asset_in(&d, &src, 1280, 800).unwrap();
        assert!(Path::new(&rec.thumb).exists(), "必须生成真实缩略图文件");
        assert_ne!(rec.thumb, rec.path, "缩略图路径不能是原图");
        let timg = image::open(&rec.thumb).unwrap();
        assert_eq!((timg.width(), timg.height()), (320, 200), "320px 等比缩略图");

        let list = list_assets_in(&d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, rec.id);
        assert!(Path::new(&db_path(&d)).exists(), "SQLite 文件落盘");

        let r = delete_asset_in(&d, &rec.id).unwrap();
        assert!(r.ok);
        assert!(!Path::new(&rec.path).exists());
        assert!(!Path::new(&rec.thumb).exists());
        assert!(list_assets_in(&d).unwrap().is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn legacy_json_is_migrated_once() {
        let d = tmp_dir("migrate");
        let src = write_png(&d, "old.png", 640, 480);
        let legacy = vec![AssetRecord {
            id: "a_old".into(),
            path: src.clone(),
            thumb: src.clone(),
            created_at: "2026-12-19T00:00:00+08:00".into(),
            width: 640,
            height: 480,
            bytes: 1,
            pinned: false,
            source: String::new(),
            meta: "{}".into(),
        }];
        fs::write(d.join("index.json"), serde_json::to_string(&legacy).unwrap()).unwrap();
        let list = list_assets_in(&d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "a_old");
        assert!(d.join("index.json.migrated").exists());
        assert!(!d.join("index.json").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn clear_removes_files_and_orphans_are_cleaned() {
        let d = tmp_dir("clear");
        let a = save_asset_in(&d, &write_png(&d, "a.png", 400, 300), 400, 300).unwrap();
        let b = save_asset_in(&d, &write_png(&d, "b.png", 400, 300), 400, 300).unwrap();
        assert_eq!(list_assets_in(&d).unwrap().len(), 2);
        // 放一个孤儿图和一个无关非图片文件
        let orphan = write_png(&d, "orphan.png", 100, 100);
        fs::write(d.join("note.txt"), "keep").unwrap();
        clean_orphans_in(&d).unwrap();
        assert!(!orphan.is_empty() && !Path::new(&orphan).exists(), "孤儿图片应被清理");
        assert!(d.join("note.txt").exists(), "非图片文件不应碰");
        assert!(Path::new(&a.thumb).exists() && Path::new(&b.thumb).exists());

        let r = clear_assets_in(&d).unwrap();
        assert!(r.ok && r.message.contains("2"));
        assert!(list_assets_in(&d).unwrap().is_empty());
        assert!(!Path::new(&a.path).exists() && !Path::new(&b.path).exists());
        assert!(!Path::new(&a.thumb).exists() && !Path::new(&b.thumb).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn migration_adds_columns_and_keeps_old_rows() {
        let d = tmp_dir("v1migrate");
        let src = write_png(&d, "old.png", 200, 100);
        // 手工造 v1 旧表（无 pinned/source/meta）
        {
            let conn = rusqlite::Connection::open(db_path(&d)).unwrap();
            conn.execute_batch(
                "CREATE TABLE assets (id TEXT PRIMARY KEY, path TEXT NOT NULL, thumb TEXT NOT NULL, created_at TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, bytes INTEGER NOT NULL);
                 CREATE INDEX idx_assets_created ON assets(created_at);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO assets(id,path,thumb,created_at,width,height,bytes) VALUES ('a_old',?1,?1,'2026-01-01T00:00:00+08:00',200,100,123)",
                [&src],
            )
            .unwrap();
        }
        let list = list_assets_in(&d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "a_old");
        assert!(!list[0].pinned);
        assert_eq!(list[0].source, "");
        assert_eq!(list[0].meta, "{}");
        // 再次打开（幂等迁移）不报错
        let list2 = list_assets_in(&d).unwrap();
        assert_eq!(list2.len(), 1);
        let uv: i64 = rusqlite::Connection::open(db_path(&d))
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 2);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn pinned_ordering_source_meta_and_batch_delete() {
        let d = tmp_dir("pin");
        let a = save_asset_full_in(&d, &write_png(&d, "a.png", 300, 200), 300, 200, "delay", r#"{"delaySec":5}"#).unwrap();
        let b = save_asset_full_in(&d, &write_png(&d, "b.png", 300, 200), 300, 200, "region", r#"{"preset":"左上"}"#).unwrap();
        let c = save_asset_full_in(&d, &write_png(&d, "c.png", 300, 200), 300, 200, "gif", r#"{"fps":10}"#).unwrap();
        let list = list_assets_in(&d).unwrap();
        assert_eq!(list[0].id, c.id, "默认按创建时间倒序");
        assert_eq!(list[0].source, "gif");
        assert_eq!(list[0].meta, r#"{"fps":10}"#);
        assert!(set_asset_pinned_in(&d, &a.id, true).unwrap().ok);
        let list = list_assets_in(&d).unwrap();
        assert_eq!(list[0].id, a.id, "置顶排最前");
        assert!(list[0].pinned);
        assert!(!set_asset_pinned_in(&d, "missing", true).unwrap().ok);
        assert!(set_asset_pinned_in(&d, &a.id, false).unwrap().ok);
        assert_eq!(list_assets_in(&d).unwrap()[0].id, c.id);

        let r = delete_assets_in(&d, &[a.id.clone(), b.id.clone(), "nope".into()]).unwrap();
        assert!(r.ok && r.message.contains("2"));
        assert!(!Path::new(&a.path).exists() && !Path::new(&b.path).exists());
        assert!(Path::new(&c.path).exists());
        assert_eq!(list_assets_in(&d).unwrap().len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_copies_and_import_adds_source() {
        let d = tmp_dir("saveas");
        let src = write_png(&d, "orig.png", 320, 240);
        let rec = save_asset_full_in(&d, &src, 320, 240, "shot", "{}").unwrap();
        let dest = d.join("exported").join("copy.png");
        let out = save_asset_as_in(&d, &rec.id, &dest.to_string_lossy()).unwrap();
        assert_eq!(Path::new(&out), dest.as_path());
        assert!(dest.exists());
        assert_eq!(fs::read(&dest).unwrap(), fs::read(&src).unwrap(), "另存副本内容一致");
        assert!(save_asset_as_in(&d, "missing", "x").is_err());
        assert!(save_asset_as_in(&d, &rec.id, "  ").is_err());

        // import 校验：非图片应失败；有效 PNG 应入库并复制到 captures
        let txt = d.join("not.txt");
        fs::write(&txt, "hello").unwrap();
        assert!(import_asset_in(&d, &txt.to_string_lossy()).is_err());
        let bad = d.join("fake.png");
        fs::write(&bad, "not png").unwrap();
        assert!(import_asset_in(&d, &bad.to_string_lossy()).is_err());
        let imported = import_asset_in(&d, &src).unwrap();
        assert_eq!(imported.source, "import");
        assert_eq!((imported.width, imported.height), (320, 240));
        assert!(Path::new(&imported.path).exists());
        assert!(Path::new(&imported.path).is_file());
        let _ = fs::remove_file(&imported.path);
        let _ = fs::remove_file(&imported.thumb);
        let _ = fs::remove_dir_all(&d);
    }

}
