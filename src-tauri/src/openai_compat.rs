// 通用 OpenAI 兼容接口：OCR（视觉 chat completions）/ 翻译（chat completions）/ 转写（audio transcriptions）
// 任何提供 OpenAI 兼容协议的服务都可接入：填 base_url + api_key + 模型名即可（key 只存本机 config.json）
// 本机服务（如 Ollama / LM Studio）可不填 api_key，此时不发送 Authorization 头
use base64::Engine as _;
use std::time::Duration;

use crate::settings::OpenAiCompatSettings;
use crate::voice::cloud_asr::{join_pieces, sec_to_byte, wrap_wav, WavPcm};

const CHAT_TIMEOUT_SECS: u64 = 120;
const ASR_TIMEOUT_SECS: u64 = 300;
/// 单段上传字节上限：OpenAI 官方转写上限 25MB，留余量取 18MB，长音频自动切段
const ASR_CHUNK_MAX_BYTES: usize = 18 * 1024 * 1024;
/// 单段时长上限（秒），避免单次请求等太久
const ASR_CHUNK_MAX_SECS: f64 = 600.0;

/// 把用户填的接口地址拼成具体端点，容错常见填法：
/// - https://api.example.com            → https://api.example.com/v1/chat/completions
/// - https://api.example.com/v1         → https://api.example.com/v1/chat/completions
/// - https://api.example.com/v1/        → 同上（尾斜杠去掉）
/// - https://api.example.com/v1/chat/completions（完整地址）→ 原样使用，不重复拼
/// - 填了另一类完整端点（如转写段填了 chat 地址）→ 剥掉端点后缀再拼目标端点
pub fn endpoint_url(base_url: &str, suffix: &str) -> Result<String, String> {
    let raw = base_url.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err("未填写通用接口地址：请到「设置」填写接口地址（baseUrl），如 https://api.openai.com/v1".into());
    }
    if !raw.starts_with("https://") && !raw.starts_with("http://") {
        return Err(format!(
            "接口地址「{}」格式不对：需以 https:// 开头（本机服务可用 http://127.0.0.1:端口/v1）",
            raw
        ));
    }
    let lower = raw.to_lowercase();
    for known in ["/chat/completions", "/audio/transcriptions", "/models"] {
        if lower.ends_with(known) {
            if known == format!("/{}", suffix) {
                return Ok(raw.to_string());
            }
            // 剥掉已知端点后缀，剩下的当 base 继续拼
            let stripped = &raw[..raw.len() - known.len()];
            return endpoint_url(stripped, suffix);
        }
    }
    // 已带版本段（/v1、智谱 /api/paas/v4）或 DeepSeek 官方地址（https://api.deepseek.com，不带 /v1）直接拼端点，不再多拼 /v1
    let has_version = lower.ends_with("/v1") || lower.ends_with("/v4") || lower == "https://api.deepseek.com" || lower == "https://api.deepseek.com/v1";
    if has_version {
        let base = if lower == "https://api.deepseek.com/v1" { "https://api.deepseek.com" } else { raw };
        Ok(format!("{}/{}", base, suffix))
    } else {
        Ok(format!("{}/v1/{}", raw, suffix))
    }
}

fn check_cfg(cfg: &OpenAiCompatSettings) -> Result<(), String> {
    if cfg.base_url.trim().is_empty() {
        return Err("未填写通用接口地址：请到「设置」填写接口地址（baseUrl），如 https://api.openai.com/v1".into());
    }
    if cfg.model.trim().is_empty() {
        return Err("未填写模型名：请到「设置」填写该接口的模型名（如 deepseek-flash / gpt-transcribe）".into());
    }
    Ok(())
}

