// v0.6.0 交互回归：真实 dist（Vue）+ 无头 Edge CDP + 模拟 Tauri IPC/事件
// 用法：node regress_v060.mjs
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const ROOT = "F:/annotator_target/ui_v060";
const SITE = path.join(ROOT, "site");
const OUT_DIR = "F:/新建文件夹 (2)/新建文件夹/2026-12-19-12-01-05/截屏标注工具/docs/验收截图-增量修复";
const PORT = 8767;
const CDP_PORT = 9335;
const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MOCK_JS = String.raw`
(() => {
  window.confirm = () => true;
  window.alert = () => {};
  const qs = new URLSearchParams(location.search);
  const label = qs.get("win") || "main";
  const calls = [];
  const unknown = [];
  const pngCache = {};
  function pngData(w, h, fill) {
    const key = w + "x" + h + ":" + (fill || "");
    if (pngCache[key]) return pngCache[key];
    const c = document.createElement("canvas");
    c.width = w; c.height = h;
    const x = c.getContext("2d");
    x.fillStyle = fill || "#e9eff7";
    x.fillRect(0, 0, w, h);
    x.fillStyle = "#c9d6e8";
    for (let i = 0; i < w; i += 24) x.fillRect(i, 0, 2, h);
    for (let j = 0; j < h; j += 24) x.fillRect(0, j, w, 2);
    x.fillStyle = "#2e7cf6";
    x.fillRect(8, 8, Math.min(60, w - 16), 10);
    const url = c.toDataURL("image/png");
    pngCache[key] = url;
    return url;
  }
  const imgCache = {};
  function imgFor(p) {
    if (!imgCache[p]) {
      let h = 0;
      for (let i = 0; i < p.length; i++) h = (h * 31 + p.charCodeAt(i)) >>> 0;
      const w = 320 + (h % 5) * 40;
      imgCache[p] = pngData(w, Math.round((w * 9) / 16), "#dce8f6");
    }
    return imgCache[p];
  }
  const settings = {
    capture: { delaySec: 3, saveHistory: true, flash: true, maskEnabled: true, maskOpacity: 0.45, monitorMode: "cursor" },
    sticker: { quality: "high", defaultScale: 0.25 },
    gif: { durationSec: 5, fps: 10, width: 720 },
    ocr: { engine: "win", lang: "zh-Hans" },
    translate: { engine: "tencent", target: "en" },
    shortcuts: { overlay: "Alt+A", delayShot: "Alt+D", directOcr: "Alt+Q" },
    textStyle: { fontSize: 28, color: "#ff3b3b", bold: true, strokeEnabled: true, strokeWidth: 3, strokeColor: "#000000", shadowEnabled: false, shadowBlur: 4, shadowX: 2, shadowY: 2, shadowColor: "rgba(0,0,0,0.55)" },
    regionPresets: [
      { id: "rp_demo", name: "行情角标", monitor: 0, x1: 40, y1: 60, x2: 340, y2: 240, hotkey: "Ctrl+Alt+1" }
    ],
  };
  const store = {
    settings,
    assets: [
      { id: "a1", path: "C:/mock/captures/shot_a1.png", thumb: "", createdAt: "2026-12-20T10:00:00", width: 800, height: 450, bytes: 120000, pinned: false, source: "shot", meta: "{}" },
      { id: "a2", path: "C:/mock/captures/delay_a2.png", thumb: "", createdAt: "2026-12-20T09:00:00", width: 800, height: 450, bytes: 98000, pinned: true, source: "delay", meta: "{\"delaySec\":5}" },
      { id: "a3", path: "C:/mock/captures/gif_a3.gif", thumb: "", createdAt: "2026-12-20T08:00:00", width: 480, height: 270, bytes: 204800, pinned: false, source: "gif", meta: "{\"fps\":10,\"durationSec\":3}" },
    ],
    customStickers: [],
    batch: [],
    assetsSeq: 10,
    shotSeq: 0,
    longSeq: 0,
    stickerSeq: 0,
  };
  const clone = (v) => JSON.parse(JSON.stringify(v));
  function deepMerge(base, patch) {
    for (const k of Object.keys(patch || {})) {
      const v = patch[k];
      if (v && typeof v === "object" && !Array.isArray(v) && base[k] && typeof base[k] === "object" && !Array.isArray(base[k])) deepMerge(base[k], v);
      else base[k] = clone(v);
    }
    return base;
  }
  function validate(s) {
    if (s.capture.delaySec < 0 || s.capture.delaySec > 60) return "延时秒数需在 0–60";
    if (s.gif.width !== 0 && (s.gif.width < 160 || s.gif.width > 3840)) return "GIF 宽度需为 0（原始）或 160–3840";
    const hks = [["框选截屏", s.shortcuts.overlay], ["延时截图", s.shortcuts.delayShot], ["直接取字", s.shortcuts.directOcr]];
    for (const p of s.regionPresets) {
      if (!p.name || !String(p.name).trim()) return "固定区域预设必须有名称";
      if (!(p.x2 > p.x1) || !(p.y2 > p.y1)) return "固定区域「" + p.name + "」坐标无效：需满足 x2 > x1 且 y2 > y1";
      if (p.x1 < 0 || p.y1 < 0) return "固定区域「" + p.name + "」坐标不能为负";
      hks.push(["固定区域「" + p.name + "」", p.hotkey]);
    }
    const seen = [];
    for (const pair of hks) {
      const h = String(pair[1] || "").trim();
      if (!h) continue;
      if (seen.some((x) => x.toLowerCase() === h.toLowerCase())) return "热键 " + h + " 重复绑定（" + pair[0] + "）";
      seen.push(h);
    }
    return "";
  }
  function actionHotkeys() {
    const out = [];
    const ov = store.settings.shortcuts.overlay;
    out.push({ action: "overlay", hotkey: ov, registered: !!ov, message: ov ? "框选截屏热键已注册" : "未注册" });
    const ds = store.settings.shortcuts.delayShot;
    if (ds) out.push({ action: "delayShot", hotkey: ds, registered: true, message: "已注册" });
    const oc = store.settings.shortcuts.directOcr;
    if (oc) out.push({ action: "directOcr", hotkey: oc, registered: true, message: "已注册" });
    for (const p of store.settings.regionPresets) {
      if (p.hotkey) out.push({ action: "region:" + p.id, hotkey: p.hotkey, registered: true, message: "已注册" });
    }
    return out;
  }
  function sortAssets() {
    store.assets.sort((a, b) => {
      if (!!a.pinned !== !!b.pinned) return a.pinned ? -1 : 1;
      if (a.createdAt !== b.createdAt) return a.createdAt < b.createdAt ? 1 : -1;
      return 0;
    });
  }
  const cbs = new Map();
  const listeners = new Map();
  function runCallback(id, data) {
    const cb = cbs.get(id);
    if (cb) cb(data);
  }
  function emit(event, payload) {
    const arr = listeners.get(event) || [];
    for (const hid of arr.slice()) runCallback(hid, { event, id: hid, payload });
  }
  let cbSeq = 0;
  function registerCallback(cb) { const id = ++cbSeq; cbs.set(id, cb); return id; }
  function unregisterCallback(id) { cbs.delete(id); }

  async function invoke(cmd, args, _options) {
    args = args || {};
    const rec = { cmd, args: clone(args) };
    calls.push(rec);
    if (cmd.startsWith("plugin:event|")) {
      if (cmd === "plugin:event|listen") {
        const e = args.event;
        if (!listeners.has(e)) listeners.set(e, []);
        listeners.get(e).push(args.handler);
        return args.handler;
      }
      if (cmd === "plugin:event|emit") { emit(args.event, args.payload); return null; }
      if (cmd === "plugin:event|emit_to") { emit(args.event, args.payload); return null; }
      if (cmd === "plugin:event|unlisten") {
        const arr = listeners.get(args.event) || [];
        const i = arr.indexOf(args.eventId);
        if (i >= 0) arr.splice(i, 1);
        return null;
      }
      return null;
    }
    if (cmd.startsWith("plugin:")) return null;
    switch (cmd) {
      case "list_monitors":
        return [{ index: 0, name: "主屏", x: 0, y: 0, width: 1920, height: 1080, scaleFactor: 1, isPrimary: true }];
      case "get_app_paths":
        return { root: "C:/mock/root", captureDir: "C:/mock/captures", historyDir: "C:/mock/history", exportDir: "C:/mock/export", recordingDir: "C:/mock/rec" };
      case "clean_orphans": return null;
      case "get_settings": return clone(store.settings);
      case "set_settings": {
        const next = clone(store.settings);
        deepMerge(next, args.patch || {});
        const err = validate(next);
        if (err) throw err;
        store.settings = next;
        return clone(store.settings);
      }
      case "get_hotkey_info": {
        const hk = store.settings.shortcuts.overlay;
        return { hotkey: hk || "Alt+A", registered: !!hk, message: hk ? "框选截屏热键已注册" : "未注册" };
      }
      case "get_action_hotkeys": return actionHotkeys();
      case "set_action_hotkey": {
        const action = args.action, hk = String(args.hotkey || "").trim();
        const s = clone(store.settings);
        if (action === "overlay") { if (!hk) throw "框选截屏热键不能清空（可改为其他组合键）"; s.shortcuts.overlay = hk; }
        else if (action === "delayShot") s.shortcuts.delayShot = hk;
        else if (action === "directOcr") s.shortcuts.directOcr = hk;
        else if (action.startsWith("region:")) {
          const id = action.slice(7);
          const p = s.regionPresets.find((x) => x.id === id);
          if (!p) throw "未找到该固定区域预设";
          p.hotkey = hk;
        } else throw "未知的热键动作";
        const err = validate(s);
        if (err) throw err;
        store.settings = s;
        return actionHotkeys();
      }
      case "set_hotkey": {
        const hk = String(args.hotkey || "").trim();
        if (!hk) throw "框选截屏热键不能清空";
        const s = clone(store.settings);
        s.shortcuts.overlay = hk;
        const err = validate(s);
        if (err) throw err;
        store.settings = s;
        return { hotkey: hk, registered: true, message: "框选截屏热键已注册" };
      }
      case "list_assets": sortAssets(); return clone(store.assets);
      case "save_asset": {
        const n = ++store.assetsSeq;
        const rec2 = {
          id: "s" + n, path: args.path, thumb: args.thumb || args.path, createdAt: new Date(Date.now() + n * 1000).toISOString(),
          width: args.width || 0, height: args.height || 0, bytes: 1000 + n * 17,
          pinned: false, source: args.source || "shot", meta: args.meta || "{}",
        };
        store.assets.push(rec2);
        return clone(rec2);
      }
      case "set_asset_pinned": {
        const a = store.assets.find((x) => x.id === args.id);
        if (a) a.pinned = !!args.pinned;
        return { ok: true, message: args.pinned ? "已置顶" : "已取消置顶" };
      }
      case "delete_assets": {
        const ids = args.ids || [];
        store.assets = store.assets.filter((x) => !ids.includes(x.id));
        return { ok: true, message: "已删除 " + ids.length + " 张历史截图" };
      }
      case "clear_assets": store.assets = []; return { ok: true, message: "已清空全部历史截图" };
      case "save_asset_as": return String(args.dest || "") + "_copy.png";
      case "import_asset": {
        const n = ++store.assetsSeq;
        const rec2 = {
          id: "imp" + n, path: "C:/mock/captures/import_" + n + ".png", thumb: "", createdAt: new Date(Date.now() + 999000 + n * 1000).toISOString(),
          width: 640, height: 360, bytes: 20480, pinned: false, source: "import", meta: "{}",
        };
        store.assets.push(rec2);
        return clone(rec2);
      }
      case "pick_image_files": return ["C:/mock/import_pic.png"];
      case "pick_save_path": return "C:/mock/saved_copy.png";
      case "read_image_base64": return imgFor(String(args.path || ""));
      case "save_canvas_png": return "C:/mock/captures/shot_" + (++store.shotSeq) + ".png";
      case "add_batch_item": store.batch.push(clone(args)); return null;
      case "list_batch": return clone(store.batch);
      case "copy_image_to_clipboard": return "截图已复制到剪贴板";
      case "show_tray": return "批次托盘已显示";
      case "hide_tray": return null;
      case "show_main_window": return null;
      case "open_folder": return "已打开文件夹：" + (args.path || "");
      case "get_autostart": return false;
      case "set_autostart": return "已开启开机自启";
      case "check_gif_env": return { ffmpegOk: true, ffmpegPath: "C:/mock/ffmpeg.exe", message: "内置 ffmpeg 就绪（mock）" };
      case "start_gif_recording": {
        const p = args.params || {};
        return { path: "C:/mock/captures/gif_" + (++store.shotSeq) + ".gif", dataUrl: pngData(480, 270, "#cfe3ff"), width: 480, height: 270, bytes: 204800, fps: p.fps || 10, durationSec: p.durationSec || 5 };
      }
      case "check_whisper": return store.whisperReady ? { ready: true, whisperBinOk: true, modelOk: true, message: "whisper 就绪（mock）" } : { ready: false, whisperBinOk: false, modelOk: false, message: "未配置 whisper（mock）" };
      case "transcribe_audio": return { transcript: "这是测试转写内容", segments: [{ start: 0, end: 1.2, text: "这是测试转写内容" }], model: "C:/mock/models/ggml-base.bin" };
      case "list_marks": return [];
      case "get_asr_config": return { engine: "local", secretId: "", hasSecretKey: true, region: "ap-guangzhou", engineType: "16k_zh" };
      case "set_asr_config": return { engine: args.engine || "local", secretId: args.secretId || "", hasSecretKey: true, region: args.region || "ap-guangzhou", engineType: args.engineType || "16k_zh" };
      case "check_recording_env": return { ffmpegOk: true, ffmpegPath: "C:/mock/ffmpeg.exe", systemAudioAvailable: true, message: "ffmpeg 就绪（mock）" };
      case "audio_input_level": return { mic: 0.05, system: 0.12 };
      case "start_audio_recording": {
        const mic = args.mic !== false, sys = args.systemAudio !== false;
        if (!mic && !sys) throw "至少打开一个声音来源（打开麦克风或打开系统声音）";
        store.audioActive = { mic, sys };
        return { id: "audio_t", dir: "C:/mock/rec/audio_t", startedAtMs: Date.now(), micPath: mic ? "C:/mock/rec/audio_t/mic.wav" : null, systemAudioPath: sys ? "C:/mock/rec/audio_t/system.wav" : null, message: (mic && sys ? "麦克风 + 系统声音录制中" : mic ? "麦克风录制中" : "系统声音录制中") };
      }
      case "stop_audio_recording": {
        const a = store.audioActive || { mic: true, sys: true };
        store.audioActive = null;
        const desc = a.mic && a.sys ? "系统声音+麦克风" : a.mic ? "麦克风" : "系统声音";
        return { id: "audio_t", dir: "C:/mock/rec/audio_t", wavPath: "C:/mock/rec/audio_t/mix.wav", durationSec: 2.4, micPath: a.mic ? "C:/mock/rec/audio_t/mic.wav" : null, systemAudioPath: a.sys ? "C:/mock/rec/audio_t/system.wav" : null, message: "录音已保存（" + desc + "，2.4 秒）" };
      }
      case "start_recording": {
        const sys = args.systemAudio !== false, mic = args.mic !== false;
        if (!mic && !sys) throw "至少打开一个声音来源（打开麦克风或打开系统声音）";
        store.videoActive = { mic, sys };
        return { id: "rec_t", dir: "C:/mock/rec/rec_t", videoPath: "C:/mock/rec/rec_t/video.mp4", systemAudioPath: sys ? "C:/mock/rec/rec_t/system.wav" : null, micPath: mic ? "C:/mock/rec/rec_t/mic.wav" : null, startedAtMs: Date.now(), systemAudioMessage: sys ? "系统声音录制中" : "按开关不录系统声音", micMessage: mic ? "麦克风录制中" : "按开关不录麦克风" };
      }
      case "stop_recording": {
        const a = store.videoActive || { mic: true, sys: true };
        store.videoActive = null;
        const desc = a.mic && a.sys ? "系统声音+麦克风" : a.mic ? "麦克风" : "系统声音";
        return { id: "rec_t", dir: "C:/mock/rec/rec_t", videoPath: "C:/mock/rec/rec_t/video.mp4", systemAudioPath: a.sys ? "C:/mock/rec/rec_t/system.wav" : null, micPath: a.mic ? "C:/mock/rec/rec_t/mic.wav" : null, durationSec: 3.2, videoBytes: 123456, message: "录屏已保存：3.2s，音轨（" + desc + "）已合入视频" };
      }
      case "capture_full_base64": return pngData(800, 450, "#e8eef7");
      case "capture_full": return { path: "C:/mock/captures/long_" + (++store.longSeq) + ".png", width: 800, height: 450, monitorIndex: 0 };
      case "stitch_files": {
        const paths = args.paths || [];
        return { dataUrl: pngData(400, 1200, "#dfe8f5"), savedPath: "", width: 400, height: 1200, screens: paths.length, overlaps: [60], direction: args.direction || "vertical", seams: [{ index: 0, pos: 540, overlap: 60, autoOverlap: 60, suspect: false }], gaps: [] };
      }
      case "open_countdown": return null;
      case "cancel_countdown": return null;
      case "trigger_flash": return null;
      case "close_flash": return null;
      case "open_overlay": return null;
      case "close_overlay": return null;
      case "overlay_payload": {
        return { dataUrl: pngData(800, 450, "#e8eef7"), width: 800, height: 450, scaleFactor: 1, monitorX: 0, monitorY: 0, mode: qs.get("ovmode") || "" };
      }
      case "crop_frozen": return pngData(Math.max(1, args.width || 1), Math.max(1, args.height || 1), "#cfe3ff");
      case "capture_region_preset": {
        const p = store.settings.regionPresets.find((x) => x.id === args.id);
        const payload = { id: args.id, name: p ? p.name : args.id, dataUrl: pngData(300, 180, "#d9e6f7"), width: 300, height: 180 };
        setTimeout(() => emit("region-captured", payload), 10);
        return payload;
      }
      case "ocr_image_base64": {
        const eng = args.engine || "win";
        const cloudNote = eng === "cloud" || eng === "auto" ? "腾讯云 OCR 不可用（mock），已自动改用本机 Windows OCR" : "";
        return { fullText: "Hello World\nSecond Line", blocks: [{ text: "Hello World", x: 0, y: 0, w: 10, h: 10 }, { text: "Second Line", x: 0, y: 12, w: 10, h: 10 }], engine: eng === "win" ? "windows-ocr" : "tencent-ocr", width: 300, height: 120, note: cloudNote };
      }
      case "list_custom_stickers": return clone(store.customStickers);
      case "import_sticker": {
        const n = ++store.stickerSeq;
        const rec2 = { id: "st" + n, name: args.name || "贴纸", category: args.category || "自定义", path: "C:/mock/stickers/st" + n + ".png", width: 64, height: 64, createdAt: new Date().toISOString() };
        store.customStickers.push(rec2);
        return clone(rec2);
      }
      case "delete_sticker": {
        store.customStickers = store.customStickers.filter((x) => x.id !== args.id);
        return "已删除贴纸";
      }
      default:
        unknown.push(cmd);
        return undefined;
    }
  }

  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label }, currentWebview: { label } },
    invoke,
    transformCallback: registerCallback,
    unregisterCallback,
    runCallback,
    callbacks: cbs,
    convertFileSrc: (p) => p,
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: (event, id) => unregisterCallback(id) };

  window.__mock = {
    calls, unknown, store, emit, png: pngData,
    callsOf(cmd) { return calls.filter((c) => c.cmd === cmd); },
    lastCall(cmd) { const arr = calls.filter((c) => c.cmd === cmd); return arr.length ? arr[arr.length - 1] : null; },
    resetCalls() { calls.length = 0; },
  };

  window.__t = {
    q(sel, i) { return document.querySelectorAll(sel)[i || 0] || null; },
    qa(sel) { return Array.from(document.querySelectorAll(sel)); },
    click(sel, i) { const e = this.q(sel, i); if (!e) throw new Error("no element " + sel); e.click(); return true; },
    clickText(sel, text) {
      const e = this.qa(sel).find((x) => (x.textContent || "").includes(text));
      if (!e) throw new Error("no " + sel + " with text " + text);
      e.click();
      return true;
    },
    setVal(sel, val, i) {
      const e = this.q(sel, i);
      if (!e) throw new Error("no " + sel + " #" + (i || 0));
      if (e.type === "checkbox") { if (e.checked !== !!val) e.click(); return true; }
      e.focus();
      e.value = String(val);
      e.dispatchEvent(new Event("input", { bubbles: true }));
      e.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    },
    key(k, opts) { window.dispatchEvent(new KeyboardEvent("keydown", Object.assign({ key: k, bubbles: true, cancelable: true }, opts || {}))); return true; },
    toast() { const t = document.querySelector(".toast"); return t ? t.textContent.trim() : ""; },
    notes() { return this.qa(".notes-card .note .note-text").map((e) => e.textContent.trim()); },
    sleep(ms) { return new Promise((r) => setTimeout(r, ms)); },
    dragSel(sel, sx, sy, ex, ey) {
      const c = this.q(sel);
      if (!c) throw new Error("no " + sel);
      const r = c.getBoundingClientRect();
      const mk = (t, x, y) => new MouseEvent(t, { bubbles: true, cancelable: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
      c.dispatchEvent(mk("mousedown", sx, sy));
      c.dispatchEvent(mk("mousemove", (sx + ex) / 2, (sy + ey) / 2));
      c.dispatchEvent(mk("mousemove", ex, ey));
      c.dispatchEvent(mk("mouseup", ex, ey));
      return true;
    },
    clickCanvas(x, y) {
      const c = this.q(".canvas-wrap canvas");
      if (!c) throw new Error("no canvas");
      const r = c.getBoundingClientRect();
      const mk = (t) => new MouseEvent(t, { bubbles: true, cancelable: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
      c.dispatchEvent(mk("mousedown"));
      c.dispatchEvent(mk("mouseup"));
      return true;
    },
  };
})();
`;

