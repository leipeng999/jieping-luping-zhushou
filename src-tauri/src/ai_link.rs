// AI 链接包：把截图/录屏/任意大文件 + 说明/转写/关键帧打包上传到 S3 兼容对象存储
// （腾讯云 COS / Cloudflare R2 / MinIO），生成一组文件直链，拼成可粘贴给 AI 的提示文本。
// 密钥只从本机 config.json 读，绝不写进链接包；过期靠存储桶生命周期规则，代码不假装自动删。
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::Emitter;

type HmacSha256 = Hmac<Sha256>;

static CANCEL: AtomicBool = AtomicBool::new(false);
static COUNTER: AtomicU64 = AtomicU64::new(0);

const PART_SIZE: u64 = 8 * 1024 * 1024; // 分片 8MiB（S3 最小分片 5MiB）
const MULTIPART_THRESHOLD: u64 = 32 * 1024 * 1024; // 32MiB 以下单次直传，免分片往返；超过才分片
const PARALLEL_FILES: usize = 4; // 包内文件并行路数（说明/拼图/原文件同时传）
const PARALLEL_PARTS: u64 = 4; // 大文件分片并行路数

// ===== 配置 =====

#[derive(Debug, Clone)]
struct StorageCfg {
    endpoint: String,
    region: String,
    bucket: String,
    access_key: String,
    secret_key: String,
    public_base_url: String,
    expire_days: u32,
}

fn load_cfg() -> StorageCfg {
    let s = crate::settings::get_settings_in(&crate::app_info::config_path()).storage;
    StorageCfg {
        endpoint: s.endpoint.trim().trim_end_matches('/').to_string(),
        region: if s.region.trim().is_empty() { "auto".into() } else { s.region.trim().to_string() },
        bucket: s.bucket.trim().to_string(),
        access_key: s.access_key.trim().to_string(),
        secret_key: s.secret_key.trim().to_string(),
        public_base_url: s.public_base_url.trim().trim_end_matches('/').to_string(),
        expire_days: s.expire_days.clamp(1, 90),
    }
}

fn missing_fields(cfg: &StorageCfg) -> Vec<String> {
    let mut m = Vec::new();
    if cfg.endpoint.is_empty() { m.push("Endpoint".into()); }
    if cfg.bucket.is_empty() { m.push("Bucket".into()); }
    if cfg.access_key.is_empty() { m.push("AccessKey".into()); }
    if cfg.secret_key.is_empty() { m.push("SecretKey".into()); }
    m
}

/// 公开访问域名是否明显填错：像是控制台登录地址（带 login 路径 / username 参数 / 查询串）。
/// 自定义域名/CDN 不会带这些；填错时自动忽略、改用存储桶默认域名拼链接，避免生成打不开的假链接。
fn public_base_looks_wrong(v: &str) -> bool {
    let s = v.trim().to_lowercase();
    !s.is_empty()
        && (s.contains("cloud.tencent.com")
            || s.contains("login")
            || s.contains("subaccount")
            || s.contains("sub_account")
            || s.contains("username=")
            || s.contains('?'))
}

/// 从 COS Endpoint 解析地域：cos.ap-guangzhou.myqcloud.com / 桶.cos.ap-guangzhou.myqcloud.com
fn endpoint_region(endpoint: &str) -> Option<String> {
    let host = split_url(endpoint).1.to_lowercase();
    let parts: Vec<&str> = host.split('.').collect();
    let i = parts.iter().position(|x| *x == "cos")?;
    let r = parts.get(i + 1)?;
    if r.starts_with("ap-") || r.starts_with("eu-") || r.starts_with("na-") || r.starts_with("sa-") {
        Some(r.to_string())
    } else { None }
}

/// 非拦截提醒：公开域名非空时需确认已绑 COS 且公有读（匿名验证会实测）
fn cfg_warnings(cfg: &StorageCfg) -> Vec<String> {
    let mut w = Vec::new();
    if !cfg.public_base_url.is_empty() {
        w.push("公开访问域名非空：请确认它已绑定到这个 COS 桶且桶是公有读，测试连接会匿名实测".into());
    }
    w
}

/// 配置防错校验（测试连接/上传前调用）。只拦确定填错、继续下去必然失败的项。
fn validate_cfg(cfg: &StorageCfg) -> Result<(), String> {
    if public_base_looks_wrong(&cfg.public_base_url) {
        return Err("公开访问域名填错了（像是腾讯云控制台/子用户登录地址），请到设置 → AI 链接包清空「公开访问域名」再试；一般留空即可".into());
    }
    if let Some(er) = endpoint_region(&cfg.endpoint) {
        if cfg.region != "auto" && cfg.region.to_lowercase() != er {
            return Err(format!(
                "Region 与 Endpoint 地域不一致：Endpoint 是 {}，Region 填的是 {}，请改成一致（都填 {}）",
                er, cfg.region, er
            ));
        }
    }
    // 腾讯云 COS 桶名格式为「名称-APPID」，APPID 是 10 位数字。
    // 常见填错是把 12 位主账号 ID 当后缀，桶必然不存在。非 COS 的 S3 兼容存储不做此校验。
    if cfg.endpoint.to_lowercase().contains("myqcloud.com") && !cfg.bucket.is_empty() {
        let suffix = cfg.bucket.rsplit('-').next().unwrap_or("");
        if suffix.len() != 10 || !suffix.chars().all(|c| c.is_ascii_digit()) {
            return Err(
                "Bucket 后缀应是 10 位 APPID，不是主账号 ID，去 COS 控制台存储桶列表复制完整桶名"
                    .into(),
            );
        }
    }
    Ok(())
}

