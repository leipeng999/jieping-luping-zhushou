// v0.6.0 交互回归：真实 dist（Vue）+ 无头 Edge CDP + 模拟 Tauri IPC/事件
// 用法：node regress_v060.mjs
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const ROOT = "F:/annotator_target/ui_v060";
const SITE = path.join(ROOT, "site");
const OUT_DIR = "F:/新建文件夹 (2)/新建文件夹/2026-12-19-12-01-05/截屏标注工具/docs/验收截图-v0.6.0";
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
    // 场景 A：主窗 — 对象层 / 序号 / 贴纸 / 文字样式 / OCR 弹窗 / 保存
    // ============================================================
    console.log("\n=== 场景 A：主窗对象层与保存 ===");
    const main = await newPage(BASE + "main");
    try {
      const init = await ev(main, `
        const m = window.__mock;
        return {
          navs: __t.qa(".nav .nav-item").map((b) => b.textContent.trim()),
          hasCanvas: !!__t.q(".canvas-wrap canvas"),
          empty: !!__t.q(".canvas-empty"),
          settingsCalls: m.callsOf("get_settings").length,
          assetCalls: m.callsOf("list_assets").length,
          gifEnv: m.callsOf("check_gif_env").length,
        };
      `);
      check("A1 主窗 5 个导航（含 GIF 截图）", init.navs.length === 5 && init.navs.includes("GIF 截图"), JSON.stringify(init.navs));
      check("A2 初始空画布并读取设置/历史/ffmpeg 环境", init.hasCanvas === false && init.empty && init.settingsCalls > 0 && init.assetCalls > 0 && init.gifEnv > 0, JSON.stringify(init));

      // 截取整屏
      await ev(main, `__t.clickText(".view[aria-label='截屏批注'] .head-actions .btn", "截取整屏"); return 1;`);
      await sleep(500);
      const shotState = await ev(main, `
        const c = __t.q(".canvas-wrap canvas");
        return {
          w: c ? c.width : 0, h: c ? c.height : 0,
          tools: __t.qa(".view[aria-label='截屏批注'] .toolbar .tool").map((b) => b.getAttribute("aria-label")),
          toast: __t.toast(),
          capCall: __mock.lastCall("capture_full_base64") ? __mock.lastCall("capture_full_base64").args.monitor : "none",
        };
      `);
      check("A3 截取整屏进画布 800×450", shotState.w === 800 && shotState.h === 450, JSON.stringify(shotState));
      check("A4 工具栏 11 种工具（含序号/贴纸）", shotState.tools.length === 11 && shotState.tools.includes("序号") && shotState.tools.includes("贴纸"), JSON.stringify(shotState.tools));
      check("A5 抓屏显示器参数（cursor → -1）", shotState.capCall === -1, String(shotState.capCall));

      // 矩形标注
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='矩形']");
        return __t.dragSel(".canvas-wrap canvas", 40, 40, 160, 120);
      `);
      await sleep(200);
      const afterRect = await ev(main, `return { notes: __t.notes(), toast: __t.toast() };`);
      check("A6 矩形标注生成清单条目", afterRect.notes.includes("矩形标注一处"), JSON.stringify(afterRect.notes));

      // 序号：添加两个 → 删除第一个 → 重排 → 再添加应为 2
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='序号']");
        __t.clickCanvas(300, 100);
        return 1;
      `);
      await sleep(150);
      const seq1 = await ev(main, `return { toast: __t.toast(), notes: __t.notes() };`);
      check("A7 序号 1 放置成功", seq1.toast.includes("已添加序号 1") && seq1.notes.includes("序号 1"), JSON.stringify(seq1));
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='序号']");
        __t.clickCanvas(360, 100);
        return 1;
      `);
      await sleep(150);
      const seq2 = await ev(main, `return { toast: __t.toast(), notes: __t.notes() };`);
      check("A8 序号 2 自动递增", seq2.toast.includes("已添加序号 2") && seq2.notes.includes("序号 2"), JSON.stringify(seq2.toast));
      // 选择工具点选第 1 个序号并删除（当前选中为序号 2，先点空白取消再点序号1）
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='选择']");
        __t.clickCanvas(600, 300);
        __t.clickCanvas(300, 100);
        __t.key("Delete");
        return 1;
      `);
      await sleep(200);
      const seqDel = await ev(main, `return { toast: __t.toast(), notes: __t.notes() };`);
      check("A9 删除序号并自动重排", seqDel.toast.includes("已删除序号，剩余编号已自动重排"), seqDel.toast);
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='序号']");
        __t.clickCanvas(300, 200);
        return 1;
      `);
      await sleep(150);
      const seqRe = await ev(main, `return { toast: __t.toast() };`);
      check("A10 删除后新序号重排为 2", seqRe.toast.includes("已添加序号 2"), seqRe.toast);

      // 贴纸面板
      await ev(main, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='贴纸']"); return 1;`);
      await sleep(200);
      const spOpen = await ev(main, `
        return {
          panel: !!__t.q(".sticker-panel"),
          cats: __t.qa(".sp-cats .seg-btn").map((b) => b.textContent.trim()),
          items: __t.qa(".sp-item").length,
        };
      `);
      check("A11 贴纸面板打开（内置 4 分类）", spOpen.panel && spOpen.items > 0 && spOpen.cats.includes("标记") && spOpen.cats.includes("气泡"), JSON.stringify(spOpen));
      await ev(main, `__t.click(".sp-item", 0); return 1;`);
      await sleep(150);
      const spPick = await ev(main, `return { foot: __t.q(".sp-foot").textContent.trim(), toast: __t.toast(), on: __t.qa(".sp-item.on").length };`);
      check("A12 选择内置贴纸并显示原始尺寸", spPick.on === 1 && spPick.foot.includes("原始尺寸"), JSON.stringify(spPick));
      await ev(main, `__t.clickCanvas(520, 200); return 1;`);
      await sleep(250);
      const spPlaced = await ev(main, `return { toast: __t.toast(), notes: __t.notes(), panel: !!__t.q(".sticker-panel") };`);
      check("A13 放置贴纸到画布并回选择工具", spPlaced.toast.includes("已贴贴纸") && spPlaced.notes.some((n) => n.startsWith("贴纸：")) && !spPlaced.panel, JSON.stringify(spPlaced));

      // 自定义贴纸：导入 + 管理删除
      await ev(main, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='贴纸']"); return 1;`);
      await sleep(150);
      await ev(main, `__t.clickText(".sp-head .btn", "导入贴纸"); return 1;`);
      await sleep(500);
      const spImp = await ev(main, `
        const m = __mock;
        return {
          customs: m.store.customStickers.length,
          calls: m.callsOf("import_sticker").length,
          cats: __t.qa(".sp-cats .seg-btn").map((b) => b.textContent.trim()),
          items: __t.qa(".sp-item.custom").length,
          toast: __t.toast(),
        };
      `);
      check("A14 导入自定义贴纸并切到自定义分类", spImp.calls === 1 && spImp.customs === 1 && spImp.items === 1 && spImp.toast.includes("已导入自定义贴纸"), JSON.stringify(spImp));
      await ev(main, `__t.clickText(".sp-head .btn", "管理"); return 1;`);
      await sleep(150);
      const spDelBtn = await ev(main, `return __t.qa(".sp-del").length;`);
      if (spDelBtn > 0) await ev(main, `__t.click(".sp-del", 0); return 1;`);
      await sleep(400);
      const spDel = await ev(main, `return { customs: __mock.store.customStickers.length, calls: __mock.callsOf("delete_sticker").length, toast: __t.toast() };`);
      check("A15 管理删除自定义贴纸", spDelBtn === 1 && spDel.calls === 1 && spDel.customs === 0, JSON.stringify(spDel));

      // 文字 + 样式条
      await ev(main, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='文字']"); return 1;`);
      await sleep(200);
      const sb = await ev(main, `
        const bar = __t.q(".style-bar");
        return {
          bar: !!bar,
          buttons: bar ? __t.qa(".style-bar .btn").map((b) => b.textContent.trim()) : [],
          colorInputs: bar ? __t.qa(".style-bar .sb-color").length : 0,
        };
      `);
      check("A16 文字工具显示样式条（含预设/描边/阴影控件）", sb.bar && sb.buttons.includes("红字白描边") && sb.colorInputs === 2, JSON.stringify(sb));
      await ev(main, `__t.clickText(".style-bar .btn", "红字白描边"); return 1;`);
      await sleep(150);
      const sbPreset = await ev(main, `
        const cs = __t.qa(".style-bar .sb-color");
        return { strokeColor: cs[0] ? cs[0].value : "", strokeChecked: __t.q(".style-bar .sb-chk input").checked };
      `);
      check("A17 样式预设生效（红字白描边）", sbPreset.strokeColor.toLowerCase() === "#ffffff" && sbPreset.strokeChecked === true, JSON.stringify(sbPreset));
      await ev(main, `__t.clickCanvas(60, 250); return 1;`);
      await sleep(250);
      const textModal = await ev(main, `return { modal: !!__t.q(".modal[aria-label='添加文字标注']"), input: !!__t.q(".modal input") };`);
      check("A18 点击画布弹出文字输入弹窗", textModal.modal && textModal.input, JSON.stringify(textModal));
      await ev(main, `
        __t.setVal(".modal[aria-label='添加文字标注'] input", "你好，世界");
        __t.clickText(".modal[aria-label='添加文字标注'] .modal-f button", "画到画布");
        return 1;
      `);
      await sleep(300);
      const textDone = await ev(main, `
        return { toast: __t.toast(), notes: __t.notes(), bar: !!__t.q(".style-bar"), modal: !!__t.q(".modal") };
      `);
      check("A19 文字落画布并保持样式条（选中文字）", textDone.notes.some((n) => n.includes("你好，世界")) && textDone.bar && !textDone.modal, JSON.stringify(textDone));
      // 改字号 → 应用并持久化到设置
      await ev(main, `__t.setVal(".style-bar input[type=range]", 40, 0); return 1;`);
      await sleep(700);
      const fs1 = await ev(main, `return { fontSize: __mock.store.settings.textStyle.fontSize, saved: __mock.callsOf("set_settings").length };`);
      check("A20 文字样式修改同步到设置（textStyle.fontSize=40）", fs1.fontSize === 40 && fs1.saved > 0, JSON.stringify(fs1));

      // 删除选中对象 + 撤销/重做
      await ev(main, `__t.key("Delete"); return 1;`);
      await sleep(200);
      const delObj = await ev(main, `return { toast: __t.toast(), notes: __t.notes() };`);
      check("A21 选中文字对象 Delete 删除", delObj.toast.includes("已删除选中对象") && delObj.notes.some((n) => n.includes("删除文字")), JSON.stringify(delObj));
      await ev(main, `__t.key("z", { ctrlKey: true }); return 1;`);
      await sleep(200);
      const undo1 = await ev(main, `return { toast: __t.toast() };`);
      check("A22 Ctrl+Z 撤销删除", undo1.toast.includes("已撤销一步"), undo1.toast);
      await ev(main, `__t.key("y", { ctrlKey: true }); return 1;`);
      await sleep(200);
      const redo1 = await ev(main, `return { toast: __t.toast() };`);
      check("A23 Ctrl+Y 重做", redo1.toast.includes("已重做一步"), redo1.toast);

      // 矩形选择 + 方向键微移 + Escape 取消选中
      await ev(main, `
        __t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='选择']");
        __t.clickCanvas(100, 80);
        return 1;
      `);
      await sleep(150);
      const beforeUndo = await ev(main, `return __t.qa(".card-head .icon-btn")[1].disabled;`);
      await ev(main, `__t.key("ArrowRight", { shiftKey: true }); return 1;`);
      await sleep(150);
      await ev(main, `__t.key("Escape"); return 1;`);
      await sleep(100);
      const arrowRes = await ev(main, `return { undoDisabled: __t.q(".card-head .icon-btn[aria-label='撤销']").disabled };`);
      check("A24 选中对象方向键微移入撤销栈", arrowRes.undoDisabled === false, JSON.stringify({ beforeUndo, arrowRes }));

      // 保存并入库 / 复制
      await ev(main, `__t.clickText(".canvas-foot-ops .btn", "保存并入库"); return 1;`);
      await sleep(600);
      const saved = await ev(main, `
        const m = __mock;
        const sa = m.lastCall("save_asset");
        return {
          source: sa ? sa.args.source : "", meta: sa ? sa.args.meta : "",
          toast: __t.toast(), batch: m.store.batch.length, assets: m.store.assets.length,
          showTray: m.callsOf("show_tray").length, saveCalls: m.callsOf("save_canvas_png").length,
        };
      `);
      check("A25 保存并入库（source=shot / 加入批次 / 托盘）", saved.source === "shot" && saved.batch >= 1 && saved.toast.includes("已保存并入库"), JSON.stringify(saved));
      await ev(main, `__t.clickText(".canvas-foot-ops .btn", "复制 PNG"); return 1;`);
      await sleep(300);
      const copied = await ev(main, `return { calls: __mock.callsOf("copy_image_to_clipboard").length, toast: __t.toast() };`);
      check("A26 复制 PNG 到剪贴板", copied.calls === 1 && copied.toast.includes("已复制到剪贴板"), JSON.stringify(copied));
      await shot(main, "01-主窗对象标注.png");

      // 覆盖层取字结果 → OCR 弹窗
      await ev(main, `window.__mock.emit("overlay-ocr-crop", { dataUrl: window.__mock.png(300, 120, "#cfe3ff"), width: 300, height: 120 }); return 1;`);
      await sleep(600);
      const ocrModal = await ev(main, `
        return {
          modal: !!__t.q(".modal[aria-label='文字识别结果']"),
          lines: __t.qa(".ocr-line-row input").map((i) => i.value),
          sub: __t.q(".modal[aria-label='文字识别结果'] .modal-sub").textContent.trim(),
          engineArg: __mock.lastCall("ocr_image_base64") ? __mock.lastCall("ocr_image_base64").args.engine : null,
          canvasW: __t.q(".canvas-wrap canvas").width,
        };
      `);
      check("A27 收到 overlay-ocr-crop → 弹 OCR 面板并列出行", ocrModal.modal && ocrModal.lines.length === 2 && ocrModal.lines[0] === "Hello World" && ocrModal.engineArg === "win", JSON.stringify(ocrModal));
      await ev(main, `__t.setVal(".ocr-line-row input", "第二行（已改）", 1); __t.clickText(".modal[aria-label='文字识别结果'] .modal-f button", "送入画布（文字对象）"); return 1;`);
      await sleep(300);
      const ocrApplied = await ev(main, `return { toast: __t.toast(), notes: __t.notes(), modal: !!__t.q(".modal[aria-label='文字识别结果']") };`);
      check("A28 OCR 文本送入画布为文字对象", !ocrApplied.modal && ocrApplied.notes.some((n) => n.includes("取字：Hello World")), JSON.stringify(ocrApplied));
      // 再次取字 → 保存取字截图到历史
      await ev(main, `window.__mock.emit("overlay-ocr-crop", { dataUrl: window.__mock.png(300, 120, "#cfe3ff"), width: 300, height: 120 }); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".modal[aria-label='文字识别结果'] .modal-f button", "保存取字截图到历史"); return 1;`);
      await sleep(500);
      const ocrSaved = await ev(main, `const sa = __mock.lastCall("save_asset"); return { source: sa ? sa.args.source : "", meta: sa ? sa.args.meta : "", toast: __t.toast() };`);
      check("A29 保存取字截图入库（source=ocr）", ocrSaved.source === "ocr" && ocrSaved.meta.includes("windows-ocr"), JSON.stringify(ocrSaved));
    } catch (e) {
      check("A 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 B：历史库（HistoryPane）
    // ============================================================
    console.log("\n=== 场景 B：历史库 ===");
    try {
      await ev(main, `__t.clickText(".nav .nav-item", "历史库"); return 1;`);
      await sleep(600);
      const h0 = await ev(main, `
        return {
          rows: __t.qa(".hist-row").length,
          firstPinned: __t.qa(".hist-row")[0].classList.contains("pinned"),
          firstText: __t.qa(".hist-row")[0].textContent.replace(/\\s+/g, " ").trim(),
          tags: __t.qa(".hist-row .src-tag").map((e) => e.textContent.trim()),
        };
      `);
      check("B1 历史库列表渲染（置顶排最前、来源标签）", h0.rows >= 5 && h0.firstPinned && h0.tags.includes("延时 5s") && h0.tags.includes("GIF 3s 10fps"), JSON.stringify(h0));
      await ev(main, `__t.click(".hist-row", 1); return 1;`);
      await sleep(500);
      const h1 = await ev(main, `
        return {
          img: !!__t.q(".hist-preview img"),
          srcHead: __t.q(".hist-preview img") ? __t.q(".hist-preview img").src.slice(0, 22) : "",
          info: __t.q(".hist-info").textContent.replace(/\\s+/g, " ").trim(),
          zoom: __t.q(".hist-zoom").textContent.trim(),
        };
      `);
      check("B2 选中行加载大图预览与详情", h1.img && h1.srcHead.startsWith("data:image/png") && h1.info.includes("C:/mock/captures"), JSON.stringify(h1));
      await ev(main, `__t.clickText(".hist-actions .btn", "置顶"); return 1;`);
      await sleep(600);
      const h2 = await ev(main, `
        const sc = __mock.lastCall("set_asset_pinned");
        return {
          call: sc ? sc.args : null, toast: __t.toast(),
          pinned: __mock.store.assets.filter((a) => a.pinned).length,
          firstPinned: __t.qa(".hist-row")[0].classList.contains("pinned"),
        };
      `);
      check("B3 置顶切换（写库并刷新排序）", !!h2.call && h2.call.pinned === true && h2.pinned === 2 && h2.firstPinned, JSON.stringify(h2));
      await ev(main, `__t.clickText(".hist-actions .btn", "另存"); return 1;`);
      await sleep(500);
      const h3 = await ev(main, `const c = __mock.lastCall("save_asset_as"); return { call: c ? c.args : null, toast: __t.toast() };`);
      check("B4 另存副本（原生另存对话框路径）", !!h3.call && h3.call.dest === "C:/mock/saved_copy.png" && h3.toast.includes("已另存副本"), JSON.stringify(h3));
      const beforeImp = await ev(main, `return __t.qa(".hist-row").length;`);
      await ev(main, `__t.clickText(".hist-actions .btn", "从本地添加"); return 1;`);
      await sleep(700);
      const h4 = await ev(main, `return { rows: __t.qa(".hist-row").length, calls: __mock.callsOf("import_asset").length, toast: __t.toast() };`);
      check("B5 从本地导入图片入库", h4.calls === 1 && h4.rows === beforeImp + 1 && h4.toast.includes("已从本地导入 1 张"), JSON.stringify({ beforeImp, h4 }));
      // 勾选前两行 → 批量删除
      await ev(main, `__t.qa(".hist-row input[type=checkbox]")[0].click(); __t.qa(".hist-row input[type=checkbox]")[1].click(); return 1;`);
      await sleep(200);
      const checkedInfo = await ev(main, `return { checked: __t.qa(".hist-row.checked").length, btn: __t.qa(".hist-actions .btn").map((b) => b.textContent.trim()).find((t) => t.includes("删除所选")) };`);
      await ev(main, `__t.clickText(".hist-actions .btn", "删除所选"); return 1;`);
      await sleep(700);
      const h5 = await ev(main, `
        const dc = __mock.lastCall("delete_assets");
        return { rows: __t.qa(".hist-row").length, ids: dc ? dc.args.ids.length : 0, toast: __t.toast() };
      `);
      check("B6 勾选批量删除（删除所选 2 张）", checkedInfo.checked === 2 && h5.ids === 2 && h5.rows === beforeImp + 1 - 2 && h5.toast.includes("已删除 2 张"), JSON.stringify({ checkedInfo, h5 }));
      // 双击行 → 重新编辑进画布
      const pathBefore = await ev(main, `return __mock.store.assets[0].path;`);
      await ev(main, `
        const row = __t.q(".hist-row");
        row.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
        return 1;
      `);
      await sleep(700);
      const h6 = await ev(main, `
        return {
          toast: __t.toast(),
          shotOn: __t.q(".view[aria-label='截屏批注']").classList.contains("on"),
          canvasW: __t.q(".canvas-wrap canvas") ? __t.q(".canvas-wrap canvas").width : 0,
          readPath: __mock.lastCall("read_image_base64") ? __mock.lastCall("read_image_base64").args.path : "",
        };
      `);
      check("B7 双击历史项重新编辑载入画布", h6.shotOn && h6.canvasW > 0 && h6.toast.includes("已打开历史截图"), JSON.stringify({ h6, pathBefore }));
      await shot(main, "02-历史库工作区.png");
    } catch (e) {
      check("B 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 C：设置中心（分组 tab / 热键 / 保存 / 固定区域 / 清除热键）
    // ============================================================
    console.log("\n=== 场景 C：设置中心 ===");
    try {
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      const c0 = await ev(main, `
        return {
          modal: !!__t.q(".modal.set-modal"),
          tabs: __t.qa(".set-tabs .seg-btn").map((b) => b.textContent.trim()),
          hkRows: __t.qa(".hk-row").length,
          hkTexts: __t.qa(".hk-row").map((r) => r.textContent.replace(/\\s+/g, " ").trim()),
        };
      `);
      check("C1 设置中心 7 个分组 tab + 3 个全局热键槽位", c0.modal && c0.tabs.length === 7 && c0.hkRows === 3 && c0.hkTexts[1].includes("延时截图"), JSON.stringify(c0));
      // 修改延时截图热键
      await ev(main, `
        const row = __t.qa(".hk-row").find((r) => r.textContent.includes("延时截图"));
        row.querySelector("button").click();
        return 1;
      `);
      await sleep(150);
      const recState = await ev(main, `return { toast: __t.toast(), btn: __t.qa(".hk-row")[1].querySelector("button").textContent.trim() };`);
      check("C2 进入热键录制态", recState.toast.includes("请为「延时截图」按下新组合键") && recState.btn.includes("请按下组合键"), JSON.stringify(recState));
      await ev(main, `__t.key("d", { altKey: true, shiftKey: true }); return 1;`);
      await sleep(600);
      const hkSet = await ev(main, `
        const c = __mock.lastCall("set_action_hotkey");
        return { args: c ? c.args : null, settingsShot: __mock.store.settings.shortcuts.delayShot, toast: __t.toast() };
      `);
      check("C3 热键录制 → set_action_hotkey(delayShot=Alt+Shift+D)", hkSet.args && hkSet.args.action === "delayShot" && hkSet.args.hotkey === "Alt+Shift+D" && hkSet.settingsShot === "Alt+Shift+D", JSON.stringify(hkSet));

      // 截屏分组：延时 7s、关闭白闪
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "截屏"); return 1;`);
      await sleep(200);
      await ev(main, `
        __t.setVal(".set-modal .modal-b .field input[type=number]", 7, 0);
        __t.click(".set-modal button[aria-label='截图白闪']");
        return 1;
      `);
      await sleep(150);
      await ev(main, `__t.clickText(".set-modal .modal-f button", "保存并生效"); return 1;`);
      await sleep(700);
      const cSave1 = await ev(main, `
        const sc = __mock.lastCall("set_settings");
        return { patch: sc ? sc.args.patch : null, store: { delaySec: __mock.store.settings.capture.delaySec, flash: __mock.store.settings.capture.flash }, modal: !!__t.q(".modal.set-modal"), toast: __t.toast() };
      `);
      check("C4 保存截屏设置（delaySec=7 / flash=false）并关闭", cSave1.store.delaySec === 7 && cSave1.store.flash === false && !cSave1.modal && cSave1.toast.includes("设置已保存并生效"), JSON.stringify(cSave1.store));

      // OCR 与翻译
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "OCR 与翻译"); return 1;`);
      await sleep(200);
      await ev(main, `
        __t.clickText(".set-modal .seg .seg-btn", "腾讯云 OCR");
        __t.clickText(".set-modal .seg .seg-btn", "MyMemory 备用");
        const sel = __t.qa(".set-modal select");
        sel[sel.length - 1].value = "ja";
        sel[sel.length - 1].dispatchEvent(new Event("change", { bubbles: true }));
        return 1;
      `);
      await sleep(200);
      await ev(main, `__t.clickText(".set-modal .modal-f button", "保存并生效"); return 1;`);
      await sleep(700);
      const cSave2 = await ev(main, `return __mock.store.settings;`);
      check("C5 保存 OCR / 翻译设置（cloud / mymemory / ja）", cSave2.ocr.engine === "cloud" && cSave2.translate.engine === "mymemory" && cSave2.translate.target === "ja", JSON.stringify({ ocr: cSave2.ocr, tr: cSave2.translate }));

      // 标注与贴纸
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "标注与贴纸"); return 1;`);
      await sleep(200);
      await ev(main, `__t.setVal(".set-modal .modal-b .field input[type=range]", 0.4, 0); return 1;`);
      await sleep(200);
      await ev(main, `__t.clickText(".set-modal .modal-f button", "保存并生效"); return 1;`);
      await sleep(700);
      const cSave3 = await ev(main, `return __mock.store.settings.sticker;`);
      check("C6 保存贴纸默认缩放（0.4）", Math.abs(cSave3.defaultScale - 0.4) < 0.001, JSON.stringify(cSave3));

      // 固定区域：添加预设 + 热键 + 保存 + 截取测试 + 清除热键
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "固定区域"); return 1;`);
      await sleep(200);
      const cR0 = await ev(main, `const c = __t.q(".rp-card"); const i = c ? c.querySelector(".rp-line > input") : null; return { cards: __t.qa(".rp-card").length, name: i ? i.value : "", text: c ? c.textContent.replace(/\\s+/g, " ").trim() : "" };`);
      check("C7 固定区域分组显示已有预设（名称/坐标/热键 Ctrl+Alt+1）", cR0.cards === 1 && cR0.name === "行情角标" && cR0.text.includes("Ctrl+Alt+1") && cR0.text.includes("已注册"), JSON.stringify(cR0));
      await ev(main, `__t.clickText(".set-modal .row-btns .btn", "添加预设"); return 1;`);
      await sleep(200);
      await ev(main, `
        const card = __t.qa(".rp-card")[1];
        const inputs = card.querySelectorAll(".rp-line.coords input");
        const name = card.querySelector(".rp-line > input");
        const set = (el, v) => { el.focus(); el.value = String(v); el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); };
        set(name, "聊天窗口");
        set(inputs[0], 10); set(inputs[1], 20); set(inputs[2], 410); set(inputs[3], 320);
        return 1;
      `);
      await sleep(200);
      await ev(main, `
        const card = __t.qa(".rp-card")[1];
        const btn = Array.from(card.querySelectorAll("button")).find((b) => b.textContent.includes("设置热键"));
        btn.click();
        return 1;
      `);
      await sleep(150);
      await ev(main, `__t.key("2", { ctrlKey: true, altKey: true }); return 1;`);
      await sleep(600);
      const cR1 = await ev(main, `
        const c = __mock.lastCall("set_action_hotkey");
        const presets = __mock.store.settings.regionPresets;
        return { args: c ? c.args : null, presets, toast: __t.toast() };
      `);
      const newPreset = cR1.presets[cR1.presets.length - 1];
      // 新增预设尚未保存到后端时 action 的 id 就是前端生成的；检查调用与保存后状态
      check("C8 新预设设置热键（先落库再 set_action_hotkey(region:<新id>, Ctrl+Alt+2)）", !!cR1.args && cR1.args.action.startsWith("region:") && cR1.args.action !== "region:rp_demo" && cR1.args.hotkey === "Ctrl+Alt+2" && cR1.toast.includes("热键已更新") && cR1.presets.some((p) => p.name === "聊天窗口" && p.hotkey === "Ctrl+Alt+2"), JSON.stringify({ args: cR1.args, presets: cR1.presets, toast: cR1.toast }));
      // 保存设置（把新预设写入）
      await ev(main, `__t.clickText(".set-modal .modal-f button", "保存并生效"); return 1;`);
      await sleep(700);
      const cR2 = await ev(main, `return { presets: __mock.store.settings.regionPresets, modal: !!__t.q(".modal.set-modal") };`);
      const savedNew = cR2.presets.find((p) => p.name === "聊天窗口");
      check("C9 保存后新固定区域落库（坐标/显示器/名称）", !!savedNew && savedNew.x1 === 10 && savedNew.y1 === 20 && savedNew.x2 === 410 && savedNew.y2 === 320 && savedNew.monitor === 0 && !cR2.modal, JSON.stringify(cR2.presets));
      // 重新打开 → 截取测试
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "固定区域"); return 1;`);
      await sleep(200);
      await shot(main, "03-设置-固定区域.png");
      await ev(main, `
        const card = __t.qa(".rp-card").find((c) => { const i = c.querySelector(".rp-line > input"); return i && i.value === "聊天窗口"; });
        const btn = card ? Array.from(card.querySelectorAll("button")).find((b) => b.textContent.includes("截取测试")) : null;
        if (btn) btn.click();
        return !!btn;
      `);
      await sleep(1000);
      const cR3 = await ev(main, `
        const cap = __mock.lastCall("capture_region_preset");
        const sa = __mock.lastCall("save_asset");
        return {
          capId: cap ? cap.args.id : "", saSource: sa ? sa.args.source : "", saMeta: sa ? sa.args.meta : "",
          canvasW: __t.q(".canvas-wrap canvas") ? __t.q(".canvas-wrap canvas").width : 0,
          toast: __t.toast(), modeOn: __t.q(".view[aria-label='截屏批注']").classList.contains("on"),
        };
      `);
      check("C10 截取测试 → 固定区域截图进画布并入库（source=region）", !!cR3.capId && cR3.canvasW === 300 && cR3.saSource === "region" && cR3.saMeta.includes("聊天窗口") && cR3.modeOn, JSON.stringify(cR3));
      // 关闭弹窗（若仍在）→ 清除第一个预设热键
      const modalStill = await ev(main, `return !!__t.q(".modal.set-modal");`);
      if (modalStill) await ev(main, `__t.clickText(".set-modal .modal-f button", "关闭"); return 1;`);
      await sleep(300);
      await ev(main, `__t.click(".topbar .icon-btn[aria-label='设置']"); return 1;`);
      await sleep(500);
      await ev(main, `__t.clickText(".set-tabs .seg-btn", "固定区域"); return 1;`);
      await sleep(200);
      await ev(main, `
        const card = __t.qa(".rp-card").find((c) => { const i = c.querySelector(".rp-line > input"); return i && i.value === "行情角标"; });
        const btn = card ? Array.from(card.querySelectorAll("button")).find((b) => b.textContent.includes("清除热键")) : null;
        if (btn) btn.click();
        return !!btn;
      `);
      await sleep(700);
      const cR4 = await ev(main, `
        const c = __mock.lastCall("set_action_hotkey");
        const p0 = __mock.store.settings.regionPresets.find((p) => p.id === "rp_demo");
        return { args: c ? c.args : null, hk: p0 ? p0.hotkey : "?", toast: __t.toast() };
      `);
      check("C11 清除固定区域热键（hotkey 置空）", cR4.args && cR4.args.action === "region:rp_demo" && cR4.args.hotkey === "" && cR4.hk === "", JSON.stringify(cR4));
      await ev(main, `__t.clickText(".set-modal .modal-f button", "关闭"); return 1;`);
      await sleep(300);
    } catch (e) {
      check("C 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 D：延时截图 / 多热键动作 / 固定区域事件
    // ============================================================
    console.log("\n=== 场景 D：延时截图与全局动作 ===");
    try {
      // 打开延时下拉 → 选 5 秒
      await ev(main, `__t.clickText(".view[aria-label='截屏批注'] .head-actions .dropdown .btn", "延时截图"); return 1;`);
      await sleep(200);
      const d0 = await ev(main, `return { items: __t.qa(".dropdown-menu .dropdown-item").map((b) => b.textContent.trim()), hasCustom: !!__t.q(".dropdown-custom") };`);
      check("D1 延时下拉菜单出现（0/3/5/10 秒 + 自定义）", d0.items.length >= 4 && d0.items.some((t) => t.includes("延时 5 秒")) && d0.hasCustom, JSON.stringify(d0));
      await ev(main, `__t.clickText(".dropdown-menu .dropdown-item", "延时 5 秒"); return 1;`);
      await sleep(400);
      const d1 = await ev(main, `
        const oc = __mock.lastCall("open_countdown");
        return { oc: oc ? oc.args : null, hide: __mock.callsOf("plugin:window|hide").length, trayHide: __mock.callsOf("hide_tray").length, toast: __t.toast(), delaySec: __mock.store.settings.capture.delaySec };
      `);
      check("D2 延时 5 秒：隐藏主窗/托盘 + open_countdown(5)", d1.oc && d1.oc.seconds === 5 && d1.hide > 0 && d1.trayHide > 0 && d1.delaySec === 5 && d1.toast.includes("延时 5 秒截图"), JSON.stringify(d1));
      // 推送倒计时结束
      await ev(main, `window.__mock.emit("countdown-fire", 5); return 1;`);
      await sleep(1100);
      const d2 = await ev(main, `
        const sa = __mock.lastCall("save_asset");
        return {
          cap: __mock.callsOf("capture_full_base64").length, saSource: sa ? sa.args.source : "", saMeta: sa ? sa.args.meta : "",
          batch: __mock.store.batch.length, toast: __t.toast(), canvasW: __t.q(".canvas-wrap canvas").width,
        };
      `);
      check("D3 countdown-fire → 抓屏进画布并入库（source=delay, delaySec=5）", d2.cap >= 2 && d2.saSource === "delay" && d2.saMeta.includes("\"delaySec\":5") && d2.canvasW === 800 && d2.toast.includes("延时 5s 截图已进画布并入库"), JSON.stringify(d2));
      // 取消倒计时
      await ev(main, `window.__mock.emit("global-hotkey-action", { action: "delayShot", hotkey: "Alt+Shift+D" }); return 1;`);
      await sleep(400);
      const d3 = await ev(main, `const oc = __mock.lastCall("open_countdown"); return { oc: oc ? oc.args : null, count: __mock.callsOf("open_countdown").length };`);
      check("D4 全局热键 delayShot → 按设置秒数启动倒计时", d3.count === 2 && d3.oc && d3.oc.seconds === 5, JSON.stringify(d3));
      await ev(main, `window.__mock.emit("countdown-cancelled", null); return 1;`);
      await sleep(250);
      const d4 = await ev(main, `return __t.toast();`);
      check("D5 取消倒计时提示", d4.includes("已取消延时截图"), d4);
      // 全局热键直接取字 → open_overlay mode ocr
      await ev(main, `window.__mock.emit("global-hotkey-action", { action: "directOcr", hotkey: "Alt+Q" }); return 1;`);
      await sleep(500);
      const d5 = await ev(main, `
        const oo = __mock.lastCall("open_overlay");
        return { oo: oo ? oo.args : null, hide: __mock.callsOf("plugin:window|hide").length, trayHide: __mock.callsOf("hide_tray").length };
      `);
      check("D6 全局热键 directOcr → 打开覆盖层取字模式", d5.oo && d5.oo.mode === "ocr" && d5.hide > 0 && d5.trayHide > 0, JSON.stringify(d5));
      // 固定区域事件
      await ev(main, `window.__mock.emit("region-captured", { id: "rp_demo", name: "行情角标", dataUrl: window.__mock.png(300, 180, "#d9e6f7"), width: 300, height: 180 }); return 1;`);
      await sleep(600);
      const d6 = await ev(main, `
        const sa = __mock.lastCall("save_asset");
        return { saSource: sa ? sa.args.source : "", saMeta: sa ? sa.args.meta : "", toast: __t.toast(), canvasW: __t.q(".canvas-wrap canvas").width };
      `);
      check("D7 region-captured → 固定区域截图进画布并入库（source=region）", d6.saSource === "region" && d6.saMeta.includes("行情角标") && d6.canvasW === 300 && d6.toast.includes("固定区域「行情角标」已截取"), JSON.stringify(d6));
    } catch (e) {
      check("D 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 E：长截图底部工具条
    // ============================================================
    console.log("\n=== 场景 E：长截图底部工具条 ===");
    try {
      await ev(main, `__t.clickText(".nav .nav-item", "长截图"); return 1;`);
      await sleep(300);
      await ev(main, `__t.clickText(".view[aria-label='长截图'] .head-actions .btn", "手动抓一屏"); return 1;`);
      await sleep(600);
      await ev(main, `__t.clickText(".view[aria-label='长截图'] .head-actions .btn", "手动抓一屏"); return 1;`);
      await sleep(600);
      const e0 = await ev(main, `return { captures: __mock.callsOf("capture_full").length, chips: __t.qa(".ls-files .chip").length };`);
      check("E1 手动抓两屏", e0.captures === 2 && e0.chips === 2, JSON.stringify(e0));
      await ev(main, `__t.clickText(".view[aria-label='长截图'] .card-head .btn", "拼接当前屏"); return 1;`);
      await sleep(900);
      const e1 = await ev(main, `
        const dock = __t.q(".long-dock");
        return {
          dock: !!dock,
          btns: dock ? __t.qa(".long-dock .btn, .long-dock .liquid").map((b) => b.textContent.trim()) : [],
          img: !!__t.q(".ls-preview .ls-img"),
        };
      `);
      check("E2 拼接完成后出现长图底部工具条（含带工具进画布/保存/复制）", e1.dock && e1.img && e1.btns.includes("送入画布继续标注") && e1.btns.includes("矩形") && e1.btns.includes("文字") && e1.btns.includes("复制长图"), JSON.stringify(e1));
      await ev(main, `__t.clickText(".long-dock .btn", "复制长图"); return 1;`);
      await sleep(400);
      const e2 = await ev(main, `const cc = __mock.lastCall("copy_image_to_clipboard"); return { has: !!cc, data: cc ? String(cc.args.dataUrl).slice(0, 22) : "", toast: __t.toast() };`);
      check("E3 底部工具条复制长图", e2.has && e2.data.startsWith("data:image/png") && e2.toast.includes("已复制"), JSON.stringify(e2));
      await ev(main, `__t.clickText(".long-dock .btn", "矩形"); return 1;`);
      await sleep(1100);
      const e3 = await ev(main, `
        const c = __t.q(".canvas-wrap canvas");
        const tool = __t.q(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='矩形']");
        const sa = __mock.lastCall("save_asset");
        return {
          shotOn: __t.q(".view[aria-label='截屏批注']").classList.contains("on"),
          w: c ? c.width : 0, h: c ? c.height : 0,
          rectOn: tool ? tool.classList.contains("on") : false,
          saSource: sa ? sa.args.source : "", toast: __t.toast(),
        };
      `);
      check("E4 带「矩形」工具进画布（长图 400×1200，source=long）", e3.shotOn && e3.w === 400 && e3.h === 1200 && e3.rectOn && e3.saSource === "long" && e3.toast.includes("当前工具：矩形"), JSON.stringify(e3));
      // 返回长截图点「关闭」收起工具条
      await ev(main, `__t.clickText(".nav .nav-item", "长截图"); return 1;`);
      await sleep(300);
      await ev(main, `__t.clickText(".long-dock .btn", "关闭"); return 1;`);
      await sleep(200);
      const e4 = await ev(main, `return { dock: !!__t.q(".long-dock") };`);
      check("E5 关闭底部工具条", e4.dock === false, JSON.stringify(e4));
    } catch (e) {
      check("E 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 F：GIF 页面
    // ============================================================
    console.log("\n=== 场景 F：GIF 截图 ===");
    try {
      await ev(main, `__t.clickText(".nav .nav-item", "GIF 截图"); return 1;`);
      await sleep(500);
      const f0 = await ev(main, `
        const view = __t.q(".view[aria-label='GIF 截图']");
        return {
          on: view.classList.contains("on"),
          env: view.querySelector(".env-line").textContent.trim(),
          nums: Array.from(view.querySelectorAll("input[type=number]")).map((i) => i.value),
          selects: Array.from(view.querySelectorAll("select")).length,
          btnDisabled: view.querySelector(".liquid.sm").disabled,
        };
      `);
      check("F1 GIF 页面：ffmpeg 就绪 + 默认参数 5s/10fps/720", f0.on && f0.env.includes("就绪") && f0.nums[0] === "5" && f0.nums[1] === "10" && !f0.btnDisabled, JSON.stringify(f0));
      await ev(main, `__t.clickText(".view[aria-label='GIF 截图'] .liquid.sm", "开始录制 GIF"); return 1;`);
      await sleep(700);
      const f1 = await ev(main, `
        const gc = __mock.lastCall("start_gif_recording");
        const view = __t.q(".view[aria-label='GIF 截图']");
        return { params: gc ? gc.args.params : null, preview: !!view.querySelector(".gif-preview img"), meta: view.querySelector(".card-meta").textContent.trim(), toast: __t.toast() };
      `);
      check("F2 全屏录制 GIF 并显示预览", f1.params && f1.params.durationSec === 5 && f1.params.fps === 10 && f1.params.width === 720 && f1.params.region === null && f1.preview && f1.meta.includes("480×270"), JSON.stringify(f1));
      await ev(main, `__t.clickText(".view[aria-label='GIF 截图'] .ls-actions .liquid.sm", "保存到历史库并加入批次"); return 1;`);
      await sleep(600);
      const f2 = await ev(main, `
        const sa = __mock.lastCall("save_asset");
        return { source: sa ? sa.args.source : "", meta: sa ? sa.args.meta : "", toast: __t.toast() };
      `);
      check("F3 GIF 入库（source=gif / meta 含 fps）", f2.source === "gif" && f2.meta.includes("\"fps\":10") && f2.toast.includes("已入库并加入批次托盘"), JSON.stringify(f2));
      // 固定区域录制
      await ev(main, `
        const view = __t.q(".view[aria-label='GIF 截图']");
        const selects = view.querySelectorAll(".gif-form select");
        selects[1].value = "region";
        selects[1].dispatchEvent(new Event("change", { bubbles: true }));
        return 1;
      `);
      await sleep(350);
      const f3 = await ev(main, `
        const view = __t.q(".view[aria-label='GIF 截图']");
        const selects = view.querySelectorAll(".gif-form select");
        const ps = Array.from(selects[2].options).map((o) => o.value);
        selects[2].value = ps[ps.length - 1];
        selects[2].dispatchEvent(new Event("change", { bubbles: true }));
        return { ps, picked: ps[ps.length - 1] };
      `);
      await sleep(200);
      await ev(main, `__t.clickText(".view[aria-label='GIF 截图'] .liquid.sm", "开始录制 GIF"); return 1;`);
      await sleep(700);
      const f4 = await ev(main, `const gc = __mock.lastCall("start_gif_recording"); return gc ? gc.args.params : null;`);
      check("F4 固定区域录制（传 region=[x,y,w,h]，主屏预设）", f4 && Array.isArray(f4.region) && f4.region.length === 4 && f4.region[2] > 0 && f4.region[3] > 0, JSON.stringify({ f3, f4 }));
      await shot(main, "04-GIF截图.png");
    } catch (e) {
      check("F 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 G：辅助窗口（overlay 取字模式 / overlay 默认模式 / countdown / flash）
    // ============================================================
    console.log("\n=== 场景 G：辅助窗口 ===");
    try {
      // G1 overlay OCR 模式
      const ovOcr = await newPage(BASE + "overlay&ovmode=ocr");
      await sleep(500);
      const g0 = await ev(ovOcr, `
        return {
          bg: !!__t.q(".ov-bg"),
          hint: __t.q(".ov-hint") ? __t.q(".ov-hint").textContent.trim() : "",
          payloadMode: __mock.lastCall("overlay_payload") ? __mock.lastCall("overlay_payload").args : null,
        };
      `);
      check("G1 overlay(mode=ocr) 加载冻结画面并显示取字提示", g0.bg && g0.hint.includes("要识别的文字区域"), JSON.stringify(g0));
      await ev(ovOcr, `
        const ov = __t.q(".ov");
        const r = ov.getBoundingClientRect();
        const mk = (t, x, y) => new MouseEvent(t, { bubbles: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
        ov.dispatchEvent(mk("mousedown", 100, 100));
        ov.dispatchEvent(mk("mousemove", 400, 300));
        ov.dispatchEvent(mk("mouseup", 400, 300));
        return 1;
      `);
      await sleep(300);
      const g1 = await ev(ovOcr, `
        const tb = __t.q(".ov-toolbar");
        return {
          hasSel: !!__t.q(".ov-sel"), toolbar: !!tb,
          toolBtns: tb ? tb.querySelectorAll(".ov-tool").length : 0,
          doneText: tb && tb.querySelector(".ov-done") ? tb.querySelector(".ov-done").textContent.trim() : "",
          hint: __t.q(".ov-hint").textContent.trim(),
          size: __t.q(".ov-size") ? __t.q(".ov-size").textContent.trim() : "",
        };
      `);
      check("G2 overlay 取字模式：仅关闭+识别按钮，提示已框选", g1.hasSel && g1.toolbar && g1.toolBtns === 1 && g1.doneText === "识别文字" && g1.hint.includes("Enter 确认识别") && g1.size.includes("×"), JSON.stringify(g1));
      await shot(ovOcr, "05-覆盖层取字选区.png");
      await ev(ovOcr, `__t.key("Enter"); return 1;`);
      await sleep(600);
      const g2 = await ev(ovOcr, `
        const cf = __mock.lastCall("crop_frozen");
        const emits = __mock.callsOf("plugin:event|emit_to");
        const oc = emits.find((c) => c.args.event === "overlay-ocr-crop");
        return {
          crop: cf ? cf.args : null,
          emitted: !!oc, payloadW: oc ? oc.args.payload.width : 0, payloadH: oc ? oc.args.payload.height : 0,
          target: oc ? oc.args.target : null,
          closed: __mock.callsOf("close_overlay").length,
        };
      `);
      check("G3 Enter → crop_frozen → 发 overlay-ocr-crop 给 main 并关闭覆盖层", !!g2.crop && g2.emitted && g2.payloadW > 0 && g2.payloadH > 0 && g2.closed === 1, JSON.stringify(g2));

      // G2 overlay 默认裁剪模式
      const ovCrop = await newPage(BASE + "overlay");
      await sleep(400);
      await ev(ovCrop, `
        const ov = __t.q(".ov");
        const r = ov.getBoundingClientRect();
        const mk = (t, x, y) => new MouseEvent(t, { bubbles: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
        ov.dispatchEvent(mk("mousedown", 120, 120));
        ov.dispatchEvent(mk("mousemove", 500, 420));
        ov.dispatchEvent(mk("mouseup", 500, 420));
        return 1;
      `);
      await sleep(300);
      const g3 = await ev(ovCrop, `
        const tb = __t.q(".ov-toolbar");
        return {
          toolBtns: tb ? tb.querySelectorAll(".ov-tool").length : 0,
          doneText: tb ? tb.querySelector(".ov-done").textContent.trim() : "",
          hint: __t.q(".ov-hint").textContent.trim(),
        };
      `);
      check("G4 overlay 默认裁剪模式：快捷工具条完整（>10 工具 + 完成）", g3.toolBtns > 10 && g3.doneText === "完成" && g3.hint.includes("选区下方工具条"), JSON.stringify(g3));
      await ev(ovCrop, `__t.key("Enter"); return 1;`);
      await sleep(600);
      const g4 = await ev(ovCrop, `
        const emits = __mock.callsOf("plugin:event|emit_to");
        const oc = emits.find((c) => c.args.event === "overlay-cropped");
        return { emitted: !!oc, quick: oc ? oc.args.payload.quick : null, closed: __mock.callsOf("close_overlay").length };
      `);
      check("G5 默认模式 Enter → overlay-cropped（quick=true）并关闭", g4.emitted && g4.quick === true && g4.closed === 1, JSON.stringify(g4));

      // countdown 窗口
      const cd = await newPage(BASE + "countdown");
      await ev(cd, `window.__mock.emit("countdown-start", 5); window.__mock.emit("countdown-tick", 4); return 1;`);
      await sleep(300);
      const g6 = await ev(cd, `return { num: __t.q(".cd-num").textContent.trim(), sub: __t.q(".cd-sub").textContent.trim(), ring: __t.q(".cd-ring").getAttribute("style"), bg: getComputedStyle(document.body).backgroundColor };`);
      check("G6 倒计时窗显示剩余秒数（透明背景）", g6.num === "4" && g6.sub.includes("秒后截屏") && String(g6.ring).includes("--p") && (g6.bg === "rgba(0, 0, 0, 0)" || g6.bg === "transparent"), JSON.stringify(g6));
      await shot(cd, "06-倒计时浮窗.png");
      await ev(cd, `__t.click(".cd-cancel"); return 1;`);
      await sleep(300);
      const g7 = await ev(cd, `return __mock.callsOf("cancel_countdown").length;`);
      check("G7 倒计时窗取消按钮调用 cancel_countdown", g7 === 1, String(g7));

      // flash 窗口
      const fl = await newPage(BASE + "flash");
      await ev(fl, `window.__mock.emit("flash-ping", null); return 1;`);
      await sleep(120);
      const g8 = await ev(fl, `const el = __t.q(".flash-win"); return { cls: el ? el.className : "", bg: getComputedStyle(document.body).backgroundColor };`);
      check("G8 白闪窗收到 flash-ping 播放动画", String(g8.cls).includes("ping"), JSON.stringify(g8));
      await sleep(500);
      const g9 = await ev(fl, `return __mock.callsOf("close_flash").length;`);
      check("G9 白闪结束后调用 close_flash", g9 >= 1, String(g9));
    } catch (e) {
      check("G 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 H：BUG-1 输入法组合输入回车不提前提交
    // ============================================================
    console.log("\n=== 场景 H：输入法组合输入回车 ===");
    try {
      const hm = await newPage(BASE + "main");
      await ev(hm, `__t.clickText(".view[aria-label='截屏批注'] .head-actions .btn", "截取整屏"); return 1;`);
      await sleep(500);
      await ev(hm, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='文字']"); __t.clickCanvas(60, 250); return 1;`);
      await sleep(250);
      const h0 = await ev(hm, `return !!__t.q(".modal[aria-label='添加文字标注'] input");`);
      check("H0 文字弹窗打开", h0 === true, String(h0));
      const h1 = await ev(hm, `
        const inp = __t.q(".modal[aria-label='添加文字标注'] input");
        __t.setVal(".modal[aria-label='添加文字标注'] input", "输入法文字");
        inp.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        return { modal: !!__t.q(".modal[aria-label='添加文字标注']"), notes: __t.notes() };
      `);
      check("H1 主窗文字弹窗：组合输入中按回车不提交（弹窗仍在）", h1.modal && !h1.notes.some((n) => n.includes("输入法文字")), JSON.stringify(h1));
      const h2 = await ev(hm, `
        const inp = __t.q(".modal[aria-label='添加文字标注'] input");
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true }));
        return { modal: !!__t.q(".modal[aria-label='添加文字标注']"), notes: __t.notes() };
      `);
      check("H2 主窗文字弹窗：isComposing=true 的回车不提交", h2.modal && !h2.notes.some((n) => n.includes("输入法文字")), JSON.stringify(h2));
      const h3 = await ev(hm, `
        const inp = __t.q(".modal[aria-label='添加文字标注'] input");
        inp.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await __t.sleep(80);
        return { modal: !!__t.q(".modal[aria-label='添加文字标注']"), notes: __t.notes() };
      `);
      check("H3 主窗文字弹窗：组合结束后回车正常提交", !h3.modal && h3.notes.some((n) => n.includes("输入法文字")), JSON.stringify(h3));

      // 讲解文字编辑弹窗
      await ev(hm, `__t.clickText(".notes-card .note .note-ops button", "编辑"); return 1;`);
      await sleep(200);
      const h4 = await ev(hm, `
        const inp = __t.q(".modal input");
        if (!inp) return { open: false };
        inp.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await __t.sleep(60);
        return { open: !!__t.q(".modal input"), notes: __t.notes() };
      `);
      check("H4 讲解编辑弹窗：组合输入中回车不提交", h4.open === true, JSON.stringify(h4));
      const h5 = await ev(hm, `
        const inp = __t.q(".modal input");
        inp.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await __t.sleep(80);
        return { open: !!__t.q(".modal input"), toast: __t.toast() };
      `);
      check("H5 讲解编辑弹窗：组合结束后回车正常保存", h5.open === false && h5.toast.includes("已保存修改"), JSON.stringify(h5));

      // 覆盖层：窗口级 Enter（完成选框）+ 文字输入框
      const ho = await newPage(BASE + "overlay");
      await sleep(500);
      await ev(ho, `
        const ov = __t.q(".ov");
        const r = ov.getBoundingClientRect();
        const mk = (t, x, y) => new MouseEvent(t, { bubbles: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
        ov.dispatchEvent(mk("mousedown", 120, 120));
        ov.dispatchEvent(mk("mousemove", 560, 460));
        ov.dispatchEvent(mk("mouseup", 560, 460));
        return 1;
      `);
      await sleep(300);
      const h6 = await ev(ho, `
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true }));
        await __t.sleep(60);
        const emits = __mock.callsOf("plugin:event|emit_to").filter((c) => c.args.event === "overlay-cropped");
        return { emitted: emits.length, closed: __mock.callsOf("close_overlay").length };
      `);
      check("H6 覆盖层：isComposing=true 的 Enter 不提交选区", h6.emitted === 0 && h6.closed === 0, JSON.stringify(h6));
      await ev(ho, `__t.click(".ov-tool[aria-label='文字']"); return 1;`);
      await sleep(150);
      await ev(ho, `
        const ov = __t.q(".ov");
        const r = ov.getBoundingClientRect();
        const mk = (t, x, y) => new MouseEvent(t, { bubbles: true, clientX: r.left + x, clientY: r.top + y, button: 0, buttons: 1 });
        ov.dispatchEvent(mk("mousedown", 240, 240));
        ov.dispatchEvent(mk("mouseup", 240, 240));
        return 1;
      `);
      await sleep(250);
      const h7 = await ev(ho, `
        const inp = __t.q(".ov-text-input");
        if (!inp) return { has: false };
        inp.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await __t.sleep(60);
        const a = !!__t.q(".ov-text-input");
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true }));
        const b = !!__t.q(".ov-text-input");
        inp.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
        inp.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await __t.sleep(80);
        const c = !!__t.q(".ov-text-input");
        return { has: true, a, b, c };
      `);
      check("H7 覆盖层文字输入框：组合输入中回车不提交，结束后回车提交", h7.has && h7.a && h7.b && h7.c === false, JSON.stringify(h7));
    } catch (e) {
      check("H 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 I：BUG-2 拖手柄/拖对象移出画布松开后状态复位
    // ============================================================
    console.log("\n=== 场景 I：拖拽移出画布复位 ===");
    try {
      const im = await newPage(BASE + "main");
      await ev(im, `__t.clickText(".view[aria-label='截屏批注'] .head-actions .btn", "截取整屏"); return 1;`);
      await sleep(500);
      await ev(im, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='矩形']"); __t.dragSel(".canvas-wrap canvas", 40, 40, 160, 120); return 1;`);
      await sleep(250);
      await ev(im, `__t.click(".view[aria-label='截屏批注'] .toolbar .tool[aria-label='选择']"); __t.clickCanvas(100, 80); return 1;`);
      await sleep(200);
      const iRes = await ev(im, `
        const c = __t.q(".canvas-wrap canvas");
        const r = c.getBoundingClientRect();
        const k = c.width / r.width;
        const hash = () => { const d = c.toDataURL(); let h = 0; for (let i = 0; i < d.length; i++) h = (h * 31 + d.charCodeAt(i)) >>> 0; return h + ":" + d.length; };
        const mk = (t, x, y, tgt) => (tgt || c).dispatchEvent(new MouseEvent(t, { bubbles: true, cancelable: true, clientX: r.left + x / k, clientY: r.top + y / k, button: 0, buttons: 1 }));
        // 1) 拖右下角手柄 → 画布外松开（mouseleave + window mouseup）→ 再把鼠标移回画布
        mk("mousedown", 160, 120);
        mk("mousemove", 220, 180);
        mk("mouseleave", 230, 190);
        window.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, clientX: r.left + 900, clientY: r.top + 600, button: 0 }));
        const afterResizeLeave = hash();
        mk("mousemove", 360, 280);
        const afterHover1 = hash();
        // 2) 拖对象移动 → 画布外松开 → 再移回画布
        mk("mousedown", 100, 100);
        mk("mousemove", 150, 150);
        mk("mouseleave", 160, 160);
        window.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, clientX: r.left + 900, clientY: r.top + 600, button: 0 }));
        const afterMoveLeave = hash();
        mk("mousemove", 420, 300);
        const afterHover2 = hash();
        // 3) 拖手柄后直接 window mouseup（没有 mouseleave）→ 再移回画布
        mk("mousedown", 40, 40);
        mk("mousemove", 30, 30);
        window.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, clientX: r.left + 900, clientY: r.top + 600, button: 0 }));
        const afterWinUp = hash();
        mk("mousemove", 480, 320);
        const afterHover3 = hash();
        return {
          resizeLeave: afterResizeLeave === afterHover1 ? "same" : "changed",
          moveLeave: afterMoveLeave === afterHover2 ? "same" : "changed",
          winUp: afterWinUp === afterHover3 ? "same" : "changed",
        };
      `);
      check("I1 拖手柄移出画布松开：复位，鼠标再移动不再缩放", iRes.resizeLeave === "same", JSON.stringify(iRes));
      check("I2 拖对象移出画布松开：复位，鼠标再移动不再拖动", iRes.moveLeave === "same", JSON.stringify(iRes));
      check("I3 窗口外 mouseup 兜底复位：之后移动鼠标不再缩放", iRes.winUp === "same", JSON.stringify(iRes));
    } catch (e) {
      check("I 场景无异常", false, e.message);
    }

    // ============================================================
    // 场景 J：BUG-B 隐藏 editor 窗口不挂工作台、不重复处理事件
    // ============================================================
    console.log("\n=== 场景 J：editor 窗口与固定区域单次处理 ===");
    try {
      const ed = await newPage(BASE + "editor");
      await sleep(300);
      const j0 = await ev(ed, `
        return {
          app: !!__t.q(".app"),
          views: __t.qa(".view").length,
          listens: __mock.callsOf("plugin:event|listen").length,
          regionListens: __mock.callsOf("plugin:event|listen").filter((c) => c.args.event === "region-captured").length,
        };
      `);
      check("J1 editor 窗口不再挂载 Workbench（无 .app/.view）", j0.app === false && j0.views === 0, JSON.stringify(j0));
      check("J2 editor 窗口不注册任何事件监听（含 region-captured）", j0.listens === 0 && j0.regionListens === 0, JSON.stringify(j0));

      const jm = await newPage(BASE + "main");
      await sleep(200);
      await ev(jm, `__mock.resetCalls(); window.__mock.emit("region-captured", { id: "rp_demo", name: "行情角标", dataUrl: window.__mock.png(300, 180, "#d9e6f7"), width: 300, height: 180 }); return 1;`);
      await sleep(800);
      const j1 = await ev(jm, `
        return {
          png: __mock.callsOf("save_canvas_png").length,
          asset: __mock.callsOf("save_asset").length,
          batch: __mock.callsOf("add_batch_item").length,
          toast: __t.toast(),
        };
      `);
      check("J3 一次 region-captured 只保存 1 个 PNG / 1 条历史 / 1 条批次", j1.png === 1 && j1.asset === 1 && j1.batch === 1 && j1.toast.includes("固定区域「行情角标」已截取"), JSON.stringify(j1));

      await ev(jm, `__mock.resetCalls(); window.__mock.emit("region-captured", { id: "rp_demo", name: "行情角标", dataUrl: window.__mock.png(300, 180, "#d9e6f7"), width: 300, height: 180 }); window.__mock.emit("region-captured", { id: "rp_demo", name: "行情角标", dataUrl: window.__mock.png(300, 180, "#d9e6f7"), width: 300, height: 180 }); return 1;`);
      await sleep(900);
      const j2 = await ev(jm, `
        return {
          png: __mock.callsOf("save_canvas_png").length,
          asset: __mock.callsOf("save_asset").length,
          batch: __mock.callsOf("add_batch_item").length,
        };
      `);
      check("J4 同一时刻重复到达的 region-captured 防重入（仍只 1 套）", j2.png === 1 && j2.asset === 1 && j2.batch === 1, JSON.stringify(j2));
    } catch (e) {
      check("J 场景无异常", false, e.message);
    }

    try { await main.send("Page.navigate", { url: "about:blank" }); } catch { /* ignore */ }
  } finally {
    try { edge.kill(); } catch { /* ignore */ }
    try { server.kill(); } catch { /* ignore */ }
    try { fs.rmSync(userDir, { recursive: true, force: true }); } catch { /* ignore */ }
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok);
  console.log("\n================ v0.6.0 回归结果 ================");
  console.log(`TOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}`);
  if (failed.length) {
    console.log("失败项：");
    for (const f of failed) console.log(" - " + f.name + " :: " + f.detail);
  }
  fs.writeFileSync(path.join(ROOT, "cdp-report-v060.txt"), results.map((r) => (r.ok ? "PASS " : "FAIL ") + r.name + (r.ok ? "" : " :: " + r.detail)).join("\n") + `\n\nTOTAL ${results.length} · PASSED ${passed} · FAILED ${failed.length}\n`);
  process.exit(failed.length ? 1 : 0);
}

run().catch((e) => {
  console.error("HARNESS ERROR:", e);
  process.exit(2);
});