/// 测试前类型兜底：明显填错类型直接人话拦住（与前端预检同口径）；名字看不出的不拦，照常真发小样本。
fn check_model_kind(kind: &str, model: &str) -> Result<(), String> {
    let m = model.trim().to_lowercase();
    if m.is_empty() { return Ok(()); }
    // 2026-12-24 官方核查：已下线型号直接说清换现行型号
    if m == "deepseek-chat" || m == "deepseek-reasoner" || m.starts_with("moonshot-v1") || m == "kimi-k2" || m.starts_with("kimi-k2-") {
        return Err(format!("「{}」已下线不能调用了。DeepSeek 现行填 deepseek-flash，Kimi 现行填 kimi-k3", model.trim()));
    }
    let speech = ["whisper", "paraformer", "sensevoice", "funasr", "fun-asr", "-asr", "transcribe", "speech"].iter().any(|k| m.contains(k));
    let vision = ["vision", "-vl", "vl-", "deepseek-flash", "qwen4-max", "kimi-k3", "gpt-4o", "gpt-4.1", "gpt-5", "gemini", "claude", "llava", "pixtral"].iter().any(|k| m.contains(k))
        || (m.starts_with("glm-") && m.contains('v'))
        || ["qwen3.5-", "qwen3.6-", "qwen3.7-", "qwen3.8-"].iter().any(|k| m.starts_with(k));
    let text_only = ["deepseek-v4-pro", "glm-4-flash", "glm-4-air", "glm-4.5-flash", "glm-4.5-air", "glm-4.7-flash", "gpt-3.5"].iter().any(|k| m.contains(k))
        || ["qwen-turbo", "qwen-plus", "qwen-max"].iter().any(|k| m == *k || m.starts_with(&format!("{}-", k)));
    match kind {
        "asr" if !speech && (vision || text_only || ["deepseek-", "kimi-", "qwen", "glm-", "gpt-", "claude", "gemini"].iter().any(|k| m.starts_with(k))) =>
            Err(format!("「{}」不是语音转写模型，听不了录音。转写要填语音模型（如 gpt-transcribe、glm-asr-2512）；DeepSeek/通义/Kimi 的转写不走这个通用接口", model.trim())),
        "translate" if speech => Err(format!("「{}」是语音模型，翻不了文字。翻译填文字模型即可（如 deepseek-flash、qwen-mt-flash、glm-4.7-flash）", model.trim())),
        "ocr" if speech => Err(format!("「{}」是语音模型，看不了图。识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash）", model.trim())),
        "ocr" if text_only && !vision => Err(format!("「{}」是纯文字模型，看不了图。识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash）", model.trim())),
        _ => Ok(()),
    }
}

fn agent(read_timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_timeout_secs))
        .build()
}

fn brief(s: &str) -> String {
    s.chars().take(200).collect::<String>().trim().to_string()
}

/// 从错误响应体里抠服务商给的错误说明（OpenAI 风格 error.message 优先）
fn error_detail(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(m) = v.pointer("/error/message").and_then(|x| x.as_str()) {
            return brief(m);
        }
        if let Some(m) = v.get("message").and_then(|x| x.as_str()) {
            return brief(m);
        }
        if let Some(m) = v.get("error").and_then(|x| x.as_str()) {
            return brief(m);
        }
    }
    brief(body)
}

/// HTTP 状态码翻成能照着修的中文
fn status_error(code: u16, body: &str) -> String {
    let detail = error_detail(body);
    let tail = if detail.is_empty() {
        String::new()
    } else {
        format!("（服务商返回：{}）", detail)
    };
    match code {
        401 | 403 => format!("通用接口拒绝访问（HTTP {}）：多半是 API Key 填错、过期或没有该模型权限，请核对设置里的 Key{}", code, tail),
        404 => format!("通用接口找不到地址或模型（HTTP 404）：请核对接口地址与模型名是否填对{}", tail),
        400 | 422 => format!("通用接口拒绝了这次请求（HTTP {}）：可能是模型不支持图片/音频输入，或参数不被该服务接受{}", code, tail),
        413 => format!("上传内容太大（HTTP 413）：请换小一点的图片/音频，或换支持更大文件的接口{}", tail),
        429 => format!("通用接口限流或额度不足（HTTP 429）：稍等一会儿再试，或检查账号余额/额度{}", tail),
        500..=599 => format!("通用接口服务端出错（HTTP {}）：稍后重试，或换一个接口/模型{}", code, tail),
        _ => format!("通用接口返回 HTTP {}{}", code, tail),
    }
}

fn transport_error(e: ureq::Error) -> String {
    let msg = e.to_string();
    let low = msg.to_lowercase();
    if low.contains("timed out") || low.contains("timeout") {
        format!("通用接口请求超时：服务响应太慢或网络不通，可重试或换模型/接口（{}）", brief(&msg))
    } else {
        format!("连不上通用接口：请检查接口地址、网络（梯子是否开着、节点能否访问该服务）后重试（{}）", brief(&msg))
    }
}

