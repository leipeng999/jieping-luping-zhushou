// 文本翻译：腾讯云机器翻译 TMT（复用 config.json 里的腾讯云密钥）/ 备用接口 MyMemory /
// 通用 OpenAI 兼容模型（translate.engine = "openai"，配置见 settings.translateOpenai，失败直接报错不回退）
// TMT 未开通或请求失败时自动回退 MyMemory（结果里会明确标注引擎与提示）
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// 腾讯云机器翻译在本机账号未开通（ActionNotFound 等）时记住，
/// 本次运行内不再优先试它、直接走备用接口，免得每次翻译都先失败一轮。
/// 进程重启后重新探测一次（用户若开通了能自动恢复）。
static TENCENT_TMT_UNAVAILABLE: AtomicBool = AtomicBool::new(false);
/// MyMemory 免费接口串行化：批量逐块/多组并行会打爆限流（HTTP 429），
/// 所有备用翻译请求排队走，一个接一个。
static MYMEMORY_LOCK: Mutex<()> = Mutex::new(());

fn tencent_unavailable_error(e: &str) -> bool {
    e.contains("ActionNotFound")
        || e.contains("UnauthorizedOperation")
        || e.contains("NotOpen")
        || e.contains("UnOpen")
        || e.contains("not available for this account")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateResult {
    pub text: String,
    pub engine: String,
    pub to: String,
    pub note: String,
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

fn cfg_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn norm_lang(s: &str) -> &'static str {
    let l = s.trim().to_lowercase();
    match l.as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-hant" | "chinese" | "中文" => "zh",
        "en" | "en-us" | "en-gb" | "english" | "英文" => "en",
        "ja" | "jp" | "japanese" | "日语" | "日文" => "ja",
        "ko" | "kr" | "korean" | "韩语" | "韩文" => "ko",
        _ => "en",
    }
}

/// 腾讯云 TMT 语言代码（日语 jp、韩语 kr）
fn tencent_lang(code: &str) -> &'static str {
    match norm_lang(code) {
        "zh" => "zh",
        "ja" => "jp",
        "ko" => "kr",
        _ => "en",
    }
}

fn mymemory_lang(code: &str) -> &'static str {
    match norm_lang(code) {
        "zh" => "zh-CN",
        "ja" => "ja",
        "ko" => "ko",
        _ => "en",
    }
}

/// 通用接口翻译提示词里的目标语言中文名
fn lang_display(code: &str) -> &'static str {
    match norm_lang(code) {
        "zh" => "简体中文",
        "ja" => "日语",
        "ko" => "韩语",
        _ => "英文",
    }
}

