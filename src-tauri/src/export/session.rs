// N10 录屏说明导出：生成 Markdown，并把引用的截图真实复制到 ./shots/
// 按编号引用截图、每段带讲解文字与时间戳；图片用相对路径，拖进对话框不裂图
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteInput {
    pub index: i32,
    #[serde(default)]
    pub image_path: String,
    pub text: String,
    pub time: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportParams {
    #[serde(default)]
    pub session_id: String,
    pub title: Option<String>,
    pub notes: Vec<NoteInput>,
    pub include_images: bool,
    #[serde(default)]
    pub include_video: bool,
    /// 为空时自动导出到 <图片>/截屏标注工具/exports/export_时间戳/
    #[serde(default)]
    pub output_dir: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub markdown: String,
    pub image_count: i32,
    pub path: String,
    pub output_dir: String,
}

#[tauri::command(async)]
pub fn export_session(params: ExportParams) -> Result<ExportResult, String> {
    let out_dir = if params.output_dir.trim().is_empty() {
        crate::app_info::export_dir().join(format!(
            "export_{}",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        ))
    } else {
        PathBuf::from(params.output_dir.trim())
    };
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建导出目录失败: {}", e))?;
    let shots_dir = out_dir.join("shots");
    if params.include_images {
        fs::create_dir_all(&shots_dir).map_err(|e| format!("创建 shots 目录失败: {}", e))?;
    }

    let title = params
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| format!("录屏说明 · {}", params.session_id));
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));

    // 同一张图被多条笔记引用时只复制一份
    let mut copied: HashMap<String, String> = HashMap::new();
    let mut image_count = 0;
    for note in &params.notes {
        if params.include_images && !note.image_path.is_empty() {
            let src = Path::new(&note.image_path);
            if src.exists() && src.is_file() {
                let rel = if let Some(name) = copied.get(&note.image_path) {
                    name.clone()
                } else {
                    let ext = src
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("png")
                        .to_lowercase();
                    let name = format!("{:02}.{}", image_count + 1, ext);
                    fs::copy(src, shots_dir.join(&name))
                        .map_err(|e| format!("复制截图 {} 失败: {}", note.image_path, e))?;
                    copied.insert(note.image_path.clone(), name.clone());
                    name
                };
                md.push_str(&format!("![{}](./shots/{})\n\n", note.index, rel));
                image_count += 1;
            } else {
                md.push_str(&format!("> （第 {} 条：未找到截图文件 {}）\n\n", note.index, note.image_path));
            }
        }
        md.push_str(&format!("## {} 标记（{}）\n\n{}\n\n", note.index, note.time, note.text));
    }
    if params.include_video {
        md.push_str("> 录屏文件：见同目录 video.mp4\n\n");
    }
    md.push_str(&format!(
        "> 共 {} 张截图 · 相对路径引用 · 编号与清单一致\n",
        image_count
    ));

    let path = out_dir.join("录屏说明.md");
    fs::write(&path, &md).map_err(|e| format!("写入 Markdown 失败: {}", e))?;

    Ok(ExportResult {
        markdown: md,
        image_count,
        path: path.to_string_lossy().to_string(),
        output_dir: out_dir.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_export_copies_images_and_writes_md() {
        // 真读一张图 → 复制进 shots → 写 md → 校验相对路径与文件都存在
        let tmp = std::env::temp_dir().join(format!("annotator_export_test_{}", chrono::Local::now().timestamp_millis()));
        fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("shot01.png");
        fs::write(&src, b"fake-png-bytes").unwrap();
        let out = tmp.join("out");
        let params = ExportParams {
            session_id: "s1".into(),
            title: Some("录屏说明 · 测试".into()),
            notes: vec![NoteInput {
                index: 1,
                image_path: src.to_string_lossy().to_string(),
                text: "圈出主菜单".into(),
                time: "00:03".into(),
            }],
            include_images: true,
            include_video: false,
            output_dir: out.to_string_lossy().to_string(),
        };
        let r = export_session(params).unwrap();
        assert!(r.markdown.contains("![1](./shots/01.png)"), "md 应引用相对路径: {}", r.markdown);
        assert!(r.markdown.contains("00:03"));
        assert_eq!(r.image_count, 1);
        let md_path = Path::new(&r.path);
        assert!(md_path.exists(), "md 文件应存在");
        assert!(out.join("shots").join("01.png").exists(), "截图应复制到 shots/01.png");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_export_missing_image_is_reported_not_silent() {
        let out = std::env::temp_dir().join(format!("annotator_export_missing_{}", chrono::Local::now().timestamp_millis()));
        let params = ExportParams {
            session_id: "s2".into(),
            title: None,
            notes: vec![NoteInput {
                index: 1,
                image_path: "C:\\not-exist\\nope.png".into(),
                text: "文字".into(),
                time: "00:01".into(),
            }],
            include_images: true,
            include_video: false,
            output_dir: out.to_string_lossy().to_string(),
        };
        let r = export_session(params).unwrap();
        assert_eq!(r.image_count, 0);
        assert!(r.markdown.contains("未找到截图文件"), "缺图必须明示: {}", r.markdown);
        let _ = fs::remove_dir_all(&out);
    }
}
