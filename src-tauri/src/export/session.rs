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
    /// include_video=true 时必填：要复制进导出目录的录屏文件路径
    #[serde(default)]
    pub video_path: String,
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
        // 真复制视频：没给路径/文件不存在/复制失败一律报错，不写假说明
        let vp = params.video_path.trim();
        if vp.is_empty() {
            return Err("已勾选附带视频，但没有提供视频文件路径，未导出".into());
        }
        let src = Path::new(vp);
        if !src.is_file() {
            return Err(format!("已勾选附带视频，但视频文件不存在：{}", vp));
        }
        fs::copy(src, out_dir.join("video.mp4"))
            .map_err(|e| format!("复制视频 {} 失败: {}", vp, e))?;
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

// ===== 截图打包发 AI：成品图 + 说明打到 exports 本地文件夹（不上传、无公网链接）=====
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPackParams {
    pub data_url: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub annotations: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub ocr_text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPackResult {
    pub dir: String,
    pub image_path: String,
    pub note_path: String,
    pub prompt_text: String,
}

#[tauri::command(async)]
pub fn pack_for_ai(params: AiPackParams) -> Result<AiPackResult, String> {
    use base64::Engine;
    let b64 = params
        .data_url
        .split_once(',')
        .map(|(_, rest)| rest)
        .unwrap_or(&params.data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("base64 解码失败: {}", e))?;
    if bytes.is_empty() {
        return Err("截图数据为空，未打包".into());
    }
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    let base = crate::app_info::export_dir();
    let mut dir = base.join(format!("ai_pack_{}", stamp));
    let mut n = 1;
    while dir.exists() {
        dir = base.join(format!("ai_pack_{}_{}", stamp, n));
        n += 1;
    }
    fs::create_dir_all(&dir).map_err(|e| format!("创建打包目录失败: {}", e))?;
    let image_path = dir.join("screenshot.png");
    fs::write(&image_path, &bytes).map_err(|e| format!("写入截图失败: {}", e))?;

    let now_text = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut md = String::new();
    md.push_str("# 截图打包（发 AI 用）\n\n");
    md.push_str(&format!("- 打包时间：{}\n", now_text));
    if params.width > 0 && params.height > 0 {
        md.push_str(&format!("- 图片尺寸：{}×{} px\n", params.width, params.height));
    }
    md.push_str("- 图片文件：screenshot.png（标注后成品图，与本说明同目录）\n\n");
    md.push_str("## 标注文字\n\n");
    if params.annotations.is_empty() {
        md.push_str("（无文字标注）\n\n");
    } else {
        for (i, t) in params.annotations.iter().enumerate() {
            md.push_str(&format!("{}. {}\n", i + 1, t));
        }
        md.push('\n');
    }
    if !params.notes.is_empty() {
        md.push_str("## 讲解清单\n\n");
        for (i, t) in params.notes.iter().enumerate() {
            md.push_str(&format!("{}. {}\n", i + 1, t));
        }
        md.push('\n');
    }
    if !params.ocr_text.trim().is_empty() {
        md.push_str("## OCR 识别文字\n\n");
        md.push_str(params.ocr_text.trim());
        md.push_str("\n\n");
    }
    md.push_str("![截图](./screenshot.png)\n");
    let note_path = dir.join("说明.md");
    fs::write(&note_path, &md).map_err(|e| format!("写入说明失败: {}", e))?;

    let dir_text = dir.to_string_lossy().to_string();
    let image_text = image_path.to_string_lossy().to_string();
    let note_text = note_path.to_string_lossy().to_string();
    let mut prompt = String::new();
    prompt.push_str("请看我打包的截图并帮我分析（下面是本机文件路径，不是公网链接；如需看图请让我把 screenshot.png 发给你）：\n");
    prompt.push_str(&format!("- 打包目录（本地路径）：{}\n", dir_text));
    prompt.push_str(&format!("- 截图文件（本地路径）：{}\n", image_text));
    prompt.push_str(&format!("- 说明文件（本地路径）：{}\n", note_text));
    prompt.push_str(&format!("- 打包时间：{}", now_text));
    if params.width > 0 && params.height > 0 {
        prompt.push_str(&format!("，尺寸 {}×{} px", params.width, params.height));
    }
    prompt.push('\n');
    if !params.annotations.is_empty() {
        prompt.push_str("标注文字：\n");
        for (i, t) in params.annotations.iter().enumerate() {
            prompt.push_str(&format!("{}. {}\n", i + 1, t));
        }
    }
    if !params.ocr_text.trim().is_empty() {
        prompt.push_str("OCR 识别文字：\n");
        prompt.push_str(params.ocr_text.trim());
        prompt.push('\n');
    }
    prompt.push_str("我的问题是：（在这里写你想问 AI 的问题）\n");

    Ok(AiPackResult {
        dir: dir_text,
        image_path: image_text,
        note_path: note_text,
        prompt_text: prompt,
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
            video_path: String::new(),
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
            video_path: String::new(),
            output_dir: out.to_string_lossy().to_string(),
        };
        let r = export_session(params).unwrap();
        assert_eq!(r.image_count, 0);
        assert!(r.markdown.contains("未找到截图文件"), "缺图必须明示: {}", r.markdown);
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn test_export_include_video_copies_file() {
        let tmp = std::env::temp_dir().join(format!("annotator_export_video_{}", chrono::Local::now().timestamp_millis()));
        fs::create_dir_all(&tmp).unwrap();
        let vid = tmp.join("rec.mp4");
        fs::write(&vid, b"fake-mp4-bytes").unwrap();
        let out = tmp.join("out");
        let params = ExportParams {
            session_id: "s3".into(),
            title: None,
            notes: vec![],
            include_images: false,
            include_video: true,
            video_path: vid.to_string_lossy().to_string(),
            output_dir: out.to_string_lossy().to_string(),
        };
        let r = export_session(params).unwrap();
        assert!(r.markdown.contains("video.mp4"));
        assert_eq!(fs::read(out.join("video.mp4")).unwrap(), b"fake-mp4-bytes");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_export_include_video_missing_path_errors() {
        let out = std::env::temp_dir().join(format!("annotator_export_novideo_{}", chrono::Local::now().timestamp_millis()));
        let params = ExportParams {
            session_id: "s4".into(),
            title: None,
            notes: vec![],
            include_images: false,
            include_video: true,
            video_path: String::new(),
            output_dir: out.to_string_lossy().to_string(),
        };
        assert!(export_session(params).is_err(), "勾了附视频却没给路径必须报错，不能假成功");
        let _ = fs::remove_dir_all(&out);
    }
}
