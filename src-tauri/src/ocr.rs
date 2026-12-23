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

/// 块按阅读顺序排：先行分组（纵向重叠过半同行），行内按 x；
/// 丢掉无坐标/空文本块（云端偶发 0 坐标块会贴到图左上角误导滑选）
fn sort_blocks(blocks: &mut Vec<OcrBlock>) {
    blocks.retain(|b| !b.text.trim().is_empty() && b.w > 0.0 && b.h > 0.0);
    blocks.sort_by(|a, b| {
        a.y.partial_cmp(&b.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut rows: Vec<Vec<OcrBlock>> = Vec::new();
    for b in blocks.drain(..) {
        let same_row = rows.last().and_then(|r: &Vec<OcrBlock>| r.first()).map(|f| {
            let overlap = (b.y + b.h).min(f.y + f.h) - b.y.max(f.y);
            overlap > b.h.min(f.h) * 0.5
        }).unwrap_or(false);
        if same_row {
            rows.last_mut().unwrap().push(b);
        } else {
            rows.push(vec![b]);
        }
    }
    for mut row in rows {
        row.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        blocks.extend(row);
    }
}


/// 常用汉字（评分用）：认对的中文常用字占比高，乱码多是生僻字/错字
const COMMON_CJK: &str = "的一是了我不人在他有这个上们来到时大地为子中你说生国年着就那和要她出也得里后自以会家可下而过天去能对小多然于心学么之都好看起发当没成只如事把还用第样道想作种开美总从无情己面最女但现前些所同日手又行意动方期它头经长儿回位分爱老因很给名法间斯知世什两次使身者被高已亲其进此话常与活正感见明问力理尔点文定本条只没结解水名真论处走义各入几口认条平系气题活尔更别打女变四神总何电数安少报才结反受目太量再感建务做接必场件计管期市直德资命山金指克许统区保至队形社便空决治展马科司五基眼书非则听白却界达光放强即像难且权思王象完设式色路记南品住告类求据程何任该各确据新像内";

/// OCR 结果质量评分：多版本预处理各识别一遍，选分数最高的。
/// 中文常用字加分、乱码符号重罚、孤行单字罚分，避免把乱码当结果。
fn ocr_quality_score(text: &str) -> f64 {
    let mut score = 0.0f64;
    for line in text.lines() {
        let t = line.trim();
        if t.chars().count() == 1 {
            score -= 2.0;
        }
        for c in t.chars() {
            if is_cjk(c) {
                score += 3.0;
                if COMMON_CJK.contains(c) {
                    score += 2.0;
                }
            } else if c.is_ascii_alphanumeric() {
                score += 1.0;
            } else if "，。、；：？！·…—「」『』（）《》【】,.!?;:()'\"-_/\\@#%+=".contains(c) {
                score += 0.3;
            } else if c.is_whitespace() {
                // 不计分
            } else {
                score -= 4.0;
            }
        }
    }
    score
}

/// 结果是否差到要提醒用户换引擎：乱码符号多、或要中文却几乎没认出中文
fn ocr_poor_quality(text: &str, want_zh: bool) -> bool {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 4 {
        return true;
    }
    let weird = chars
        .iter()
        .filter(|c| {
            !is_cjk(**c)
                && !c.is_ascii_alphanumeric()
                && !"，。、；：？！·…—「」『』（）《》【】,.!?;:()'\"-_/\\@#%+=".contains(**c)
        })
        .count();
    if weird as f64 / chars.len() as f64 > 0.12 {
        return true;
    }
    if want_zh {
        let cjk = chars.iter().filter(|c| is_cjk(**c)).count();
        if chars.len() > 8 && (cjk as f64 / chars.len() as f64) < 0.3 {
            return true;
        }
    }
    false
}

fn luma(px: &[u8; 4]) -> u8 {
    ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as u8
}

/// 灰度 + 对比度拉伸（1%/99% 分位）：彩色粗字、浅色高亮底这类图先压成黑白分明再认
fn grayscale_contrast(img: &image::RgbaImage) -> image::RgbaImage {
    let mut hist = [0u64; 256];
    for px in img.pixels() {
        hist[luma(&px.0) as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let (mut lo, mut hi) = (0u8, 255u8);
    let (mut acc, mut found_lo) = (0u64, false);
    for (i, &n) in hist.iter().enumerate() {
        acc += n;
        if !found_lo && acc * 100 >= total {
            lo = i as u8;
            found_lo = true;
        }
        if acc * 100 >= total * 99 {
            hi = i as u8;
            break;
        }
    }
    let span = (hi as u32).saturating_sub(lo as u32).max(1);
    let mut out = img.clone();
    for px in out.pixels_mut() {
        let g = luma(&px.0) as u32;
        let v = ((g.saturating_sub(lo as u32) * 255) / span).min(255) as u8;
        px.0 = [v, v, v, 255];
    }
    out
}

/// Otsu 二值化：文字变纯黑、底变纯白；深底浅字自动反相成黑字白底
fn binarize_otsu(img: &image::RgbaImage) -> image::RgbaImage {
    let gray = grayscale_contrast(img);
    let mut hist = [0u64; 256];
    for px in gray.pixels() {
        hist[px.0[0] as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let sum_all: u64 = hist.iter().enumerate().map(|(i, &n)| i as u64 * n).sum();
    let (mut w0, mut sum0, mut best, mut thresh) = (0u64, 0u64, -1.0f64, 127u8);
    for (i, &n) in hist.iter().enumerate() {
        w0 += n;
        if w0 == 0 || w0 == total {
            continue;
        }
        sum0 += i as u64 * n;
        let m0 = sum0 as f64 / w0 as f64;
        let m1 = (sum_all - sum0) as f64 / (total - w0) as f64;
        let between = w0 as f64 * (total - w0) as f64 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            thresh = i as u8;
        }
    }
    let dark = hist[..=thresh as usize].iter().sum::<u64>();
    let invert = dark * 5 > total * 3; // 深色占六成以上：多半是深底浅字
    let mut out = gray;
    for px in out.pixels_mut() {
        let is_dark = px.0[0] <= thresh;
        let v = if is_dark != invert { 0 } else { 255 };
        px.0 = [v, v, v, 255];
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
        "openai" => "openai",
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
                text: normalize_ocr_line(&text),
                x: bx,
                y: by,
                w: bw,
                h: bh,
            });
        }
    }
    sort_blocks(&mut blocks);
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

/// 通用 OpenAI 兼容视觉模型 OCR（配置见 settings.ocrOpenai）；不返回文字位置，blocks 为空
fn openai_ocr_rgba(
    img: &image::RgbaImage,
    cfg: &crate::settings::OpenAiCompatSettings,
) -> Result<OcrResult, String> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| format!("编码 PNG 失败: {e}"))?;
    let full_text = crate::openai_compat::ocr_png(cfg, &png.into_inner())?;
    Ok(OcrResult {
        full_text,
        blocks: Vec::new(),
        engine: "openai-ocr".into(),
        width: w,
        height: h,
        note: format!(
            "通用接口 OCR（模型 {}）：该引擎不返回文字位置",
            cfg.model.trim()
        ),
    })
}

/// 识别一张图片（data URL）中的文字，按行返回可编辑文本。
/// `engine` 可选："win"（Windows 本地 OCR）/ "cloud"（腾讯云 OCR）/ "auto"（先云端，失败回退本地）/ "openai"（通用视觉模型）
#[tauri::command(async)]
pub fn ocr_image_base64(data_url: String, engine: Option<String>) -> Result<OcrResult, String> {
    let mut img = decode_image_data_url(&data_url)?;
    // 透明底图片（贴图/抠图）直接 OCR 会把透明当黑，文字全丢：先合到白底
    for px in img.pixels_mut() {
        let a = px[3] as u32;
        if a < 255 {
            for c in 0..3 {
                px[c] = ((px[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
            px[3] = 255;
        }
    }
    let settings = crate::settings::get_settings_in(&crate::app_info::config_path());
    let want = resolve_ocr_engine(Some(&settings.ocr.engine), engine.as_deref());
    if want == "openai" {
        // 用户明确选了通用接口：失败直接报错（方便照提示改地址/Key/模型），不悄悄回退本地
        return openai_ocr_rgba(&img, &settings.ocr_openai);
    }
    if want == "cloud" || want == "auto" {
        match cloud_ocr_rgba(&img) {
            Ok(r) => return Ok(r),
            Err(cloud_err) => {
                let brief: String = cloud_err.chars().take(80).collect();
                match ocr_rgba(&img, &settings.ocr.lang) {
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
    ocr_rgba(&img, &settings.ocr.lang)
}

#[cfg(windows)]
fn ocr_rgba(img: &image::RgbaImage, lang: &str) -> Result<OcrResult, String> {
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

    // 选引擎：设置里的 OCR 语言优先（默认 zh-Hans）。
    // 以前先用系统用户语言，系统语言顺序里英文靠前时就会拿英文引擎认中文、全是乱码。
    let want = lang.trim();
    let want_zh = want.is_empty() || want.to_lowercase().starts_with("zh");
    let mut tags: Vec<String> = Vec::new();
    if !want.is_empty() {
        tags.push(want.to_string());
        if want.eq_ignore_ascii_case("zh-Hans") {
            tags.push("zh-Hans-CN".into());
            tags.push("zh-CN".into());
        }
    }
    for t in ["zh-Hans-CN", "zh-Hans", "zh-CN"] {
        if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            tags.push(t.into());
        }
    }
    let mut engine_opt: Option<OcrEngine> = None;
    for tag in &tags {
        if let Ok(l) = Language::CreateLanguage(&HSTRING::from(tag.as_str())) {
            if let Ok(e) = OcrEngine::TryCreateFromLanguage(&l) {
                engine_opt = Some(e);
                break;
            }
        }
    }
    if engine_opt.is_none() {
        if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
            engine_opt = Some(e);
        }
    }
    if engine_opt.is_none() {
        if let Ok(list) = OcrEngine::AvailableRecognizerLanguages() {
            let n = list.Size().unwrap_or(0);
            for i in 0..n {
                if let Ok(l) = list.GetAt(i) {
                    if let Ok(e) = OcrEngine::TryCreateFromLanguage(&l) {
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
    let recognizer_tag = engine
        .RecognizerLanguage()
        .ok()
        .and_then(|l| l.LanguageTag().ok())
        .map(|t| t.to_string_lossy())
        .unwrap_or_default();

    // 放大到长边约 1800（最多 3 倍）再认：以前 915 宽的图只放大 1.2 倍，字太小认错一片。
    // 四周加白边，贴边文字不被引擎裁掉；坐标换算时减掉白边。
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600).max(64);
    let longest = orig_w.max(orig_h);
    let scale = if longest > max_dim {
        max_dim as f64 / longest as f64
    } else {
        (1800.0 / longest as f64).clamp(1.0, 3.0)
    };
    let nw = ((orig_w as f64 * scale).round() as u32).max(1);
    let nh = ((orig_h as f64 * scale).round() as u32).max(1);
    let scaled: image::RgbaImage = if (scale - 1.0).abs() > 0.01 {
        image::imageops::resize(img, nw, nh, image::imageops::FilterType::CatmullRom)
    } else {
        img.clone()
    };
    const PAD: u32 = 24;
    let pad_white = |src: &image::RgbaImage| -> image::RgbaImage {
        let mut out = image::RgbaImage::from_pixel(
            src.width() + PAD * 2,
            src.height() + PAD * 2,
            image::Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut out, src, PAD as i64, PAD as i64);
        out
    };

    // 三个版本各认一遍选最好的：原图 / 灰度对比度拉伸 / 二值化。
    // 彩色粗字、浅蓝高亮选区底这类图，原图常认错，灰度或二值化能救回来。
    let variants = [
        pad_white(&scaled),
        pad_white(&grayscale_contrast(&scaled)),
        pad_white(&binarize_otsu(&scaled)),
    ];

    let recognize = |variant: &image::RgbaImage| -> Result<Vec<OcrBlock>, String> {
        let (w, h) = variant.dimensions();
        let mut bgra = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for p in variant.pixels() {
            let [r, g, b, a] = p.0;
            bgra.extend_from_slice(&[b, g, r, a]);
        }
        let buffer = CryptographicBuffer::CreateFromByteArray(&bgra)
            .map_err(|e| format!("创建图像缓冲区失败: {e}"))?;
        let bitmap =
            SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32)
                .map_err(|e| format!("创建 SoftwareBitmap 失败: {e}"))?;
        let op = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("启动系统 OCR 失败: {e}"))?;
        let result = op.join().map_err(|e| format!("系统 OCR 识别失败: {e}"))?;
        let lines = result.Lines().map_err(|e| format!("读取 OCR 结果失败: {e}"))?;
        let inv = 1.0 / scale as f32;
        let pad = PAD as f32;
        let mut blocks = Vec::new();
        let n = lines.Size().unwrap_or(0);
        for i in 0..n {
            let line = lines.GetAt(i).map_err(|e| format!("读取 OCR 文本行失败: {e}"))?;
            let text = normalize_ocr_line(
                &line.Text().map(|s| s.to_string_lossy()).unwrap_or_default().trim().to_string(),
            )
            .trim()
            .to_string();
            if text.is_empty() {
                continue;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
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
                    (((x0 - pad) * inv).max(0.0)) as f64,
                    (((y0 - pad) * inv).max(0.0)) as f64,
                    ((x1 - x0) * inv) as f64,
                    ((y1 - y0) * inv) as f64,
                )
            } else {
                (0.0, 0.0, orig_w as f64, orig_h as f64)
            };
            blocks.push(OcrBlock { text, x: bx, y: by, w: bw, h: bh });
        }
        sort_blocks(&mut blocks);
        Ok(blocks)
    };

    let mut best: Option<(f64, Vec<OcrBlock>)> = None;
    let mut last_err = String::new();
    for variant in &variants {
        match recognize(variant) {
            Ok(blocks) => {
                let text = blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join("\n");
                let score = ocr_quality_score(&text);
                if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best = Some((score, blocks));
                }
            }
            Err(e) => last_err = e,
        }
    }
    let blocks = match best {
        Some((_, b)) => b,
        None => return Err(if last_err.is_empty() { "系统 OCR 识别失败".into() } else { last_err }),
    };
    let full_text = blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join("\n");

    let mut note = String::new();
    if want_zh && !recognizer_tag.is_empty() && !recognizer_tag.to_lowercase().starts_with("zh") {
        note = format!(
            "系统没有中文 OCR 语言包，当前用 {} 识别，中文容易认错：请安装中文（简体）语言包，或到设置→OCR与翻译换腾讯云 OCR / 通用接口",
            recognizer_tag
        );
    } else if ocr_poor_quality(&full_text, want_zh) {
        note = "识别效果差，结果可能有错字：可到设置→OCR与翻译换腾讯云 OCR / 通用接口再试，或把图截大一点".into();
    }

    Ok(OcrResult {
        full_text,
        blocks,
        engine: "windows-ocr".into(),
        width: orig_w,
        height: orig_h,
        note,
    })
}

#[cfg(not(windows))]
fn ocr_rgba(_img: &image::RgbaImage, _lang: &str) -> Result<OcrResult, String> {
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
    fn quality_score_prefers_correct_chinese_over_garbage() {
        let good = "这个预览小窗的话，我们点击之后，要么是打开，要么是关闭";
        let bad = "《 个览小的送， 我们点击之后 ． 么\n畏打开 0 么畏芏闭 ， 不说成 《\n0\n39";
        assert!(ocr_quality_score(good) > ocr_quality_score(bad));
        assert!(!ocr_poor_quality(good, true));
        assert!(ocr_poor_quality(bad, true));
        assert!(ocr_poor_quality("", true));
    }

    #[test]
    fn ocr_engine_resolution_prefers_arg_then_setting() {
        assert_eq!(resolve_ocr_engine(None, None), "win");
        assert_eq!(resolve_ocr_engine(Some("cloud"), None), "cloud");
        assert_eq!(resolve_ocr_engine(Some("cloud"), Some("win")), "win");
        assert_eq!(resolve_ocr_engine(Some("auto"), None), "auto");
        assert_eq!(resolve_ocr_engine(Some("garbage"), None), "win");
        assert_eq!(resolve_ocr_engine(None, Some("tencent")), "cloud");
        assert_eq!(resolve_ocr_engine(Some("openai"), None), "openai");
        assert_eq!(resolve_ocr_engine(Some("win"), Some("openai")), "openai");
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
