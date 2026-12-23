// 云端转写引擎（可选）：腾讯云「一句话识别」SentenceRecognition / 通用 OpenAI 兼容转写（openai_compat）
// 思路借自本机的「转录助手」：音频按 55 秒切段逐段识别再拼接（单句上限 60 秒、上传大小有限）
// 只有把转写引擎设为 cloud / openai 时音频片段才会出网；默认 local（本地 whisper.cpp，全程离线）
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SEG_SECONDS: f64 = 55.0;
const HOST: &str = "asr.tencentcloudapi.com";

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AsrConfig {
    /// local | cloud | openai
    pub engine: String,
    pub secret_id: String,
    pub has_secret_key: bool,
    pub region: String,
    pub engine_type: String,
    /// 通用接口（engine = "openai" 时用，存 config 的 asrOpenai 段；Key 只报有无、不回传明文）
    pub openai_base_url: String,
    pub openai_model: String,
    pub has_openai_api_key: bool,
}

pub(crate) struct CloudCred {
    pub secret_id: String,
    pub secret_key: String,
    pub region: String,
    pub engine_type: String,
}

fn cfg_path() -> PathBuf {
    crate::app_info::config_path()
}

fn read_cfg() -> serde_json::Value {
    fs::read_to_string(cfg_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn write_cfg(v: &serde_json::Value) -> Result<(), String> {
    let p = cfg_path();
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    fs::write(&p, serde_json::to_string_pretty(v).unwrap_or_default())
        .map_err(|e| format!("写入配置失败: {}", e))
}

fn cfg_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn norm_asr_engine(raw: &str) -> &'static str {
    match raw.trim().to_lowercase().as_str() {
        "cloud" => "cloud",
        "openai" => "openai",
        _ => "local",
    }
}

fn openai_section_str(v: &serde_json::Value, key: &str) -> String {
    v.get("asrOpenai")
        .and_then(|x| x.get(key))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn config_to_public(v: &serde_json::Value) -> AsrConfig {
    let engine = norm_asr_engine(&cfg_str(v, "asrEngine"));
    let region = {
        let r = cfg_str(v, "tencentRegion");
        if r.is_empty() { "ap-guangzhou".to_string() } else { r }
    };
    let engine_type = {
        let e = cfg_str(v, "tencentEngineType");
        if e.is_empty() { "16k_zh".to_string() } else { e }
    };
    AsrConfig {
        engine: engine.to_string(),
        secret_id: cfg_str(v, "tencentSecretId"),
        has_secret_key: !cfg_str(v, "tencentSecretKey").is_empty(),
        region,
        engine_type,
        openai_base_url: openai_section_str(v, "baseUrl"),
        openai_model: openai_section_str(v, "model"),
        has_openai_api_key: !openai_section_str(v, "apiKey").is_empty(),
    }
}

/// 取当前引擎：显式参数优先，其次 config.json 的 asrEngine，默认 local（local | cloud | openai）
pub(crate) fn resolve_engine_with(arg: Option<String>, cfg_engine: &str) -> String {
    let a = arg.unwrap_or_default().trim().to_lowercase();
    if !a.is_empty() {
        return norm_asr_engine(&a).to_string();
    }
    norm_asr_engine(cfg_engine).to_string()
}

pub(crate) fn resolve_engine(arg: Option<String>) -> String {
    let cfg_engine = cfg_str(&read_cfg(), "asrEngine");
    resolve_engine_with(arg, &cfg_engine)
}

/// 通用接口转写配置（config 的 asrOpenai 段，含 Key 明文，仅后端内部使用）
pub(crate) fn openai_cfg() -> crate::settings::OpenAiCompatSettings {
    crate::settings::get_settings_in(&cfg_path()).asr_openai
}

pub(crate) fn cloud_cred() -> Result<CloudCred, String> {
    let v = read_cfg();
    let secret_id = cfg_str(&v, "tencentSecretId");
    let secret_key = cfg_str(&v, "tencentSecretKey");
    if secret_id.is_empty() || secret_key.is_empty() {
        return Err("尚未配置腾讯云 ASR 密钥：请到「设置 → 转写引擎」选择腾讯云并填写 SecretId 与 SecretKey（可沿用转录助手 config.json 里的那一对；密钥只存在本机 config.json）".into());
    }
    let region = {
        let r = cfg_str(&v, "tencentRegion");
        if r.is_empty() { "ap-guangzhou".to_string() } else { r }
    };
    let engine_type = {
        let e = cfg_str(&v, "tencentEngineType");
        if e.is_empty() { "16k_zh".to_string() } else { e }
    };
    Ok(CloudCred { secret_id, secret_key, region, engine_type })
}

#[tauri::command]
pub fn get_asr_config() -> AsrConfig {
    config_to_public(&read_cfg())
}

#[tauri::command]
pub fn set_asr_config(
    engine: String,
    secret_id: Option<String>,
    secret_key: Option<String>,
    region: Option<String>,
    engine_type: Option<String>,
    // 通用接口（engine = "openai"）：base_url/model 传了就存（可清空）；api_key 传空表示保持已保存的不变
    openai_base_url: Option<String>,
    openai_api_key: Option<String>,
    openai_model: Option<String>,
) -> Result<AsrConfig, String> {
    let mut v = read_cfg();
    if !v.is_object() {
        v = serde_json::json!({});
    }
    let obj = v.as_object_mut().ok_or_else(|| "配置格式异常".to_string())?;
    obj.insert("asrEngine".into(), serde_json::json!(norm_asr_engine(&engine)));
    if let Some(sid) = secret_id {
        let t = sid.trim();
        if !t.is_empty() {
            obj.insert("tencentSecretId".into(), serde_json::json!(t));
        }
    }
    if let Some(sk) = secret_key {
        let t = sk.trim();
        if !t.is_empty() {
            obj.insert("tencentSecretKey".into(), serde_json::json!(t));
        }
    }
    if let Some(r) = region {
        let t = r.trim();
        if !t.is_empty() {
            obj.insert("tencentRegion".into(), serde_json::json!(t));
        }
    }
    if let Some(e) = engine_type {
        let t = e.trim();
        if !t.is_empty() {
            obj.insert("tencentEngineType".into(), serde_json::json!(t));
        }
    }
    // 通用接口段 asrOpenai：与 settings 的同名字段共用一份存储
    if openai_base_url.is_some() || openai_api_key.is_some() || openai_model.is_some() {
        if !obj.get("asrOpenai").map(|x| x.is_object()).unwrap_or(false) {
            obj.insert("asrOpenai".into(), serde_json::json!({}));
        }
        if let Some(sec) = obj.get_mut("asrOpenai").and_then(|x| x.as_object_mut()) {
            if let Some(b) = openai_base_url {
                sec.insert(
                    "baseUrl".into(),
                    serde_json::json!(b.trim().trim_end_matches('/')),
                );
            }
            if let Some(k) = openai_api_key {
                let t = k.trim();
                if !t.is_empty() {
                    sec.insert("apiKey".into(), serde_json::json!(t));
                }
            }
            if let Some(m) = openai_model {
                sec.insert("model".into(), serde_json::json!(m.trim()));
            }
        }
    }
    write_cfg(&v)?;
    Ok(config_to_public(&v))
}

// ===== WAV（16bit PCM）解析 / 切片 / 重新封头 =====

pub struct WavPcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub data: Vec<u8>,
}

pub fn parse_wav(bytes: &[u8]) -> Result<WavPcm, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("音频不是有效的 WAV 文件".into());
    }
    let mut pos = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut data: Option<Vec<u8>> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]);
            sample_rate = u32::from_le_bytes([bytes[body + 4], bytes[body + 5], bytes[body + 6], bytes[body + 7]]);
            bits = u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]);
        } else if id == b"data" {
            let end = (body + size).min(bytes.len());
            data = Some(bytes[body..end].to_vec());
            break;
        }
        pos = body + size + (size & 1);
    }
    if sample_rate == 0 || channels == 0 || bits == 0 {
        return Err("WAV 缺少 fmt 块".into());
    }
    let data = data.ok_or_else(|| "WAV 缺少 data 块".to_string())?;
    Ok(WavPcm { sample_rate, channels, bits, data })
}

