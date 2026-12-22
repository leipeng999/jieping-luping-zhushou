// 腾讯云 API v3（TC3-HMAC-SHA256）公共签名与 POST 调用（翻译等能力复用）
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

pub fn build_auth(
    host: &str,
    service: &str,
    secret_id: &str,
    secret_key: &str,
    body: &str,
    ts: u64,
    date: &str,
) -> String {
    let signed_headers = "content-type;host";
    let canonical_headers = format!(
        "content-type:application/json; charset=utf-8\nhost:{}\n",
        host
    );
    let canonical_request = format!(
        "POST\n/\n\n{}\n{}\n{}",
        canonical_headers,
        signed_headers,
        sha256_hex(body.as_bytes())
    );
    let scope = format!("{}/{}/tc3_request", date, service);
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{}\n{}\n{}",
        ts,
        scope,
        sha256_hex(canonical_request.as_bytes())
    );
    let secret_date = hmac_sha256(format!("TC3{}", secret_key).as_bytes(), date.as_bytes());
    let secret_service = hmac_sha256(&secret_date, service.as_bytes());
    let secret_signing = hmac_sha256(&secret_service, b"tc3_request");
    let signature = hex(&hmac_sha256(&secret_signing, string_to_sign.as_bytes()));
    format!(
        "TC3-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        secret_id, scope, signed_headers, signature
    )
}

/// 调用腾讯云 API v3 动作，返回完整 JSON（业务错误在 Response.Error 里，不在这里判错）
#[allow(clippy::too_many_arguments)]
pub fn post_action(
    host: &str,
    service: &str,
    action: &str,
    version: &str,
    region: &str,
    secret_id: &str,
    secret_key: &str,
    payload: &serde_json::Value,
    read_timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    let body = payload.to_string();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp(ts as i64, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string());
    let auth = build_auth(host, service, secret_id, secret_key, &body, ts, &date);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_timeout_secs))
        .build();
    let mut req = agent
        .post(&format!("https://{}", host))
        .set("Authorization", &auth)
        .set("Content-Type", "application/json; charset=utf-8")
        .set("Host", host)
        .set("X-TC-Action", action)
        .set("X-TC-Timestamp", &ts.to_string())
        .set("X-TC-Version", version);
    if !region.is_empty() {
        req = req.set("X-TC-Region", region);
    }
    let text = match req.send_string(&body) {
        Ok(resp) => resp
            .into_string()
            .map_err(|e| format!("读取腾讯云响应失败: {}", e))?,
        Err(ureq::Error::Status(code, resp)) => {
            let t = resp.into_string().unwrap_or_default();
            return Err(format!("腾讯云返回 HTTP {}: {}", code, t.chars().take(180).collect::<String>()));
        }
        Err(e) => return Err(format!("请求腾讯云失败（请检查网络）: {}", e)),
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|e| format!("解析腾讯云响应失败: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_header_is_deterministic_and_well_formed() {
        let a = build_auth(
            "tmt.tencentcloudapi.com",
            "tmt",
            "AKIDtest",
            "secret",
            "{\"SourceText\":\"hi\"}",
            1700000000,
            "2023-11-14",
        );
        let b = build_auth(
            "tmt.tencentcloudapi.com",
            "tmt",
            "AKIDtest",
            "secret",
            "{\"SourceText\":\"hi\"}",
            1700000000,
            "2023-11-14",
        );
        assert_eq!(a, b);
        assert!(a.starts_with("TC3-HMAC-SHA256 Credential=AKIDtest/2023-11-14/tmt/tc3_request, SignedHeaders=content-type;host, Signature="));
        let sig = a.rsplit("Signature=").next().unwrap();
        assert_eq!(sig.len(), 64, "签名应为 64 位十六进制");
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
        // 换 body 必须换签名
        let c = build_auth(
            "tmt.tencentcloudapi.com",
            "tmt",
            "AKIDtest",
            "secret",
            "{\"SourceText\":\"hello\"}",
            1700000000,
            "2023-11-14",
        );
        assert_ne!(a, c);
    }
}