/// 把对象存储的英文错误翻成人话；context 说明是哪一步失败（如「上传 说明.md」）。
fn friendly_http_error(context: &str, status: u16, body: &str) -> String {
    if body.contains("NoSuchBucket") || status == 404 {
        format!(
            "{}失败：存储桶不存在（NoSuchBucket），请核对 Bucket 完整桶名（后缀应是 10 位 APPID）和地域 Endpoint 是否对应，去 COS 控制台存储桶列表复制完整桶名",
            context
        )
    } else if body.contains("SignatureDoesNotMatch") {
        format!(
            "{}失败：签名对不上（SignatureDoesNotMatch），请检查 SecretKey 是否填对、Region 是否与存储桶地域一致",
            context
        )
    } else if body.contains("InvalidAccessKeyId") || body.contains("InvalidAccessKey") {
        format!("{}失败：AccessKey 不存在或已禁用，请检查 AccessKey 是否填对", context)
    } else if body.contains("AccessDenied") || status == 403 {
        format!(
            "{}失败：密钥无权访问该存储桶（HTTP 403），请检查 AccessKey/SecretKey 与存储桶权限（子账号要给这个桶读+写）",
            context
        )
    } else {
        format!("{}失败 HTTP {} {}", context, status, err_snippet(body))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiLinkStatus {
    pub configured: bool,
    pub missing: Vec<String>,
    pub expire_days: u32,
}

#[tauri::command]
pub fn ai_link_status() -> AiLinkStatus {
    let cfg = load_cfg();
    let missing = missing_fields(&cfg);
    AiLinkStatus { configured: missing.is_empty(), missing, expire_days: cfg.expire_days }
}

#[tauri::command]
pub fn cancel_ai_link_upload() -> String {
    CANCEL.store(true, Ordering::SeqCst);
    "正在取消上传…".into()
}

// ===== SigV4 签名 =====

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hmac_bytes(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC key 任意长度均可");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// RFC3986 百分号编码；keep_slash 时保留 /（对象键路径），已编码的 % 不重复编码
fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '%') || (keep_slash && c == '/') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// 拆 URL 为 (scheme, authority, path)；path 缺省为 /
fn split_url(url: &str) -> (String, String, String) {
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (s.to_string(), r),
        None => ("https".to_string(), url),
    };
    match rest.find('/') {
        Some(i) => (scheme, rest[..i].to_string(), rest[i..].to_string()),
        None => (scheme, rest.to_string(), "/".to_string()),
    }
}

/// 存储桶访问基址：COS/R2 用虚拟主机风格（bucket.host），其余（MinIO 等）用路径风格
fn bucket_base(cfg: &StorageCfg) -> String {
    let endpoint = if cfg.endpoint.contains("://") {
        cfg.endpoint.clone()
    } else {
        format!("https://{}", cfg.endpoint)
    };
    let (scheme, authority, path) = split_url(&endpoint);
    let prefix = path.trim_end_matches('/');
    let virtual_host = (authority.contains("myqcloud.com")
        || authority.contains("r2.cloudflarestorage.com"))
        && !authority.starts_with(&format!("{}.", cfg.bucket));
    if virtual_host {
        format!("{}://{}.{}{}", scheme, cfg.bucket, authority, prefix)
    } else if authority.starts_with(&format!("{}.", cfg.bucket)) {
        format!("{}://{}{}", scheme, authority, prefix)
    } else {
        format!("{}://{}{}/{}", scheme, authority, prefix, cfg.bucket)
    }
}

fn public_url(cfg: &StorageCfg, key: &str) -> String {
    // 公开访问域名明显填错（如登录地址）时忽略它，按存储桶默认域名拼链接
    let base = if cfg.public_base_url.is_empty() || public_base_looks_wrong(&cfg.public_base_url) {
        bucket_base(cfg)
    } else if cfg.public_base_url.contains("://") {
        cfg.public_base_url.clone()
    } else {
        format!("https://{}", cfg.public_base_url)
    };
    format!("{}/{}", base.trim_end_matches('/'), uri_encode(key, true))
}

struct HttpResult {
    status: u16,
    etag: Option<String>,
    body: String,
}

/// 发一个 SigV4 签名请求。query 为未编码键值对；body 为原始字节。
fn signed_request(
    cfg: &StorageCfg,
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    query: &[(String, String)],
    body: &[u8],
    content_type: Option<&str>,
) -> Result<HttpResult, String> {
    let now = chrono::Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = sha256_hex(body);
    let (_scheme, authority, path) = split_url(url);
    let canonical_uri = uri_encode(&path, true);

    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("&");

    let canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
        authority, payload_hash, amz_date
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method, canonical_uri, canonical_query, canonical_headers, signed_headers, payload_hash
    );
    let scope = format!("{}/{}/s3/aws4_request", date_stamp, cfg.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        amz_date,
        scope,
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_bytes(format!("AWS4{}", cfg.secret_key).as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_bytes(&k_date, cfg.region.as_bytes());
    let k_service = hmac_bytes(&k_region, b"s3");
    let k_signing = hmac_bytes(&k_service, b"aws4_request");
    let signature = hex(&hmac_bytes(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        cfg.access_key, scope, signed_headers, signature
    );

    let full_url = if canonical_query.is_empty() {
        url.to_string()
    } else {
        format!("{}?{}", url, canonical_query)
    };
    let mut req = agent
        .request(method, &full_url)
        .set("Authorization", &authorization)
        .set("x-amz-content-sha256", &payload_hash)
        .set("x-amz-date", &amz_date);
    if let Some(ct) = content_type {
        req = req.set("Content-Type", ct);
    }
    // PUT/POST 用 send_bytes；HEAD/GET/DELETE 无 body 也可走 send_bytes（空）
    match req.send_bytes(body) {
        Ok(resp) => {
            let status = resp.status();
            let etag = resp.header("ETag").map(|s| s.to_string());
            let text = resp.into_string().unwrap_or_default();
            Ok(HttpResult { status, etag, body: text })
        }
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            Ok(HttpResult { status: code, etag: None, body: text })
        }
        Err(ureq::Error::Transport(e)) => Err(format!("网络请求失败: {}", e)),
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(180))
        .timeout_write(Duration::from_secs(900))
        .redirects(0)
        .build()
}

fn err_snippet(body: &str) -> String {
    let t = body.trim();
    if t.chars().count() > 300 {
        format!("{}…", t.chars().take(300).collect::<String>())
    } else {
        t.to_string()
    }
}

/// 带重试的签名请求：网络错误或 5xx 重试，最多 3 次
fn request_retry(
    cfg: &StorageCfg,
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    query: &[(String, String)],
    body: &[u8],
    content_type: Option<&str>,
) -> Result<HttpResult, String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(attempt));
        }
        match signed_request(cfg, agent, method, url, query, body, content_type) {
            Ok(r) if r.status < 500 => return Ok(r),
            Ok(r) => last_err = format!("HTTP {} {}", r.status, err_snippet(&r.body)),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

// ===== 进度事件 =====

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    stage: String,
    file: String,
    uploaded_bytes: u64,
    total_bytes: u64,
    percent: u32,
}

fn emit_progress(app: &tauri::AppHandle, stage: &str, file: &str, uploaded: u64, total: u64) {
    let percent = if total == 0 { 100 } else { ((uploaded as f64 / total as f64) * 100.0).min(100.0) as u32 };
    let _ = app.emit(
        "ai-link-progress",
        Progress {
            stage: stage.to_string(),
            file: file.to_string(),
            uploaded_bytes: uploaded,
            total_bytes: total,
            percent,
        },
    );
}

// ===== 匿名可读验证（不带签名，模拟另一个 AI 打开链接）=====

