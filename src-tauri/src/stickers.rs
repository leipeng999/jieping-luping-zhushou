// 自定义贴纸库：<图片>/截屏标注工具/stickers/<分类>/<id>.<ext> + stickers.json 清单
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerRecord {
    pub id: String,
    pub name: String,
    pub category: String,
    /// 贴纸文件绝对路径（前端用 read_image_base64 读取）
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub created_at: String,
}

fn root_dir() -> PathBuf {
    let d = crate::app_info::root_dir().join("stickers");
    let _ = fs::create_dir_all(&d);
    d
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join("stickers.json")
}

fn load_manifest(dir: &Path) -> Vec<StickerRecord> {
    fs::read_to_string(manifest_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<StickerRecord>>(&t).ok())
        .unwrap_or_default()
}

fn save_manifest(dir: &Path, list: &[StickerRecord]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建贴纸目录失败: {e}"))?;
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    fs::write(manifest_path(dir), text).map_err(|e| format!("写入贴纸清单失败: {e}"))
}

/// 分类名清洗：去掉路径分隔符与非法字符，限制长度；为空则归到「自定义」
pub fn sanitize_category(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .take(24)
        .collect();
    let c = cleaned.trim().trim_matches('.').to_string();
    if c.is_empty() {
        "自定义".into()
    } else {
        c
    }
}

fn mime_ext(data_url: &str) -> (&'static str, &'static str) {
    let head = data_url.split_once(',').map(|(m, _)| m.to_lowercase()).unwrap_or_default();
    if head.contains("image/jpeg") || head.contains("image/jpg") {
        ("jpg", "image/jpeg")
    } else if head.contains("image/webp") {
        ("webp", "image/webp")
    } else if head.contains("image/gif") {
        ("gif", "image/gif")
    } else {
        ("png", "image/png")
    }
}

fn list_in(dir: &Path) -> Vec<StickerRecord> {
    let mut list = load_manifest(dir);
    // 过滤掉文件已丢失的条目（不删清单，等用户删除或重新导入）
    list.retain(|r| Path::new(&r.path).is_file());
    list
}

fn import_in(
    dir: &Path,
    name: &str,
    category: &str,
    data_url: &str,
) -> Result<StickerRecord, String> {
    let b64 = data_url
        .split_once(',')
        .map(|(_, r)| r)
        .unwrap_or(data_url)
        .trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("贴纸数据不是有效 base64: {e}"))?;
    if bytes.is_empty() {
        return Err("贴纸文件为空".into());
    }
    let img = image::load_from_memory(&bytes).map_err(|e| format!("不是受支持的图片格式: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("贴纸尺寸为 0".into());
    }
    let (ext, _) = mime_ext(data_url);
    let cat = sanitize_category(category);
    let cat_dir = dir.join(&cat);
    fs::create_dir_all(&cat_dir).map_err(|e| format!("创建贴纸分类目录失败: {e}"))?;
    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
    let id = format!("st_{}", ts);
    let path = cat_dir.join(format!("{}.{}", id, ext));
    fs::write(&path, &bytes).map_err(|e| format!("写入贴纸文件失败: {e}"))?;
    let nm = {
        let t = name.trim();
        if t.is_empty() {
            format!("贴纸 {}", chrono::Local::now().format("%H:%M:%S"))
        } else {
            t.chars().take(40).collect()
        }
    };
    let rec = StickerRecord {
        id: id.clone(),
        name: nm,
        category: cat,
        path: path.to_string_lossy().to_string(),
        width: w,
        height: h,
        created_at: chrono::Local::now().to_rfc3339(),
    };
    let mut list = load_manifest(dir);
    list.retain(|r| r.id != id);
    list.push(rec.clone());
    save_manifest(dir, &list)?;
    Ok(rec)
}

fn delete_in(dir: &Path, id: &str) -> Result<String, String> {
    let mut list = load_manifest(dir);
    let pos = list
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| "未找到该自定义贴纸".to_string())?;
    let rec = list.remove(pos);
    let p = PathBuf::from(&rec.path);
    // 只删除贴纸目录内的文件，防止清单被外部篡改后误删
    if p.starts_with(dir) {
        let _ = fs::remove_file(&p);
    }
    save_manifest(dir, &list)?;
    Ok(format!("已删除贴纸「{}」", rec.name))
}

#[tauri::command(async)]
pub fn list_custom_stickers() -> Vec<StickerRecord> {
    list_in(&root_dir())
}

#[tauri::command(async)]
pub fn import_sticker(name: String, category: String, data_url: String) -> Result<StickerRecord, String> {
    import_in(&root_dir(), &name, &category, &data_url)
}

#[tauri::command(async)]
pub fn delete_sticker(id: String) -> Result<String, String> {
    delete_in(&root_dir(), &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "annot_stickers_{}_{}_{}",
            tag,
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample_data_url() -> String {
        let img = image::RgbaImage::from_pixel(64, 48, image::Rgba([20, 180, 90, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
        )
    }

    #[test]
    fn sanitize_category_removes_path_chars() {
        assert_eq!(sanitize_category("  我的/分类\\x  "), "我的分类x");
        assert_eq!(sanitize_category("///"), "自定义");
        assert_eq!(sanitize_category(""), "自定义");
    }

    #[test]
    fn import_list_delete_roundtrip() {
        let d = tmp("crud");
        let rec = import_in(&d, "箭头", "我的/分类", &sample_data_url()).unwrap();
        assert_eq!(rec.width, 64);
        assert_eq!(rec.height, 48);
        assert_eq!(rec.category, "我的分类");
        assert!(Path::new(&rec.path).is_file());
        assert!(Path::new(&rec.path).starts_with(d.join("我的分类")));
        assert_eq!(list_in(&d).len(), 1);

        let msg = delete_in(&d, &rec.id).unwrap();
        assert!(msg.contains("已删除"));
        assert!(!Path::new(&rec.path).exists());
        assert!(list_in(&d).is_empty());

        assert!(import_in(&d, "bad", "x", "data:image/png;base64,AAAA").is_err());
        let _ = fs::remove_dir_all(&d);
    }
}
