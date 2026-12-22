// 本地 OCR：调用 Windows 10/11 自带的 Windows.Media.Ocr（离线、零额外依赖、不产生网络请求）
// 只负责「图 → 文本行」，结果编辑/复制/插入画布由前端面板完成
use base64::Engine as _;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrBlock {
    pub text: String,
    /// 以下坐标均为原图像素（左上角原点）
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub full_text: String,
    pub blocks: Vec<OcrBlock>,
    pub engine: String,
    pub width: u32,
    pub height: u32,
    /// 附加说明（例如云端未开通时自动回退本地 OCR）
    #[serde(default)]
    pub note: String,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// Windows OCR 会在相邻汉字之间插入空格（如「截 屏 标 注」），这里只清掉「汉字-空格-汉字」里的空格，
/// 英文单词间空格与中英混排的空格保持不变
fn normalize_ocr_line(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            let prev = out.chars().last();
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let next = chars.get(j).copied();
            if let (Some(p), Some(n)) = (prev, next) {
                if is_cjk(p) && is_cjk(n) {
                    i = j;
                    continue;
                }
            }
            out.push(' ');
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// 解析 data URL（或纯 base64）为 RGBA 图像
pub fn decode_image_data_url(data_url: &str) -> Result<image::RgbaImage, String> {
    let b64 = data_url.split_once(',').map(|(_, r)| r).unwrap_or(data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("图片数据不是有效 base64: {e}"))?;
    image::load_from_memory(&bytes)
        .map(|d| d.to_rgba8())
        .map_err(|e| format!("图片解码失败: {e}"))
}

/// 解析 OCR 引擎选择：显式参数优先，其次设置里的 ocr.engine；默认 Windows 本地 OCR
pub fn resolve_ocr_engine(setting: Option<&str>, arg: Option<&str>) -> &'static str {
    let raw = arg
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .or_else(|| setting.map(|s| s.trim().to_lowercase()))
        .unwrap_or_default();
    match raw.as_str() {
        "cloud" | "tencent" | "tencent-ocr" => "cloud",
        "auto" => "auto",
        _ => "win",
    }
}

/// 解析腾讯云 OCR（GeneralBasicOCR）响应为逐行文本块
fn parse_cloud_ocr_response(resp: &serde_json::Value) -> Result<(Vec<OcrBlock>, String), String> {
    let r = resp.get("Response").ok_or("腾讯云 OCR 返回缺少 Response")?;
    if let Some(err) = r.get("Error") {
        let code = err.get("Code").and_then(|x| x.as_str()).unwrap_or("Error");
        let msg = err.get("Message").and_then(|x| x.as_str()).unwrap_or("");
        return Err(format!("{}: {}", code, msg));
    }
    let mut blocks: Vec<OcrBlock> = Vec::new();
    if let Some(arr) = r.get("TextDetections").and_then(|x| x.as_array()) {
        for det in arr {
            let text = det
                .get("DetectedText")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let mut x0 = f64::MAX;
            let mut y0 = f64::MAX;
            let mut x1 = f64::MIN;
            let mut y1 = f64::MIN;
            if let Some(poly) = det.get("Polygon").and_then(|x| x.as_array()) {
                for p in poly {
                    let px = p.get("X").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let py = p.get("Y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    x0 = x0.min(px);
                    y0 = y0.min(py);
                    x1 = x1.max(px);
                    y1 = y1.max(py);
                }
            } else if let Some(ip) = det.get("ItemPolygon") {
                let px = ip.get("X").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let py = ip.get("Y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let pw = ip.get("Width").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let ph = ip.get("Height").and_then(|v| v.as_f64()).unwrap_or(0.0);
                x0 = px;
                y0 = py;
                x1 = px + pw;
                y1 = py + ph;
            }
            let (bx, by, bw, bh) = if x1 > x0 && y1 > y0 {
                (x0, y0, x1 - x0, y1 - y0)
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            blocks.push(OcrBlock {
                text,
                x: bx,
                y: by,
                w: bw,
                h: bh,
            });
        }
    }
    let full_text = blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((blocks, full_text))
}

/// 腾讯云通用印刷体识别（GeneralBasicOCR），复用 config.json 里的腾讯云密钥
fn cloud_ocr_rgba(img: &image::RgbaImage) -> Result<OcrResult, String> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    let root = std::fs::read_to_string(crate::app_info::config_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let sid = root
        .get("tencentSecretId")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let skey = root
        .get("tencentSecretKey")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if sid.is_empty() || skey.is_empty() {
        return Err("未配置腾讯云密钥".into());
    }
    let region = root
        .get("tencentRegion")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ap-guangzhou".into());
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| format!("编码 PNG 失败: {e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let payload = serde_json::json!({ "ImageBase64": b64 });
    let resp = crate::tc3::post_action(
        "ocr.tencentcloudapi.com",
        "ocr",
        "GeneralBasicOCR",
        "2018-11-19",
        &region,
        &sid,
        &skey,
        &payload,
        25,
    )?;
    let (blocks, full_text) = parse_cloud_ocr_response(&resp)?;
    Ok(OcrResult {
        full_text,
        blocks,
        engine: "tencent-ocr".into(),
        width: w,
        height: h,
        note: String::new(),
    })
}

/// 识别一张图片（data URL）中的文字，按行返回可编辑文本。
/// `engine` 可选："win"（Windows 本地 OCR）/ "cloud"（腾讯云 OCR）/ "auto"（先云端，失败回退本地）
#[tauri::command(async)]
pub fn ocr_image_base64(data_url: String, engine: Option<String>) -> Result<OcrResult, String> {
    let img = decode_image_data_url(&data_url)?;
    let setting = crate::settings::get_settings_in(&crate::app_info::config_path()).ocr.engine;
    let want = resolve_ocr_engine(Some(&setting), engine.as_deref());
    if want == "cloud" || want == "auto" {
        match cloud_ocr_rgba(&img) {
            Ok(r) => return Ok(r),
            Err(cloud_err) => {
                let brief: String = cloud_err.chars().take(80).collect();
                match ocr_rgba(&img) {
                    Ok(mut r) => {
                        r.note = format!(
                            "腾讯云 OCR 不可用（{}），已自动改用本机 Windows OCR",
                            brief
                        );
                        return Ok(r);
                    }
                    Err(local_err) => {
                        return Err(format!(
                            "腾讯云 OCR 失败：{}；本机 Windows OCR 也失败：{}",
                            brief, local_err
                        ))
                    }
                }
            }
        }
    }
    ocr_rgba(&img)
}

#[cfg(windows)]
fn ocr_rgba(img: &image::RgbaImage) -> Result<OcrResult, String> {
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;

    // WinRT 需要线程初始化 COM（MTA）；线程已以其它模式初始化时忽略错误
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Err("图片尺寸为 0".into());
    }

    // 超过系统 OCR 上限时等比缩小，坐标再换算回原图
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600).max(64);
    let longest = orig_w.max(orig_h);
    let scale = if longest > max_dim {
        max_dim as f64 / longest as f64
    } else {
        1.0
    };
    let small: image::RgbaImage = if scale < 1.0 {
        let nw = ((orig_w as f64 * scale).round() as u32).max(1);
        let nh = ((orig_h as f64 * scale).round() as u32).max(1);
        image::imageops::resize(img, nw, nh, image::imageops::FilterType::CatmullRom)
    } else {
        img.clone()
    };
    let (w, h) = small.dimensions();

    let mut bgra = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for p in small.pixels() {
        let [r, g, b, a] = p.0;
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(&bgra)
        .map_err(|e| format!("创建图像缓冲区失败: {e}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
    )
    .map_err(|e| format!("创建 SoftwareBitmap 失败: {e}"))?;

    // 选择 OCR 引擎：优先用户配置语言 → 常见中文/英文标签 → 任意可用语言
    let mut engine_opt: Option<OcrEngine> = None;
    if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
        engine_opt = Some(e);
    }
    if engine_opt.is_none() {
        for tag in ["zh-Hans-CN", "zh-Hans", "zh-CN", "en-US"] {
            if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(tag)) {
                if let Ok(e) = OcrEngine::TryCreateFromLanguage(&lang) {
                    engine_opt = Some(e);
                    break;
                }
            }
        }
    }
    if engine_opt.is_none() {
        if let Ok(list) = OcrEngine::AvailableRecognizerLanguages() {
            let n = list.Size().unwrap_or(0);
            for i in 0..n {
                if let Ok(lang) = list.GetAt(i) {
                    if let Ok(e) = OcrEngine::TryCreateFromLanguage(&lang) {
                        engine_opt = Some(e);
                        break;
                    }
                }
            }
        }
    }
    let engine = engine_opt.ok_or_else(|| {
        "系统没有可用的 OCR 语言包：请到 Windows 设置 → 时间和语言 → 语言和区域，安装中文（简体）语言包（含 OCR）后重试".to_string()
    })?;

    let op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("启动系统 OCR 失败: {e}"))?;
    let result = op.join().map_err(|e| format!("系统 OCR 识别失败: {e}"))?;
    let lines = result
        .Lines()
        .map_err(|e| format!("读取 OCR 结果失败: {e}"))?;

    let inv = 1.0 / scale as f32;
    let mut blocks = Vec::new();
    let n = lines.Size().unwrap_or(0);
    for i in 0..n {
        let line = lines
            .GetAt(i)
            .map_err(|e| format!("读取 OCR 文本行失败: {e}"))?;
        let text = normalize_ocr_line(
            &line
                .Text()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default()
                .trim()
                .to_string(),
        )
        .trim()
        .to_string();
        if text.is_empty() {
            continue;
        }
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        if let Ok(words) = line.Words() {
            let wn = words.Size().unwrap_or(0);
            for j in 0..wn {
                if let Ok(word) = words.GetAt(j) {
                    if let Ok(r) = word.BoundingRect() {
                        x0 = x0.min(r.X);
                        y0 = y0.min(r.Y);
                        x1 = x1.max(r.X + r.Width);
                        y1 = y1.max(r.Y + r.Height);
                    }
                }
            }
        }
        let (bx, by, bw, bh) = if x0 <= x1 && y0 <= y1 {
            (
                (x0 * inv) as f64,
                (y0 * inv) as f64,
                ((x1 - x0) * inv) as f64,
                ((y1 - y0) * inv) as f64,
            )
        } else {
            (0.0, 0.0, orig_w as f64, orig_h as f64)
        };
        blocks.push(OcrBlock {
            text,
            x: bx,
            y: by,
            w: bw,
            h: bh,
        });
    }

    let full_text = if blocks.is_empty() {
        result
            .Text()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    Ok(OcrResult {
        full_text,
        blocks,
        engine: "windows-ocr".into(),
        width: orig_w,
        height: orig_h,
        note: String::new(),
    })
}

#[cfg(not(windows))]
fn ocr_rgba(_img: &image::RgbaImage) -> Result<OcrResult, String> {
    Err("系统 OCR 仅支持 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode_image_data_url("data:image/png;base64,AAAA").is_err());
        assert!(decode_image_data_url("not-an-image").is_err());
    }

    #[test]
    fn normalize_only_strips_spaces_between_cjk() {
        assert_eq!(normalize_ocr_line("截 屏 标 注 2026"), "截屏标注 2026");
        assert_eq!(normalize_ocr_line("Hello OCR 123"), "Hello OCR 123");
        assert_eq!(normalize_ocr_line("你好 world 世 界"), "你好 world 世界");
    }

    #[cfg(windows)]
    #[test]
    fn windows_ocr_reads_sample_text() {
        let bytes = include_bytes!("../tests/fixtures/ocr_sample.png");
        let data_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let res = ocr_image_base64(data_url, Some("win".into())).expect("系统 OCR 应可识别示例图");
        println!("OCR 全文: {:?}", res.full_text);
        println!("OCR 行块: {}", res.blocks.len());
        for b in &res.blocks {
            println!("  [{}] {:?} @ ({:.0},{:.0},{:.0},{:.0})", res.engine, b.text, b.x, b.y, b.w, b.h);
        }
        assert_eq!(res.width, 560);
        assert_eq!(res.height, 140);
        assert!(res.full_text.contains("2026"), "应识别出数字 2026，实际: {:?}", res.full_text);
        assert!(res.full_text.contains("截屏标注"), "汉字之间不应有空格，实际: {:?}", res.full_text);
        assert!(!res.blocks.is_empty(), "应返回逐行文本块");
    }

    #[test]
    fn ocr_engine_resolution_prefers_arg_then_setting() {
        assert_eq!(resolve_ocr_engine(None, None), "win");
        assert_eq!(resolve_ocr_engine(Some("cloud"), None), "cloud");
        assert_eq!(resolve_ocr_engine(Some("cloud"), Some("win")), "win");
        assert_eq!(resolve_ocr_engine(Some("auto"), None), "auto");
        assert_eq!(resolve_ocr_engine(Some("garbage"), None), "win");
        assert_eq!(resolve_ocr_engine(None, Some("tencent")), "cloud");
    }

    #[test]
    fn cloud_ocr_response_parses_lines_and_errors() {
        let ok = serde_json::json!({
            "Response": {
                "TextDetections": [
                    {"DetectedText":"截屏标注 2026","Polygon":[{"X":10,"Y":20},{"X":210,"Y":20},{"X":210,"Y":60},{"X":10,"Y":60}]},
                    {"DetectedText":"Hello OCR","ItemPolygon":{"X":12,"Y":80,"Width":180,"Height":40}},
                    {"DetectedText":"   "}
                ],
                "RequestId":"r1"
            }
        });
        let (blocks, full) = parse_cloud_ocr_response(&ok).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(full, "截屏标注 2026\nHello OCR");
        assert_eq!((blocks[0].x, blocks[0].y, blocks[0].w, blocks[0].h), (10.0, 20.0, 200.0, 40.0));
        assert_eq!((blocks[1].x, blocks[1].y, blocks[1].w, blocks[1].h), (12.0, 80.0, 180.0, 40.0));

        let err = serde_json::json!({"Response":{"Error":{"Code":"FailedOperation.UnOpenError","Message":"not opened"}}});
        let e = parse_cloud_ocr_response(&err).unwrap_err();
        assert!(e.contains("FailedOperation.UnOpenError"));
    }

    /// 联网实测：腾讯云 OCR（默认忽略）：cargo test live_cloud_ocr -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_cloud_ocr_falls_back_or_succeeds() {
        let bytes = include_bytes!("../tests/fixtures/ocr_sample.png");
        let data_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let r = ocr_image_base64(data_url, Some("cloud".into())).expect("cloud 或本地回退应成功");
        println!("engine={} note={} text={:?}", r.engine, r.note, r.full_text);
        assert!(r.full_text.contains("2026"));
    }

}