/// 源语言自动判断（备用接口不支持 auto）
fn detect_lang(text: &str) -> &'static str {
    let mut zh = 0usize;
    let mut ja = 0usize;
    let mut ko = 0usize;
    for c in text.chars() {
        match c as u32 {
            0x3040..=0x30FF => ja += 1,
            0xAC00..=0xD7AF => ko += 1,
            0x4E00..=0x9FFF => zh += 1,
            _ => {}
        }
    }
    if ja > 0 && ja >= zh {
        "ja"
    } else if ko > 0 && ko >= zh {
        "ko"
    } else if zh > 0 {
        "zh"
    } else {
        "en"
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else if c == ' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn decode_entities(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// 按 UTF-8 字节上限切块（优先在换行处切，超长行硬切），避免超出免费接口单次查询上限
fn split_chunks(text: &str, max_bytes: usize) -> Vec<String> {
    let max_bytes = max_bytes.max(16);
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let push_cur = |cur: &mut String, chunks: &mut Vec<String>| {
        let t = cur.trim();
        if !t.is_empty() {
            chunks.push(t.to_string());
        }
        cur.clear();
    };
    for line in text.lines() {
        let line_bytes = line.len();
        if line_bytes > max_bytes {
            push_cur(&mut cur, &mut chunks);
            let mut part = String::new();
            for ch in line.chars() {
                if part.len() + ch.len_utf8() > max_bytes {
                    chunks.push(std::mem::take(&mut part));
                }
                part.push(ch);
            }
            if !part.is_empty() {
                chunks.push(part);
            }
            continue;
        }
        if !cur.is_empty() && cur.len() + 1 + line_bytes > max_bytes {
            push_cur(&mut cur, &mut chunks);
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    push_cur(&mut cur, &mut chunks);
    chunks
}

fn tencent_translate(text: &str, from: &str, to: &str) -> Result<String, String> {
    let cfg = read_cfg();
    let sid = cfg_str(&cfg, "tencentSecretId");
    let skey = cfg_str(&cfg, "tencentSecretKey");
    if sid.is_empty() || skey.is_empty() {
        return Err("未配置腾讯云密钥".into());
    }
    let region = {
        let r = cfg_str(&cfg, "tencentRegion");
        if r.is_empty() {
            "ap-guangzhou".to_string()
        } else {
            r
        }
    };
    let source = if from.is_empty() || from == "auto" {
        "auto"
    } else {
        tencent_lang(from)
    };
    let payload = serde_json::json!({
        "SourceText": text,
        "Source": source,
        "Target": tencent_lang(to),
        "ProjectId": 0,
    });
    let resp = crate::tc3::post_action(
        "tmt.tencentcloudapi.com",
        "tmt",
        "TextTranslate",
        "2018-03-21",
        &region,
        &sid,
        &skey,
        &payload,
        25,
    )?;
    let r = resp.get("Response").ok_or("腾讯云返回缺少 Response")?;
    if let Some(err) = r.get("Error") {
        let code = err.get("Code").and_then(|x| x.as_str()).unwrap_or("Error");
        let msg = err.get("Message").and_then(|x| x.as_str()).unwrap_or("");
        return Err(format!("{}: {}", code, msg));
    }
    r.get("TargetText")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .ok_or_else(|| "腾讯云返回缺少 TargetText".to_string())
}

fn mymemory_translate(text: &str, from: &str, to: &str) -> Result<String, String> {
    let src = if from.is_empty() || from == "auto" {
        detect_lang(text)
    } else {
        from
    };
    let pair_from = mymemory_lang(src);
    let pair_to = mymemory_lang(to);
    if pair_from == pair_to {
        return Ok(text.to_string());
    }
    // 串行走备用接口，避免批量并行触发限流
    let _guard = MYMEMORY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .build();
    let mut parts: Vec<String> = Vec::new();
    for chunk in split_chunks(text, 480) {
        let url = format!(
            "https://api.mymemory.translated.net/get?q={}&langpair={}|{}",
            url_encode(&chunk),
            url_encode(pair_from),
            url_encode(pair_to)
        );
        // 429 限流/5xx：退避重试最多 2 次（1.5s、3s），还不行才报失败
        let mut attempt = 0;
        let body = loop {
            match agent.get(&url).call() {
                Ok(r) => break r
                    .into_string()
                    .map_err(|e| format!("备用翻译接口响应读取失败: {}", e))?,
                Err(ureq::Error::Status(code, _)) if (code == 429 || code >= 500) && attempt < 2 => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(1500 * attempt));
                }
                Err(ureq::Error::Status(code, _)) => {
                    return Err(format!("备用翻译接口返回 HTTP {}", code))
                }
                Err(e) => {
                    return Err(format!("备用翻译接口请求失败（请检查网络）: {}", e))
                }
            }
        };
        let v: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| format!("备用翻译接口响应解析失败: {}", e))?;
        let status_ok = v
            .get("responseStatus")
            .map(|s| s.as_i64() == Some(200) || s.as_str() == Some("200"))
            .unwrap_or(false);
        if !status_ok {
            let detail = v
                .get("responseDetails")
                .and_then(|x| x.as_str())
                .unwrap_or("未知错误");
            return Err(format!("备用翻译接口拒绝请求: {}", detail));
        }
        let t = v
            .pointer("/responseData/translatedText")
            .and_then(|x| x.as_str())
            .ok_or_else(|| "备用翻译接口返回格式异常".to_string())?;
        parts.push(decode_entities(t.trim()));
    }
    Ok(parts.join("\n"))
}