class CDP {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    ws.onmessage = (ev) => {
      const m = JSON.parse(ev.data);
      if (m.id && this.pending.has(m.id)) {
        const p = this.pending.get(m.id);
        this.pending.delete(m.id);
        if (m.error) p.reject(new Error(m.error.message || JSON.stringify(m.error)));
        else p.resolve(m.result);
      }
    };
  }
  static async connect(url) {
    const ws = new WebSocket(url);
    await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error("ws connect failed")); });
    return new CDP(ws);
  }
  send(method, params = {}, sessionId) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      const msg = { id, method, params };
      if (sessionId) msg.sessionId = sessionId;
      this.ws.send(JSON.stringify(msg));
    });
  }
}

const results = [];
function check(name, cond, detail = "") {
  const ok = !!cond;
  results.push({ name, ok, detail: String(detail).slice(0, 400) });
  console.log((ok ? "PASS " : "FAIL ") + name + (ok ? "" : " :: " + String(detail).slice(0, 400)));
}

async function run() {
  fs.mkdirSync(OUT_DIR, { recursive: true });
  const server = spawn("python", ["-m", "http.server", String(PORT), "--bind", "127.0.0.1", "--directory", SITE], { stdio: "ignore" });
  const userDir = fs.mkdtempSync(path.join(os.tmpdir(), "edge_v060_"));
  const edge = spawn(EDGE, [
    "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check",
    "--remote-debugging-port=" + CDP_PORT, "--user-data-dir=" + userDir, "--window-size=1440,900", "about:blank",
  ], { stdio: "ignore" });
  let browser;
  try {
    let info = null;
    for (let i = 0; i < 40; i++) {
      try {
        const r = await fetch("http://127.0.0.1:" + CDP_PORT + "/json/version");
        info = await r.json();
        if (info && info.webSocketDebuggerUrl) break;
      } catch { /* retry */ }
      await sleep(300);
    }
    if (!info) throw new Error("无法连接 Edge CDP");
    browser = await CDP.connect(info.webSocketDebuggerUrl);

    async function newPage(url) {
      const { targetId } = await browser.send("Target.createTarget", { url: "about:blank" });
      const { sessionId } = await browser.send("Target.attachToTarget", { targetId, flatten: true });
      const page = { sessionId, targetId };
      page.send = (method, params = {}) => browser.send(method, params, sessionId);
      await page.send("Page.enable");
      await page.send("Runtime.enable");
      await page.send("Page.addScriptToEvaluateOnNewDocument", { source: MOCK_JS });
      await page.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
      await page.send("Page.navigate", { url });
      await sleep(1400);
      return page;
    }
    async function ev(page, code) {
      const r = await page.send("Runtime.evaluate", { expression: "(async () => { " + code + " })()", awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) {
        const d = (r.exceptionDetails.exception && r.exceptionDetails.exception.description) || JSON.stringify(r.exceptionDetails);
        throw new Error("EVAL: " + d);
      }
      return r.result ? r.result.value : undefined;
    }
    async function shot(page, file) {
      try {
        const r = await page.send("Page.captureScreenshot", { format: "png" });
        fs.writeFileSync(path.join(OUT_DIR, file), Buffer.from(r.data, "base64"));
      } catch (e) { console.log("screenshot failed", file, e.message); }
    }
    const BASE = "http://127.0.0.1:" + PORT + "/?win=";
  // ============================================================
  // 场景 V：录音转写「打开麦克风 / 打开系统声音」开关 + 双路录音/录屏
  // ============================================================
  console.log("\n=== 场景 V：录音转写声音开关与双路录音/录屏 ===");
  const main = await newPage(BASE + "main");
  try {
    await main.send("Emulation.setDeviceMetricsOverride", { width: 1260, height: 820, deviceScaleFactor: 1, mobile: false });
    for (let i = 0; i < 24; i++) {
      if (await ev(main, `return document.querySelectorAll(".nav-item").length >= 4;`)) break;
      await sleep(250);
    }
    await ev(main, `window.dispatchEvent(new Event("resize")); __t.clickText(".nav-item", "录音转写"); return 1;`);
    await sleep(450);

    const v0 = await ev(main, `
      const bar = __t.q(".src-bar");
      const btns = __t.qa(".src-toggle");
      return {
        hasBar: !!bar,
        texts: btns.map((b) => b.textContent.replace(/\\s+/g, "")),
        on: btns.map((b) => b.classList.contains("on")),
        aria: btns.map((b) => b.getAttribute("aria-pressed")),
        tip: __t.q(".src-tip") ? __t.q(".src-tip").textContent.trim() : "",
      };
    `);
    check("V1 录音转写页有「打开麦克风」「打开系统声音」两个开关，默认都开",
      v0.hasBar && v0.texts.length === 2
      && v0.texts[0].includes("打开麦克风") && v0.texts[0].includes("已开")
      && v0.texts[1].includes("打开系统声音") && v0.texts[1].includes("已开")
      && v0.on.join(",") === "true,true" && v0.aria.join(",") === "true,true"
      && v0.tip.includes("两路都录"),
      JSON.stringify(v0));
    await shot(main, "11-录音转写声音开关.png");

    const v2 = await ev(main, `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const btns = __t.qa(".src-toggle");
      btns[0].click(); await sleep(140);
      const afterMic = {
        on: btns.map((b) => b.classList.contains("on")),
        tip: __t.q(".src-tip").textContent.trim(),
        ls: localStorage.getItem("annot.recMic"),
        toast: __t.toast(),
      };
      btns[1].click(); await sleep(140);
      const bothOff = { on: btns.map((b) => b.classList.contains("on")), tip: __t.q(".src-tip").textContent.trim() };
      window.__mock.resetCalls();
      __t.clickText(".view[aria-label='录音转写'] .voice-actions button", "开始录音");
      await sleep(260);
      const blocked = { toast: __t.toast(), calls: window.__mock.callsOf("start_audio_recording").length, chip: __t.q(".view[aria-label='录音转写'] .card .chip").textContent.trim() };
      // 恢复两个都开
      btns[1].click(); await sleep(80);
      btns[0].click(); await sleep(80);
      // 点开关切换后本机记忆恢复
      return { afterMic, bothOff, blocked, backOn: btns.map((b) => b.classList.contains("on")), lsSys: localStorage.getItem("annot.recSys") };
    `);
    check("V2 关掉麦克风：开关变灰、提示只录系统声音、记忆到本机",
      v2.afterMic.on.join(",") === "false,true" && v2.afterMic.tip === "只录系统声音"
      && v2.afterMic.ls === "0" && v2.afterMic.toast.includes("已关闭麦克风"),
      JSON.stringify(v2.afterMic));
    check("V3 两个开关都关：点「开始录音」被拦下并提示，未调用后端",
      v2.bothOff.tip === "至少打开一个声音来源" && v2.blocked.toast.includes("至少打开一个声音来源")
      && v2.blocked.calls === 0 && v2.blocked.chip === "待机",
      JSON.stringify(v2.blocked));
    check("V4 重新打开两个开关：恢复双开且本机记住",
      v2.backOn.join(",") === "true,true" && v2.lsSys === "1",
      JSON.stringify({ backOn: v2.backOn, lsSys: v2.lsSys }));

    // 双开录音：开始 → 轮询电平 → 停止并转写
    const v5 = await ev(main, `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      window.__mock.store.whisperReady = true;
      window.__mock.resetCalls();
      __t.clickText(".view[aria-label='录音转写'] .voice-actions button", "开始录音");
      await sleep(420);
      const startCall = window.__mock.lastCall("start_audio_recording");
      const during = {
        chip: __t.q(".view[aria-label='录音转写'] .card .chip").textContent.trim(),
        meta: __t.q(".view[aria-label='录音转写'] .voice-meta").textContent.trim(),
        levelCalls: window.__mock.callsOf("audio_input_level").length,
        waveMax: Math.max(...__t.qa(".view[aria-label='录音转写'] .wave i").map((i) => parseInt(i.style.height, 10) || 0)),
        stopBtn: __t.qa(".view[aria-label='录音转写'] .voice-actions button").map((b) => b.textContent.trim()),
      };
      __t.clickText(".view[aria-label='录音转写'] .voice-actions button", "停止并转写");
      await sleep(480);
      const stopCall = window.__mock.lastCall("stop_audio_recording");
      const transCall = window.__mock.lastCall("transcribe_audio");
      const after = {
        chip: __t.q(".view[aria-label='录音转写'] .card .chip").textContent.trim(),
        meta: __t.q(".view[aria-label='录音转写'] .voice-meta").textContent.trim(),
        segText: __t.qa(".view[aria-label='录音转写'] .seg-row .seg-x").map((e) => e.textContent.trim()),
        startArgs: startCall ? startCall.args : null,
        stopCalled: !!stopCall,
        transAudio: transCall ? transCall.args.audio : null,
      };
      return { during, after };
    `);
    check("V5 双开录音：后端收到 mic=true、systemAudio=true，进入录音中且电平在刷波形",
      v5.after.startArgs && v5.after.startArgs.mic === true && v5.after.startArgs.systemAudio === true
      && v5.during.chip.startsWith("录音中") && v5.during.meta.includes("麦克风 + 系统声音录制中")
      && v5.during.levelCalls >= 1 && v5.during.waveMax > 4
      && v5.during.stopBtn.some((t) => t.includes("停止并转写")),
      JSON.stringify(v5));
    check("V6 停止录音：调用停止接口，混音 WAV 交给 whisper 转写并显示分段",
      v5.after.stopCalled && v5.after.transAudio === "C:/mock/rec/audio_t/mix.wav"
      && v5.after.segText.join("|").includes("这是测试转写内容")
      && v5.after.meta.includes("转写完成") && v5.after.chip === "待机",
      JSON.stringify(v5.after));

    // 只开麦克风录音
    const v7 = await ev(main, `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const btns = __t.qa(".src-toggle");
      btns[1].click(); await sleep(100); // 关系统声音
      window.__mock.resetCalls();
      __t.clickText(".view[aria-label='录音转写'] .voice-actions button", "开始录音");
      await sleep(260);
      const c = window.__mock.lastCall("start_audio_recording");
      const msg = __t.q(".view[aria-label='录音转写'] .voice-meta").textContent.trim();
      __t.clickText(".view[aria-label='录音转写'] .voice-actions button", "停止并转写");
      await sleep(360);
      btns[1].click(); await sleep(100); // 恢复系统声音
      return { args: c ? c.args : null, msg, on: btns.map((b) => b.classList.contains("on")) };
    `);
    check("V7 只开麦克风录音：后端收到 mic=true、systemAudio=false，提示只录麦克风",
      v7.args && v7.args.mic === true && v7.args.systemAudio === false
      && v7.msg.includes("麦克风录制中") && !v7.msg.includes("系统声音")
      && v7.on.join(",") === "true,true",
      JSON.stringify(v7));

    // 录屏双开
    const v8 = await ev(main, `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      window.__mock.resetCalls();
      __t.clickText(".view[aria-label='录音转写'] .head-actions button", "开始录屏");
      await sleep(450);
      const startCall = window.__mock.lastCall("start_recording");
      const recBtn = __t.qa(".view[aria-label='录音转写'] .head-actions button").map((b) => b.textContent.trim());
      const msg = __t.q(".view[aria-label='录音转写'] .card .field-note").textContent.trim();
      __t.clickText(".view[aria-label='录音转写'] .head-actions button", "停止录屏");
      await sleep(500);
      const stopCall = window.__mock.lastCall("stop_recording");
      const info = __t.q(".rv-info") ? __t.q(".rv-info").textContent.replace(/\\s+/g, " ").trim() : "";
      return { args: startCall ? startCall.args : null, recBtn, msg, info, stopCalled: !!stopCall };
    `);
    check("V8 双开录屏：后端收到 systemAudio=true、mic=true，按钮变停止录屏；点停止调用 stop_recording",
      v8.args && v8.args.systemAudio === true && v8.args.mic === true && v8.args.fps === 12
      && v8.recBtn.some((t) => t.includes("停止录屏"))
      && v8.msg.includes("系统声音录制中") && v8.msg.includes("麦克风录制中")
      && v8.stopCalled,
      JSON.stringify({ args: v8.args, recBtn: v8.recBtn, msg: v8.msg, stopCalled: v8.stopCalled }));
    check("V9 录屏结束：结果区显示系统声轨与麦克风轨，提示已合入视频",
      v8.info.includes("system.wav") && v8.info.includes("mic.wav") && v8.info.includes("已合入视频"),
      v8.info);
    await shot(main, "12-录屏双轨完成.png");

    // 录屏只开系统声音
    const v10 = await ev(main, `
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const btns = __t.qa(".src-toggle");
      btns[0].click(); await sleep(100); // 关麦克风
      window.__mock.resetCalls();
      __t.clickText(".view[aria-label='录音转写'] .head-actions button", "开始录屏");
      await sleep(420);
      const c = window.__mock.lastCall("start_recording");
      const msg = __t.q(".view[aria-label='录音转写'] .card .field-note").textContent.trim();
      __t.clickText(".view[aria-label='录音转写'] .head-actions button", "停止录屏");
      await sleep(500);
      btns[0].click(); await sleep(100); // 恢复麦克风
      return { args: c ? c.args : null, msg, on: btns.map((b) => b.classList.contains("on")) };
    `);
    check("V10 只开系统声音录屏：后端收到 systemAudio=true、mic=false，提示按开关不录麦克风",
      v10.args && v10.args.systemAudio === true && v10.args.mic === false
      && v10.msg.includes("系统声音录制中") && v10.msg.includes("按开关不录麦克风")
      && v10.on.join(",") === "true,true",
      JSON.stringify(v10));
  } catch (e) {
    check("V 场景无异常", false, e.message);
  }

  try { await main.send("Page.navigate", { url: "about:blank" }); } catch { /* ignore */ }
  } finally {
    try { edge.kill(); } catch { /* ignore */ }
    try { server.kill(); } catch { /* ignore */ }
    try { fs.rmSync(userDir, { recursive: true, force: true }); } catch { /* ignore */ }
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok);
  console.log("\n================ 录音转写声音开关回归结果 ================");
  console.log(`TOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}`);
  if (failed.length) {
    console.log("失败项：");
    for (const f of failed) console.log(" - " + f.name + " :: " + f.detail);
  }
  fs.writeFileSync(path.join(ROOT, "cdp-report-voice.txt"), results.map((r) => (r.ok ? "PASS " : "FAIL ") + r.name + (r.ok ? "" : " :: " + r.detail)).join("\n") + `\n\nTOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}\n`);
  process.exit(failed.length ? 1 : 0);
}

run().catch((e) => {
  console.error("HARNESS ERROR:", e);
  process.exit(2);
});
