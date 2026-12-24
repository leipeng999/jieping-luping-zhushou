// 跨窗口批次：每张截图独立复制到 batch/items/，维护 batch.json 顺序与缩略图
use crate::store::db::StoreResult;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BATCH_FILE: &str = "batch.json";

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
    pub id: String,
    /// 批次内的独立副本
    pub path: String,
    /// 原文件路径（入批时的源文件）；删除时连原文件+历史记录一起删。
    /// 旧批次数据没有此字段，serde default 兼容（旧项只能删批次副本）。
    #[serde(default)]
    pub source: String,
    pub thumb: String,
    /// image / video
    pub kind: String,
    pub created_at: String,
    pub width: u32,
    pub height: u32,
    /// 视频时长（秒），图片/旧数据为 0
    #[serde(default)]
    pub duration_sec: f64,
    /// 原图：第一次截屏、未编辑（前端入批时判定）；旧数据无此字段=false，不乱标
    #[serde(default)]
    pub original: bool,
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

// 批次索引全局锁：list_batch(同步命令,主线程) 与删除/撤销等异步命令会并发
// 读写 batch.json。旧版无锁+直接覆盖写，读者可能读到写一半的文件，
// 解析失败被当成空批次返回，小窗图片整表闪没、下一轮又恢复。
static BATCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn batch_lock() -> std::sync::MutexGuard<'static, ()> {
    BATCH_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 读索引：文件不存在=真空；文件在但为空/解析失败=报错，绝不冒充空批次
/// （前端收到错误会保留现有列表，收到空数组却会把小窗清空）。
/// Windows 上原子改名替换的瞬间、杀毒/同步软件短暂占用时，读会报
/// sharing violation（os error 32）或读到空文件：这类瞬时错误先在后端
/// 隔 60/180ms 重读两次再报错，不把一次占用放大成前端红条。
fn load_in_checked(dir: &Path) -> Result<Vec<BatchItem>, String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(if attempt == 1 { 60 } else { 180 }));
        }
        match fs::read_to_string(dir.join(BATCH_FILE)) {
            Ok(s) => {
                if s.trim().is_empty() {
                    last_err = "批次索引文件为空（可能正被写入）".into();
                    continue;
                }
                match serde_json::from_str(&s) {
                    Ok(items) => return Ok(items),
                    Err(e) => last_err = format!("批次索引解析失败: {}", e),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => last_err = format!("读取批次索引失败: {}", e),
        }
    }
    Err(last_err)
}

fn load_in(dir: &Path) -> Vec<BatchItem> {
    load_in_checked(dir).unwrap_or_default()
}

fn save_in(dir: &Path, items: &[BatchItem]) -> Result<(), String> {
    let s = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    // 原子写：先写临时文件再改名替换，读者永远只看到完整旧版或完整新版，
    // 不会读到截断一半的 batch.json。
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".batch.json.tmp-{}-{}", std::process::id(), seq));
    fs::write(&tmp, &s).map_err(|e| format!("写入批次索引失败: {}", e))?;
    // Windows 改名替换：目标正被读者/杀毒占用时 rename 直接失败
    // （os error 5/32）。先隔 60/180ms 重试改名；仍失败再兜底直接写
    // 目标文件——宁可短暂非原子，也不能让索引永远写不进去、每次自愈
    // 都重复判定 changed。直接写失败才真报错，并把英文原文记日志。
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(if attempt == 1 { 60 } else { 180 }));
        }
        match fs::rename(&tmp, dir.join(BATCH_FILE)) {
            Ok(()) => return Ok(()),
            Err(e) => last_err = e.to_string(),
        }
    }
    let _ = fs::remove_file(&tmp);
    match fs::write(dir.join(BATCH_FILE), &s) {
        Ok(()) => {
            crate::app_info::write_log_rate_limited(
                "batch-save-rename", 60, "警告", "批次",
                &format!("batch.json 原子改名失败已直接写入兜底: {}", last_err),
            );
            Ok(())
        }
        Err(e) => {
            crate::app_info::write_log_rate_limited(
                "batch-save", 60, "错误", "批次",
                &format!("batch.json 写入失败 rename={} direct={}", last_err, e),
            );
            Err(format!("写入批次索引失败: {}", e))
        }
    }
}