struct AnonResult { status: u16, content_type: String, location: String, body: String }

fn anon_get(url: &str) -> Result<AnonResult, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .redirects(0)
        .build();
    let req = agent.get(url).set("Range", "bytes=0-8191").set("User-Agent", "Mozilla/5.0");
    let read = |resp: ureq::Response| -> AnonResult {
        let status = resp.status();
        let content_type = resp.header("Content-Type").unwrap_or("").to_string();
        let location = resp.header("Location").unwrap_or("").to_string();
        let mut buf = Vec::new();
        let _ = resp.into_reader().take(8192).read_to_end(&mut buf);
        AnonResult { status, content_type, location, body: String::from_utf8_lossy(&buf).to_string() }
    };
    match req.call() {
        Ok(resp) => Ok(read(resp)),
        Err(ureq::Error::Status(_, resp)) => Ok(read(resp)),
        Err(ureq::Error::Transport(e)) => Err(format!("匿名验证网络失败: {}", e)),
    }
}

/// 判断匿名 GET 结果是不是真文件；expected 为正文应包含的片段
fn classify_anon(r: &AnonResult, expected: &str) -> Result<(), String> {
    let body_l = r.body.to_lowercase();
    let loc_l = r.location.to_lowercase();
    if loc_l.contains("login") || body_l.contains("子用户登录") || body_l.contains("cloud.tencent.com/login") {
        return Err("链接打开的是腾讯云登录页，不是文件：公开访问域名填错了，请清空「公开访问域名」（一般留空）".into());
    }
    if body_l.contains("edgeone") || body_l.contains("人机验证") || body_l.contains("captcha") {
        return Err("链接被腾讯云边缘防护（EdgeOne）人机验证拦截，AI 读不到：请清空公开访问域名改用桶默认域名，或关掉该域名的防护/验证".into());
    }
    if r.body.contains("NoSuchBucket") {
        return Err("存储桶不存在（NoSuchBucket）：Bucket 完整桶名填错（后缀应是 10 位 APPID），去 COS 控制台复制完整桶名".into());
    }
    if r.status == 403 || r.body.contains("AccessDenied") {
        return Err("匿名访问被拒（403）：存储桶不是公有读，请在 COS 控制台把桶权限改成「公有读私有写」".into());
    }
    if (300..400).contains(&r.status) {
        return Err(format!("链接被重定向（HTTP {} → {}），不是文件直链，请检查公开访问域名", r.status, r.location));
    }
    if r.status != 200 && r.status != 206 {
        return Err(format!("匿名访问失败 HTTP {}：{}", r.status, err_snippet(&r.body)));
    }
    let ct = r.content_type.to_lowercase();
    if ct.contains("text/html") || body_l.contains("<!doctype html") || body_l.contains("<html") {
        return Err("链接返回的是 HTML 网页（登录/验证页），不是文件：请清空公开访问域名、确认桶是公有读".into());
    }
    if !expected.is_empty() && !r.body.contains(expected) {
        return Err("链接能打开但内容对不上（可能域名指向别的桶/文件），请检查公开访问域名绑定".into());
    }
    Ok(())
}

fn verify_public_url(url: &str, expected: &str) -> Result<(), String> {
    classify_anon(&anon_get(url)?, expected)
}

// ===== 上传单个对象 =====

