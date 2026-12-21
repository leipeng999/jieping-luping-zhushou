// v0.6.0 交互回归：真实 dist（Vue）+ 无头 Edge CDP + 模拟 Tauri IPC/事件
// 用法：node regress_v060.mjs
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const ROOT = "F:/annotator_target/ui_v060";
const SITE = path.join(ROOT, "site");
const OUT_DIR = "F:/新建文件夹 (2)/新建文件夹/2026-12-19-12-01-05/截屏标注工具/docs/验收截图-增量修复";
const PORT = 8766;
const CDP_PORT = 9334;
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
      case "drag_out_batch": return new Promise((resolve) => { window.__dragResolve = () => resolve("已拖出 " + ((args.ids && args.ids.length) ? 1 : store.batch.length) + " 个文件"); });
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
  // 场景 T：批次托盘 340×300 布局 / 拖拽提示 / 预览按钮
  // ============================================================
  console.log("\n=== 场景 T：托盘面板（340×300）===");
  const tray = await newPage(BASE + "tray");
  try {
    await tray.send("Emulation.setDeviceMetricsOverride", { width: 340, height: 300, deviceScaleFactor: 1, mobile: false });
    await sleep(250);
    await ev(tray, `
      __mock.store.batch = [
        { id: "b1", path: "C:/mock/batch/a.png", thumb: "C:/mock/batch/a_thumb.png", kind: "image", createdAt: "2026-12-20T10:01:00", width: 1920, height: 1080 },
        { id: "b2", path: "C:/mock/batch/b.png", thumb: "C:/mock/batch/b_thumb.png", kind: "image", createdAt: "2026-12-20T10:02:00", width: 800, height: 450 },
      ];
      __mock.emit("batch-changed");
      return 1;
    `);
    await sleep(500);

    const t0 = await ev(tray, `
      const hint = __t.q(".hint");
      const foot = __t.q(".foot");
      const btns = __t.qa(".foot-btns button");
      const trayEl = __t.q(".tray");
      const cards = __t.qa(".card");
      return {
        vw: innerWidth, vh: innerHeight,
        trayW: trayEl.clientWidth, trayH: trayEl.clientHeight,
        hintText: hint.textContent.trim(),
        hintClipped: hint.scrollWidth > hint.clientWidth + 1,
        hintW: Math.round(hint.getBoundingClientRect().width),
        hintH: Math.round(hint.getBoundingClientRect().height),
        btns: btns.map((b) => { const r = b.getBoundingClientRect(); return { t: b.textContent.trim(), w: Math.round(r.width), h: Math.round(r.height), sw: b.scrollWidth, cw: b.clientWidth }; }),
        footH: Math.round(foot.getBoundingClientRect().height),
        cardCount: cards.length,
        docOverX: document.documentElement.scrollWidth > innerWidth,
        badge: __t.q(".drag-dot") ? __t.q(".drag-dot").textContent.trim() : "",
      };
    `);
    check("T1 340×300 托盘底部提示完整显示不截断（单行、无省略号）", t0.hintText === "点图预览 · 右键删除 · 按住「拖」拖出" && t0.hintClipped === false && t0.hintH <= 16, JSON.stringify(t0));
    check("T2 「拖出整批」「清空」单行显示（不换行、不裁字）", t0.btns.length === 2 && t0.btns[0].t === "拖出整批" && t0.btns[1].t === "清空" && t0.btns.every((b) => b.h <= 24 && b.sw <= b.cw + 1) && t0.footH <= 26, JSON.stringify(t0.btns));
    check("T3 托盘两卡缩略图与「拖」徽标正常显示，无横向溢出", t0.cardCount === 2 && t0.badge === "拖" && t0.trayW === 340 && t0.trayH === 300 && t0.docOverX === false, JSON.stringify(t0));
    await shot(tray, "08-托盘面板修复.png");

    // 按住卡片「拖」徽标：进入拖拽 → 提示常驻；拖拽未结束重复按下不重复触发
    await ev(tray, `
      const badge = __t.q(".card .drag-dot");
      badge.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, buttons: 1 }));
      return 1;
    `);
    await sleep(150);
    const t1 = await ev(tray, `
      const m = __t.q(".msg");
      return {
        msg: m.textContent, on: m.classList.contains("on"), op: getComputedStyle(m).opacity,
        calls: __mock.callsOf("drag_out_batch").length, args: __mock.lastCall("drag_out_batch") ? __mock.lastCall("drag_out_batch").args : null,
        mh: Math.round(m.getBoundingClientRect().height), clippedX: m.scrollWidth > m.clientWidth + 1, clippedY: m.scrollHeight > m.clientHeight + 1,
      };
    `);
    check("T4 按住卡片「拖」→ 调用 drag_out_batch（只带该张 id）并显示单行完整提示", t1.calls === 1 && t1.args && Array.isArray(t1.args.ids) && t1.args.ids.length === 1 && t1.args.ids[0] === "b2" && t1.msg === "拖到资源管理器或聊天窗口后松手（Esc 取消）…" && t1.on && parseFloat(t1.op) > 0.9 && t1.clippedX === false && t1.clippedY === false, JSON.stringify(t1));
    await shot(tray, "09-托盘拖拽中提示.png");

    // 拖拽未结束时再次按下：不并发启动第二次拖放
    await ev(tray, `
      __t.q(".card .drag-dot").dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, buttons: 1 }));
      return 1;
    `);
    await sleep(120);
    // 旧逻辑 2.4s 会自动清掉提示；等 2.7s 验证拖拽提示仍在
    await sleep(2700);
    const t2 = await ev(tray, `
      const m = __t.q(".msg");
      return { calls: __mock.callsOf("drag_out_batch").length, msg: m.textContent, on: m.classList.contains("on") };
    `);
    check("T5 拖拽中重复按住不并发触发；超过 2.4 秒提示仍常驻", t2.calls === 1 && t2.on && t2.msg === "拖到资源管理器或聊天窗口后松手（Esc 取消）…", JSON.stringify(t2));

    // 拖拽结束（模拟松手落地）→ 显示结果，解除忙锁
    await ev(tray, `if (window.__dragResolve) window.__dragResolve(); return 1;`);
    await sleep(250);
    const t3 = await ev(tray, `
      const m = __t.q(".msg");
      __t.q(".card .drag-dot").dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, buttons: 1 }));
      await new Promise((r) => setTimeout(r, 150));
      if (window.__dragResolve) window.__dragResolve();
      await new Promise((r) => setTimeout(r, 200));
      return { afterResolve: m.textContent, calls: __mock.callsOf("drag_out_batch").length, lastIds: __mock.lastCall("drag_out_batch").args.ids };
    `);
    check("T6 拖拽结束提示「已拖出 1 个文件」，并可立刻再次拖动", t3.calls === 2 && t3.lastIds && t3.lastIds[0] === "b2" && t3.afterResolve.includes("已拖出 1 个文件"), JSON.stringify(t3));

    // 预览模式按钮排布
    await ev(tray, `__t.click(".card"); return 1;`);
    await sleep(350);
    const t4 = await ev(tray, `
      const acts = __t.q(".acts");
      const btns = __t.qa(".acts button");
      const pri = __t.q(".acts .pri");
      const trayEl = __t.q(".tray");
      const rows = new Set(btns.map((b) => Math.round(b.getBoundingClientRect().top / 6)));
      return {
        texts: btns.map((b) => b.textContent.trim()),
        wrap: btns.filter((b) => { const r = b.getBoundingClientRect(); return r.height > 26 || b.scrollWidth > b.clientWidth + 1; }).map((b) => b.textContent.trim()),
        priColor: getComputedStyle(pri).color,
        overflowRight: Math.max(...btns.map((b) => b.getBoundingClientRect().right)) > trayEl.getBoundingClientRect().right + 0.5,
        rows: rows.size, hasPreview: !!__t.q(".pv"),
      };
    `);
    check("T7 预览模式 5 个按钮不裁字、不超出托盘右边界，「拖出此图」保持白字", t4.hasPreview && t4.texts.join("/") === "拖出此图/复制图片/定位文件/删除这张/返回" && t4.wrap.length === 0 && t4.overflowRight === false && t4.priColor === "rgb(255, 255, 255)" && t4.rows <= 2, JSON.stringify(t4));
    await shot(tray, "10-托盘预览模式.png");
  } catch (e) {
    check("T 场景无异常", false, e.message);
  }

  try { await tray.send("Page.navigate", { url: "about:blank" }); } catch { /* ignore */ }
  } finally {
    try { edge.kill(); } catch { /* ignore */ }
    try { server.kill(); } catch { /* ignore */ }
    try { fs.rmSync(userDir, { recursive: true, force: true }); } catch { /* ignore */ }
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok);
  console.log("\n================ 托盘面板回归结果 ================");
  console.log(`TOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}`);
  if (failed.length) {
    console.log("失败项：");
    for (const f of failed) console.log(" - " + f.name + " :: " + f.detail);
  }
  fs.writeFileSync(path.join(ROOT, "cdp-report-tray.txt"), results.map((r) => (r.ok ? "PASS " : "FAIL ") + r.name + (r.ok ? "" : " :: " + r.detail)).join("\n") + `\n\nTOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}\n`);
  process.exit(failed.length ? 1 : 0);
}

run().catch((e) => {
  console.error("HARNESS ERROR:", e);
  process.exit(2);
});