/// ffmpeg 抽视频帧做缩略图 + 解析时长/分辨率。失败回退空缩略图（前端占位）。
/// CREATE_NO_WINDOW 不闪进程窗口。返回 (thumb路径, 时长秒, 宽, 高)
fn video_thumb_meta(dir: &Path, id: &str, video: &Path) -> (String, f64, u32, u32) {
    let Some(ffmpeg) = crate::recording::resolve_ffmpeg(None) else {
        return (String::new(), 0.0, 0, 0);
    };
    let run = |args: &[String]| -> Option<std::process::Output> {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        cmd.output().ok()
    };
    // 探时长/分辨率：ffmpeg -i 的 stderr 里有 Duration: HH:MM:SS.xx 与 Video: ... 1920x1080
    let mut duration = 0.0f64;
    let (mut w, mut h) = (0u32, 0u32);
    if let Some(out) = run(&["-hide_banner".into(), "-i".into(), video.to_string_lossy().to_string()]) {
        let err = String::from_utf8_lossy(&out.stderr);
        if let Some(pos) = err.find("Duration:") {
            let t = err[pos + 9..].trim_start();
            let mut parts = t.split(|c: char| c == ':' || c == ',' || c == ' ');
            if let (Some(hh), Some(mm), Some(ss)) = (parts.next(), parts.next(), parts.next()) {
                duration = hh.parse::<f64>().unwrap_or(0.0) * 3600.0
                    + mm.parse::<f64>().unwrap_or(0.0) * 60.0
                    + ss.parse::<f64>().unwrap_or(0.0);
            }
        }
        if let Some(pos) = err.find("Video:") {
            for tok in err[pos..].split(|c: char| c == ' ' || c == ',') {
                if let Some((a, b)) = tok.split_once('x') {
                    if let (Ok(ww), Ok(hh)) = (a.parse::<u32>(), b.parse::<u32>()) {
                        if ww >= 16 && hh >= 16 { w = ww; h = hh; break; }
                    }
                }
            }
        }
    }
    // 抽一帧：优先 1 秒处（避开黑场开头），短视频/失败再试 0 秒
    let thumbs = dir.join("thumbs");
    let _ = fs::create_dir_all(&thumbs);
    let dst = thumbs.join(format!("{}.jpg", id));
    let seek = if duration > 2.0 { "1" } else { "0" };
    for ss in [seek, "0"] {
        let args: Vec<String> = vec![
            "-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
            "-ss".into(), ss.into(), "-i".into(), video.to_string_lossy().to_string(),
            "-frames:v".into(), "1".into(), "-vf".into(), "scale=480:-2".into(),
            "-q:v".into(), "4".into(), dst.to_string_lossy().to_string(),
        ];
        if let Some(out) = run(&args) {
            if out.status.success() && dst.is_file() && fs::metadata(&dst).map(|m| m.len()).unwrap_or(0) > 0 {
                return (dst.to_string_lossy().to_string(), duration, w, h);
            }
        }
        if ss == "0" { break; }
    }
    (String::new(), duration, w, h)
}