fn read_body(resp: ureq::Response) -> Result<String, String> {
    resp.into_string()
        .map_err(|e| format!("读取通用接口响应失败: {}", e))
}

/// 解析成功响应：200 但带 error 字段的也当失败；非 JSON 时给出可操作提示
fn parse_ok_json(body: &str) -> Result<serde_json::Value, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        format!(
            "通用接口返回的不是 JSON，请确认地址是 OpenAI 兼容接口（返回开头：{}）",
            brief(body)
        )
    })?;
    if let Some(err) = v.get("error") {
        if !err.is_null() {
            return Err(format!("通用接口返回错误：{}", error_detail(body)));
        }
    }
    Ok(v)
}

fn post_json(
    cfg: &OpenAiCompatSettings,
    suffix: &str,
    payload: &serde_json::Value,
    read_timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    check_cfg(cfg)?;
    let url = endpoint_url(&cfg.base_url, suffix)?;
    let mut req = agent(read_timeout_secs)
        .post(&url)
        .set("Content-Type", "application/json");
    let key = cfg.api_key.trim();
    if !key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", key));
    }
    let body = match req.send_string(&payload.to_string()) {
        Ok(resp) => read_body(resp)?,
        Err(ureq::Error::Status(code, resp)) => {
            let t = resp.into_string().unwrap_or_default();
            return Err(status_error(code, &t));
        }
        Err(e) => return Err(transport_error(e)),
    };
    parse_ok_json(&body)
}

/// 从 chat completions 响应抠正文：content 可能是字符串，也可能是分段数组 [{type:"text",text:"..."}]
fn chat_content(v: &serde_json::Value) -> Result<String, String> {
    let msg = v
        .pointer("/choices/0/message")
        .ok_or_else(|| "通用接口返回缺少 choices[0].message，请确认该模型支持 chat completions".to_string())?;
    if let Some(s) = msg.get("content").and_then(|x| x.as_str()) {
        return Ok(s.trim().to_string());
    }
    if let Some(arr) = msg.get("content").and_then(|x| x.as_array()) {
        let mut out = String::new();
        for part in arr {
            if let Some(t) = part.get("text").and_then(|x| x.as_str()) {
                out.push_str(t);
            }
        }
        return Ok(out.trim().to_string());
    }
    Err("通用接口返回的 content 为空，请确认模型名填对且该模型能正常对话".into())
}

fn chat(cfg: &OpenAiCompatSettings, messages: serde_json::Value) -> Result<String, String> {
    let payload = serde_json::json!({
        "model": cfg.model.trim(),
        "messages": messages,
        "temperature": 0,
        "stream": false,
    });
    let v = post_json(cfg, "chat/completions", &payload, CHAT_TIMEOUT_SECS)?;
    chat_content(&v)
}

/// 视觉 OCR：图片以 base64 data URL 发给支持看图的模型，提取全部文字（不返回文字位置）
pub fn ocr_png(cfg: &OpenAiCompatSettings, png_bytes: &[u8]) -> Result<String, String> {
    if png_bytes.is_empty() {
        return Err("图片数据为空".into());
    }
    let data_url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png_bytes)
    );
    let text = chat(
        cfg,
        serde_json::json!([
            {"role": "system", "content": "你是 OCR 文字提取工具，只输出提取到的文字本身。"},
            {"role": "user", "content": [
                {"type": "text", "text": "请提取这张图片中的全部文字，按原有阅读顺序逐行输出，保留换行。如果是表格：每一行输出一行，同一行不同列之间用制表符分隔，不要把相邻列粘连在一起，也不要把一行拆成多行。保留繁体/简体原文，不要繁简转换。数字与字母仔细区分：0 与 O、1 与 l 与 I 不要混淆。只输出文字本身，不要解释、不要加 Markdown 代码块或标题；看不清的字用 □ 代替；图片中没有文字时什么都不要输出。"},
                {"type": "image_url", "image_url": {"url": data_url}}
            ]}
        ]),
    )?;
    Ok(text)
}

