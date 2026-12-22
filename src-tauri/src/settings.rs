// 设置中心：config.json 的结构化读写（保留未知顶层键），供设置面板 / OCR / 翻译 / 截屏 / 热键共用
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn config_path() -> PathBuf {
    crate::app_info::config_path()
}

fn default_quality() -> String { "high".into() }
fn default_monitor_mode() -> String { "cursor".into() }
fn default_ocr_engine() -> String { "win".into() }
fn default_ocr_lang() -> String { "zh-Hans".into() }
fn default_translate_engine() -> String { "tencent".into() }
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
pub struct GifSettings {
    pub duration_sec: u32,
    pub fps: u32,
    /// 0 = 原始宽度
    pub width: u32,
}

impl Default for GifSettings {
    fn default() -> Self {
        Self {
            duration_sec: 5,
            fps: 10,
            width: 720,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OcrSettings {
    /// win（Windows 本地 OCR）| cloud（腾讯云 OCR，失败自动回退本地）| auto（先云端，失败回退本地）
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
    /// tencent（腾讯云 TMT，失败自动回退备用接口）| mymemory（直接走备用接口）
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub capture: CaptureSettings,
    pub sticker: StickerSettings,
    pub gif: GifSettings,
    pub ocr: OcrSettings,
    pub translate: TranslateSettings,
    pub shortcuts: ShortcutsSettings,
    pub text_style: TextStyleSettings,
    pub region_presets: Vec<RegionPreset>,
    pub storage: StorageSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            capture: CaptureSettings::default(),
            sticker: StickerSettings::default(),
            gif: GifSettings::default(),
            ocr: OcrSettings::default(),
            translate: TranslateSettings::default(),
            shortcuts: ShortcutsSettings::default(),
            text_style: TextStyleSettings::default(),
            region_presets: Vec::new(),
            storage: StorageSettings::default(),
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
        gif: section(root, "gif"),
        ocr: section(root, "ocr"),
        translate: section(root, "translate"),
        shortcuts: section(root, "shortcuts"),
        text_style: section(root, "textStyle"),
        storage: section(root, "storage"),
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
    if s.gif.duration_sec == 0 || s.gif.duration_sec > 15 {
        s.gif.duration_sec = s.gif.duration_sec.clamp(1, 15);
    }
    s.gif.fps = s.gif.fps.clamp(5, 20);
    if s.gif.width != 0 && !(160..=3840).contains(&s.gif.width) {
        return Err("GIF 宽度需为 0（原始）或 160–3840".into());
    }
    match s.sticker.quality.as_str() {
        "high" | "medium" | "low" => {}
        _ => s.sticker.quality = default_quality(),
    }
    s.sticker.default_scale = s.sticker.default_scale.clamp(0.05, 1.0);
    match s.ocr.engine.as_str() {
        "win" | "cloud" | "auto" => {}
        _ => s.ocr.engine = default_ocr_engine(),
    }
    match s.translate.engine.as_str() {
        "tencent" | "mymemory" => {}
        _ => s.translate.engine = default_translate_engine(),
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
    root["gif"] = serde_json::to_value(&cur.gif).map_err(|e| e.to_string())?;
    root["ocr"] = serde_json::to_value(&cur.ocr).map_err(|e| e.to_string())?;
    root["translate"] = serde_json::to_value(&cur.translate).map_err(|e| e.to_string())?;
    root["shortcuts"] = serde_json::to_value(&cur.shortcuts).map_err(|e| e.to_string())?;
    root["textStyle"] = serde_json::to_value(&cur.text_style).map_err(|e| e.to_string())?;
    root["regionPresets"] = serde_json::to_value(&cur.region_presets).map_err(|e| e.to_string())?;
    root["storage"] = serde_json::to_value(&cur.storage).map_err(|e| e.to_string())?;
    merge_json(&mut root, patch);
    // 注意：merge_json 对空数组/非对象直接替换；shortcuts.overlay 为空字符串时补默认
    let mut next = settings_from_config(&root);
    // 若 patch 显式给了 shortcuts.regionPresets 结构以外字段，忽略未知键但保留在 root
    validate_settings(&mut next)?;
    root["capture"] = serde_json::to_value(&next.capture).map_err(|e| e.to_string())?;
    root["sticker"] = serde_json::to_value(&next.sticker).map_err(|e| e.to_string())?;
    root["gif"] = serde_json::to_value(&next.gif).map_err(|e| e.to_string())?;
    root["ocr"] = serde_json::to_value(&next.ocr).map_err(|e| e.to_string())?;
    root["translate"] = serde_json::to_value(&next.translate).map_err(|e| e.to_string())?;
    root["shortcuts"] = serde_json::to_value(&next.shortcuts).map_err(|e| e.to_string())?;
    root["textStyle"] = serde_json::to_value(&next.text_style).map_err(|e| e.to_string())?;
    root["regionPresets"] = serde_json::to_value(&next.region_presets).map_err(|e| e.to_string())?;
    root["storage"] = serde_json::to_value(&next.storage).map_err(|e| e.to_string())?;
    // 同步旧键，兼容旧代码 / 旧前端
    root["hotkey"] = Value::String(next.shortcuts.overlay.clone());
    root["translateEngine"] = Value::String(next.translate.engine.clone());
    write_root(path, &root)?;
    Ok(next)
}

#[tauri::command]
pub fn get_settings() -> Result<AppSettings, String> {
    Ok(get_settings_in(&config_path()))
}

#[tauri::command]
pub fn set_settings(app: tauri::AppHandle, patch: Value) -> Result<AppSettings, String> {
    let s = set_settings_in(&config_path(), &patch)?;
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
        assert_eq!(s.gif.fps, 15);
        let root: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(root["tencentSecretKey"], "keep-me");
        assert_eq!(root["asrEngine"], "cloud");
        assert_eq!(root["hotkey"], "Alt+A");
        // 再读一次仍一致
        let again = get_settings_in(&p);
        assert_eq!(again.capture.delay_sec, 5);
        assert_eq!(again.gif.fps, 15);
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
