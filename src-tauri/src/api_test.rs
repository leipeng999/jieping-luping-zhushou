
// 全接口小样本测试：凡填密钥/接 API 处，点「测试」先真发一个小样本验证，再保存使用。
// 腾讯云 OCR/翻译/ASR、MyMemory、本地 whisper；通用接口测试在 openai_compat::test_openai_compat（同样真发小样本）。
// 表单值优先（不必先保存），密钥留空时用已保存的；不回显密钥。
use base64::Engine as _;
use std::time::{Duration, Instant};

/// 测试图（白底黑字 Hello 123，360x120 PNG base64）
pub const TEST_PNG_B64: &str = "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";

pub fn test_png_bytes() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(TEST_PNG_B64).unwrap_or_default()
}

/// 1 秒 16k 单声道测试音频 WAV（440Hz 正弦，证明接口能收音频；识别为空也算连通）
pub fn test_wav_bytes() -> Vec<u8> {
    let pcm = crate::voice::cloud_asr::WavPcm {
        sample_rate: 16000, channels: 1, bits: 16,
        data: (0..16000).flat_map(|i| {
            let v = (2.0 * std::f64::consts::PI * 440.0 * i as f64 / 16000.0).sin();
            ((v * 6000.0) as i16).to_le_bytes()
        }).collect(),
    };
    crate::voice::cloud_asr::wrap_wav(&pcm, &pcm.data.clone())
}

fn saved_cfg() -> serde_json::Value {
    std::fs::read_to_string(crate::app_info::config_path()).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}
fn cfg_str(v: &serde_json::Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}
fn pick(form: &Option<String>, saved: String) -> String {
    form.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(saved)
}
fn tencent_cred(secret_id: &Option<String>, secret_key: &Option<String>, region: &Option<String>) -> Result<(String,String,String), String> {
    let cfg = saved_cfg();
    let sid = pick(secret_id, cfg_str(&cfg, "tencentSecretId"));
    let skey = pick(secret_key, cfg_str(&cfg, "tencentSecretKey"));
    if sid.is_empty() || skey.is_empty() {
        return Err("还没填腾讯云密钥：到「设置 → 转写」选腾讯云 ASR 填 SecretId/SecretKey（OCR、翻译、ASR 共用一对），填完不用先保存，直接点测试".into());
    }
    let region = pick(region, { let r = cfg_str(&cfg, "tencentRegion"); if r.is_empty() { "ap-guangzhou".into() } else { r } });
    Ok((sid, skey, region))
}
fn tc_error(resp: &serde_json::Value, svc: &str) -> Result<serde_json::Value, String> {
    let r = resp.get("Response").ok_or(format!("{}返回缺少 Response，请重试", svc))?;
    if let Some(err) = r.get("Error") {
        let code = err.get("Code").and_then(|x| x.as_str()).unwrap_or("Error");
        let msg = err.get("Message").and_then(|x| x.as_str()).unwrap_or("");
        let hint = if code.contains("AuthFailure") || code.contains("InvalidCredential") {
            "（密钥不对：核对 SecretId/SecretKey 是否复制完整、有无多余空格）"
        } else if code.contains("NotOpen") || code.contains("UnOpen") || code.contains("UnauthorizedOperation") {
            "（服务未开通或子账号没权限：点上方控制台按钮开通，并给子账号对应权限）"
        } else if code.contains("LimitExceeded") || code.contains("Quota") {
            "（额度/限流：稍等再试或查控制台用量）"
        } else { "" };
        return Err(format!("{}测试失败 {}: {}{}", svc, code, msg, hint));
    }
    Ok(r.clone())
}
fn brief(s: &str) -> String { s.chars().take(60).collect::<String>().replace('\n', " ") }