pub fn wrap_wav(pcm: &WavPcm, data: &[u8]) -> Vec<u8> {
    let block_align = pcm.channels * pcm.bits / 8;
    let byte_rate = pcm.sample_rate * block_align as u32;
    let data_len = data.len() as u32;
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&pcm.channels.to_le_bytes());
    out.extend_from_slice(&pcm.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&pcm.bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(data);
    out
}

pub(crate) fn sec_to_byte(pcm: &WavPcm, sec: f64) -> usize {
    let block = (pcm.channels as u32 * pcm.bits as u32 / 8).max(1) as usize;
    let per_sec = pcm.sample_rate as f64 * block as f64;
    let raw = (sec.max(0.0) * per_sec) as usize;
    (raw / block) * block
}

pub(crate) fn join_pieces(parts: &[String]) -> String {
    let mut out = String::new();
    for p in parts {
        let t = p.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let a = out.chars().last().unwrap_or(' ');
            let b = t.chars().next().unwrap_or(' ');
            if a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric() {
                out.push(' ');
            }
        }
        out.push_str(t);
    }
    out
}

// ===== TC3-HMAC-SHA256 签名 =====

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex(&h.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn build_auth(secret_id: &str, secret_key: &str, body: &str, ts: u64, date: &str) -> String {
    let signed_headers = "content-type;host";
    let canonical_headers = format!(
        "content-type:application/json; charset=utf-8\nhost:{}\n",
        HOST
    );
    let canonical_request = format!(
        "POST\n/\n\n{}\n{}\n{}",
        canonical_headers,
        signed_headers,
        sha256_hex(body.as_bytes())
    );
    let scope = format!("{}/asr/tc3_request", date);
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{}\n{}\n{}",
        ts,
        scope,
        sha256_hex(canonical_request.as_bytes())
    );
    let secret_date = hmac_sha256(format!("TC3{}", secret_key).as_bytes(), date.as_bytes());
    let secret_service = hmac_sha256(&secret_date, b"asr");
    let secret_signing = hmac_sha256(&secret_service, b"tc3_request");
    let signature = hex(&hmac_sha256(&secret_signing, string_to_sign.as_bytes()));
    format!(
        "TC3-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        secret_id, scope, signed_headers, signature
    )
}