/// 文本翻译：target_name 为目标语言中文名（如「简体中文」「英文」）
pub fn translate_text(
    cfg: &OpenAiCompatSettings,
    text: &str,
    target_name: &str,
) -> Result<String, String> {
    let out = chat(
        cfg,
        serde_json::json!([
            {"role": "system", "content": format!(
                "你是专业翻译。把用户给出的文本翻译成{}。只输出译文本身，不要解释、不要加引号或 Markdown 代码块；保留原文的换行、段落、数字、专有名词与标点风格。",
                target_name
            )},
            {"role": "user", "content": text}
        ]),
    )?;
    if out.is_empty() {
        return Err("通用接口翻译返回为空，请确认模型名填对".into());
    }
    Ok(out)
}

fn mime_for(filename: &str) -> &'static str {
    let low = filename.to_lowercase();
    if low.ends_with(".wav") {
        "audio/wav"
    } else if low.ends_with(".mp3") {
        "audio/mpeg"
    } else if low.ends_with(".m4a") {
        "audio/mp4"
    } else if low.ends_with(".ogg") {
        "audio/ogg"
    } else if low.ends_with(".webm") {
        "audio/webm"
    } else if low.ends_with(".flac") {
        "audio/flac"
    } else if low.ends_with(".mp4") {
        "video/mp4"
    } else {
        "application/octet-stream"
    }
}

/// multipart/form-data 手工拼包：model + response_format + 可选 language + file
fn build_multipart(
    boundary: &str,
    model: &str,
    language: Option<&str>,
    filename: &str,
    file_bytes: &[u8],
) -> Vec<u8> {
    let mut body: Vec<u8> = Vec::with_capacity(file_bytes.len() + 512);
    let field = |body: &mut Vec<u8>, name: &str, value: &str| {
        body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
                boundary, name, value
            )
            .as_bytes(),
        );
    };
    field(&mut body, "model", model);
    field(&mut body, "response_format", "json");
    if let Some(lang) = language {
        let l = lang.trim();
        if !l.is_empty() && !l.eq_ignore_ascii_case("auto") {
            // OpenAI gpt-transcribe 官方用 languages（复数），其余转写模型用 language
            let name = if model.trim().eq_ignore_ascii_case("gpt-transcribe") { "languages" } else { "language" };
            field(&mut body, name, l);
        }
    }
    // 文件名去掉引号/换行，防止拼包被破坏
    let safe_name: String = filename
        .chars()
        .filter(|c| *c != '"' && *c != '\r' && *c != '\n')
        .collect();
    let safe_name = if safe_name.trim().is_empty() {
        "audio.wav".to_string()
    } else {
        safe_name
    };
    body.extend_from_slice(
        format!(
            "--{}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            boundary,
            safe_name,
            mime_for(&safe_name)
        )
        .as_bytes(),
    );
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    body
}

/// 单个音频文件转写（audio transcriptions），返回正文
pub fn transcribe_file(
    cfg: &OpenAiCompatSettings,
    filename: &str,
    file_bytes: &[u8],
    language: Option<&str>,
) -> Result<String, String> {
    check_cfg(cfg)?;
    if file_bytes.is_empty() {
        return Err("音频数据为空".into());
    }
    let url = endpoint_url(&cfg.base_url, "audio/transcriptions")?;
    let boundary = format!(
        "----annot-openai-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let body = build_multipart(&boundary, cfg.model.trim(), language, filename, file_bytes);
    let mut req = agent(ASR_TIMEOUT_SECS).post(&url).set(
        "Content-Type",
        &format!("multipart/form-data; boundary={}", boundary),
    );
    let key = cfg.api_key.trim();
    if !key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", key));
    }
    let text = match req.send_bytes(&body) {
        Ok(resp) => read_body(resp)?,
        Err(ureq::Error::Status(code, resp)) => {
            let t = resp.into_string().unwrap_or_default();
            return Err(status_error(code, &t));
        }
        Err(e) => return Err(transport_error(e)),
    };
    // 标准返回 {"text": "..."}；少数服务直接回纯文本，也接受
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        let v = parse_ok_json(trimmed)?;
        if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
            return Ok(t.trim().to_string());
        }
        return Err("通用接口转写返回缺少 text 字段，请确认该模型是语音转写模型（如 gpt-transcribe、glm-asr-2512）".into());
    }
    Ok(trimmed.to_string())
}