fn content_type_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else if lower.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".mp4") {
        "video/mp4"
    } else if lower.ends_with(".mov") {
        "video/quicktime"
    } else if lower.ends_with(".webm") {
        "video/webm"
    } else if lower.ends_with(".mkv") {
        "video/x-matroska"
    } else if lower.ends_with(".mp3") {
        "audio/mpeg"
    } else if lower.ends_with(".wav") {
        "audio/wav"
    } else if lower.ends_with(".pdf") {
        "application/pdf"
    } else {
        "application/octet-stream"
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn extract_xml(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = body.find(&open)? + open.len();
    let end = body[start..].find(&close)? + start;
    Some(
        body[start..end]
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .trim()
            .to_string(),
    )
}

/// 上传一个本地文件到对象键；uploaded 为全包累计已传字节（进出），total 为全包总字节
#[allow(clippy::too_many_arguments)]
fn upload_file(
    app: &tauri::AppHandle,
    cfg: &StorageCfg,
    agent: &ureq::Agent,
    local: &Path,
    key: &str,
    display_name: &str,
    uploaded: &AtomicU64,
    total: u64,
) -> Result<(), String> {
    let size = fs::metadata(local).map(|m| m.len()).unwrap_or(0);
    let url = format!("{}/{}", bucket_base(cfg), uri_encode(key, true));
    let ct = content_type_of(display_name);

    if size <= MULTIPART_THRESHOLD {
        if CANCEL.load(Ordering::SeqCst) {
            return Err("已取消上传".into());
        }
        let bytes = fs::read(local).map_err(|e| format!("读取 {} 失败: {}", display_name, e))?;
        let r = request_retry(cfg, agent, "PUT", &url, &[], &bytes, Some(ct))?;
        if !(200..300).contains(&r.status) {
            return Err(friendly_http_error(&format!("上传 {}", display_name), r.status, &r.body));
        }
        let done = uploaded.fetch_add(size, Ordering::SeqCst) + size;
        emit_progress(app, "upload", display_name, done, total);
        return Ok(());
    }

    // 分片上传：initiate → 逐片 PUT → complete；取消/失败 abort
    let init = request_retry(
        cfg,
        agent,
        "POST",
        &url,
        &[("uploads".into(), "".into())],
        &[],
        Some("application/xml"),
    )?;
    if !(200..300).contains(&init.status) {
        return Err(friendly_http_error("发起分片上传", init.status, &init.body));
    }
    let upload_id = extract_xml(&init.body, "UploadId")
        .ok_or_else(|| format!("分片上传未返回 UploadId: {}", err_snippet(&init.body)))?;

    let abort = |cfg: &StorageCfg, agent: &ureq::Agent| {
        let _ = signed_request(
            cfg,
            agent,
            "DELETE",
            &url,
            &[("uploadId".into(), upload_id.clone())],
            &[],
            None,
        );
    };

    let parts = (size + PART_SIZE - 1) / PART_SIZE;
    let mut etags: Vec<(u64, String)> = Vec::new();
    // 分片 4 路并行：一批一批发，任一片失败整包报错并 abort
    let mut start_part = 0u64;
    while start_part < parts {
        if CANCEL.load(Ordering::SeqCst) {
            abort(cfg, agent);
            return Err("已取消上传".into());
        }
        let end_part = (start_part + PARALLEL_PARTS).min(parts);
        let results: Vec<Result<(u64, String), String>> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for i in start_part..end_part {
                let upload_id = &upload_id;
                let url = &url;
                handles.push(scope.spawn(move || -> Result<(u64, String), String> {
                    if CANCEL.load(Ordering::SeqCst) {
                        return Err("已取消上传".into());
                    }
                    let offset = i * PART_SIZE;
                    let len = PART_SIZE.min(size - offset) as usize;
                    let mut buf = vec![0u8; len];
                    let mut file = fs::File::open(local)
                        .map_err(|e| format!("打开 {} 失败: {}", display_name, e))?;
                    file.seek(SeekFrom::Start(offset))
                        .and_then(|_| file.read_exact(&mut buf))
                        .map_err(|e| format!("读取 {} 分片失败: {}", display_name, e))?;
                    let r = request_retry(
                        cfg,
                        agent,
                        "PUT",
                        url,
                        &[
                            ("partNumber".into(), (i + 1).to_string()),
                            ("uploadId".into(), upload_id.clone()),
                        ],
                        &buf,
                        Some("application/octet-stream"),
                    )
                    .map_err(|e| format!("上传 {} 第 {} 片失败: {}", display_name, i + 1, e))?;
                    if !(200..300).contains(&r.status) {
                        return Err(friendly_http_error(
                            &format!("上传 {} 第 {} 片", display_name, i + 1),
                            r.status,
                            &r.body,
                        ));
                    }
                    let etag = r.etag.unwrap_or_default();
                    if etag.is_empty() {
                        return Err(format!("上传 {} 第 {} 片未返回 ETag", display_name, i + 1));
                    }
                    let done = uploaded.fetch_add(len as u64, Ordering::SeqCst) + len as u64;
                    emit_progress(app, "upload", display_name, done, total);
                    Ok((i + 1, etag))
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("分片上传线程异常".into())))
                .collect()
        });
        for r in results {
            match r {
                Ok(pair) => etags.push(pair),
                Err(e) => {
                    abort(cfg, agent);
                    return Err(e);
                }
            }
        }
        start_part = end_part;
    }
    etags.sort_by_key(|(num, _)| *num);

    let mut xml = String::from("<CompleteMultipartUpload>");
    for (num, etag) in &etags {
        xml.push_str(&format!(
            "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
            num,
            xml_escape(etag)
        ));
    }
    xml.push_str("</CompleteMultipartUpload>");
    let done = request_retry(
        cfg,
        agent,
        "POST",
        &url,
        &[("uploadId".into(), upload_id.clone())],
        xml.as_bytes(),
        Some("application/xml"),
    )?;
    // S3/COS 完成分片可能 HTTP 200 但 body 里带 Error
    if !(200..300).contains(&done.status) || done.body.contains("<Error>") {
        abort(cfg, agent);
        return Err(friendly_http_error("完成分片上传", done.status, &done.body));
    }
    Ok(())
}

// ===== 关键帧拼图 =====

fn is_video(name: &str) -> bool {
    let l = name.to_lowercase();
    [".mp4", ".mov", ".mkv", ".webm", ".avi", ".m4v"].iter().any(|e| l.ends_with(e))
}

/// 视频抽关键帧拼图；帧数按时长自适应（短视频不留黑格），单格宽 360 封顶拼图长边。
/// 失败返回 None（不阻断打包）
fn make_keyframes(video: &Path, out: &Path) -> Option<()> {
    let ff = crate::voice::media::ffmpeg_exe().ok()?;
    let duration = crate::voice::media::probe_duration(&ff, video).unwrap_or(60.0).max(1.0);
    let (cols, rows) = if duration <= 15.0 {
        (3, 2) // ≤15 秒 6 帧
    } else if duration <= 30.0 {
        (4, 2) // ≤30 秒 8 帧
    } else if duration <= 180.0 {
        (4, 3) // ≤3 分钟 12 帧
    } else {
        (4, 4) // 长视频 16 帧
    };
    let frames = (cols * rows) as f64;
    let interval = (duration / frames).max(0.2);
    let vf = format!(
        "fps=1/{:.3},scale=360:-2,tile={}x{}:margin=4:padding=4",
        interval, cols, rows
    );
    let mut cmd = std::process::Command::new(&ff);
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"])
        .arg("-i")
        .arg(video)
        .args(["-vf", &vf, "-frames:v", "1", "-q:v", "6"])
        .arg(out);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let res = cmd.output().ok()?;
    if res.status.success() && out.is_file() && fs::metadata(out).map(|m| m.len()).unwrap_or(0) > 0 {
        Some(())
    } else {
        let _ = fs::remove_file(out);
        None
    }
}

// ===== 打包上传命令 =====

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiLinkParams {
    #[serde(default)]
    pub title: String,
    /// 画布成品图 dataURL（截图入口）
    #[serde(default)]
    pub image_data_url: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// 本地原文件路径（录屏/历史库/任意大文件入口）
    #[serde(default)]
    pub file_path: String,
    /// 多个本地文件路径（批量截图一个包入口；非空时优先于 file_path/image_data_url）
    #[serde(default)]
    pub file_paths: Vec<String>,
    #[serde(default)]
    pub annotations: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub ocr_text: String,
    #[serde(default)]
    pub transcript: String,
    /// 转写范围：none 不带 / marks 只带标记段 / full 带全部；空串按有无转写推断（旧调用兼容）
    #[serde(default)]
    pub transcript_scope: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiLinkResult {
    pub prompt_text: String,
    pub note_url: String,
    pub file_url: String,
    pub manifest_url: String,
    pub expire_at: String,
    pub dir: String,
    pub uploaded_bytes: u64,
    /// 非致命提醒（如公开访问域名填错已被忽略）；无提醒时为空串
    pub warning: String,
}

// ===== 打包给 AI 历史：只存本机数据目录 pack-history.json，链接不外发、不进日志 =====
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackHistoryEntry {
    pub id: String,
    pub created_at: String,
    pub title: String,
    /// 内容构成摘要，如「5 个视频 + 3 张图片」「15 张图片」
    pub summary: String,
    pub note_url: String,
    pub prompt_text: String,
    pub expire_at: String,
    pub uploaded_bytes: u64,
}

fn pack_history_path() -> PathBuf {
    let root = crate::app_info::root_dir();
    let _ = fs::create_dir_all(&root);
    root.join("pack-history.json")
}

fn load_pack_history() -> Vec<PackHistoryEntry> {
    fs::read_to_string(pack_history_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<PackHistoryEntry>>(&t).ok())
        .unwrap_or_default()
}

fn save_pack_history(list: &[PackHistoryEntry]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    // 原子写：先写临时文件再改名，防写一半损坏
    let path = pack_history_path();
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| format!("写打包历史失败: {}", e))?;
    fs::rename(&tmp, &path).map_err(|e| format!("保存打包历史失败: {}", e))
}

/// 构成摘要：按原文件扩展名统计图片/视频/录音/其他
fn pack_summary(items: &[PackItem]) -> String {
    let (mut img, mut vid, mut aud, mut other) = (0usize, 0usize, 0usize, 0usize);
    for it in items.iter().filter(|i| i.role == "original") {
        let n = it.name.to_lowercase();
        if is_video(&n) { vid += 1; }
        else if [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|e| n.ends_with(e)) { img += 1; }
        else if [".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg"].iter().any(|e| n.ends_with(e)) { aud += 1; }
        else { other += 1; }
    }
    let mut parts: Vec<String> = Vec::new();
    if vid > 0 { parts.push(format!("{} 个视频", vid)); }
    if img > 0 { parts.push(format!("{} 张图片", img)); }
    if aud > 0 { parts.push(format!("{} 条录音", aud)); }
    if other > 0 { parts.push(format!("{} 个文件", other)); }
    if parts.is_empty() { "1 个文件".into() } else { parts.join(" + ") }
}

#[tauri::command]
pub fn list_pack_history() -> Vec<PackHistoryEntry> {
    load_pack_history()
}

#[tauri::command]
pub fn delete_pack_history(id: String) -> Result<Vec<PackHistoryEntry>, String> {
    let mut list = load_pack_history();
    list.retain(|e| e.id != id);
    save_pack_history(&list)?;
    Ok(list)
}

#[tauri::command]
pub fn clear_pack_history() -> Result<Vec<PackHistoryEntry>, String> {
    save_pack_history(&[])?;
    Ok(Vec::new())
}

fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let t = cleaned.trim();
    if t.is_empty() { "file.bin".into() } else { t.to_string() }
}