/// 识别一段 WAV 字节（≤55 秒）→ 文字。参数名按腾讯云文档是 EngSerViceType（不是 EngineModelType）
pub(crate) fn recognize_wav(cred: &CloudCred, wav: &[u8]) -> Result<String, String> {
    let data = base64::engine::general_purpose::STANDARD.encode(wav);
    let payload = serde_json::json!({
        "EngSerViceType": cred.engine_type,
        "SourceType": 1,
        "VoiceFormat": "wav",
        "Data": data,
        "DataLen": wav.len(),
        "ProjectId": 0,
        "SubServiceType": 2,
        "UsrAudioKey": format!("annot-{}", std::process::id()),
    });
    let body = payload.to_string();
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp(ts as i64, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string());
    let auth = build_auth(&cred.secret_id, &cred.secret_key, &body, ts, &date);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(45))
        .build();
    let mut req = agent
        .post(&format!("https://{}", HOST))
        .set("Authorization", &auth)
        .set("Content-Type", "application/json; charset=utf-8")
        .set("Host", HOST)
        .set("X-TC-Action", "SentenceRecognition")
        .set("X-TC-Timestamp", &ts.to_string())
        .set("X-TC-Version", "2019-06-14");
    if !cred.region.is_empty() {
        req = req.set("X-TC-Region", &cred.region);
    }
    let text = match req.send_string(&body) {
        Ok(resp) => resp.into_string().map_err(|e| format!("读取云端响应失败: {}", e))?,
        Err(ureq::Error::Status(code, resp)) => {
            let t = resp.into_string().unwrap_or_default();
            return Err(format!("腾讯云 ASR 返回 HTTP {}: {}", code, brief_error(&t)));
        }
        Err(e) => return Err(format!("请求腾讯云 ASR 失败（请检查网络）: {}", e)),
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("解析云端响应失败: {}", e))?;
    let resp = v.get("Response").ok_or_else(|| "云端响应缺少 Response 字段".to_string())?;
    if let Some(err) = resp.get("Error") {
        let code = err.get("Code").and_then(|x| x.as_str()).unwrap_or("?");
        let msg = err.get("Message").and_then(|x| x.as_str()).unwrap_or("");
        return Err(format!("腾讯云 ASR 错误（{}）: {}", code, msg));
    }
    Ok(resp.get("Result").and_then(|x| x.as_str()).unwrap_or("").trim().to_string())
}

fn brief_error(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(e) = v.get("Response").and_then(|r| r.get("Error")) {
            let code = e.get("Code").and_then(|x| x.as_str()).unwrap_or("?");
            let msg = e.get("Message").and_then(|x| x.as_str()).unwrap_or("");
            return format!("{} {}", code, msg);
        }
    }
    body.chars().take(200).collect()
}