fn add_in(
    dir: &Path,
    src: &str,
    width: u32,
    height: u32,
    kind: &str,
    original: bool,
) -> Result<BatchItem, String> {
    // 复制文件/抽帧/做缩略图都不占批次锁：旧版全程持锁，视频抽帧
    // ffmpeg 一慢，小窗 3 秒轮询的 list_batch 就排队等锁，表现为
    // 列表读不到。锁只护最后读-改-写索引这一小段。
    let src_path = Path::new(src);
    if !src_path.exists() {
        return Err(format!("源文件不存在: {}", src));
    }
    // 同一源文件只入批次一次：录屏停止后端先入批，前端事件再入时
    // 直接返回已有项，不复制第二份、不在小窗出现两条。
    {
        let _guard = batch_lock();
        if let Some(existing) = load_in(dir)
            .into_iter()
            .find(|i| i.source == src && Path::new(&i.path).exists())
        {
            return Ok(existing);
        }
    }
    static ADD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ts = chrono::Local::now().timestamp_millis();
    let seq = ADD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("b_{}_{}_{}", ts, std::process::id(), seq);
    // 保留源文件扩展名：图片 png、录屏 mp4 等，拖出落地才是正确类型
    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 8)
        .unwrap_or("png")
        .to_ascii_lowercase();
    let dst = items_dir(dir).join(format!("{}.{}", id, ext));
    fs::copy(src_path, &dst).map_err(|e| format!("复制到批次失败: {}", e))?;
    // 视频用 ffmpeg 抽一帧做缩略图并解析时长；图片走原缩略图
    let (thumb, duration_sec, vw, vh) = if kind == "video" {
        video_thumb_meta(dir, &id, &dst)
    } else {
        (crate::store::db::make_thumb_for(dir, &id, &dst), 0.0, 0, 0)
    };
    let width = if width == 0 { vw } else { width };
    let height = if height == 0 { vh } else { height };
    let item = BatchItem {
        id,
        path: dst.to_string_lossy().to_string(),
        source: src.to_string(),
        thumb,
        kind: kind.to_string(),
        created_at: chrono::Local::now().to_rfc3339(),
        width,
        height,
        duration_sec,
        original,
    };
    let _guard = batch_lock();
    let mut items = load_in_checked(dir)?;
    if let Some(existing) = items
        .iter()
        .find(|i| i.source == src && Path::new(&i.path).exists())
    {
        let existing = existing.clone();
        drop(_guard);
        let _ = fs::remove_file(&dst);
        return Ok(existing);
    }
    items.push(item.clone());
    save_in(dir, &items)?;
    Ok(item)
}

/// 安全删文件：canonicalize 后必须落在 allowed 目录内才删，防索引被改后误删任意文件
fn safe_remove(path: &str, allowed: &[PathBuf]) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let canon = match fs::canonicalize(path) {
        Ok(c) => c,
        Err(_) => return false, // 文件已不存在
    };
    let inside = allowed.iter().any(|root| {
        fs::canonicalize(root)
            .map(|r| canon.starts_with(&r))
            .unwrap_or(false)
    });
    inside && fs::remove_file(&canon).is_ok()
}

/// 删一项的全部文件：批次副本+缩略图（限批次目录内）+ 原文件（限应用根目录内）
/// 并清掉历史库里指向原文件的记录。旧项无 source 时只删批次副本。
fn delete_item_files(dir: &Path, it: &BatchItem) {
    let batch_roots = vec![dir.join("items"), dir.join("thumbs")];
    safe_remove(&it.path, &batch_roots);
    if it.thumb != it.path {
        safe_remove(&it.thumb, &batch_roots);
    }
    if !it.source.trim().is_empty() {
        let root = crate::app_info::root_dir();
        if safe_remove(&it.source, std::slice::from_ref(&root)) {
            let _ = crate::store::db::delete_assets_by_path(&it.source);
        }
    }
}

fn remove_in(dir: &Path, id: &str) -> Result<StoreResult, String> {
    remove_many_in(dir, std::slice::from_ref(&id.to_string()))
}

/// 批量删除：删原文件+批次副本+历史记录，返回实际删除项数
fn remove_many_in(dir: &Path, ids: &[String]) -> Result<StoreResult, String> {
    let _guard = batch_lock();
    let mut items = load_in_checked(dir)?;
    let mut removed = 0usize;
    for id in ids {
        if let Some(pos) = items.iter().position(|x| &x.id == id) {
            let it = items.remove(pos);
            delete_item_files(dir, &it);
            removed += 1;
        }
    }
    if removed == 0 {
        return Ok(StoreResult { ok: false, message: "批次中未找到要删除的项".into() });
    }
    save_in(dir, &items)?;
    Ok(StoreResult {
        ok: true,
        message: format!("已删除 {} 项（含原文件）", removed),
    })
}