fn random_id() -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let seed = format!(
        "{}-{}-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0),
        std::process::id(),
        n
    );
    sha256_hex(seed.as_bytes())[..24].to_string()
}

fn fmt_bytes(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", n as f64 / 1073741824.0)
    } else if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.0)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{} B", n)
    }
}

struct PackItem {
    local: PathBuf,
    name: String, // 包内文件名（对象键尾段）
    role: String, // note | transcript | keyframes | original | manifest
}

fn transcript_scope_label(scope: &str, has_transcript: bool) -> &'static str {
    match scope.trim() {
        "marks" => "只带标记段",
        "full" => "带全部转写",
        "none" => "不带转写",
        _ => if has_transcript { "带全部转写" } else { "不带转写" },
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackTranscriptInfo {
    pub has_marks: bool,
    pub mark_count: usize,
    pub has_transcript: bool,
    pub marks_text: String,
    pub full_text: String,
}

fn fmt_mmss(sec: f64) -> String {
    let t = sec.max(0.0).round() as u64;
    format!("{:02}:{:02}", t / 60, t % 60)
}

fn norm_path(p: &str) -> String {
    p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// 按文件路径找录屏/录音会话的标记与转写：小窗/批量打包视频时判定默认范围并取文本。
/// 找不到会话或没转写过时返回空，不报错（前端据此禁用选项并人话提示）。
#[tauri::command]
pub fn pack_transcript_info(paths: Vec<String>) -> PackTranscriptInfo {
    let empty = PackTranscriptInfo { has_marks: false, mark_count: 0, has_transcript: false, marks_text: String::new(), full_text: String::new() };
    let mut session_dir: Option<PathBuf> = None;
    for path in &paths {
        let p = Path::new(path);
        if let Some(parent) = p.parent() {
            if parent.join("marks.json").is_file() || parent.join("session.json").is_file() {
                session_dir = Some(parent.to_path_buf());
                break;
            }
        }
    }
    if session_dir.is_none() {
        // 导出成品名「录屏_<id>.mp4」反解会话目录 recordings/<id>
        for path in &paths {
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Some(rest) = name.strip_prefix("录屏_") {
                let id = rest.rsplit_once('.').map(|(a, _)| a).unwrap_or(rest);
                let dir = crate::app_info::recording_dir().join(id);
                if dir.join("session.json").is_file() || dir.join("marks.json").is_file() {
                    session_dir = Some(dir);
                    break;
                }
            }
        }
    }
    if session_dir.is_none() {
        let wanted: Vec<String> = paths.iter().map(|p| norm_path(p)).collect();
        if let Ok(rd) = fs::read_dir(crate::app_info::recording_dir()) {
            for e in rd.flatten() {
                let dir = e.path();
                if !dir.is_dir() { continue; }
                let Ok(text) = fs::read_to_string(dir.join("session.json")) else { continue };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                let hit = ["videoPath", "savedPath"].iter().any(|k| {
                    v.get(*k).and_then(|x| x.as_str()).map(|x| wanted.contains(&norm_path(x))).unwrap_or(false)
                });
                if hit { session_dir = Some(dir); break; }
            }
        }
    }
    let Some(dir) = session_dir else { return empty };
    let duration = fs::read_to_string(dir.join("session.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("durationSec").and_then(|x| x.as_f64()))
        .unwrap_or(0.0);
    let mut marks: Vec<serde_json::Value> = fs::read_to_string(dir.join("marks.json")).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    marks.sort_by(|a, b| {
        let ta = a.get("timeSec").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let tb = b.get("timeSec").and_then(|x| x.as_f64()).unwrap_or(0.0);
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut parts: Vec<String> = Vec::new();
    for (i, m) in marks.iter().enumerate() {
        let text = m.get("text").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        if text.is_empty() { continue; }
        let start = m.get("timeSec").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let segment = m.get("segment").and_then(|x| x.as_bool()).unwrap_or(false);
        let end = match m.get("endSec").and_then(|x| x.as_f64()) {
            Some(e) if segment => e,
            _ if i + 1 < marks.len() => marks[i + 1].get("timeSec").and_then(|x| x.as_f64()).unwrap_or(start),
            _ => duration.max(start),
        };
        parts.push(format!("标记 {}（{} – {}）\n{}", i + 1, fmt_mmss(start), fmt_mmss(end), text));
    }
    let intro = fs::read_to_string(dir.join("intro.txt")).unwrap_or_default();
    let transcript = fs::read_to_string(dir.join("transcript.txt")).unwrap_or_default();
    let full_text = [intro.trim(), transcript.trim()].iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
    PackTranscriptInfo {
        has_marks: !marks.is_empty(),
        mark_count: marks.len(),
        has_transcript: !full_text.trim().is_empty() || !parts.is_empty(),
        marks_text: parts.join("\n\n"),
        full_text,
    }
}

#[tauri::command(async)]
pub fn upload_ai_link_pack(app: tauri::AppHandle, params: AiLinkParams) -> Result<AiLinkResult, String> {
    let cfg = load_cfg();
    let missing = missing_fields(&cfg);
    if !missing.is_empty() {
        return Err(format!(
            "对象存储未配置完整（缺 {}），请到设置 → AI 链接包填写",
            missing.join("、")
        ));
    }
    // 配置防错：桶名后缀等确定填错的先拦下，不打包、不生成链接
    validate_cfg(&cfg)?;
    // 上传前预检存储桶是否存在：404/NoSuchBucket 直接报错，不生成假链接、不复制到剪贴板。
    // 403 等不拦（子账号可能只有对象读写权、HEAD 桶被拒，但 PUT 能成功），交给正式上传判定；
    // 网络错误也不拦，正式上传会给出明确报错。
    if let Ok(head) = signed_request(
        &cfg,
        &agent(),
        "HEAD",
        &format!("{}/", bucket_base(&cfg)),
        &[],
        &[],
        None,
    ) {
        if head.status == 404 || head.body.contains("NoSuchBucket") {
            return Err(friendly_http_error("上传前检查存储桶", head.status, &head.body));
        }
    }
    CANCEL.store(false, Ordering::SeqCst);

    // 本地打包目录（说明/转写/关键帧/manifest 的本地副本也留一份）
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    let base = crate::app_info::export_dir();
    let mut dir = base.join(format!("ai_link_{}", stamp));
    let mut n = 1;
    while dir.exists() {
        dir = base.join(format!("ai_link_{}_{}", stamp, n));
        n += 1;
    }
    fs::create_dir_all(&dir).map_err(|e| format!("创建打包目录失败: {}", e))?;

    let pack_id = random_id();
    let prefix = format!("ai-pack/{}", pack_id);
    let now = chrono::Local::now();
    let expire_at = now + chrono::Duration::days(cfg.expire_days as i64);
    let expire_text = expire_at.format("%Y-%m-%d %H:%M").to_string();

    let mut items: Vec<PackItem> = Vec::new();
    let mut title = params.title.trim().to_string();

    // 原文件：多文件批量 / 单个本地文件 / 截图 dataURL（按此优先）
    let original_name: String;
    let mut original_is_video = false;
    let multi_paths: Vec<String> = params.file_paths.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if !multi_paths.is_empty() {
        let mut used_names: Vec<String> = Vec::new();
        for (idx, fp) in multi_paths.iter().enumerate() {
            let src = PathBuf::from(fp);
            if !src.is_file() {
                return Err(format!("文件不存在: {}", fp));
            }
            let mut name = sanitize_name(&src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            if used_names.contains(&name) {
                // 同名文件加序号前缀防对象键冲突
                name = format!("{:02}-{}", idx + 1, name);
            }
            used_names.push(name.clone());
            items.push(PackItem { local: src, name, role: "original".into() });
        }
        original_name = items[0].name.clone();
        if title.is_empty() {
            title = format!("批量截图（{} 张）", items.len());
        }
    } else if !params.file_path.trim().is_empty() {
        let src = PathBuf::from(params.file_path.trim());
        if !src.is_file() {
            return Err(format!("文件不存在: {}", params.file_path.trim()));
        }
        original_name = sanitize_name(&src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
        original_is_video = is_video(&original_name);
        if title.is_empty() {
            title = original_name.clone();
        }
        items.push(PackItem { local: src, name: original_name.clone(), role: "original".into() });
    } else if !params.image_data_url.trim().is_empty() {
        use base64::Engine;
        let b64 = params
            .image_data_url
            .split_once(',')
            .map(|(_, rest)| rest)
            .unwrap_or(&params.image_data_url);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("base64 解码失败: {}", e))?;
        if bytes.is_empty() {
            return Err("截图数据为空，未打包".into());
        }
        let p = dir.join("screenshot.png");
        fs::write(&p, &bytes).map_err(|e| format!("写入截图失败: {}", e))?;
        original_name = "screenshot.png".into();
        if title.is_empty() {
            title = "截图".into();
        }
        items.push(PackItem { local: p, name: original_name.clone(), role: "original".into() });
    } else {
        return Err("没有要打包的内容：请先截屏，或选择一个文件".into());
    }

    // 关键帧拼图（视频才有，失败不阻断）
    let mut keyframes_name = String::new();
    if original_is_video {
        emit_progress(&app, "keyframes", "关键帧拼图.jpg", 0, 0);
        let kf = dir.join("关键帧拼图.jpg");
        let video_local = items[0].local.clone();
        if make_keyframes(&video_local, &kf).is_some() {
            keyframes_name = "关键帧拼图.jpg".into();
            items.push(PackItem { local: kf, name: keyframes_name.clone(), role: "keyframes".into() });
        }
    }

    // 转写稿（有才带）
    let mut transcript_name = String::new();
    if !params.transcript.trim().is_empty() {
        let p = dir.join("transcript.txt");
        fs::write(&p, params.transcript.trim()).map_err(|e| format!("写入转写稿失败: {}", e))?;
        transcript_name = "transcript.txt".into();
        items.push(PackItem { local: p, name: transcript_name.clone(), role: "transcript".into() });
    }

    // 先算全部直链，再写说明与 manifest（里面要引用链接）
    let url_of = |name: &str| public_url(&cfg, &format!("{}/{}", prefix, name));
    let note_url = url_of("说明.md");
    let file_url = url_of(&original_name);
    let manifest_url = url_of("manifest.json");

    let mut md = String::new();
    md.push_str(&format!("# AI 链接包 · {}\n\n", title));
    md.push_str(&format!("- 打包时间：{}\n", now.format("%Y-%m-%d %H:%M:%S")));
    md.push_str(&format!("- 设定过期时间：{}（{} 天后；程序不自动删除云端文件，需存储桶已设 ai-pack/ 前缀生命周期规则才会到期删除，未设则链接一直有效）\n", expire_text, cfg.expire_days));
    md.push_str(&format!("- 转写范围：{}\n", transcript_scope_label(&params.transcript_scope, !params.transcript.trim().is_empty())));
    if params.width > 0 && params.height > 0 {
        md.push_str(&format!("- 图片尺寸：{}×{} px\n", params.width, params.height));
    }
    md.push_str("\n## 文件清单（直链）\n\n");
    md.push_str(&format!("- 说明（本文件）：{}\n", note_url));
    for it in items.iter().filter(|it| it.role == "original") {
        let size = fs::metadata(&it.local).map(|m| m.len()).unwrap_or(0);
        md.push_str(&format!("- 原文件 {}（{}）：{}\n", it.name, fmt_bytes(size), url_of(&it.name)));
    }
    if !keyframes_name.is_empty() {
        md.push_str(&format!("- 关键帧拼图（视频抽帧）：{}\n", url_of(&keyframes_name)));
    }
    if !transcript_name.is_empty() {
        md.push_str(&format!("- 转写稿：{}\n", url_of(&transcript_name)));
    }
    md.push_str(&format!("- 清单 manifest.json：{}\n", manifest_url));
    if !params.annotations.is_empty() {
        md.push_str("\n## 标注文字\n\n");
        for (i, t) in params.annotations.iter().enumerate() {
            md.push_str(&format!("{}. {}\n", i + 1, t));
        }
    }
    if !params.notes.is_empty() {
        md.push_str("\n## 讲解清单\n\n");
        for (i, t) in params.notes.iter().enumerate() {
            md.push_str(&format!("{}. {}\n", i + 1, t));
        }
    }
    if !params.ocr_text.trim().is_empty() {
        md.push_str("\n## OCR 识别文字\n\n");
        md.push_str(params.ocr_text.trim());
        md.push('\n');
    }
    if !params.transcript.trim().is_empty() {
        md.push_str(&format!("\n## 转写稿（{}，另见 transcript.txt）\n\n", transcript_scope_label(&params.transcript_scope, true)));
        md.push_str(params.transcript.trim());
        md.push('\n');
    }
    let note_path = dir.join("说明.md");
    fs::write(&note_path, &md).map_err(|e| format!("写入说明失败: {}", e))?;
    items.push(PackItem { local: note_path, name: "说明.md".into(), role: "note".into() });

    // manifest.json
    let mut manifest_files = Vec::new();
    for it in &items {
        let size = fs::metadata(&it.local).map(|m| m.len()).unwrap_or(0);
        manifest_files.push(serde_json::json!({
            "name": it.name,
            "role": it.role,
            "sizeBytes": size,
            "url": url_of(&it.name),
        }));
    }
    let manifest = serde_json::json!({
        "title": title,
        "packId": pack_id,
        "createdAt": now.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        "expireAt": expire_at.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        "transcriptScope": if params.transcript_scope.trim().is_empty() { if params.transcript.trim().is_empty() { "none" } else { "full" } } else { params.transcript_scope.trim() },
        "files": manifest_files,
    });
    let manifest_path = dir.join("manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_string(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("写入 manifest 失败: {}", e))?;
    items.push(PackItem { local: manifest_path, name: "manifest.json".into(), role: "manifest".into() });

    // 上传：包内文件 4 路并行（说明/拼图/转写/原文件同时传），大文件内部分片再并行；
    // 进度按总字节原子累计。任一文件失败整包报错（已传的留在桶里靠生命周期过期）。
    let total: u64 = items.iter().map(|it| fs::metadata(&it.local).map(|m| m.len()).unwrap_or(0)).sum();
    let agent = agent();
    let uploaded_counter = AtomicU64::new(0);
    emit_progress(&app, "start", "", 0, total);
    // 原文件排前面先占路，小文件随后补位，避免大文件最后才开传
    let mut ordered: Vec<&PackItem> = items.iter().filter(|it| it.role == "original").collect();
    ordered.extend(items.iter().filter(|it| it.role != "original"));
    for chunk in ordered.chunks(PARALLEL_FILES) {
        let results: Vec<Result<(), String>> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for it in chunk {
                let key = format!("{}/{}", prefix, it.name);
                let uploaded_ref = &uploaded_counter;
                let app_ref = &app;
                let cfg_ref = &cfg;
                let agent_ref = &agent;
                handles.push(scope.spawn(move || {
                    upload_file(app_ref, cfg_ref, agent_ref, &it.local, &key, &it.name, uploaded_ref, total)
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("上传线程异常".into())))
                .collect()
        });
        for r in results {
            r?;
        }
    }
    let uploaded = uploaded_counter.load(Ordering::SeqCst);
    // 生成后匿名验证说明链接：另一个 AI 能读到才算成功，验证不过不返回提示文本（前端不会复制假链接）
    emit_progress(&app, "verify", "说明.md", uploaded, total);
    if let Err(e) = verify_public_url(&note_url, "# AI 链接包") {
        return Err(format!(
            "文件已上传，但链接匿名验证没通过，AI 会读不到，已停止复制链接。原因：{}。本地副本在 {}",
            e,
            dir.to_string_lossy()
        ));
    }
    emit_progress(&app, "done", "", uploaded, total);

    // 可粘贴给 AI 的提示文本
    let mut prompt = String::new();
    prompt.push_str(&format!("请帮我分析这个 AI 链接包「{}」（文件直链，可直接下载/读取；设定过期时间 {}，到期是否删除取决于存储桶生命周期规则）：\n", title, expire_text));
    prompt.push_str(&format!("1. 先读说明：{}\n", note_url));
    if !keyframes_name.is_empty() {
        prompt.push_str(&format!("2. 视频关键帧拼图：{}\n", url_of(&keyframes_name)));
    }
    if !transcript_name.is_empty() {
        prompt.push_str(&format!("- 语音转写稿（{}）：{}\n", transcript_scope_label(&params.transcript_scope, true), url_of(&transcript_name)));
    }
    for it in items.iter().filter(|it| it.role == "original") {
        let size = fs::metadata(&it.local).map(|m| m.len()).unwrap_or(0);
        prompt.push_str(&format!("- 原文件 {}（{}）：{}\n", it.name, fmt_bytes(size), url_of(&it.name)));
    }
    prompt.push_str(&format!("- 文件清单 manifest.json：{}\n", manifest_url));
    if !params.annotations.is_empty() {
        prompt.push_str("标注文字：\n");
        for (i, t) in params.annotations.iter().enumerate() {
            prompt.push_str(&format!("{}. {}\n", i + 1, t));
        }
    }
    prompt.push_str("我的问题是：（在这里写你想问 AI 的问题）\n");

    // 记一条打包历史（本机持久化，失败不影响打包结果）
    {
        let mut list = load_pack_history();
        list.insert(0, PackHistoryEntry {
            id: pack_id.clone(),
            created_at: now.format("%Y-%m-%d %H:%M").to_string(),
            title: title.clone(),
            summary: pack_summary(&items),
            note_url: note_url.clone(),
            prompt_text: prompt.clone(),
            expire_at: expire_text.clone(),
            uploaded_bytes: uploaded,
        });
        list.truncate(200);
        let _ = save_pack_history(&list);
    }

    Ok(AiLinkResult {
        prompt_text: prompt,
        note_url,
        file_url,
        manifest_url,
        expire_at: expire_text,
        dir: dir.to_string_lossy().to_string(),
        uploaded_bytes: uploaded,
        warning: cfg_warnings(&cfg).join("；"),
    })
}

/// 测试对象存储配置：HEAD 桶 + 上传探针文件匿名 GET 验证 AI 真能读，探针随后删除
#[tauri::command(async)]
pub fn ai_link_test() -> Result<String, String> {
    let cfg = load_cfg();
    let missing = missing_fields(&cfg);
    if !missing.is_empty() {
        return Err(format!("配置不完整，缺 {}", missing.join("、")));
    }
    validate_cfg(&cfg)?;
    let agent = agent();
    let url = format!("{}/", bucket_base(&cfg));
    let head = signed_request(&cfg, &agent, "HEAD", &url, &[], &[], None)?;
    if head.status == 404 || head.body.contains("NoSuchBucket") {
        return Err(friendly_http_error("测试连接", head.status, &head.body));
    }
    // 探针：签名 PUT 小文件 -> 无签名公开链接 GET 核对 -> 签名 DELETE 清理
    let token = format!("ai-link-probe-{}", random_id());
    let key = format!("ai-pack/probe-{}.txt", random_id());
    let put_url = format!("{}/{}", bucket_base(&cfg), uri_encode(&key, true));
    let put = request_retry(&cfg, &agent, "PUT", &put_url, &[], token.as_bytes(), Some("text/plain; charset=utf-8"))?;
    if !(200..300).contains(&put.status) {
        return Err(friendly_http_error("测试连接上传探针", put.status, &put.body));
    }
    let verify = verify_public_url(&public_url(&cfg, &key), &token);
    let _ = signed_request(&cfg, &agent, "DELETE", &put_url, &[], &[], None);
    verify.map_err(|e| format!("连接通了但 AI 读不到链接：{}", e))?;
    let mut msg = format!(
        "连接成功且匿名验证通过：存储桶 {}（{}）公有可读，生成的链接 AI 能直接打开",
        cfg.bucket, cfg.region
    );
    let w = cfg_warnings(&cfg);
    if !w.is_empty() {
        msg.push_str("。注意：");
        msg.push_str(&w.join("；"));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_sanitize() {
        assert_eq!(uri_encode("ai-pack/说明.md", true), "ai-pack/%E8%AF%B4%E6%98%8E.md");
        assert_eq!(uri_encode("a b+c", false), "a%20b%2Bc");
        assert_eq!(sanitize_name("C:\\x\\a:b.mp4"), "a_b.mp4");
        assert_eq!(extract_xml("<x><UploadId>abc&amp;1</UploadId></x>", "UploadId").unwrap(), "abc&1");
    }

    #[test]
    fn bucket_base_styles() {
        let mut cfg = StorageCfg {
            endpoint: "https://cos.ap-guangzhou.myqcloud.com".into(),
            region: "ap-guangzhou".into(),
            bucket: "ai-pack-1250000000".into(),
            access_key: "AK".into(),
            secret_key: "SK".into(),
            public_base_url: String::new(),
            expire_days: 7,
        };
        assert_eq!(bucket_base(&cfg), "https://ai-pack-1250000000.cos.ap-guangzhou.myqcloud.com");
        cfg.endpoint = "http://127.0.0.1:9000".into();
        assert_eq!(bucket_base(&cfg), "http://127.0.0.1:9000/ai-pack-1250000000");
    }

    #[test]
    fn config_guards() {
        let mut cfg = StorageCfg {
            endpoint: "https://cos.ap-guangzhou.myqcloud.com".into(),
            region: "ap-guangzhou".into(),
            bucket: "ai-link-pack-1250000000".into(),
            access_key: "AK".into(),
            secret_key: "SK".into(),
            public_base_url: String::new(),
            expire_days: 7,
        };
        assert!(validate_cfg(&cfg).is_ok());
        // 12 位主账号 ID 当后缀 → 拦下
        cfg.bucket = "ai-link-pack-123456789012".into();
        assert!(validate_cfg(&cfg).unwrap_err().contains("10 位 APPID"));
        // 非 COS 存储桶名无数字后缀不误伤
        cfg.endpoint = "https://acct.r2.cloudflarestorage.com".into();
        cfg.bucket = "my-bucket".into();
        assert!(validate_cfg(&cfg).is_ok());

        // 公开域名填成登录地址 → 判定填错，链接改用存储桶默认域名
        cfg.endpoint = "https://cos.ap-guangzhou.myqcloud.com".into();
        cfg.bucket = "ai-link-pack-1250000000".into();
        cfg.public_base_url =
            "https://cloud.tencent.com/login/subAccount?username=demo".into();
        assert!(public_base_looks_wrong(&cfg.public_base_url));
        assert!(validate_cfg(&cfg).unwrap_err().contains("清空"));
        assert_eq!(
            public_url(&cfg, "ai-pack/x/说明.md"),
            "https://ai-link-pack-1250000000.cos.ap-guangzhou.myqcloud.com/ai-pack/x/%E8%AF%B4%E6%98%8E.md"
        );
        // 正常自定义域名不误判
        cfg.public_base_url = "https://cdn.example.com".into();
        assert!(!public_base_looks_wrong(&cfg.public_base_url));
        assert_eq!(public_url(&cfg, "a.txt"), "https://cdn.example.com/a.txt");

        // NoSuchBucket 翻成人话
        let msg = friendly_http_error(
            "上传 说明.md",
            404,
            "<Error><Code>NoSuchBucket</Code></Error>",
        );
        assert!(msg.contains("存储桶不存在") && msg.contains("10 位 APPID"));
    }

    #[test]
    fn anon_classify() {
        let ok = AnonResult { status: 200, content_type: "text/plain".into(), location: String::new(), body: "# AI 链接包".into() };
        assert!(classify_anon(&ok, "# AI 链接包").is_ok());
        let login = AnonResult { status: 200, content_type: "text/html".into(), location: String::new(), body: "子用户登录".into() };
        assert!(classify_anon(&login, "x").unwrap_err().contains("登录页"));
        let edge = AnonResult { status: 200, content_type: "text/html".into(), location: String::new(), body: "TencentEdgeOne captcha".into() };
        assert!(classify_anon(&edge, "x").unwrap_err().contains("人机验证"));
        let denied = AnonResult { status: 403, content_type: "application/xml".into(), location: String::new(), body: "AccessDenied".into() };
        assert!(classify_anon(&denied, "x").unwrap_err().contains("公有读"));
        assert_eq!(endpoint_region("https://cos.ap-guangzhou.myqcloud.com").as_deref(), Some("ap-guangzhou"));
    }
}