/// 对 16k 单声道 WAV 的 [start_sec, end_sec) 做云端识别：按 55 秒切段、逐段识别、拼接
/// 返回 (正文, 请求段数)。end_sec 传 f64::MAX 表示到音频结尾
pub(crate) fn transcribe_wav_range(pcm: &WavPcm, start_sec: f64, end_sec: f64, cred: &CloudCred) -> Result<(String, usize), String> {
    let total = sec_to_byte(pcm, pcm.data.len() as f64 / (pcm.sample_rate as f64 * (pcm.channels as f64) * (pcm.bits as f64 / 8.0)));
    let mut s = sec_to_byte(pcm, start_sec).min(total);
    let e = if end_sec.is_finite() { sec_to_byte(pcm, end_sec).min(total) } else { total }.max(s);
    if e <= s {
        return Ok((String::new(), 0));
    }
    let step = sec_to_byte(pcm, SEG_SECONDS).max(1);
    let mut parts: Vec<String> = Vec::new();
    let mut chunks = 0usize;
    while s < e {
        let t = (s + step).min(e);
        let wav = wrap_wav(pcm, &pcm.data[s..t]);
        let text = recognize_wav(cred, &wav)?;
        if !text.is_empty() {
            parts.push(text);
        }
        chunks += 1;
        s = t;
    }
    Ok((join_pieces(&parts), chunks))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_pcm(seconds: u32) -> WavPcm {
        let rate = 16000u32;
        WavPcm {
            sample_rate: rate,
            channels: 1,
            bits: 16,
            data: vec![0u8; (rate * 2 * seconds) as usize],
        }
    }

    #[test]
    fn wav_roundtrip_and_range_math() {
        let pcm = fake_pcm(3);
        let bytes = wrap_wav(&pcm, &pcm.data);
        assert_eq!(bytes.len(), 44 + 16000 * 2 * 3);
        let parsed = parse_wav(&bytes).unwrap();
        assert_eq!(parsed.sample_rate, 16000);
        assert_eq!(parsed.channels, 1);
        assert_eq!(parsed.bits, 16);
        assert_eq!(parsed.data.len(), pcm.data.len());
        // 1 秒 = 32000 字节，切点对齐帧
        assert_eq!(sec_to_byte(&parsed, 1.0), 32000);
        let part = wrap_wav(&parsed, &parsed.data[sec_to_byte(&parsed, 1.0)..sec_to_byte(&parsed, 2.5)]);
        assert_eq!(part.len(), 44 + 48000);
        // 非 WAV 拒绝
        assert!(parse_wav(b"not a wav").is_err());
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_case2() {
        // RFC 4231 Test Case 2
        let key = b"Jefe";
        let data = b"what do ya want for nothing?";
        let got = hex(&hmac_sha256(key, data));
        assert_eq!(got, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn auth_header_is_well_formed() {
        let a = build_auth("AKIDxxx", "SECRETxxx", "{\"a\":1}", 1700000000, "2023-11-14");
        assert!(a.starts_with("TC3-HMAC-SHA256 Credential=AKIDxxx/2023-11-14/asr/tc3_request, SignedHeaders=content-type;host, Signature="));
        let sig = a.rsplit("Signature=").next().unwrap();
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn join_pieces_handles_cjk_and_ascii() {
        assert_eq!(join_pieces(&["你好".into(), "世界".into()]), "你好世界");
        assert_eq!(join_pieces(&["hello".into(), "world".into()]), "hello world");
        assert_eq!(join_pieces(&["".into(), "  ".into()]), "");
    }

    #[test]
    fn resolve_engine_defaults_to_local() {
        // 不读本机真实 config.json：纯逻辑覆盖显式参数与配置默认值
        assert_eq!(resolve_engine_with(Some("cloud".into()), ""), "cloud");
        assert_eq!(resolve_engine_with(Some("local".into()), "cloud"), "local");
        assert_eq!(resolve_engine_with(Some("".into()), "cloud"), resolve_engine_with(None, "cloud"));
        assert_eq!(resolve_engine_with(None, ""), "local");
        assert_eq!(resolve_engine_with(None, "cloud"), "cloud");
        assert_eq!(resolve_engine_with(Some("openai".into()), "local"), "openai");
        assert_eq!(resolve_engine_with(None, "openai"), "openai");
        assert_eq!(resolve_engine_with(Some("garbage".into()), "cloud"), "local");
    }

    /// 真实联网冒烟（默认忽略）：验证本机密钥下 ASR 的 TC3 签名能被接受；cargo test live_asr -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_asr_auth_and_silence() {
        let mut cred = super::cloud_cred().expect("config.json 应已配置腾讯云密钥");
        cred.engine_type = "16k_zh".into();
        let n: u32 = 16000;
        let mut wav: Vec<u8> = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + n * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(n * 2).to_le_bytes());
        wav.extend_from_slice(&vec![0u8; (n * 2) as usize]);
        let r = recognize_wav(&cred, &wav);
        println!("live asr result: {:?}", r);
        let text = r.expect("ASR 请求应通过鉴权并返回结果");
        assert_eq!(text, "");
    }

}