/// 历史库删原文件后，清掉批次里 source 指向这些原文件的引用（含批次副本）
pub(crate) fn remove_by_source_paths(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let _guard = batch_lock();
    let dir = batch_dir();
    // 读失败绝不拿空表继续写回（会把整个批次索引冲掉）
    let mut items = match load_in_checked(&dir) {
        Ok(v) => v,
        Err(e) => {
            crate::app_info::write_log_rate_limited("batch-load", 60, "错误", "批次", &e);
            return;
        }
    };
    let before = items.len();
    let batch_roots = vec![dir.join("items"), dir.join("thumbs")];
    items.retain(|it| {
        if !it.source.is_empty() && paths.iter().any(|p| p == &it.source) {
            safe_remove(&it.path, &batch_roots);
            if it.thumb != it.path {
                safe_remove(&it.thumb, &batch_roots);
            }
            false
        } else {
            true
        }
    });
    if items.len() != before {
        let _ = save_in(&dir, &items);
    }
}

fn clear_in(dir: &Path) -> Result<StoreResult, String> {
    let _guard = batch_lock();
    let items = load_in_checked(dir)?;
    let n = items.len();
    // 清空只清批次副本，不删原文件（与单删/批量删区分，防误清）
    let batch_roots = vec![dir.join("items"), dir.join("thumbs")];
    for it in &items {
        safe_remove(&it.path, &batch_roots);
        if it.thumb != it.path {
            safe_remove(&it.thumb, &batch_roots);
        }
    }
    save_in(dir, &[])?;
    Ok(StoreResult { ok: true, message: format!("已清空批次（{} 项）", n) })
}

/// 按 id 取完整批次项（删除进暂存前留底）
pub(crate) fn items_by_ids(ids: &[String]) -> Vec<BatchItem> {
    let _guard = batch_lock();
    load_in(&batch_dir())
        .into_iter()
        .filter(|i| ids.iter().any(|x| x == &i.id))
        .collect()
}

/// 按原文件路径取批次项（历史删原文件时连带清引用）
pub(crate) fn items_by_sources(paths: &[String]) -> Vec<BatchItem> {
    if paths.is_empty() { return Vec::new(); }
    let _guard = batch_lock();
    load_in(&batch_dir())
        .into_iter()
        .filter(|i| !i.source.is_empty() && paths.iter().any(|p| p == &i.source))
        .collect()
}

/// 只从索引移除不动文件（文件已进暂存区）
/// 改名后同步批次索引：source（及 path 若恰为原文件）指向新路径，小窗不指向旧名
pub(crate) fn rename_source(old_path: &str, new_path: &str) {
    let _guard = batch_lock();
    let dir = batch_dir();
    let mut items = match load_in_checked(&dir) {
        Ok(v) => v,
        Err(e) => {
            crate::app_info::write_log_rate_limited("batch-load", 60, "错误", "批次", &e);
            return;
        }
    };
    let mut changed = false;
    for it in items.iter_mut() {
        if it.source == old_path {
            it.source = new_path.to_string();
            changed = true;
        }
        if it.path == old_path {
            it.path = new_path.to_string();
            changed = true;
        }
    }
    if changed {
        let _ = save_in(&dir, &items);
    }
}

pub(crate) fn remove_items_from_index(ids: &[String]) {
    if ids.is_empty() { return; }
    let _guard = batch_lock();
    let dir = batch_dir();
    let mut items = match load_in_checked(&dir) {
        Ok(v) => v,
        Err(e) => {
            crate::app_info::write_log_rate_limited("batch-load", 60, "错误", "批次", &e);
            return;
        }
    };
    let before = items.len();
    items.retain(|i| !ids.iter().any(|x| x == &i.id));
    if items.len() != before {
        let _ = save_in(&dir, &items);
    }
}