/// 翻译文本：`to`/`from` 支持 zh / en / ja / ko，`from` 可空或 "auto" 自动识别
#[tauri::command(async)]
pub fn translate_text(
    text: String,
    to: String,
    from: Option<String>,
) -> Result<TranslateResult, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("没有可翻译的文字".into());
    }
    let to_norm = norm_lang(&to);
    let from_raw = from.unwrap_or_default();
    let from_norm = if from_raw.trim().is_empty() || from_raw.eq_ignore_ascii_case("auto") {
        "auto"
    } else {
        norm_lang(&from_raw)
    };
    let cfg = read_cfg();
    // 优先读新结构 translate.engine，兼容旧顶层 translateEngine；默认 tencent（TMT 优先）
    let prefer = {
        let nested = cfg
            .get("translate")
            .and_then(|x| x.get("engine"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let raw = if nested.trim().is_empty() {
            cfg_str(&cfg, "translateEngine")
        } else {
            nested.trim().to_string()
        };
        let low = raw.to_lowercase();
        if low.is_empty() { "tencent".to_string() } else { low }
    };
    let has_key = !cfg_str(&cfg, "tencentSecretId").is_empty()
        && !cfg_str(&cfg, "tencentSecretKey").is_empty();

    if prefer == "openai" {
        // 用户明确选了通用接口：失败直接报错，不悄悄把文本发给备用第三方接口
        let ocfg = crate::settings::get_settings_in(&cfg_path()).translate_openai;
        let out = crate::openai_compat::translate_text(&ocfg, &text, lang_display(to_norm))?;
        return Ok(TranslateResult {
            text: out,
            engine: "openai".into(),
            to: to_norm.into(),
            note: format!("通用接口翻译（模型 {}）", ocfg.model.trim()),
        });
    }

    let mut note = String::new();
    if prefer != "mymemory" && has_key && !TENCENT_TMT_UNAVAILABLE.load(Ordering::Relaxed) {
        match tencent_translate(&text, from_norm, to_norm) {
            Ok(t) => {
                return Ok(TranslateResult {
                    text: t,
                    engine: "tencent-tmt".into(),
                    to: to_norm.into(),
                    note: "腾讯云机器翻译".into(),
                })
            }
            Err(e) => {
                // 账号未开通机器翻译：记住，本次运行不再优先试，直接走备用
                if tencent_unavailable_error(&e) {
                    TENCENT_TMT_UNAVAILABLE.store(true, Ordering::Relaxed);
                }
                eprintln!("[translate] 腾讯云机器翻译不可用，改用备用接口：{}", e);
                note = "已改用备用免费接口 MyMemory（文本会发送到第三方）".into();
            }
        }
    } else if prefer != "mymemory" {
        note = "已使用备用免费接口 MyMemory（文本会发送到第三方）".into();
    }

    // 全部失败只给用户一句人话，英文错误码进日志不甩界面
    let out = mymemory_translate(&text, from_norm, to_norm).map_err(|e| {
        eprintln!("[translate] 备用翻译接口失败：{}（{}）", e, note);
        "翻译暂时不可用，稍后再试".to_string()
    })?;
    Ok(TranslateResult {
        text: out,
        engine: "mymemory".into(),
        to: to_norm.into(),
        note,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateBatchItem {
    pub text: String,
    pub error: String,
}

/// 批量翻译：先把多块合并成一次请求（换行分隔）减少接口次数、防限流，
/// 返回行数对得上就按行拆回；对不上或合并失败再逐块翻译兜底，
/// 单块失败只标该块，失败原因逐块返回（人话，不带英文错误码）
#[tauri::command(async)]
pub fn translate_texts(
    texts: Vec<String>,
    to: String,
    from: Option<String>,
) -> Vec<TranslateBatchItem> {
    let cleaned: Vec<String> = texts
        .iter()
        .map(|t| t.replace(['\n', '\r'], " ").trim().to_string())
        .collect();
    let nonempty: Vec<usize> = cleaned
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.is_empty())
        .map(|(i, _)| i)
        .collect();
    if nonempty.len() > 1 {
        let joined = nonempty
            .iter()
            .map(|&i| cleaned[i].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Ok(r) = translate_text(joined, to.clone(), from.clone()) {
            let lines: Vec<&str> = r.text.lines().collect();
            if lines.len() == nonempty.len() {
                let mut out: Vec<TranslateBatchItem> = cleaned
                    .iter()
                    .map(|_| TranslateBatchItem { text: String::new(), error: String::new() })
                    .collect();
                for (k, &i) in nonempty.iter().enumerate() {
                    out[i].text = lines[k].trim().to_string();
                }
                return out;
            }
            eprintln!(
                "[translate] 合并翻译行数对不上（{} 块回 {} 行），改逐块翻译",
                nonempty.len(),
                lines.len()
            );
        }
    }
    cleaned
        .into_iter()
        .map(|t| {
            if t.is_empty() {
                return TranslateBatchItem { text: String::new(), error: String::new() };
            }
            match translate_text(t, to.clone(), from.clone()) {
                Ok(r) => TranslateBatchItem { text: r.text, error: String::new() },
                Err(e) => TranslateBatchItem { text: String::new(), error: e },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_codes_map_per_engine() {
        assert_eq!(norm_lang("zh-CN"), "zh");
        assert_eq!(norm_lang("EN"), "en");
        assert_eq!(norm_lang("日语"), "ja");
        assert_eq!(norm_lang("kr"), "ko");
        assert_eq!(tencent_lang("ja"), "jp");
        assert_eq!(tencent_lang("ko"), "kr");
        assert_eq!(mymemory_lang("zh"), "zh-CN");
    }

    #[test]
    fn detect_lang_guesses_scripts() {
        assert_eq!(detect_lang("你好，世界"), "zh");
        assert_eq!(detect_lang("こんにちは世界"), "ja");
        assert_eq!(detect_lang("안녕하세요"), "ko");
        assert_eq!(detect_lang("Hello world"), "en");
    }

    #[test]
    fn url_encode_escapes_unicode_and_spaces() {
        assert_eq!(url_encode("a b&c=1"), "a%20b%26c%3D1");
        assert_eq!(url_encode("你好"), "%E4%BD%A0%E5%A5%BD");
    }

    #[test]
    fn chunks_respect_byte_limit_and_keep_lines() {
        let text = "第一行\n第二行比较长一些\nhello world";
        let chunks = split_chunks(text, 30);
        assert!(chunks.len() >= 2);
        for c in &chunks {
            assert!(c.len() <= 30, "chunk too big: {} bytes {:?}", c.len(), c);
        }
        assert!(chunks.iter().any(|c| c.contains("hello world")));
        // 单行超长也要切且不丢字符
        let long = "中".repeat(100); // 300 bytes
        let cs = split_chunks(&long, 40);
        assert!(cs.iter().all(|c| c.len() <= 40));
        assert_eq!(cs.concat().chars().count(), 100);
    }

    #[test]
    fn html_entities_decoded() {
        assert_eq!(decode_entities("It&#39;s &quot;ok&quot; &amp; fine"), "It's \"ok\" & fine");
    }

    /// 真实联网测试（默认忽略）：cargo test live_translate -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_translate_zh_to_en() {
        let r = translate_text("你好，世界".into(), "en".into(), None).expect("翻译应成功");
        println!("engine={} note={} text={:?}", r.engine, r.note, r.text);
        let low = r.text.to_lowercase();
        assert!(low.contains("hello") || low.contains("world"), "译文异常: {:?}", r.text);
        assert_eq!(r.to, "en");
    }
}