/// kind: tencent-ocr | tencent-translate | mymemory | tencent-asr | whisper
#[tauri::command(async)]
pub fn test_api_sample(
    kind: String,
    secret_id: Option<String>,
    secret_key: Option<String>,
    region: Option<String>,
    whisper_bin: Option<String>,
    whisper_model: Option<String>,
) -> Result<String, String> {
    let t0 = Instant::now();
    let ms = |t0: Instant| t0.elapsed().as_millis();
    match kind.trim() {
        "tencent-ocr" => {
            let (sid, skey, region) = tencent_cred(&secret_id, &secret_key, &region)?;
            let payload = serde_json::json!({ "ImageBase64": TEST_PNG_B64 });
            let resp = crate::tc3::post_action("ocr.tencentcloudapi.com", "ocr", "GeneralBasicOCR", "2018-11-19", &region, &sid, &skey, &payload, 25)
                .map_err(|e| format!("腾讯云 OCR 连不上（检查网络/梯子）：{}", e))?;
            let r = tc_error(&resp, "腾讯云 OCR")?;
            let text: Vec<String> = r.get("TextDetections").and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|d| d.get("DetectedText").and_then(|x| x.as_str()).map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default();
            if text.is_empty() { return Err("腾讯云 OCR 接口通了但测试图没识别出字，请重试；仍空请查控制台 OCR 是否开通通用印刷体".into()); }
            Ok(format!("✓ 腾讯云 OCR 通了：测试图识别出「{}」（{}ms）", brief(&text.join(" ")), ms(t0)))
        }
        "tencent-translate" => {
            let (sid, skey, region) = tencent_cred(&secret_id, &secret_key, &region)?;
            let payload = serde_json::json!({ "SourceText": "Hello", "Source": "en", "Target": "zh", "ProjectId": 0 });
            let resp = crate::tc3::post_action("tmt.tencentcloudapi.com", "tmt", "TextTranslate", "2018-03-21", &region, &sid, &skey, &payload, 25)
                .map_err(|e| format!("腾讯云翻译连不上（检查网络/梯子）：{}", e))?;
            let r = tc_error(&resp, "腾讯云翻译")?;
            let out = r.get("TargetText").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            if out.is_empty() { return Err("腾讯云翻译返回为空，请查控制台机器翻译是否开通".into()); }
            Ok(format!("✓ 腾讯云翻译通了：Hello → {}（{}ms）", brief(&out), ms(t0)))
        }
        "mymemory" => {
            let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(20)).build();
            let url = "https://api.mymemory.translated.net/get?q=Hello&langpair=en|zh-CN";
            let resp = agent.get(url).call().map_err(|e| format!("MyMemory 连不上（免费接口需联网，检查网络/梯子）：{}", e))?;
            let body = resp.into_string().map_err(|e| format!("MyMemory 响应读取失败：{}", e))?;
            let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("MyMemory 响应解析失败：{}", e))?;
            let ok = v.get("responseStatus").map(|s| s.as_i64() == Some(200) || s.as_str() == Some("200")).unwrap_or(false);
            if !ok {
                let d = v.get("responseDetails").and_then(|x| x.as_str()).unwrap_or("未知错误");
                return Err(format!("MyMemory 拒绝请求：{}（免费额度可能用完，稍后再试或换腾讯云/通用接口）", d));
            }
            let out = v.pointer("/responseData/translatedText").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
            Ok(format!("✓ MyMemory 通了：Hello → {}（{}ms）", brief(&out), ms(t0)))
        }
        "tencent-asr" => {
            let (sid, skey, region) = tencent_cred(&secret_id, &secret_key, &region)?;
            let cfg = saved_cfg();
            let engine_type = { let e = cfg_str(&cfg, "tencentEngineType"); if e.is_empty() { "16k_zh".into() } else { e } };
            let cred = crate::voice::cloud_asr::CloudCred { secret_id: sid, secret_key: skey, region, engine_type };
            let text = crate::voice::cloud_asr::recognize_wav(&cred, &test_wav_bytes())
                .map_err(|e| format!("{}（查：ASR 是否开通一句话识别、子账号权限、密钥是否完整）", e))?;
            let shown = if text.trim().is_empty() { "测试音无语音，识别为空属正常".to_string() } else { format!("识别出「{}」", brief(&text)) };
            Ok(format!("✓ 腾讯云 ASR 通了：1 秒测试音频已送达，{}（{}ms）", shown, ms(t0)))
        }
        "whisper" => {
            let bin = whisper_bin.unwrap_or_default();
            let model = whisper_model.unwrap_or_default();
            let st = crate::voice::transcribe::check_whisper(bin.clone(), model.clone());
            if !st.ready {
                return Err(format!("{}（填好两个路径再点测试，或点「自动查找常见位置」）", st.message));
            }
            let bin_eff = if bin.trim().is_empty() { st.suggested_bin.clone() } else { bin.trim().to_string() };
            let model_eff = if model.trim().is_empty() { st.suggested_model.clone() } else { model.trim().to_string() };
            let dir = std::env::temp_dir();
            let wav_path = dir.join(format!("annot-api-test-{}.wav", std::process::id()));
            std::fs::write(&wav_path, test_wav_bytes()).map_err(|e| format!("写测试音频失败：{}", e))?;
            let prefix = dir.join(format!("annot-api-test-{}", std::process::id()));
            let mut cmd = std::process::Command::new(&bin_eff);
            cmd.arg("-m").arg(&model_eff).arg("-f").arg(&wav_path).arg("-l").arg("zh").arg("-oj").arg("-of").arg(&prefix);
            #[cfg(windows)]
            { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
            let out = cmd.output();
            let _ = std::fs::remove_file(&wav_path);
            let _ = std::fs::remove_file(prefix.with_extension("json"));
            match out {
                Ok(o) if o.status.success() => Ok(format!("✓ 本地 whisper 通了：程序与模型都在，1 秒测试音频转写跑通（{}ms）", ms(t0))),
                Ok(o) => Err(format!("whisper 程序在但转写失败：{}（核对模型文件是否完整、与程序版本是否匹配）", brief(&String::from_utf8_lossy(&o.stderr)))),
                Err(e) => Err(format!("启动 whisper 失败：{}（核对 whisper-cli.exe 路径）", e)),
            }
        }
        other => Err(format!("未知测试类型：{}", other)),
    }
}
