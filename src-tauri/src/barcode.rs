// 二维码 / 条形码识别（SnipLite 借鉴第 3 项）
// 用 rxing（ZXing 的纯 Rust 移植，Apache-2.0）解码：QR、Code39/93/128、
// EAN-8/13、UPC-A/E、ITF、Codabar、DataMatrix、Aztec、PDF417 等。
// 输入为前端传来的 dataUrl（框选裁图 / 画布图），本地解码不联网。
use base64::Engine as _;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BarcodeHit {
    pub text: String,
    pub format: String,
    pub is_url: bool,
}

fn decode_data_url(data_url: &str) -> Result<image::DynamicImage, String> {
    let b64 = data_url
        .split_once(',')
        .map(|(_, rest)| rest)
        .unwrap_or(data_url)
        .trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("图片数据解码失败: {e}"))?;
    image::load_from_memory(&bytes).map_err(|e| format!("图片读取失败: {e}"))
}

fn detect(img: &image::DynamicImage) -> Vec<BarcodeHit> {
    let luma = img.to_luma8();
    let (w, h) = (luma.width(), luma.height());
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let results = rxing::helpers::detect_multiple_in_luma(luma.into_raw(), w, h)
        .unwrap_or_default();
    let mut hits: Vec<BarcodeHit> = Vec::new();
    for r in results {
        let text = r.getText().trim().to_string();
        if text.is_empty() {
            continue;
        }
        let format = format!("{}", r.getBarcodeFormat());
        if hits.iter().any(|x: &BarcodeHit| x.text == text && x.format == format) {
            continue;
        }
        let is_url = text.starts_with("http://") || text.starts_with("https://");
        hits.push(BarcodeHit { text, format, is_url });
    }
    hits
}

/// 识别图中的二维码/条形码。先原图识别；没识别到且图较小时放大 2 倍再试，
/// 小尺寸二维码在截图里放大后更容易被检测到。
#[tauri::command]
pub async fn decode_barcode_image_base64(data_url: String) -> Result<Vec<BarcodeHit>, String> {
    let img = decode_data_url(&data_url)?;
    let mut hits = detect(&img);
    if hits.is_empty() && img.width() < 1200 && img.height() < 1200 {
        let big = img.resize(
            img.width() * 2,
            img.height() * 2,
            image::imageops::FilterType::Triangle,
        );
        hits = detect(&big);
    }
    Ok(hits)
}