/// 撤销删除：恢复批次项（已存在则忽略）
pub(crate) fn restore_items(records: &[BatchItem]) {
    if records.is_empty() { return; }
    let _guard = batch_lock();
    let dir = batch_dir();
    let mut items = match load_in_checked(&dir) {
        Ok(v) => v,
        Err(e) => {
            crate::app_info::write_log_rate_limited("batch-load", 60, "错误", "批次", &e);
            return;
        }
    };
    for r in records {
        if !items.iter().any(|i| i.id == r.id) {
            items.push(r.clone());
        }
    }
    let _ = save_in(&dir, &items);
}

/// 自愈批次索引：批次副本被移走/删掉时，源文件还在就恢复副本（旧版拖出 MOVE 移走的
/// 正是这种情况）；源文件也不在的失效项直接清理，不再让前端报 os error 原文。
/// 最近一次成功读到的批次（进程内缓存）：索引被短暂占用读失败时
/// 直接回这份，不把瞬时占用变成前端红条；真读不到且无缓存才报错。
static LAST_GOOD: std::sync::Mutex<Option<Vec<BatchItem>>> = std::sync::Mutex::new(None);

fn heal_in(dir: &Path) -> Result<Vec<BatchItem>, String> {
    let _guard = batch_lock();
    // 旧视频补抽帧每项每进程只试一次，避免 3 秒轮询反复拉 ffmpeg
    static TRIED: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
        std::sync::Mutex::new(None);
    let items = match load_in_checked(dir) {
        Ok(v) => v,
        Err(e) => {
            crate::app_info::write_log_rate_limited(
                "list-batch", 60, "错误", "批次",
                &format!("list_batch 读取失败: {}", e),
            );
            let cached = LAST_GOOD
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            if let Some(cached) = cached {
                if !cached.is_empty() {
                    return Ok(cached);
                }
            }
            return Err(e);
        }
    };
    // 旧批次项没有 original 字段（功能上线前入批的图）：按源文件路径匹配历史库补标。
    // 历史 meta.original=true，或来源是整屏/延时/固定区域（必然未编辑）才补；
    // 画布保存(shot)/框选标注(overlay)/长图/拼接/GIF 等不推断，编辑图不误标。
    // 只补标一次/进程，避免 3 秒轮询反复查历史库；补标结果会写回 batch.json
    static BACKFILLED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    let do_backfill = {
        let mut g = BACKFILLED.lock().unwrap_or_else(|e| e.into_inner());
        let first = !*g;
        *g = true;
        first
    };
    let original_paths: std::collections::HashSet<String> =
        if do_backfill && items.iter().any(|i| i.kind == "image" && !i.original && !i.source.is_empty()) {
            crate::store::db::list_assets()
                .unwrap_or_default()
                .into_iter()
                .filter(|a| {
                    let meta_original = serde_json::from_str::<serde_json::Value>(&a.meta)
                        .ok()
                        .and_then(|v| v.get("original").and_then(|o| o.as_bool()));
                    match meta_original {
                        Some(v) => v,
                        None => matches!(a.source.as_str(), "full" | "delay" | "region"),
                    }
                })
                .map(|a| a.path)
                .collect()
        } else {
            Default::default()
        };
    let mut kept = Vec::with_capacity(items.len());
    let mut changed = false;
    for mut it in items {
        if it.kind == "image" && !it.original && original_paths.contains(&it.source) {
            it.original = true;
            changed = true;
        }
        if Path::new(&it.path).is_file() {
            let is_video = it.kind == "video";
            let thumb_missing = it.thumb.is_empty() || !Path::new(&it.thumb).is_file();
            if is_video && (thumb_missing || it.duration_sec <= 0.0) {
                let first_try = {
                    let mut g = TRIED.lock().unwrap_or_else(|e| e.into_inner());
                    g.get_or_insert_with(Default::default).insert(it.id.clone())
                };
                if first_try {
                    let (thumb, dur, vw, vh) = video_thumb_meta(dir, &it.id, Path::new(&it.path));
                    // 只有真补到了东西才算 changed：抽帧失败还标 changed
                    // 会让每次轮询都重写 batch.json（写失败时无限重复）
                    if !thumb.is_empty() && thumb != it.thumb { it.thumb = thumb; changed = true; }
                    if dur > 0.0 && (dur - it.duration_sec).abs() > 0.01 { it.duration_sec = dur; changed = true; }
                    if it.width == 0 && vw > 0 { it.width = vw; changed = true; }
                    if it.height == 0 && vh > 0 { it.height = vh; changed = true; }
                }
            }
            kept.push(it);
        } else if !it.source.trim().is_empty() && Path::new(&it.source).is_file() {
            let dst = Path::new(&it.path);
            if let Some(parent) = dst.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::copy(&it.source, dst).is_ok() {
                kept.push(it);
            } else {
                changed = true;
            }
        } else {
            changed = true; // 失效项清理
        }
    }
    if changed {
        // 自愈写回失败只记日志、照常返回列表：读成功不能被写失败拖成
        // 整个 list_batch 失败（前端红条的来源之一）
        if let Err(e) = save_in(dir, &kept) {
            crate::app_info::write_log_rate_limited(
                "batch-heal-save", 60, "错误", "批次",
                &format!("批次自愈写回失败（列表照常返回）: {}", e),
            );
        }
    }
    *LAST_GOOD.lock().unwrap_or_else(|e| e.into_inner()) = Some(kept.clone());
    Ok(kept)
}

