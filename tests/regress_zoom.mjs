// v0.6.0 交互回归：真实 dist（Vue）+ 无头 Edge CDP + 模拟 Tauri IPC/事件
// 用法：node regress_v060.mjs
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const ROOT = "F:/annotator_target/ui_v060";
const SITE = path.join(ROOT, "site");
const OUT_DIR = "F:/新建文件夹 (2)/新建文件夹/2026-12-19-12-01-05/截屏标注工具/docs/验收截图-增量修复";
const PORT = 8765;
const CDP_PORT = 9333;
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
      case "check_whisper": return { ready: false, whisperBinOk: false, modelOk: false, message: "未配置 whisper（mock）" };
      case "get_asr_config": return { engine: "local", secretId: "", hasSecretKey: true, region: "ap-guangzhou", engineType: "16k_zh" };
      case "set_asr_config": return { engine: args.engine || "local", secretId: args.secretId || "", hasSecretKey: true, region: args.region || "ap-guangzhou", engineType: args.engineType || "16k_zh" };
      case "check_recording_env": return { ffmpegOk: true, ffmpegPath: "C:/mock/ffmpeg.exe", systemAudioAvailable: true, message: "ffmpeg 就绪（mock）" };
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
    // 场景 Z：主画布滚轮缩放 / 缩放条 / 中键平移 / 缩放后坐标映射
    // ============================================================
    console.log("\n=== 场景 Z：主画布缩放 ===");
    const main = await newPage(BASE + "main");
    try {
      await main.send("Emulation.setDeviceMetricsOverride", { width: 1260, height: 760, deviceScaleFactor: 1, mobile: false });
      await ev(main, `window.dispatchEvent(new Event("resize")); return 1;`);
      await sleep(300);
      await ev(main, `__t.clickText(".view[aria-label='截屏批注'] .head-actions .btn", "截取整屏"); return 1;`);
      await sleep(500);

      const z0 = await ev(main, `
        const c = __t.q(".canvas-wrap canvas");
        const sc = __t.q(".canvas-scroll");
        const cr = c.getBoundingClientRect();
        const zr = __t.q(".canvas-zoom");
        return {
          hasZoom: !!zr,
          btns: zr ? __t.qa(".canvas-zoom button").map((b) => b.textContent.trim()) : [],
          pct: __t.q(".canvas-zoom .cz-pct") ? __t.q(".canvas-zoom .cz-pct").textContent.trim() : "",
          fitOn: __t.q(".canvas-zoom .cz-fit") ? __t.q(".canvas-zoom .cz-fit").classList.contains("on") : false,
          cssW: cr.width, cssH: cr.height, natW: c.width, natH: c.height,
          inside: sc ? (cr.width <= sc.clientWidth + 1 && cr.height <= sc.clientHeight + 1) : false,
          scroll: sc ? [sc.clientWidth, sc.clientHeight, sc.scrollWidth, sc.scrollHeight] : null,
        };
      `);
      const z0ExpectedPct = Math.round((z0.cssW / z0.natW) * 100) + "%";
      check("Z1 主画布有缩放条（− / 百分比 / + / 适应），初始适应窗口且整幅在视口内",
        z0.hasZoom && z0.btns.join("|") === "−|" + z0.pct + "|+|适应" && z0.fitOn && z0.inside && z0.natW === 800 && z0.natH === 450 && z0.pct === z0ExpectedPct && z0.cssW < 800 && z0.cssW > 0,
        JSON.stringify(z0));
      check("Z1b 默认缩放条命中 1260×760 小视口：适应后 < 100%", parseInt(z0.pct, 10) < 100 && parseInt(z0.pct, 10) > 30, z0.pct);

      // 滚轮放大：以画布内某点为锚点（连滚两格，让画布两轴都溢出后验证锚点保持）
      const z1 = await ev(main, `
        const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
        const sc = __t.q(".canvas-scroll"), c = __t.q(".canvas-wrap canvas");
        const cr0 = c.getBoundingClientRect();
        const s0 = cr0.width / c.width;
        const x = cr0.left + cr0.width * 0.35, y = cr0.top + cr0.height * 0.5;
        const wheel = () => sc.dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: x, clientY: y, deltaY: -100 }));
        wheel(); await sleep(170);
        const cr1 = c.getBoundingClientRect();
        const s1 = cr1.width / c.width;
        const nxA = (x - cr1.left) / s1, nyA = (y - cr1.top) / s1;
        wheel(); await sleep(220);
        const cr2 = c.getBoundingClientRect();
        const s2 = cr2.width / c.width;
        const nxB = (x - cr2.left) / s2, nyB = (y - cr2.top) / s2;
        return {
          pct: __t.q(".canvas-zoom .cz-pct").textContent.trim(), s0, s1, s2,
          nxA, nyA, nxB, nyB, w: cr2.width, h: cr2.height,
          fitOn: __t.q(".canvas-zoom .cz-fit").classList.contains("on"),
          overX: sc.scrollWidth > sc.clientWidth + 10, overY: sc.scrollHeight > sc.clientHeight + 10,
        };
      `);
      check("Z2 滚轮向上连滚两格放大画布（约 1.16² ≈ 1.35 倍），退出「适应」高亮",
        z1.s2 / z1.s0 > 1.3 && z1.s2 / z1.s0 < 1.42 && z1.fitOn === false && Math.abs(z1.w / z1.h - 800 / 450) < 0.02,
        JSON.stringify(z1));
      check("Z3 画布两轴溢出后，滚轮缩放以鼠标为锚点（光标下的画面点不动，误差 ≤ 2.5 像素）",
        z1.overX && z1.overY && Math.abs(z1.nxB - z1.nxA) <= 2.5 && Math.abs(z1.nyB - z1.nyA) <= 2.5,
        JSON.stringify({ overX: z1.overX, overY: z1.overY, nxA: z1.nxA, nxB: z1.nxB, nyA: z1.nyA, nyB: z1.nyB }));

      // 键盘 1 / + / - / 0、按钮 + / 百分比 / 适应、滚轮缩到最小钳制
      const z2 = await ev(main, `
        const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
        const pctEl = () => __t.q(".canvas-zoom .cz-pct").textContent.trim();
        const scale = () => __t.q(".canvas-wrap canvas").getBoundingClientRect().width / 800;
        const plusBtn = () => __t.qa(".canvas-zoom .cz-btn").find((b) => b.textContent.trim() === "+");
        const minusBtn = () => __t.qa(".canvas-zoom .cz-btn").find((b) => b.textContent.trim() === "−");
        const sc = __t.q(".canvas-scroll");
        __t.key("1"); await sleep(140);
        const at100 = { pct: pctEl(), scale: scale() };
        __t.key("+"); await sleep(140);
        const plus = { pct: pctEl(), scale: scale() };
        __t.key("-"); __t.key("-"); await sleep(160);
        const minus = { pct: pctEl(), scale: scale() };
        plusBtn().click(); await sleep(140);
        const btnPlus = { pct: pctEl(), scale: scale() };
        __t.key("0"); await sleep(160);
        const fit = { pct: pctEl(), fitOn: __t.q(".canvas-zoom .cz-fit").classList.contains("on"), scroll: [sc.scrollLeft, sc.scrollTop] };
        __t.q(".canvas-zoom .cz-pct").click(); await sleep(160);
        const viaPct = { pct: pctEl(), scale: scale() };
        for (let i = 0; i < 40; i++) sc.dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: 100, clientY: 200, deltaY: 200 }));
        await sleep(200);
        const min = { pct: pctEl(), fitOn: __t.q(".canvas-zoom .cz-fit").classList.contains("on"), minusDisabled: minusBtn().disabled };
        return { at100, plus, minus, btnPlus, fit, viaPct, min };
      `);
      check("Z4 键盘 1 = 100%（画布 800×450 显示 800px）", z2.at100.pct === "100%" && Math.abs(z2.at100.scale - 1) < 0.02, JSON.stringify(z2.at100));
      check("Z5 键盘 + / - 与按钮 + 生效（+ 到 125%，- 两次到 80%，按钮 + 回 100%）",
        z2.plus.pct === "125%" && Math.abs(z2.plus.scale - 1.25) < 0.02 && z2.minus.pct === "80%" && Math.abs(z2.minus.scale - 0.8) < 0.02 && z2.btnPlus.pct === "100%" && Math.abs(z2.btnPlus.scale - 1) < 0.02,
        JSON.stringify({ plus: z2.plus, minus: z2.minus, btnPlus: z2.btnPlus }));
      check("Z6 键盘 0 回到「适应」并清零滚动条", z2.fit.fitOn && z2.fit.scroll[0] === 0 && z2.fit.scroll[1] === 0 && z2.fit.pct === z0.pct, JSON.stringify(z2.fit));
      check("Z7 点百分比切到 100%；滚轮缩小到底钳制在「适应」不再缩小", z2.viaPct.pct === "100%" && z2.min.fitOn && z2.min.pct === z0.pct, JSON.stringify({ viaPct: z2.viaPct, min: z2.min }));

      // 放大后出现滚动范围；中键拖动平移
      const z3 = await ev(main, `
        const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
        __t.key("1"); await sleep(120);
        __t.key("+"); await sleep(140);
        const sc = __t.q(".canvas-scroll");
        const before = { cw: sc.clientWidth, ch: sc.clientHeight, sw: sc.scrollWidth, sh: sc.scrollHeight, sl: sc.scrollLeft, st: sc.scrollTop, pct: __t.q(".canvas-zoom .cz-pct").textContent.trim() };
        const r = sc.getBoundingClientRect();
        const sx = r.left + 70, sy = r.top + 70;
        sc.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 1, buttons: 4, clientX: sx, clientY: sy }));
        window.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, cancelable: true, button: 1, buttons: 4, clientX: sx - 80, clientY: sy - 90 }));
        window.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, button: 1, buttons: 0, clientX: sx - 80, clientY: sy - 90 }));
        await sleep(100);
        const after = { sl: sc.scrollLeft, st: sc.scrollTop };
        return { before, after, d: { sl: after.sl - before.sl, st: after.st - before.st } };
      `);
      check("Z8 放大到 125% 后横向/纵向都出现滚动范围（可滚动查看整图）",
        z3.before.sw > z3.before.cw + 10 && z3.before.sh > z3.before.ch + 10 && z3.before.pct === "125%",
        JSON.stringify(z3.before));
      check("Z9 按住鼠标中键拖动可平移画布（滚动位置随拖动方向移动）",
        z3.d.sl >= 40 && z3.d.st >= 40,
        JSON.stringify({ before: z3.before, after: z3.after, d: z3.d }));

      // 缩放 156% + 滚动偏移下：文字落点与再次点选命中一致（坐标映射正确）
      const z4 = await ev(main, `
        const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
        __t.q(".canvas-zoom .cz-pct").click(); await sleep(150);
        const plusBtn = __t.qa(".canvas-zoom .cz-btn").find((b) => b.textContent.trim() === "+");
        plusBtn.click(); await sleep(110);
        plusBtn.click(); await sleep(160);
        const sc = __t.q(".canvas-scroll");
        sc.scrollLeft = 140; sc.scrollTop = 90; await sleep(100);
        const c = __t.q(".canvas-wrap canvas");
        const cr = c.getBoundingClientRect();
        const sr = sc.getBoundingClientRect();
        const px = Math.round(sr.left + sr.width * 0.42);
        const py = Math.round(sr.top + sr.height * 0.58);
        const scale = cr.width / 800;
        window.__zp = { x: px, y: py, nx: (px - cr.left) / scale, ny: (py - cr.top) / scale, sl: sc.scrollLeft, st: sc.scrollTop, pct: __t.q(".canvas-zoom .cz-pct").textContent.trim() };
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='文字']");
        await sleep(80);
        c.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, buttons: 1, clientX: px, clientY: py }));
        c.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, button: 0, buttons: 0, clientX: px, clientY: py }));
        await sleep(260);
        __t.setVal(".modal[aria-label='添加文字标注'] input", "缩放定位");
        __t.clickText(".modal[aria-label='添加文字标注'] .modal-f button", "画到画布");
        await sleep(320);
        const zp = window.__zp;
        return { zp, notes: __t.notes(), modal: !!__t.q(".modal"), bar: !!__t.q(".style-bar") };
      `);
      check("Z10 放大 156% 且滚动偏移时，文字按点击位置落画布（坐标换算正确）",
        z4.notes.some((n) => n.includes("缩放定位")) && !z4.modal && Math.abs(z4.zp.sl - 140) < 2 && Math.abs(z4.zp.st - 90) < 2,
        JSON.stringify({ note: z4.notes.slice(-1), zp: z4.zp }));
      await shot(main, "07-主画布缩放.png");
      const z5 = await ev(main, `
        const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
        const c = __t.q(".canvas-wrap canvas");
        const p = window.__zp;
        const sc = __t.q(".canvas-scroll");
        const before = { sl: sc.scrollLeft, st: sc.scrollTop, toast: __t.toast() };
        c.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, buttons: 1, clientX: p.x, clientY: p.y }));
        c.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, button: 0, buttons: 0, clientX: p.x, clientY: p.y }));
        await sleep(220);
        const selected = { bar: !!__t.q(".style-bar"), scrollSame: sc.scrollLeft === before.sl && sc.scrollTop === before.st };
        __t.key("Delete"); await sleep(220);
        return { selected, toast: __t.toast(), notes: __t.notes() };
      `);
      check("Z11 同一视口点再点选能命中刚放的文字（缩放+滚动下命中测试一致）并删除",
        z5.selected.bar && z5.selected.scrollSame && z5.toast.includes("已删除选中对象") && z5.notes.some((n) => n.includes("删除文字")),
        JSON.stringify(z5));
    } catch (e) {
      check("Z 场景无异常", false, e.message);
    }

    try { await main.send("Page.navigate", { url: "about:blank" }); } catch { /* ignore */ }
  } finally {
    try { edge.kill(); } catch { /* ignore */ }
    try { server.kill(); } catch { /* ignore */ }
    try { fs.rmSync(userDir, { recursive: true, force: true }); } catch { /* ignore */ }
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok);
  console.log("\n================ 主画布缩放回归结果 ================");
  console.log(`TOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}`);
  if (failed.length) {
    console.log("失败项：");
    for (const f of failed) console.log(" - " + f.name + " :: " + f.detail);
  }
  fs.writeFileSync(path.join(ROOT, "cdp-report-zoom.txt"), results.map((r) => (r.ok ? "PASS " : "FAIL ") + r.name + (r.ok ? "" : " :: " + r.detail)).join("\n") + `\n\nTOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}\n`);
  process.exit(failed.length ? 1 : 0);
}

run().catch((e) => {
  console.error("HARNESS ERROR:", e);
  process.exit(2);
});