/// 一段转写结果（时间单位秒，相对整段音频起点）
pub struct AsrChunk {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// 对 WAV 的 [start_sec, end_sec) 做通用接口转写：按字节/时长上限切段逐段上传。
/// end_sec 传 f64::MAX 表示到音频结尾。返回逐段结果（含时间），空段也保留以对齐时间轴。
pub fn transcribe_wav_chunks(
    cfg: &OpenAiCompatSettings,
    pcm: &WavPcm,
    start_sec: f64,
    end_sec: f64,
    language: Option<&str>,
) -> Result<Vec<AsrChunk>, String> {
    check_cfg(cfg)?;
    let block = (pcm.channels as usize * pcm.bits as usize / 8).max(1);
    let bytes_per_sec = (pcm.sample_rate as f64 * block as f64).max(1.0);
    let total = pcm.data.len() - (pcm.data.len() % block);
    let mut s = sec_to_byte(pcm, start_sec).min(total);
    let e = if end_sec.is_finite() {
        sec_to_byte(pcm, end_sec).min(total)
    } else {
        total
    }
    .max(s);
    if e <= s {
        return Ok(Vec::new());
    }
    // 智谱 glm-asr-2512 官方单段上限 30 秒，切 28 秒一段；其余按通用上限
    let max_secs = if cfg.model.trim().to_lowercase().starts_with("glm-asr") { 28.0 } else { ASR_CHUNK_MAX_SECS };
    let by_secs = (max_secs * bytes_per_sec) as usize;
    let mut step = ASR_CHUNK_MAX_BYTES.min(by_secs);
    step = (step / block) * block;
    if step == 0 {
        step = block;
    }
    let mut chunks: Vec<AsrChunk> = Vec::new();
    while s < e {
        let t = (s + step).min(e);
        let wav = wrap_wav(pcm, &pcm.data[s..t]);
        let text = transcribe_file(cfg, "audio.wav", &wav, language)?;
        chunks.push(AsrChunk {
            start: s as f64 / bytes_per_sec,
            end: t as f64 / bytes_per_sec,
            text,
        });
        s = t;
    }
    Ok(chunks)
}

/// 同上但直接拼成正文，返回 (正文, 段数)；签名与腾讯云 transcribe_wav_range 对齐，方便会话转写分流
pub fn transcribe_wav_range(
    cfg: &OpenAiCompatSettings,
    pcm: &WavPcm,
    start_sec: f64,
    end_sec: f64,
    language: Option<&str>,
) -> Result<(String, usize), String> {
    let chunks = transcribe_wav_chunks(cfg, pcm, start_sec, end_sec, language)?;
    let n = chunks.len();
    let parts: Vec<String> = chunks.into_iter().map(|c| c.text).collect();
    Ok((join_pieces(&parts), n))
}

/// 测试通用接口：真发小样本（OCR 发测试图、翻译发 Hello、转写发 1 秒测试音频），
/// 用当前表单值测不必先保存；api_key 不传用已保存的，传空按无 Key 测（本机服务）。
#[tauri::command(async)]
pub fn test_openai_compat(
    kind: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
) -> Result<String, String> {
    let settings = crate::settings::get_settings_in(&crate::app_info::config_path());
    let kind_s = kind.as_deref().map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let saved = match kind_s.as_str() {
        "translate" => settings.translate_openai.clone(),
        "asr" => settings.asr_openai.clone(),
        _ => settings.ocr_openai.clone(),
    };
    let cfg = OpenAiCompatSettings {
        base_url: base_url.unwrap_or(saved.base_url),
        api_key: api_key.unwrap_or(saved.api_key),
        model: model.unwrap_or(saved.model),
    };
    check_cfg(&cfg)?;
    check_model_kind(&kind_s, &cfg.model)?;
    let t0 = std::time::Instant::now();
    let brief60 = |s: &str| s.chars().take(60).collect::<String>().replace('\n', " ");
    match kind_s.as_str() {
        "translate" => {
            let out = translate_text(&cfg, "Hello", "简体中文")?;
            Ok(format!("✓ 通用接口翻译通了：Hello → {}（模型 {}，{}ms）", brief60(&out), cfg.model.trim(), t0.elapsed().as_millis()))
        }
        "asr" => {
            let wav = crate::api_test::test_wav_bytes();
            let out = transcribe_file(&cfg, "test.wav", &wav, Some("zh"))?;
            let shown = if out.trim().is_empty() { "测试音无语音，识别为空属正常".to_string() } else { format!("识别出「{}」", brief60(&out)) };
            Ok(format!("✓ 通用接口转写通了：1 秒测试音频已送达，{}（模型 {}，{}ms）", shown, cfg.model.trim(), t0.elapsed().as_millis()))
        }
        _ => {
            let out = ocr_png(&cfg, &crate::api_test::test_png_bytes())?;
            if out.trim().is_empty() {
                return Err("通用接口通了但测试图没识别出字：确认模型支持看图（视觉模型），或换模型再测".into());
            }
            Ok(format!("✓ 通用接口 OCR 通了：测试图识别出「{}」（模型 {}，{}ms）", brief60(&out), cfg.model.trim(), t0.elapsed().as_millis()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_url_tolerates_common_base_forms() {
        assert_eq!(
            endpoint_url("https://api.openai.com", "chat/completions").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://api.openai.com/v1", "chat/completions").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://api.openai.com/v1/", "audio/transcriptions").unwrap(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
        assert_eq!(
            endpoint_url("https://api.example.com/v1/chat/completions", "chat/completions").unwrap(),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://api.example.com/chat/completions", "chat/completions").unwrap(),
            "https://api.example.com/chat/completions"
        );
        // 填了另一类完整端点：剥掉再拼目标端点
        assert_eq!(
            endpoint_url("https://api.example.com/v1/chat/completions", "audio/transcriptions").unwrap(),
            "https://api.example.com/v1/audio/transcriptions"
        );
        assert_eq!(
            endpoint_url("http://127.0.0.1:11434/v1", "models").unwrap(),
            "http://127.0.0.1:11434/v1/models"
        );
        assert_eq!(
            endpoint_url("https://open.bigmodel.cn/api/paas/v4", "chat/completions").unwrap(),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://open.bigmodel.cn/api/paas/v4", "audio/transcriptions").unwrap(),
            "https://open.bigmodel.cn/api/paas/v4/audio/transcriptions"
        );
        assert_eq!(
            endpoint_url("https://api.deepseek.com", "chat/completions").unwrap(),
            "https://api.deepseek.com/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://api.deepseek.com/v1", "chat/completions").unwrap(),
            "https://api.deepseek.com/chat/completions"
        );
        assert!(endpoint_url("", "models").is_err());
        assert!(endpoint_url("api.openai.com/v1", "models").is_err());
    }

    #[test]
    fn chat_content_reads_string_and_parts() {
        let a = serde_json::json!({"choices":[{"message":{"content":" 你好 "}}]});
        assert_eq!(chat_content(&a).unwrap(), "你好");
        let b = serde_json::json!({"choices":[{"message":{"content":[{"type":"text","text":"你"},{"type":"text","text":"好"}]}}]});
        assert_eq!(chat_content(&b).unwrap(), "你好");
        assert!(chat_content(&serde_json::json!({})).is_err());
    }

    #[test]
    fn multipart_body_has_model_file_and_boundary() {
        let body = build_multipart("BOUND", "whisper-1", Some("zh"), "a.wav", b"RIFFxxxx");
        let s = String::from_utf8_lossy(&body);
        assert!(s.contains("name=\"model\"\r\n\r\nwhisper-1"));
        assert!(s.contains("name=\"language\"\r\n\r\nzh"));
        assert!(s.contains("name=\"file\"; filename=\"a.wav\""));
        assert!(s.contains("Content-Type: audio/wav"));
        assert!(s.ends_with("--BOUND--\r\n"));
        // language=auto 不发送该字段
        let body2 = build_multipart("BOUND", "m", Some("auto"), "a.mp3", b"x");
        assert!(!String::from_utf8_lossy(&body2).contains("name=\"language\""));
    }

    #[test]
    fn status_errors_are_actionable_chinese() {
        assert!(status_error(401, "{\"error\":{\"message\":\"bad key\"}}").contains("API Key"));
        assert!(status_error(404, "").contains("模型名"));
        assert!(status_error(429, "").contains("额度"));
    }
}