// async 命令在线程池跑，不占主线程：同步命令在主线程执行时若正逢窗口
// 建/毁（低内存流程主窗销毁、小窗重建、截屏藏窗），Tauri 拿不到调用窗的
// webview reference 直接报错（2026-12-24 真机「failed to acquire webview
// reference」+小窗 0 项）。本命令不依赖任何窗口，纯读文件，放线程池最稳。
#[tauri::command(async)]
pub fn list_batch() -> Result<Vec<BatchItem>, String> {
    heal_in(&batch_dir())
}

/// 供整批拖出使用：按批次顺序返回文件路径；`ids` 有值时只取这些项（顺序按批次）
pub fn ordered_paths(ids: Option<Vec<String>>) -> Vec<String> {
    let items = heal_in(&batch_dir()).unwrap_or_default();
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

/// 后端直接入批次（录屏停止用）：不依赖主窗/小窗前端事件监听，
/// 窗口关着或不存在时成品也进小窗。去重在 add_in 内。
pub(crate) fn add_batch_item_backend(path: &str, kind: &str) -> Result<BatchItem, String> {
    add_in(&batch_dir(), path, 0, 0, kind, false)
}

#[tauri::command(async)]
pub fn add_batch_item(
    app: tauri::AppHandle,
    path: String,
    width: u32,
    height: u32,
    kind: Option<String>,
    original: Option<bool>,
) -> Result<BatchItem, String> {
    let item = add_in(&batch_dir(), &path, width, height, kind.as_deref().unwrap_or("image"), original.unwrap_or(false))?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(item)
}

/// 单项删除：先进暂存区，60 秒内可撤销
#[tauri::command(async)]
pub fn remove_batch_item(
    app: tauri::AppHandle,
    id: String,
) -> Result<crate::store::trash::TrashResult, String> {
    let r = crate::store::trash::delete_batch(std::slice::from_ref(&id))?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

/// 批量删除勾选项：先进暂存区删原文件，60 秒内可撤销
#[tauri::command(async)]
pub fn remove_batch_items(
    app: tauri::AppHandle,
    ids: Vec<String>,
) -> Result<crate::store::trash::TrashResult, String> {
    if ids.is_empty() {
        return Ok(crate::store::trash::TrashResult {
            ok: false,
            message: "先勾选要删除的项".into(),
            trash_id: None,
            count: 0,
            expires_in_sec: crate::store::trash::UNDO_WINDOW_SEC,
        });
    }
    let r = crate::store::trash::delete_batch(&ids)?;
    use tauri::Emitter;
    let _ = app.emit("batch-changed", ());
    Ok(r)
}

#[tauri::command(async)]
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
        let a = add_in(&d, &src, 640, 480, "image", true).unwrap();
        let b = add_in(&d, &src, 640, 480, "image", true).unwrap();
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
