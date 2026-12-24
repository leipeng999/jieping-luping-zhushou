// 设置中心：config.json 的结构化读写（保留未知顶层键），供设置面板 / OCR / 翻译 / 截屏 / 热键共用
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn config_path() -> PathBuf {
    crate::app_info::config_path()
}

fn default_true() -> bool { true }
fn default_quality() -> String { "high".into() }
fn default_monitor_mode() -> String { "cursor".into() }
fn default_ocr_engine() -> String { "win".into() }
fn default_ocr_lang() -> String { "zh-Hans".into() }
fn default_translate_engine() -> String { "mymemory".into() } // 腾讯云机器翻译已停售（2027-01-31 停服），默认免费翻译；已开通用户仍可手动切腾讯云
fn default_asr_engine() -> String { "local".into() }
fn default_translate_target() -> String { "en".into() }
fn default_overlay_hotkey() -> String { "Alt+A".into() }
fn default_delay_hotkey() -> String { "Alt+D".into() }
fn default_ocr_hotkey() -> String { "Alt+Q".into() }
fn default_mark_hotkey() -> String { "Alt+M".into() }
fn default_text_color() -> String { "#ff3b3b".into() }
fn default_stroke_color() -> String { "#000000".into() }
fn default_shadow_color() -> String { "rgba(0,0,0,0.55)".into() }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureSettings {
    /// 上次使用的延时秒数（0 表示不延时，默认 3）
    pub delay_sec: u32,
    /// 保存历史：开=保存/延时会写 SQLite 与批次；关=只落 captures 文件不入库
    pub save_history: bool,
    /// 截图白闪
    pub flash: bool,
    /// 框选时选区外暗化
    pub mask_enabled: bool,
    pub mask_opacity: f64,
    /// cursor | primary
    pub monitor_mode: String,
    /// 截屏后自动复制到系统剪贴板（旧配置无此字段默认开）
    #[serde(default = "default_true")]
    pub auto_copy: bool,
    /// 防截屏保护：开=贴图/小锁/录屏悬浮条/长截图悬浮条/区域预览框截屏录屏截不进去，
    /// 但远程桌面看不见（黑框）；关=远程能看见，但会被截进画面。默认开，远程用时关。
    #[serde(default = "default_true")]
    pub content_protection: bool,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            delay_sec: 3,
            save_history: true,
            flash: true,
            mask_enabled: true,
            mask_opacity: 0.45,
            monitor_mode: default_monitor_mode(),
            auto_copy: true,
            content_protection: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct StickerSettings {
    /// high | medium | low
    pub quality: String,
    /// 放置贴纸时默认最大边占画布宽度的比例
    pub default_scale: f64,
}

impl Default for StickerSettings {
    fn default() -> Self {
        Self {
            quality: default_quality(),
            default_scale: 0.25,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OcrSettings {
    /// win（Windows 本地 OCR）| cloud（腾讯云 OCR，失败自动回退本地）| auto（先云端，失败回退本地）| openai（通用 OpenAI 兼容视觉模型，配置见 ocrOpenai）
    pub engine: String,
    pub lang: String,
}

impl Default for OcrSettings {
    fn default() -> Self {
        Self {
            engine: default_ocr_engine(),
            lang: default_ocr_lang(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TranslateSettings {
    /// mymemory（免费翻译，默认）| tencent（腾讯云 TMT，已停售、已开通用户可选，失败自动回退免费接口）| openai（通用 OpenAI 兼容模型，配置见 translateOpenai）
    pub engine: String,
    pub target: String,
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self {
            engine: default_translate_engine(),
            target: default_translate_target(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShortcutsSettings {
    pub overlay: String,
    pub delay_shot: String,
    pub direct_ocr: String,
    /// 录屏打标记（空 = 不绑全局热键）
    pub record_mark: String,
    /// 截取整屏（空 = 未设置，界面不显示假键；设置页可一键设置）
    pub full_shot: String,
    /// 开始/停止录屏开关（空 = 未设置）
    pub record_toggle: String,
    /// 长截图（框选区域后框边选方向；空 = 未设置）
    pub long_shot: String,
    /// 贴图置顶：把剪贴板图片贴到桌面（默认 F3，真实注册；空 = 未设置）
    pub pin_clipboard: String,
}

impl Default for ShortcutsSettings {
    fn default() -> Self {
        Self {
            overlay: default_overlay_hotkey(),
            delay_shot: default_delay_hotkey(),
            direct_ocr: default_ocr_hotkey(),
            record_mark: default_mark_hotkey(),
            // 整屏/录屏/长截图默认不绑：不预置虚幻快捷键，用户一键设置后才真实注册
            full_shot: String::new(),
            record_toggle: String::new(),
            long_shot: String::new(),
            pin_clipboard: "F3".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TextStyleSettings {
    pub font_size: u32,
    pub color: String,
    pub bold: bool,
    pub stroke_enabled: bool,
    pub stroke_width: f64,
    pub stroke_color: String,
    pub shadow_enabled: bool,
    pub shadow_blur: f64,
    pub shadow_x: f64,
    pub shadow_y: f64,
    pub shadow_color: String,
}

impl Default for TextStyleSettings {
    fn default() -> Self {
        Self {
            font_size: 28,
            color: default_text_color(),
            bold: true,
            stroke_enabled: true,
            stroke_width: 3.0,
            stroke_color: default_stroke_color(),
            shadow_enabled: false,
            shadow_blur: 4.0,
            shadow_x: 2.0,
            shadow_y: 2.0,
            shadow_color: default_shadow_color(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionPreset {
    pub id: String,
    pub name: String,
    /// 显示器索引（与 list_monitors 顺序一致）
    pub monitor: usize,
    /// 逻辑像素坐标（相对该显示器左上角）
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub hotkey: String,
}

impl Default for RegionPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            monitor: 0,
            x1: 0,
            y1: 0,
            x2: 0,
            y2: 0,
            hotkey: String::new(),
        }
    }
}

/// AI 链接包对象存储配置（S3 兼容：腾讯云 COS / Cloudflare R2 / MinIO）
/// 密钥只存本机 config.json，不进链接包、不外传
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct StorageSettings {
    /// 如 https://cos.ap-guangzhou.myqcloud.com
    pub endpoint: String,
    /// 如 ap-guangzhou（R2 填 auto）
    pub region: String,
    /// 如 ai-pack-1250000000（COS 桶名含 APPID）
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    /// 公开访问域名（留空用存储桶默认域名）
    pub public_base_url: String,
    /// 链接过期天数（靠存储桶生命周期规则删除）
    pub expire_days: u32,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: String::new(),
            bucket: String::new(),
            access_key: String::new(),
            secret_key: String::new(),
            public_base_url: String::new(),
            expire_days: 7,
        }
    }
}

/// 通用 OpenAI 兼容接口配置（OCR / 翻译 / 转写各一份，互不影响）
/// api_key 只存本机 config.json，不进链接包、不外传；本机服务（如 Ollama）可留空
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenAiCompatSettings {
    /// 接口地址，如 https://api.openai.com/v1（填域名或完整端点也可，后端自动拼）
    pub base_url: String,
    pub api_key: String,
    /// 模型名，如 gpt-4o-mini（OCR/翻译）/ whisper-1（转写）
    pub model: String,
}

impl Default for OpenAiCompatSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub capture: CaptureSettings,
    pub sticker: StickerSettings,
    pub ocr: OcrSettings,
    pub translate: TranslateSettings,
    pub shortcuts: ShortcutsSettings,
    pub text_style: TextStyleSettings,
    pub region_presets: Vec<RegionPreset>,
    pub storage: StorageSettings,
    /// OCR 通用接口（ocr.engine = "openai" 时用）
    pub ocr_openai: OpenAiCompatSettings,
    /// 翻译通用接口（translate.engine = "openai" 时用）
    pub translate_openai: OpenAiCompatSettings,
    /// 转写通用接口（asr_engine = "openai" 时用）
    pub asr_openai: OpenAiCompatSettings,
    /// 转写引擎：local（本地 whisper.cpp）| cloud（腾讯云 ASR）| openai（通用接口）；与 config 顶层 asrEngine 同步
    pub asr_engine: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            capture: CaptureSettings::default(),
            sticker: StickerSettings::default(),
            ocr: OcrSettings::default(),
            translate: TranslateSettings::default(),
            shortcuts: ShortcutsSettings::default(),
            text_style: TextStyleSettings::default(),
            region_presets: Vec::new(),
            storage: StorageSettings::default(),
            ocr_openai: OpenAiCompatSettings::default(),
            translate_openai: OpenAiCompatSettings::default(),
            asr_openai: OpenAiCompatSettings::default(),
            asr_engine: default_asr_engine(),
        }
    }
}

fn read_root(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}))
}

fn section<T: for<'de> Deserialize<'de> + Default>(root: &Value, key: &str) -> T {
    match root.get(key) {
        Some(v) if v.is_object() => serde_json::from_value(v.clone()).unwrap_or_default(),
        _ => T::default(),
    }
}

/// 从 config.json 的原始 JSON 解析出完整设置（兼容旧顶层键 hotkey / translateEngine）
pub fn settings_from_config(root: &Value) -> AppSettings {
    let mut s = AppSettings {
        capture: section(root, "capture"),
        sticker: section(root, "sticker"),
        ocr: section(root, "ocr"),
        translate: section(root, "translate"),
        shortcuts: section(root, "shortcuts"),
        text_style: section(root, "textStyle"),
        storage: section(root, "storage"),
        ocr_openai: section(root, "ocrOpenai"),
        translate_openai: section(root, "translateOpenai"),
        asr_openai: section(root, "asrOpenai"),
        asr_engine: root
            .get("asrEngine")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(default_asr_engine),
        region_presets: match root.get("regionPresets") {
            Some(Value::Array(a)) => serde_json::from_value(Value::Array(a.clone())).unwrap_or_default(),
            _ => Vec::new(),
        },
    };
    // 旧键兼容：hotkey → shortcuts.overlay
    if root.get("shortcuts").and_then(|x| x.get("overlay")).is_none() {
        if let Some(h) = root.get("hotkey").and_then(|x| x.as_str()) {
            if !h.trim().is_empty() {
                s.shortcuts.overlay = h.trim().to_string();
            }
        }
    }
    // 旧键兼容：translateEngine → translate.engine
    if root.get("translate").and_then(|x| x.get("engine")).is_none() {
        if let Some(e) = root.get("translateEngine").and_then(|x| x.as_str()) {
            if e.eq_ignore_ascii_case("mymemory") {
                s.translate.engine = "mymemory".into();
            } else if e.eq_ignore_ascii_case("openai") {
                s.translate.engine = "openai".into();
            } else if !e.trim().is_empty() {
                s.translate.engine = "tencent".into();
            }
        }
    }
    s
}

/// 规范化并校验单个热键（空串允许，返回空串）
fn norm_hotkey(slot: &str, raw: &str, seen: &mut Vec<String>) -> Result<String, String> {
    let t = raw.trim().to_string();
    if t.is_empty() {
        return Ok(String::new());
    }
    let (_, _, canon) = crate::platform::parse_hotkey(&t)
        .map_err(|e| format!("{}热键「{}」无效：{}", slot, t, e))?;
    if seen.iter().any(|x| x.eq_ignore_ascii_case(&canon)) {
        return Err(format!("热键 {} 重复绑定（{}）", canon, slot));
    }
    seen.push(canon.clone());
    Ok(canon)
}

/// 校验并规范化设置：坐标/延时范围夹紧、预设必填、热键可解析且不重复
pub fn validate_settings(s: &mut AppSettings) -> Result<(), String> {
    s.capture.delay_sec = s.capture.delay_sec.min(60);
    s.capture.mask_opacity = s.capture.mask_opacity.clamp(0.0, 0.9);
    if s.capture.monitor_mode != "primary" && s.capture.monitor_mode != "cursor" {
        s.capture.monitor_mode = "cursor".into();
    }
    match s.sticker.quality.as_str() {
        "high" | "medium" | "low" => {}
        _ => s.sticker.quality = default_quality(),
    }
    s.sticker.default_scale = s.sticker.default_scale.clamp(0.05, 1.0);
    match s.ocr.engine.as_str() {
        "win" | "cloud" | "auto" | "openai" => {}
        _ => s.ocr.engine = default_ocr_engine(),
    }
    match s.translate.engine.as_str() {
        "tencent" | "mymemory" | "openai" => {}
        _ => s.translate.engine = default_translate_engine(),
    }
    match s.asr_engine.as_str() {
        "local" | "cloud" | "openai" => {}
        _ => s.asr_engine = default_asr_engine(),
    }
    // 通用接口三段：去首尾空格，地址去尾斜杠（拼端点时再容错）
    for c in [&mut s.ocr_openai, &mut s.translate_openai, &mut s.asr_openai] {
        c.base_url = c.base_url.trim().trim_end_matches('/').to_string();
        c.api_key = c.api_key.trim().to_string();
        c.model = c.model.trim().to_string();
    }
    s.storage.expire_days = s.storage.expire_days.clamp(1, 90);
    s.storage.endpoint = s.storage.endpoint.trim().trim_end_matches('/').to_string();
    s.storage.public_base_url = s.storage.public_base_url.trim().trim_end_matches('/').to_string();
    s.text_style.font_size = s.text_style.font_size.clamp(10, 160);
    s.text_style.stroke_width = s.text_style.stroke_width.clamp(0.0, 12.0);
    s.text_style.shadow_blur = s.text_style.shadow_blur.clamp(0.0, 24.0);

    // 预设 id 唯一
    for i in 0..s.region_presets.len() {
        let id = s.region_presets[i].id.trim().to_string();
        if !id.is_empty() && s.region_presets[..i].iter().any(|q| q.id == id) {
            return Err(format!("固定区域 id 重复：{}", id));
        }
    }

    let mut seen: Vec<String> = Vec::new();
    let ov = norm_hotkey("框选截屏", &s.shortcuts.overlay, &mut seen)?;
    s.shortcuts.overlay = if ov.is_empty() {
        let def = default_overlay_hotkey();
        if seen.iter().any(|x| x.eq_ignore_ascii_case(&def)) {
            return Err(format!("热键 {} 重复绑定（框选截屏）", def));
        }
        seen.push(def.clone());
        def
    } else {
        ov
    };
    let ds = norm_hotkey("延时截图", &s.shortcuts.delay_shot, &mut seen)?;
    s.shortcuts.delay_shot = ds;
    let oc = norm_hotkey("直接取字", &s.shortcuts.direct_ocr, &mut seen)?;
    s.shortcuts.direct_ocr = oc;
    let mk = norm_hotkey("打标记", &s.shortcuts.record_mark, &mut seen)?;
    s.shortcuts.record_mark = mk;
    let fs = norm_hotkey("截取整屏", &s.shortcuts.full_shot, &mut seen)?;
    s.shortcuts.full_shot = fs;
    let rt = norm_hotkey("开始/停止录屏", &s.shortcuts.record_toggle, &mut seen)?;
    s.shortcuts.record_toggle = rt;
    let ls = norm_hotkey("长截图", &s.shortcuts.long_shot, &mut seen)?;
    s.shortcuts.long_shot = ls;
    let pc = norm_hotkey("贴图置顶", &s.shortcuts.pin_clipboard, &mut seen)?;
    s.shortcuts.pin_clipboard = pc;

    for i in 0..s.region_presets.len() {
        let (id, name, raw_hk) = {
            let p = &s.region_presets[i];
            (p.id.clone(), p.name.trim().to_string(), p.hotkey.clone())
        };
        if name.is_empty() {
            return Err("固定区域预设必须有名称".into());
        }
        let (x1, y1, x2, y2) = {
            let p = &s.region_presets[i];
            (p.x1, p.y1, p.x2, p.y2)
        };
        if x2 <= x1 || y2 <= y1 {
            return Err(format!("固定区域「{}」坐标无效：需满足 x2 > x1 且 y2 > y1", name));
        }
        if x1 < 0 || y1 < 0 {
            return Err(format!("固定区域「{}」坐标不能为负（相对于显示器左上角）", name));
        }
        let hk = norm_hotkey(&format!("固定区域「{}」", name), &raw_hk, &mut seen)?;
        let p = &mut s.region_presets[i];
        let new_id = if id.is_empty() {
            format!("rp_{}_{}", chrono::Local::now().format("%Y%m%d%H%M%S"), i)
        } else {
            id
        };
        p.id = new_id;
        p.name = name;
        p.hotkey = hk;
    }
    Ok(())
}

fn merge_json(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_object() {
                    if !b.get(k).map(|x| x.is_object()).unwrap_or(false) {
                        b.insert(k.clone(), json!({}));
                    }
                    if let Some(slot) = b.get_mut(k) {
                        merge_json(slot, v);
                    }
                } else {
                    b.insert(k.clone(), v.clone());
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

fn write_root(path: &Path, root: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建设置目录失败: {}", e))?;
    }
    let text = serde_json::to_string_pretty(root).map_err(|e| format!("序列化设置失败: {}", e))?;
    fs::write(path, text).map_err(|e| format!("写入设置失败: {}", e))
}

pub fn get_settings_in(path: &Path) -> AppSettings {
    let root = read_root(path);
    let mut s = settings_from_config(&root);
    let _ = validate_settings(&mut s);
    s
}

/// 深合并 patch 到 config.json 并写回结构化设置段（保留未知顶层键，如腾讯云密钥 / asrEngine）
pub fn set_settings_in(path: &Path, patch: &Value) -> Result<AppSettings, String> {
    let mut root = read_root(path);
    if !patch.is_object() {
        return Err("设置补丁必须是 JSON 对象".into());
    }
    // 先把现有兼容键合入 root 再合并 patch
    let cur = settings_from_config(&root);
    root["capture"] = serde_json::to_value(&cur.capture).map_err(|e| e.to_string())?;
    root["sticker"] = serde_json::to_value(&cur.sticker).map_err(|e| e.to_string())?;
    root["ocr"] = serde_json::to_value(&cur.ocr).map_err(|e| e.to_string())?;
    root["translate"] = serde_json::to_value(&cur.translate).map_err(|e| e.to_string())?;
    root["shortcuts"] = serde_json::to_value(&cur.shortcuts).map_err(|e| e.to_string())?;
    root["textStyle"] = serde_json::to_value(&cur.text_style).map_err(|e| e.to_string())?;
    root["regionPresets"] = serde_json::to_value(&cur.region_presets).map_err(|e| e.to_string())?;
    root["storage"] = serde_json::to_value(&cur.storage).map_err(|e| e.to_string())?;
    root["ocrOpenai"] = serde_json::to_value(&cur.ocr_openai).map_err(|e| e.to_string())?;
    root["translateOpenai"] = serde_json::to_value(&cur.translate_openai).map_err(|e| e.to_string())?;
    root["asrOpenai"] = serde_json::to_value(&cur.asr_openai).map_err(|e| e.to_string())?;
    root["asrEngine"] = Value::String(cur.asr_engine.clone());
    merge_json(&mut root, patch);
    // 注意：merge_json 对空数组/非对象直接替换；shortcuts.overlay 为空字符串时补默认
    let mut next = settings_from_config(&root);
    // 若 patch 显式给了 shortcuts.regionPresets 结构以外字段，忽略未知键但保留在 root
    validate_settings(&mut next)?;
    root["capture"] = serde_json::to_value(&next.capture).map_err(|e| e.to_string())?;
    root["sticker"] = serde_json::to_value(&next.sticker).map_err(|e| e.to_string())?;
    root["ocr"] = serde_json::to_value(&next.ocr).map_err(|e| e.to_string())?;
    root["translate"] = serde_json::to_value(&next.translate).map_err(|e| e.to_string())?;
    root["shortcuts"] = serde_json::to_value(&next.shortcuts).map_err(|e| e.to_string())?;
    root["textStyle"] = serde_json::to_value(&next.text_style).map_err(|e| e.to_string())?;
    root["regionPresets"] = serde_json::to_value(&next.region_presets).map_err(|e| e.to_string())?;
    root["storage"] = serde_json::to_value(&next.storage).map_err(|e| e.to_string())?;
    root["ocrOpenai"] = serde_json::to_value(&next.ocr_openai).map_err(|e| e.to_string())?;
    root["translateOpenai"] = serde_json::to_value(&next.translate_openai).map_err(|e| e.to_string())?;
    root["asrOpenai"] = serde_json::to_value(&next.asr_openai).map_err(|e| e.to_string())?;
    // 同步旧键，兼容旧代码 / 旧前端
    root["hotkey"] = Value::String(next.shortcuts.overlay.clone());
    root["translateEngine"] = Value::String(next.translate.engine.clone());
    root["asrEngine"] = Value::String(next.asr_engine.clone());
    // GIF 功能已移除：旧 config 里的 gif 段读取时忽略，保存时顺手清掉
    if let Some(obj) = root.as_object_mut() {
        obj.remove("gif");
    }
    write_root(path, &root)?;
    Ok(next)
}

/// 防截屏保护开关当前值（新建贴图/悬浮条/区域预览窗时按此建窗；旧配置无字段默认开）
pub fn content_protection_enabled() -> bool {
    get_settings_in(&config_path()).capture.content_protection
}

/// 受防截屏保护管辖的窗口：贴图 pin1..pin8、小锁 pinlock1..pinlock8、
/// 录屏悬浮条、长截图悬浮条、固定区域预览框
fn is_protected_label(label: &str) -> bool {
    if matches!(label, "recordbar" | "longbar" | "regionpreview") {
        return true;
    }
    let rest = label.strip_prefix("pinlock").or_else(|| label.strip_prefix("pin"));
    match rest {
        Some(n) => !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// 把保护开关立刻套到所有已存在的受管窗口。任一失败则回滚已改的，
/// 不留一半开一半关；返回实际改到的窗口数。
pub fn apply_content_protection(app: &tauri::AppHandle, enabled: bool) -> Result<usize, String> {
    use tauri::Manager;
    let mut done: Vec<tauri::WebviewWindow> = Vec::new();
    for (label, win) in app.webview_windows() {
        if !is_protected_label(&label) {
            continue;
        }
        match win.set_content_protected(enabled) {
            Ok(()) => done.push(win),
            Err(e) => {
                for w in &done {
                    let _ = w.set_content_protected(!enabled);
                }
                return Err(format!("窗口「{label}」切换失败：{e}"));
            }
        }
    }
    Ok(done.len())
}

/// 设置页「防截屏保护」开关：先套到现有窗口、成功再持久化，立刻生效不用点保存。
/// 任一步失败都回滚并报人话，开关显示与实际一致。
#[tauri::command]
pub fn set_content_protection(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let old = content_protection_enabled();
    apply_content_protection(&app, enabled)
        .map_err(|e| format!("防截屏保护没切过去，还是{}：{e}", if old { "开着" } else { "关着" }))?;
    let patch = json!({ "capture": { "contentProtection": enabled } });
    if let Err(e) = set_settings_in(&config_path(), &patch) {
        let _ = apply_content_protection(&app, old);
        return Err(format!("防截屏保护保存失败，已恢复原样：{e}"));
    }
    crate::app_info::write_log(
        "信息",
        "设置",
        if enabled { "防截屏保护已打开" } else { "防截屏保护已关闭（远程可见）" },
    );
    Ok(enabled)
}

#[tauri::command(async)]
pub fn get_settings() -> Result<AppSettings, String> {
    Ok(get_settings_in(&config_path()))
}

#[tauri::command]
pub fn set_settings(app: tauri::AppHandle, patch: Value) -> Result<AppSettings, String> {
    let s = set_settings_in(&config_path(), &patch)?;
    // 防截屏保护随保存立刻套到现有窗口（开关单独切换走 set_content_protection）
    apply_content_protection(&app, s.capture.content_protection)
        .map_err(|e| format!("设置已保存，但防截屏保护没套上：{e}"))?;
    // 热键 / 托盘菜单立即按最新设置重建（失败不影响保存，前端可读取状态）
    crate::platform::refresh_after_settings(&app);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_cfg(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "annot_settings_{}_{}_{}",
            tag,
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        d.join("config.json")
    }

    #[test]
    fn defaults_and_legacy_keys_are_mapped() {
        let p = tmp_cfg("legacy");
        fs::write(
            &p,
            r#"{"hotkey":"Ctrl+Alt+S","translateEngine":"mymemory","tencentSecretId":"AKIDx","unknownKeep":1}"#,
        )
        .unwrap();
        let s = get_settings_in(&p);
        assert_eq!(s.shortcuts.overlay, "Ctrl+Alt+S");
        assert_eq!(s.translate.engine, "mymemory");
        assert_eq!(s.capture.delay_sec, 3);
        assert!(s.capture.save_history);
        assert_eq!(s.ocr.engine, "win");
        assert_eq!(s.text_style.font_size, 28);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn patch_deep_merges_and_preserves_unknown_keys() {
        let p = tmp_cfg("merge");
        fs::write(&p, r#"{"tencentSecretKey":"keep-me","asrEngine":"cloud"}"#).unwrap();
        let s = set_settings_in(
            &p,
            &json!({"capture":{"delaySec":5,"flash":false},"ocr":{"engine":"cloud"},"gif":{"fps":15}}),
        )
        .unwrap();
        assert_eq!(s.capture.delay_sec, 5);
        assert!(!s.capture.flash);
        assert!(s.capture.save_history, "未改字段保持默认");
        assert_eq!(s.ocr.engine, "cloud");
        let root: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert!(root.get("gif").is_none(), "旧 gif 段保存时清掉");
        assert_eq!(root["tencentSecretKey"], "keep-me");
        assert_eq!(root["asrEngine"], "cloud");
        assert_eq!(root["hotkey"], "Alt+A");
        // 再读一次仍一致
        let again = get_settings_in(&p);
        assert_eq!(again.capture.delay_sec, 5);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn openai_sections_and_engines_roundtrip() {
        let p = tmp_cfg("openai");
        // 旧 config 没有新字段：默认值为空段 + 原引擎
        fs::write(&p, r#"{"asrEngine":"cloud"}"#).unwrap();
        let s0 = get_settings_in(&p);
        assert_eq!(s0.asr_engine, "cloud");
        assert_eq!(s0.ocr_openai.base_url, "");
        assert_eq!(s0.ocr.engine, "win");
        let s = set_settings_in(
            &p,
            &json!({
                "ocr": {"engine": "openai"},
                "translate": {"engine": "openai"},
                "asrEngine": "openai",
                "ocrOpenai": {"baseUrl": "https://api.example.com/v1/", "apiKey": "sk-test", "model": "vision-1"},
                "asrOpenai": {"baseUrl": "https://api.example.com", "model": "whisper-1"}
            }),
        )
        .unwrap();
        assert_eq!(s.ocr.engine, "openai");
        assert_eq!(s.translate.engine, "openai");
        assert_eq!(s.asr_engine, "openai");
        assert_eq!(s.ocr_openai.base_url, "https://api.example.com/v1");
        assert_eq!(s.asr_openai.model, "whisper-1");
        // 深合并只改 model 时，已保存的 apiKey 不丢
        let s2 = set_settings_in(&p, &json!({"ocrOpenai": {"model": "vision-2"}})).unwrap();
        assert_eq!(s2.ocr_openai.model, "vision-2");
        assert_eq!(s2.ocr_openai.api_key, "sk-test");
        assert_eq!(s2.asr_engine, "openai");
        let root: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(root["asrEngine"], "openai");
        assert_eq!(root["translateEngine"], "openai");
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn validation_rejects_bad_presets_and_duplicate_hotkeys() {
        let p = tmp_cfg("validate");
        let bad = set_settings_in(
            &p,
            &json!({"regionPresets":[{"name":"bad","monitor":0,"x1":100,"y1":100,"x2":50,"y2":50}]}),
        );
        assert!(bad.is_err(), "x2<=x1 应拒绝");

        let ok = set_settings_in(
            &p,
            &json!({"shortcuts":{"delayShot":"Alt+Shift+D"},"regionPresets":[
                {"id":"r1","name":"左上","monitor":0,"x1":0,"y1":0,"x2":300,"y2":200,"hotkey":"Ctrl+Alt+1"}
            ]}),
        )
        .unwrap();
        assert_eq!(ok.region_presets.len(), 1);
        assert_eq!(ok.region_presets[0].hotkey, "Ctrl+Alt+1");
        assert_eq!(ok.shortcuts.delay_shot, "Alt+Shift+D");

        let dup = set_settings_in(
            &p,
            &json!({"regionPresets":[
                {"id":"a","name":"A","monitor":0,"x1":0,"y1":0,"x2":100,"y2":100,"hotkey":"Ctrl+Alt+1"},
                {"id":"b","name":"B","monitor":0,"x1":0,"y1":0,"x2":100,"y2":100,"hotkey":"Ctrl+Alt+1"}
            ]}),
        );
        assert!(dup.is_err(), "热键重复应拒绝");
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }
}
