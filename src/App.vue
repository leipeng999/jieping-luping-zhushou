<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Workbench from "./components/Workbench.vue";
import TrayPanel from "./components/TrayPanel.vue";

// 当前窗口 label：主窗口显示完整工作台，overlay 显示冻结画面选区层（框选 + 选区下方快捷工具条）
const label = getCurrentWindow().label;
const isOverlay = label === "overlay";
const isTray = label === "tray";
const isCountdown = label === "countdown";
const isFlash = label === "flash";
// 隐藏的 editor 辅助窗口与主窗口加载同一入口；只有 main 挂载工作台，
// 避免 editor 里的 Workbench 重复监听 region-captured 等广播事件（Tauri JS listen 默认 Any 目标会收到 emit_to("main") 的事件）。
const isEditor = label === "editor";
const isMain = label === "main";
if (typeof document !== "undefined") document.documentElement.dataset.win = label;

// ===== 辅助窗：倒计时 / 白闪 =====
const countdownTotal = ref(3);
const countdownLeft = ref(3);
const flashPing = ref(false);
let unlistenCountdownStart: (() => void) | null = null;
let unlistenCountdownTick: (() => void) | null = null;
let unlistenFlash: (() => void) | null = null;
let flashTimer: ReturnType<typeof setTimeout> | null = null;
function cancelCountdown() { invoke("cancel_countdown").catch(() => { /* ignore */ }); }
function onFlashPing() {
  flashPing.value = false;
  nextTick(() => { flashPing.value = true; });
  if (flashTimer) clearTimeout(flashTimer);
  flashTimer = setTimeout(() => { invoke("close_flash").catch(() => { /* ignore */ }); }, 280);
}

interface OverlayPayload {
  dataUrl: string;
  width: number;
  height: number;
  scaleFactor: number;
  monitorX: number;
  monitorY: number;
  mode?: string;
}
const ovMode = ref<"crop" | "ocr" | "long" | "preset">("crop");
// 长截图两步：先框选→点「确认区域」，再点选区四边箭头定滚动方向（↑↓←→）
const longConfirmed = ref(false);
const isLong = computed(() => ovMode.value === "long");
type LongScrollDir = "up" | "down" | "left" | "right";

// ===== 选区基础状态 =====
const frozen = ref<OverlayPayload | null>(null);
const imgRef = ref<HTMLImageElement | null>(null);
const loupeRef = ref<HTMLCanvasElement | null>(null);
const imgReady = ref(false);

const box = ref({ x: 0, y: 0, w: 0, h: 0 });
const cursor = ref({ x: 0, y: 0 });
const loupeOn = ref(false);
let dragMode: "new" | "move" | "crop-new" | null = null;
let dragStart = { x: 0, y: 0 };
let moveOffset = { dx: 0, dy: 0 };
let cropOldBox: { x: number; y: number; w: number; h: number } | null = null;
let cropCleared = false;
let unlistenShow: (() => void) | null = null;

const hasSel = computed(() => box.value.w >= 2 && box.value.h >= 2);
const loupeStyle = computed(() => {
  const c = cursor.value;
  const w = window.innerWidth, h = window.innerHeight;
  const lx = c.x + 22 + 132 > w ? c.x - 22 - 132 : c.x + 22;
  const ly = c.y + 22 + 156 > h ? c.y - 22 - 156 : c.y + 22;
  return { left: lx + "px", top: ly + "px" };
});
const sizeText = computed(() => {
  if (!frozen.value) return "";
  const rx = frozen.value.width / window.innerWidth;
  const ry = frozen.value.height / window.innerHeight;
  return `${Math.round(box.value.w * rx)} × ${Math.round(box.value.h * ry)}`;
});

// ===== 快捷工具栏 / 对象层 =====
type OvTool = "select" | "rect" | "ellipse" | "arrow" | "line" | "pen" | "text" | "mosaic" | "crop";
const OV_TOOLS: { id: OvTool; name: string; svg: string }[] = [
  { id: "select", name: "移动选区", svg: "M5 3l14 9-6 1-3 6z" },
  { id: "rect", name: "矩形", svg: "M4 6h16v12H4z" },
  { id: "ellipse", name: "椭圆", svg: "M12 5c4.4 0 8 3.1 8 7s-3.6 7-8 7-8-3.1-8-7 3.6-7 8-7z" },
  { id: "arrow", name: "箭头", svg: "M4 20L20 4M13 4h7v7" },
  { id: "line", name: "直线", svg: "M4 20L20 4" },
  { id: "pen", name: "画笔", svg: "M4 20l4-1 11-11-3-3L5 16z" },
  { id: "text", name: "文字", svg: "M5 6h14M12 6v13" },
  { id: "mosaic", name: "马赛克", svg: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z" },
];
const OV_COLORS = ["#ff3b3b", "#ffd93d", "#2e7cf6", "#22b573", "#ffffff", "#1c2230"];

interface OvObj {
  type: "rect" | "ellipse" | "arrow" | "line" | "pen" | "mosaic" | "text";
  color: string;
  width: number;
  x: number;
  y: number;
  w: number;
  h: number;
  points?: { x: number; y: number }[];
  text?: string;
  size?: number;
}

const ovTool = ref<OvTool>("select");
const ovColor = ref("#ff3b3b");
const ovWidth = ref(3);
const objects = ref<OvObj[]>([]);
const undoStack = ref<OvObj[][]>([]);
const redoStack = ref<OvObj[][]>([]);
const draft = ref<OvObj | null>(null);
let draftBefore: OvObj[] | null = null;
const inkRef = ref<HTMLCanvasElement | null>(null);
const toolbarRef = ref<HTMLElement | null>(null);
const toolbarW = ref(760);
const ovBusy = ref(false);
const ovMsg = ref("");
let ovMsgTimer: ReturnType<typeof setTimeout> | null = null;
let mosaicTmp: HTMLCanvasElement | null = null;

const textDraft = ref<{ x: number; y: number; value: string } | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
// 输入法组合输入态：keyup 时 isComposing 可能已变 false，故用 composition 事件记录
const textComposing = ref(false);
function onTextCompStart() { textComposing.value = true; }
function onTextCompEnd() { textComposing.value = false; }
function onTextKeyEnter(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229 || textComposing.value) return;
  e.preventDefault();
  commitText();
}

// ===== OCR / 翻译面板 =====
const ocrOpen = ref(false);
const ocrBusy = ref(false);
const ocrError = ref("");
const ocrEngine = ref("");
const ocrLines = ref<string[]>([]);
const trOpen = ref(false);
const trBusy = ref(false);
const trError = ref("");
const trTo = ref("en");
const trResult = ref("");
const trEngine = ref("");
const trNote = ref("");

function clamp(v: number, lo: number, hi: number) { return Math.max(lo, Math.min(hi, v)); }

function flashMsg(msg: string) {
  ovMsg.value = msg;
  if (ovMsgTimer) clearTimeout(ovMsgTimer);
  ovMsgTimer = setTimeout(() => { ovMsg.value = ""; }, 1900);
}

function snapshot(): OvObj[] { return JSON.parse(JSON.stringify(objects.value)) as OvObj[]; }
function pushUndo(before: OvObj[]) {
  undoStack.value.push(before);
  if (undoStack.value.length > 60) undoStack.value.shift();
  redoStack.value = [];
}
function undoSomething() {
  if (!undoStack.value.length) return;
  redoStack.value.push(snapshot());
  objects.value = undoStack.value.pop()!;
  draft.value = null; textDraft.value = null;
  redrawInk();
}
function redoSomething() {
  if (!redoStack.value.length) return;
  undoStack.value.push(snapshot());
  objects.value = redoStack.value.pop()!;
  draft.value = null; textDraft.value = null;
  redrawInk();
}

function resetPanels() {
  ocrOpen.value = false; trOpen.value = false;
  ocrError.value = ""; ocrEngine.value = ""; ocrLines.value = [];
  trError.value = ""; trResult.value = ""; trEngine.value = ""; trNote.value = "";
}
function resetAnnotations() {
  objects.value = []; undoStack.value = []; redoStack.value = [];
  draft.value = null; draftBefore = null; textDraft.value = null;
  resetPanels();
}

// ===== 渲染 =====
function normalizeBox(o: OvObj) {
  const x0 = Math.min(o.x, o.x + o.w);
  const y0 = Math.min(o.y, o.y + o.h);
  o.w = Math.abs(o.w); o.h = Math.abs(o.h);
  o.x = x0; o.y = y0;
}

function drawMosaic(ctx: CanvasRenderingContext2D, o: OvObj) {
  const img = imgRef.value; const p = frozen.value;
  if (!img || !p || !imgReady.value) return;
  const x = Math.min(o.x, o.x + o.w), y = Math.min(o.y, o.y + o.h);
  const w = Math.abs(o.w), h = Math.abs(o.h);
  if (w < 2 || h < 2) return;
  const rx = p.width / window.innerWidth, ry = p.height / window.innerHeight;
  const block = 12;
  const tw = Math.max(1, Math.round(w / block)), th = Math.max(1, Math.round(h / block));
  if (!mosaicTmp) mosaicTmp = document.createElement("canvas");
  mosaicTmp.width = tw; mosaicTmp.height = th;
  const tc = mosaicTmp.getContext("2d");
  if (!tc) return;
  tc.imageSmoothingEnabled = true;
  tc.clearRect(0, 0, tw, th);
  tc.drawImage(img, x * rx, y * ry, w * rx, h * ry, 0, 0, tw, th);
  ctx.save();
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(mosaicTmp, 0, 0, tw, th, x, y, w, h);
  ctx.restore();
}

function drawObj(ctx: CanvasRenderingContext2D, o: OvObj) {
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (o.type === "rect") {
    ctx.strokeStyle = o.color; ctx.lineWidth = o.width;
    ctx.strokeRect(Math.min(o.x, o.x + o.w), Math.min(o.y, o.y + o.h), Math.abs(o.w), Math.abs(o.h));
  } else if (o.type === "ellipse") {
    const x = Math.min(o.x, o.x + o.w), y = Math.min(o.y, o.y + o.h);
    const w = Math.abs(o.w), h = Math.abs(o.h);
    if (w >= 1 && h >= 1) {
      ctx.strokeStyle = o.color; ctx.lineWidth = o.width;
      ctx.beginPath(); ctx.ellipse(x + w / 2, y + h / 2, w / 2, h / 2, 0, 0, Math.PI * 2); ctx.stroke();
    }
  } else if (o.type === "line") {
    ctx.strokeStyle = o.color; ctx.lineWidth = o.width;
    ctx.beginPath(); ctx.moveTo(o.x, o.y); ctx.lineTo(o.x + o.w, o.y + o.h); ctx.stroke();
  } else if (o.type === "arrow") {
    const ex = o.x + o.w, ey = o.y + o.h;
    const ang = Math.atan2(o.h, o.w);
    const head = Math.max(12, o.width * 4.2);
    ctx.strokeStyle = o.color; ctx.lineWidth = o.width;
    ctx.beginPath(); ctx.moveTo(o.x, o.y); ctx.lineTo(ex, ey); ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(ex - head * Math.cos(ang - 0.45), ey - head * Math.sin(ang - 0.45));
    ctx.lineTo(ex, ey);
    ctx.lineTo(ex - head * Math.cos(ang + 0.45), ey - head * Math.sin(ang + 0.45));
    ctx.stroke();
  } else if (o.type === "pen") {
    const pts = o.points || [];
    if (pts.length >= 2) {
      ctx.strokeStyle = o.color; ctx.lineWidth = o.width;
      ctx.beginPath(); ctx.moveTo(pts[0].x, pts[0].y);
      for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i].x, pts[i].y);
      ctx.stroke();
    }
  } else if (o.type === "mosaic") {
    drawMosaic(ctx, o);
  } else if (o.type === "text") {
    const lines = (o.text || "").split(/\r?\n/);
    const size = o.size || 22;
    ctx.font = `bold ${size}px "Microsoft YaHei","PingFang SC","Segoe UI",sans-serif`;
    ctx.textBaseline = "top";
    const lh = Math.round(size * 1.32);
    for (let idx = 0; idx < lines.length; idx++) {
      const ln = lines[idx];
      const y = o.y + idx * lh;
      ctx.strokeStyle = "rgba(0,0,0,.82)";
      ctx.lineWidth = Math.max(3, size / 7);
      ctx.strokeText(ln, o.x, y);
      ctx.fillStyle = o.color;
      ctx.fillText(ln, o.x, y);
    }
  }
  ctx.restore();
}

function redrawInk() {
  const cv = inkRef.value;
  if (!cv) return;
  const dpr = window.devicePixelRatio || 1;
  const cw = window.innerWidth, ch = window.innerHeight;
  const tw = Math.max(1, Math.round(cw * dpr)), th = Math.max(1, Math.round(ch * dpr));
  if (cv.width !== tw || cv.height !== th) { cv.width = tw; cv.height = th; }
  const ctx = cv.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, cv.width, cv.height);
  if (!hasSel.value) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.save();
  ctx.beginPath();
  ctx.rect(box.value.x, box.value.y, box.value.w, box.value.h);
  ctx.clip();
  for (const o of objects.value) drawObj(ctx, o);
  if (draft.value) drawObj(ctx, draft.value);
  ctx.restore();
}

function shiftObjects(dx: number, dy: number) {
  for (const o of objects.value) {
    o.x += dx; o.y += dy;
    if (o.points) for (const p of o.points) { p.x += dx; p.y += dy; }
  }
}

// ===== 工具条 / 面板定位 =====
function measureToolbar() {
  nextTick(() => {
    const w = toolbarRef.value?.offsetWidth;
    if (w && w > 80) toolbarW.value = w;
    redrawInk();
  });
}
const barPos = computed(() => {
  const bw = toolbarW.value, bh = 46;
  const b = box.value;
  const vw = window.innerWidth, vh = window.innerHeight;
  let left = b.x + b.w / 2 - bw / 2;
  left = Math.max(8, Math.min(left, Math.max(8, vw - bw - 8)));
  let top = b.y + b.h + 14;
  let below = true;
  if (top + bh + 8 > vh) {
    below = false;
    const up = b.y - bh - 14;
    top = up >= 8 ? up : Math.max(8, Math.min(vh - bh - 8, top));
  }
  return { left, top, below };
});
const panelPos = computed(() => {
  const bp = barPos.value;
  const pw = Math.min(390, window.innerWidth - 16);
  const left = Math.max(8, Math.min(bp.left, window.innerWidth - pw - 8));
  const roomBelow = window.innerHeight - (bp.top + 46 + 8) - 8;
  const roomAbove = bp.top - 16;
  // 优先放在工具条下方；下方空间不够（会压住工具条）就放到工具条上方
  if (roomBelow >= 200 || roomBelow >= roomAbove) {
    return { left: left + "px", top: bp.top + 46 + 8 + "px", maxHeight: Math.max(140, Math.min(320, roomBelow)) + "px" };
  }
  return { left: left + "px", bottom: window.innerHeight - bp.top + 8 + "px", maxHeight: Math.max(140, Math.min(320, roomAbove)) + "px" };
});

function pickOvTool(t: OvTool) {
  if (!hasSel.value) return;
  if (textDraft.value) commitText();
  if (t !== "select" && t !== "crop" && ovTool.value === t) {
    ovTool.value = "select";
  } else {
    ovTool.value = t;
  }
  if (ovTool.value !== "text") textDraft.value = null;
  if (ovTool.value !== "select" && ovTool.value !== "text") { ocrOpen.value = false; trOpen.value = false; }
}

// ===== 文字 / OCR / 翻译 =====
function addTextObject(text: string, x?: number, y?: number) {
  const t = text.trim();
  if (!t) return;
  const before = snapshot();
  objects.value.push({
    type: "text", color: ovColor.value, width: ovWidth.value,
    x: x ?? box.value.x + 14, y: y ?? box.value.y + 14, w: 0, h: 0, text: t, size: 20,
  });
  pushUndo(before);
  redrawInk();
}
function commitText() {
  const d = textDraft.value;
  if (!d) return;
  const val = d.value.trim();
  textDraft.value = null;
  if (!val) return;
  addTextObject(val, d.x, d.y);
}
function cancelText() { textDraft.value = null; }

async function copyOut(text: string, okMsg: string) {
  const t = text.trim();
  if (!t) { flashMsg("没有可复制的文字"); return; }
  try {
    await navigator.clipboard.writeText(t);
    flashMsg(okMsg);
  } catch {
    const ta = document.createElement("textarea");
    ta.value = t; ta.style.position = "fixed"; ta.style.opacity = "0";
    document.body.appendChild(ta); ta.select();
    let ok = false;
    try { ok = document.execCommand("copy"); } catch { ok = false; }
    document.body.removeChild(ta);
    flashMsg(ok ? okMsg : "复制失败，请手动选择");
  }
}

async function captureBasePng(): Promise<string> {
  const p = frozen.value!;
  const rx = p.width / window.innerWidth, ry = p.height / window.innerHeight;
  const px = Math.max(0, Math.round(box.value.x * rx));
  const py = Math.max(0, Math.round(box.value.y * ry));
  const pw = Math.max(1, Math.min(p.width - px, Math.round(box.value.w * rx)));
  const ph = Math.max(1, Math.min(p.height - py, Math.round(box.value.h * ry)));
  return await invoke<string>("crop_frozen", { x: px, y: py, width: pw, height: ph });
}

async function ocrCore(): Promise<boolean> {
  ocrError.value = ""; ocrEngine.value = "";
  try {
    const base = await captureBasePng();
    const r = await invoke<{ fullText: string; blocks: { text: string }[]; engine: string }>("ocr_image_base64", { dataUrl: base });
    const raw = r.blocks && r.blocks.length ? r.blocks.map((b) => b.text) : (r.fullText || "").split(/\r?\n/);
    const lines = raw.map((s) => (s || "").trim()).filter(Boolean);
    if (!lines.length) { ocrError.value = "未识别到文字：可调整选区，或确认系统已安装中文 OCR 语言包"; return false; }
    ocrLines.value = lines;
    ocrEngine.value = r.engine || "windows-ocr";
    return true;
  } catch (e) {
    ocrError.value = "识别失败：" + (typeof e === "string" ? e : String(e));
    return false;
  }
}
async function ensureOcr(): Promise<boolean> {
  if (ocrLines.value.some((s) => s.trim())) return true;
  ocrBusy.value = true;
  const ok = await ocrCore();
  ocrBusy.value = false;
  return ok;
}
async function rerunOcr() {
  if (ocrBusy.value) return;
  ocrLines.value = [];
  ocrBusy.value = true;
  await ocrCore();
  ocrBusy.value = false;
}
function openOcr() {
  if (!hasSel.value) return;
  if (textDraft.value) commitText();
  trOpen.value = false; ocrOpen.value = true;
  if (!ocrLines.value.some((s) => s.trim())) void ensureOcr();
}
function copyOcr() {
  const t = ocrLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
  void copyOut(t, "识别结果已复制");
}
function insertOcr() {
  const t = ocrLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
  if (!t) { flashMsg("没有可插入的文字"); return; }
  addTextObject(t);
  ocrOpen.value = false;
  flashMsg("识别文字已叠加到选区");
}

async function doTranslateInner() {
  trError.value = "";
  const text = ocrLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
  if (!text) { trError.value = "没有可翻译的文字"; return; }
  try {
    const r = await invoke<{ text: string; engine: string; to: string; note?: string }>("translate_text", { text, to: trTo.value, from: null });
    trResult.value = r.text || "";
    trEngine.value = r.engine || "";
    trNote.value = r.note || "";
  } catch (e) {
    trError.value = "翻译失败：" + (typeof e === "string" ? e : String(e));
  }
}
async function doTranslate() {
  if (trBusy.value) return;
  trBusy.value = true;
  try { await doTranslateInner(); } finally { trBusy.value = false; }
}
async function openTranslate() {
  if (!hasSel.value) return;
  if (textDraft.value) commitText();
  ocrOpen.value = false; trOpen.value = true;
  trError.value = ""; trResult.value = ""; trEngine.value = ""; trNote.value = "";
  trBusy.value = true;
  try {
    if (!ocrLines.value.some((s) => s.trim())) {
      const ok = await ocrCore();
      if (!ok) { trError.value = ocrError.value || "未识别到文字，无法翻译"; return; }
    }
    await doTranslateInner();
  } finally {
    trBusy.value = false;
  }
}
function rerunTranslate() { void doTranslate(); }
function insertTranslation() {
  const t = trResult.value.trim();
  if (!t) { flashMsg("译文为空"); return; }
  addTextObject(t);
  trOpen.value = false;
  flashMsg("译文已叠加到选区");
}

// ===== 合成 / 保存 / 完成 =====
async function renderSelection(): Promise<{ dataUrl: string; width: number; height: number } | null> {
  const p = frozen.value, img = imgRef.value;
  if (!p || !img || !imgReady.value || !hasSel.value) return null;
  const rx = p.width / window.innerWidth, ry = p.height / window.innerHeight;
  const px = Math.max(0, Math.round(box.value.x * rx));
  const py = Math.max(0, Math.round(box.value.y * ry));
  const pw = Math.max(1, Math.min(p.width - px, Math.round(box.value.w * rx)));
  const ph = Math.max(1, Math.min(p.height - py, Math.round(box.value.h * ry)));
  const c = document.createElement("canvas");
  c.width = pw; c.height = ph;
  const ctx = c.getContext("2d");
  if (!ctx) return null;
  ctx.drawImage(img, px, py, pw, ph, 0, 0, pw, ph);
  if (objects.value.length) {
    ctx.save();
    ctx.setTransform(pw / box.value.w, 0, 0, ph / box.value.h, -box.value.x * pw / box.value.w, -box.value.y * ph / box.value.h);
    ctx.beginPath(); ctx.rect(box.value.x, box.value.y, box.value.w, box.value.h); ctx.clip();
    for (const o of objects.value) drawObj(ctx, o);
    ctx.restore();
  }
  return { dataUrl: c.toDataURL("image/png"), width: pw, height: ph };
}

async function startLongDir(dir: LongScrollDir) {
  const p = frozen.value;
  if (!p || !hasSel.value || ovBusy.value) return;
  ovBusy.value = true;
  try {
    await emitTo("main", "overlay-long-region", {
      x: Math.round(box.value.x),
      y: Math.round(box.value.y),
      width: Math.round(box.value.w),
      height: Math.round(box.value.h),
      direction: dir,
      monitorX: p.monitorX,
      monitorY: p.monitorY,
      scaleFactor: p.scaleFactor,
    }).catch(() => { /* ignore */ });
    await invoke("close_overlay").catch(() => { /* ignore */ });
  } finally { ovBusy.value = false; }
}

async function finishToCanvas() {
  if (ovBusy.value) return;
  if (textDraft.value) commitText();
  // 区域长截图模式：只回传选区矩形（逻辑坐标，相对本显示器）+ 方向 + 显示器物理原点/缩放，
  // 主窗据此逐屏抓该区域、在选区中心发滚轮、再拼接；不在覆盖层烘焙标注
  // 固定区域鼠标画：只回传选区矩形（逻辑坐标，相对本显示器）+ 显示器原点，主窗回填预设
  if (ovMode.value === "preset") {
    const p = frozen.value;
    if (!p || !hasSel.value) { flashMsg("请先拖动框选要保存为固定区域的范围"); return; }
    ovBusy.value = true;
    try {
      await emitTo("main", "overlay-preset-region", {
        x: Math.round(box.value.x),
        y: Math.round(box.value.y),
        width: Math.round(box.value.w),
        height: Math.round(box.value.h),
        monitorX: p.monitorX,
        monitorY: p.monitorY,
        scaleFactor: p.scaleFactor,
      }).catch(() => { /* ignore */ });
      await invoke("close_overlay").catch(() => { /* ignore */ });
    } finally { ovBusy.value = false; }
    return;
  }
  if (isLong.value) {
    if (!hasSel.value) { flashMsg("请先框选要长截取的区域"); return; }
    // 第一步只确认区域；确认后四边出现方向箭头，点哪个方向往哪个方向滚
    if (!longConfirmed.value) {
      longConfirmed.value = true;
      flashMsg("区域已确认：点框边箭头选滚动方向（也可按方向键）");
      return;
    }
    await startLongDir("down"); // 已确认后再按 Enter/点按钮 = 默认向下采集
    return;
  }
  // 取字模式：只裁出选区并回传主窗做 OCR，不烘焙标注
  if (ovMode.value === "ocr") {
    const p = frozen.value;
    if (!p || !hasSel.value) { flashMsg("请先框选要识别的文字区域"); return; }
    ovBusy.value = true;
    try {
      const rx = p.width / window.innerWidth, ry = p.height / window.innerHeight;
      const px = Math.max(0, Math.round(box.value.x * rx));
      const py = Math.max(0, Math.round(box.value.y * ry));
      const pw = Math.max(1, Math.min(p.width - px, Math.round(box.value.w * rx)));
      const ph = Math.max(1, Math.min(p.height - py, Math.round(box.value.h * ry)));
      const dataUrl = await invoke<string>("crop_frozen", { x: px, y: py, width: pw, height: ph });
      await emitTo("main", "overlay-ocr-crop", { dataUrl, width: pw, height: ph }).catch(() => { /* ignore */ });
      await invoke("close_overlay").catch(() => { /* ignore */ });
    } catch (e) {
      flashMsg("取字失败：" + (typeof e === "string" ? e : String(e)));
    } finally { ovBusy.value = false; }
    return;
  }
  const out = await renderSelection();
  if (!out) return;
  ovBusy.value = true;
  try {
    await emitTo("main", "overlay-cropped", { dataUrl: out.dataUrl, width: out.width, height: out.height, quick: true }).catch(() => { /* ignore */ });
    await invoke("close_overlay").catch(() => {});
  } finally { ovBusy.value = false; }
}

async function saveClose() {
  if (ovBusy.value) return;
  if (textDraft.value) commitText();
  const out = await renderSelection();
  if (!out) return;
  ovBusy.value = true;
  try {
    const path = await invoke<string>("save_canvas_png", { dataUrl: out.dataUrl });
    await invoke("save_asset", { path, thumb: path, width: out.width, height: out.height });
    await invoke("add_batch_item", { path, width: out.width, height: out.height, kind: "image" }).catch(() => { /* ignore */ });
    await emitTo("main", "overlay-saved", { path, width: out.width, height: out.height }).catch(() => { /* ignore */ });
    await invoke("close_overlay").catch(() => {});
  } catch (e) {
    flashMsg("保存失败：" + (typeof e === "string" ? e : String(e)));
  } finally { ovBusy.value = false; }
}

async function actionToMain(action: "long" | "history") {
  if (ovBusy.value) return;
  ovBusy.value = true;
  try {
    await emitTo("main", "overlay-action", { action }).catch(() => { /* ignore */ });
    await invoke("close_overlay").catch(() => {});
  } finally { ovBusy.value = false; }
}

// ===== 选区交互 =====
function clampBox() {
  const maxX = window.innerWidth - box.value.w;
  const maxY = window.innerHeight - box.value.h;
  box.value.x = Math.max(0, Math.min(box.value.x, Math.max(0, maxX)));
  box.value.y = Math.max(0, Math.min(box.value.y, Math.max(0, maxY)));
}

function loadPayload(p: OverlayPayload) {
  frozen.value = p;
  ovMode.value =
    p.mode === "ocr" || p.mode === "preset" ? p.mode
    : p.mode === "long" || p.mode === "long-vertical" || p.mode === "long-horizontal" ? "long"
    : "crop";
  longConfirmed.value = false;
  imgReady.value = false;
  dragMode = null;
  box.value = { x: 0, y: 0, w: 0, h: 0 };
  ovTool.value = "select";
  toolbarW.value = 760;
  resetAnnotations();
  undoStack.value = []; redoStack.value = [];
  nextTick(() => {
    const img = imgRef.value;
    if (img && img.complete && img.naturalWidth > 0) imgReady.value = true;
    redrawInk();
  });
}

function onImgLoad() {
  imgReady.value = true;
  nextTick(() => redrawInk());
}

function pointInBox(x: number, y: number) {
  const b = box.value;
  return hasSel.value && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
}
function isUiTarget(e: MouseEvent) {
  const t = e.target as HTMLElement | null;
  return !!t && typeof t.closest === "function" && !!t.closest(".ov-toolbar,.ov-panel,.ov-text-input,.ov-edge-dir");
}

function startNewSelection(e: MouseEvent) {
  longConfirmed.value = false; // 重新框选要重新确认区域
  dragMode = "new";
  dragStart = { x: e.clientX, y: e.clientY };
  cropOldBox = null;
  box.value = { x: e.clientX, y: e.clientY, w: 0, h: 0 };
  resetAnnotations();
  redrawInk();
}

function onDown(e: MouseEvent) {
  if (e.button !== 0 || !frozen.value || isUiTarget(e)) return;
  if (textDraft.value) commitText();
  if (!hasSel.value) { startNewSelection(e); return; }
  const t = ovTool.value;
  if (t === "select") {
    if (pointInBox(e.clientX, e.clientY)) {
      dragMode = "move";
      moveOffset = { dx: e.clientX - box.value.x, dy: e.clientY - box.value.y };
    } else {
      startNewSelection(e);
    }
    return;
  }
  if (t === "crop") {
    dragMode = "crop-new";
    dragStart = { x: e.clientX, y: e.clientY };
    cropOldBox = { ...box.value };
    cropCleared = false;
    return;
  }
  if (!pointInBox(e.clientX, e.clientY)) return;
  const x = clamp(e.clientX, box.value.x, box.value.x + box.value.w);
  const y = clamp(e.clientY, box.value.y, box.value.y + box.value.h);
  if (t === "text") {
    textDraft.value = { x, y, value: "" };
    nextTick(() => textInputRef.value?.focus());
    return;
  }
  draftBefore = snapshot();
  if (t === "pen") {
    draft.value = { type: "pen", color: ovColor.value, width: ovWidth.value, x, y, w: 0, h: 0, points: [{ x, y }] };
  } else if (t === "rect" || t === "ellipse" || t === "mosaic" || t === "arrow" || t === "line") {
    draft.value = { type: t, color: ovColor.value, width: ovWidth.value, x, y, w: 0, h: 0 };
  }
}

function onMove(e: MouseEvent) {
  if (isUiTarget(e)) return;
  cursor.value = { x: e.clientX, y: e.clientY };
  const showLoupe = !draft.value && !dragMode && (ovTool.value === "select" || ovTool.value === "crop" || !hasSel.value);
  loupeOn.value = !!frozen.value && showLoupe;
  if (loupeOn.value) drawLoupe(e.clientX, e.clientY);

  if (dragMode === "move") {
    const oldX = box.value.x, oldY = box.value.y;
    box.value.x = e.clientX - moveOffset.dx;
    box.value.y = e.clientY - moveOffset.dy;
    clampBox();
    const dx = box.value.x - oldX, dy = box.value.y - oldY;
    if (dx || dy) { shiftObjects(dx, dy); redrawInk(); }
    return;
  }
  if (dragMode === "new") {
    const x0 = Math.max(0, Math.min(dragStart.x, e.clientX));
    const y0 = Math.max(0, Math.min(dragStart.y, e.clientY));
    const x1 = Math.min(window.innerWidth, Math.max(dragStart.x, e.clientX));
    const y1 = Math.min(window.innerHeight, Math.max(dragStart.y, e.clientY));
    box.value = { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    redrawInk();
    return;
  }
  if (dragMode === "crop-new") {
    const x0 = Math.max(0, Math.min(dragStart.x, e.clientX));
    const y0 = Math.max(0, Math.min(dragStart.y, e.clientY));
    const x1 = Math.min(window.innerWidth, Math.max(dragStart.x, e.clientX));
    const y1 = Math.min(window.innerHeight, Math.max(dragStart.y, e.clientY));
    const w = x1 - x0, h = y1 - y0;
    if (w >= 4 && h >= 4) {
      if (!cropCleared) { resetAnnotations(); cropCleared = true; }
      box.value = { x: x0, y: y0, w, h };
      redrawInk();
    }
    return;
  }
  if (draft.value) {
    const x = clamp(e.clientX, box.value.x, box.value.x + box.value.w);
    const y = clamp(e.clientY, box.value.y, box.value.y + box.value.h);
    if (draft.value.type === "pen") {
      const pts = draft.value.points || [];
      const last = pts[pts.length - 1];
      if (!last || Math.hypot(x - last.x, y - last.y) >= 1.5) pts.push({ x, y });
    } else {
      draft.value.w = x - draft.value.x;
      draft.value.h = y - draft.value.y;
    }
    redrawInk();
  }
}

function onUp() {
  if (draft.value) {
    const d = JSON.parse(JSON.stringify(draft.value)) as OvObj;
    let ok = true;
    if (d.type === "pen") {
      ok = (d.points?.length || 0) >= 2;
    } else if (d.type === "rect" || d.type === "ellipse" || d.type === "mosaic") {
      ok = Math.abs(d.w) >= 5 && Math.abs(d.h) >= 5;
      if (ok) normalizeBox(d);
    } else {
      ok = Math.hypot(d.w, d.h) >= 6;
    }
    draft.value = null;
    if (ok && draftBefore) {
      objects.value.push(d);
      pushUndo(draftBefore);
    }
    draftBefore = null;
    redrawInk();
    return;
  }
  if (!dragMode) return;
  if (dragMode === "crop-new") {
    dragMode = null;
    if (!cropCleared) {
      if (cropOldBox) box.value = cropOldBox;
    } else {
      ovTool.value = "select";
    }
    cropOldBox = null; cropCleared = false;
    measureToolbar();
    redrawInk();
    return;
  }
  if (dragMode === "new") {
    dragMode = null;
    if (box.value.w < 4 || box.value.h < 4) {
      box.value = { x: 0, y: 0, w: 0, h: 0 };
    } else {
      measureToolbar();
    }
    redrawInk();
    return;
  }
  dragMode = null;
  if (box.value.w < 4 || box.value.h < 4) {
    box.value = { x: 0, y: 0, w: 0, h: 0 };
    redrawInk();
    return;
  }
  measureToolbar();
}

function drawLoupe(cx: number, cy: number) {
  const cv = loupeRef.value;
  const img = imgRef.value;
  const p = frozen.value;
  if (!cv || !img || !p || !imgReady.value) return;
  const ctx = cv.getContext("2d");
  if (!ctx) return;
  const rx = p.width / window.innerWidth;
  const ry = p.height / window.innerHeight;
  const ix = cx * rx;
  const iy = cy * ry;
  const half = 10;
  const sx = ix - half;
  const sy = iy - half;
  ctx.imageSmoothingEnabled = false;
  ctx.fillStyle = "#111";
  ctx.fillRect(0, 0, cv.width, cv.height);
  ctx.drawImage(img, sx, sy, half * 2, half * 2, 0, 0, cv.width, cv.height);
  const cell = cv.width / (half * 2);
  ctx.strokeStyle = "rgba(74,158,255,.95)";
  ctx.lineWidth = 1.5;
  ctx.strokeRect(half * cell, half * cell, cell, cell);
  ctx.strokeStyle = "rgba(255,255,255,.75)";
  ctx.beginPath();
  ctx.moveTo(cv.width / 2, 0); ctx.lineTo(cv.width / 2, cv.height);
  ctx.moveTo(0, cv.height / 2); ctx.lineTo(cv.width, cv.height / 2);
  ctx.stroke();
}

async function cancel() {
  // 固定区域鼠标画取消：通知主窗回设置页（不改原坐标）
  if (ovMode.value === "preset") {
    await emitTo("main", "overlay-preset-cancelled", {}).catch(() => { /* ignore */ });
  } else {
    // 框选取消不弹主窗：回到小窗（截后不打断当前工作的同一口径）
    await invoke("show_tray").catch(() => { /* ignore */ });
  }
  dragMode = null;
  draft.value = null; textDraft.value = null;
  box.value = { x: 0, y: 0, w: 0, h: 0 };
  loupeOn.value = false;
  resetAnnotations();
  undoStack.value = []; redoStack.value = [];
  redrawInk();
  await invoke("close_overlay").catch(() => {});
}

function onKeydown(e: KeyboardEvent) {
  const t = e.target as HTMLElement | null;
  if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT")) {
    if (e.key === "Escape") {
      e.preventDefault();
      (t as HTMLElement).blur();
      if (textDraft.value) textDraft.value = null;
    }
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    if (ocrOpen.value || trOpen.value) { ocrOpen.value = false; trOpen.value = false; return; }
    if (textDraft.value) { textDraft.value = null; return; }
    void cancel();
    return;
  }
  if (isLong.value && longConfirmed.value && e.key.startsWith("Arrow")) {
    e.preventDefault();
    const dir: LongScrollDir = e.key === "ArrowUp" ? "up" : e.key === "ArrowLeft" ? "left" : e.key === "ArrowRight" ? "right" : "down";
    void startLongDir(dir);
    return;
  }
  if (e.key === "Enter") {
    if (e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    void finishToCanvas();
    return;
  }
  const k = e.key.toLowerCase();
  if ((e.ctrlKey || e.metaKey) && k === "z") { e.preventDefault(); if (e.shiftKey) redoSomething(); else undoSomething(); return; }
  if ((e.ctrlKey || e.metaKey) && k === "y") { e.preventDefault(); redoSomething(); return; }
  if (!hasSel.value || ovTool.value !== "select") return;
  const step = e.shiftKey ? 10 : 1;
  let dx = 0, dy = 0;
  if (e.key === "ArrowLeft") dx = -step;
  else if (e.key === "ArrowRight") dx = step;
  else if (e.key === "ArrowUp") dy = -step;
  else if (e.key === "ArrowDown") dy = step;
  else return;
  e.preventDefault();
  box.value.x += dx;
  box.value.y += dy;
  clampBox();
  shiftObjects(dx, dy);
  redrawInk();
}

onMounted(async () => {
  if (isCountdown) {
    try {
      unlistenCountdownStart = await listen<number>("countdown-start", (ev) => {
        countdownTotal.value = Math.max(1, Number(ev.payload) || 3);
        countdownLeft.value = countdownTotal.value;
      });
      unlistenCountdownTick = await listen<number>("countdown-tick", (ev) => {
        countdownLeft.value = Math.max(0, Number(ev.payload) || 0);
      });
    } catch { /* ignore */ }
    return;
  }
  if (isFlash) {
    try {
      unlistenFlash = await listen("flash-ping", onFlashPing);
    } catch { /* ignore */ }
    return;
  }
  if (!isOverlay) return;
  window.addEventListener("keydown", onKeydown);
  window.addEventListener("blur", () => { loupeOn.value = false; });
  try {
    unlistenShow = await listen<OverlayPayload>("overlay-show", (ev) => loadPayload(ev.payload));
  } catch { /* ignore */ }
  try {
    const p = await invoke<OverlayPayload>("overlay_payload");
    if (p) loadPayload(p);
  } catch { /* 首次等待热键打开 */ }
});

onUnmounted(() => {
  if (isCountdown) {
    if (unlistenCountdownStart) { try { unlistenCountdownStart(); } catch { /* ignore */ } }
    if (unlistenCountdownTick) { try { unlistenCountdownTick(); } catch { /* ignore */ } }
    return;
  }
  if (isFlash) {
    if (unlistenFlash) { try { unlistenFlash(); } catch { /* ignore */ } }
    if (flashTimer) { clearTimeout(flashTimer); flashTimer = null; }
    return;
  }
  if (!isOverlay) return;
  window.removeEventListener("keydown", onKeydown);
  if (unlistenShow) { try { unlistenShow(); } catch { /* ignore */ } }
  if (ovMsgTimer) clearTimeout(ovMsgTimer);
});
</script>

<template>
  <!-- 主窗口：完整工作台 -->
  <Workbench v-if="!isOverlay && !isTray && !isCountdown && !isFlash && !isEditor" />

  <!-- 浮动批次托盘 -->
  <TrayPanel v-else-if="isTray" />

  <!-- 延时截图倒计时浮窗 -->
  <div v-else-if="isCountdown" class="cd-win" role="timer" :aria-label="'延时截图倒计时 ' + countdownLeft + ' 秒'">
    <div class="cd-ring" :style="{ '--p': countdownTotal > 0 ? String(countdownLeft / countdownTotal) : '0' }">
      <b class="cd-num">{{ countdownLeft }}</b>
      <span class="cd-sub">秒后截屏</span>
    </div>
    <button class="cd-cancel" @click="cancelCountdown">取消延时截图</button>
  </div>

  <!-- 截图白闪 -->
  <div v-else-if="isFlash" class="flash-win" :class="{ ping: flashPing }"></div>

  <!-- 覆盖层：冻结当前显示器画面 + 框选 + 选区下方快捷工具条（快改）→ 完成进画布继续编辑 -->
  <div
    v-else
    class="ov"
    @mousedown="onDown"
    @mousemove="onMove"
    @mouseup="onUp"
    @mouseleave="onUp"
    @contextmenu.prevent="cancel"
  >
    <img v-if="frozen" ref="imgRef" :src="frozen.dataUrl" class="ov-bg" draggable="false" alt="冻结画面" @load="onImgLoad" />
    <div v-if="!frozen" class="ov-wait">正在准备选区…</div>

    <template v-if="frozen && hasSel">
      <div class="ov-shade" :style="{ left: '0px', top: '0px', width: '100vw', height: box.y + 'px' }"></div>
      <div class="ov-shade" :style="{ left: '0px', top: box.y + box.h + 'px', width: '100vw', height: 'calc(100vh - ' + (box.y + box.h) + 'px)' }"></div>
      <div class="ov-shade" :style="{ left: '0px', top: box.y + 'px', width: box.x + 'px', height: box.h + 'px' }"></div>
      <div class="ov-shade" :style="{ left: box.x + box.w + 'px', top: box.y + 'px', width: 'calc(100vw - ' + (box.x + box.w) + 'px)', height: box.h + 'px' }"></div>
      <div
        class="ov-sel"
        :class="{ moving: dragMode === 'move' }"
        :style="{ left: box.x + 'px', top: box.y + 'px', width: box.w + 'px', height: box.h + 'px' }"
      >
        <span class="ov-size" :style="{ top: box.y < 28 ? '4px' : '-26px' }">{{ sizeText }}</span>
      </div>
      <!-- 长截图确认区域后：四边中点方向钮，点哪个往哪个方向滚动采集 -->
      <template v-if="isLong && longConfirmed">
        <button class="ov-edge-dir" title="向上滚动采集" aria-label="向上滚动采集"
          :style="{ left: box.x + box.w / 2 + 'px', top: box.y + 'px' }"
          @mousedown.stop @mouseup.stop @click="startLongDir('up')">↑</button>
        <button class="ov-edge-dir" title="向下滚动采集" aria-label="向下滚动采集"
          :style="{ left: box.x + box.w / 2 + 'px', top: box.y + box.h + 'px' }"
          @mousedown.stop @mouseup.stop @click="startLongDir('down')">↓</button>
        <button class="ov-edge-dir" title="向左滚动采集" aria-label="向左滚动采集"
          :style="{ left: box.x + 'px', top: box.y + box.h / 2 + 'px' }"
          @mousedown.stop @mouseup.stop @click="startLongDir('left')">←</button>
        <button class="ov-edge-dir" title="向右滚动采集" aria-label="向右滚动采集"
          :style="{ left: box.x + box.w + 'px', top: box.y + box.h / 2 + 'px' }"
          @mousedown.stop @mouseup.stop @click="startLongDir('right')">→</button>
      </template>
      <canvas ref="inkRef" class="ov-ink" aria-hidden="true"></canvas>
    </template>

    <input
      v-if="textDraft"
      ref="textInputRef"
      v-model="textDraft.value"
      class="ov-text-input"
      :style="{ left: textDraft.x + 'px', top: textDraft.y + 'px' }"
      placeholder="输入文字…"
      aria-label="文字标注输入"
      @mousedown.stop
      @keydown.enter="onTextKeyEnter"
      @keydown.esc.prevent="cancelText"
      @compositionstart="onTextCompStart"
      @compositionend="onTextCompEnd"
      @blur="commitText"
    />

    <div class="ov-hint">
      {{ ovMode === 'ocr'
        ? (hasSel ? '已框选要识别的文字区域 · Enter 确认识别 · Esc 取消' : '按住左键拖动框选要识别的文字区域 · Esc 取消')
        : ovMode === 'preset'
          ? (hasSel ? '已框选固定区域 · Enter 或点「确定区域」回填坐标 · Esc 取消' : '按住左键拖动框选要保存为固定区域的范围 · Esc 取消')
          : ovMode === 'long'
          ? (!hasSel ? '拖动框选要长截取的区域（框住可滚动内容）· Esc 取消'
            : longConfirmed ? '点选区四边箭头选滚动方向：上↑ 下↓ 左← 右→（也可按方向键）· Esc 取消'
            : '已框选长截图区域 · 点「确认区域」后在框边选滚动方向 · Esc 取消')
            : (hasSel ? '选区下方工具条可直接标注 · Enter 完成进画布继续编辑 · Esc 取消' : '按住左键拖动框选要截取的区域 · Esc 取消') }}
    </div>

    <canvas
      v-show="frozen && loupeOn && imgReady"
      ref="loupeRef"
      class="ov-loupe"
      width="128"
      height="128"
      :style="loupeStyle"
    ></canvas>

    <!-- 选区下方快捷工具条（参考主流截图工具的小工具条：截完直接改） -->
    <div
      v-if="frozen && hasSel"
      ref="toolbarRef"
      class="ov-toolbar"
      :style="{ left: barPos.left + 'px', top: barPos.top + 'px' }"
      role="toolbar"
      aria-label="快捷工具"
      @mousedown.stop
      @mousemove.stop
      @mouseup.stop
      @contextmenu.stop
    >
      <template v-if="ovMode === 'crop'">
      <button
        v-for="t in OV_TOOLS"
        :key="t.id"
        class="ov-tool"
        :class="{ on: ovTool === t.id }"
        :title="t.name"
        :aria-label="t.name"
        :aria-pressed="ovTool === t.id"
        @click="pickOvTool(t.id)"
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path :d="t.svg" /></svg>
      </button>

      <span class="ov-swatches" role="group" aria-label="颜色">
        <button
          v-for="c in OV_COLORS"
          :key="c"
          class="ov-swatch"
          :class="{ on: ovColor === c }"
          :style="{ background: c }"
          :title="'颜色 ' + c"
          :aria-label="'颜色 ' + c"
          @click="ovColor = c"
        ></button>
      </span>

      <span class="ov-sep"></span>

      <button class="ov-tool" title="长截图" aria-label="长截图" @click="actionToMain('long')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="7" y="3" width="10" height="18" rx="2" /><path d="M12 7v7M9.5 11.5L12 14l2.5-2.5" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: ovTool === 'crop' }" title="裁剪（重新框选范围）" aria-label="裁剪" @click="pickOvTool('crop')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 1 2 2v14" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: ocrOpen }" title="文字识别（OCR）" aria-label="文字识别" @click="openOcr">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16" /><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: trOpen }" title="翻译（先识别再翻译）" aria-label="翻译" @click="openTranslate">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h9M8.5 4v2M6 6c.6 3 2.6 5.4 5.5 6.8M11 6c-.8 3.4-3 6-6.5 7.6M13 20l4-9 4 9M14.4 17h5.2" /></svg>
      </button>

      <span class="ov-sep"></span>

      <button class="ov-tool" title="历史库" aria-label="历史库" @click="actionToMain('history')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6.5A2.5 2.5 0 0 1 6.5 4H9l1.5 2H18a2 2 0 0 1 2 2v9.5a2 2 0 0 1-2 2H6.5A2.5 2.5 0 0 1 4 17z" /></svg>
      </button>
      <button class="ov-tool" title="撤销 (Ctrl+Z)" aria-label="撤销" :disabled="!undoStack.length" @click="undoSomething">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3" /></svg>
      </button>
      <button class="ov-tool" title="重做 (Ctrl+Y)" aria-label="重做" :disabled="!redoStack.length" @click="redoSomething">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3" /></svg>
      </button>
      <button class="ov-tool" title="保存并入库" aria-label="保存" :disabled="ovBusy" @click="saveClose">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 20h14" /></svg>
      </button>
      </template>
      <button class="ov-tool ov-close" title="关闭（Esc）" aria-label="关闭" @click="cancel">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
      <button class="ov-done" :disabled="ovBusy" :title="ovMode === 'ocr' ? '识别框选区域文字（Enter）' : ovMode === 'preset' ? '确定区域，回填到固定区域预设（Enter）' : ovMode === 'crop' ? '完成，进入主画布继续编辑（Enter）' : longConfirmed ? '默认向下滚动采集；或点框边箭头选方向' : '确认区域，然后在框边选滚动方向（Enter）'" @click="finishToCanvas">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>
        {{ ovMode === 'ocr' ? '识别文字' : ovMode === 'preset' ? '确定区域' : ovMode === 'crop' ? '完成' : longConfirmed ? '向下采集 ↓' : '确认区域' }}
      </button>
    </div>

    <!-- OCR 结果面板：逐行可编辑 + 复制 + 插入选区 -->
    <div
      v-if="frozen && hasSel && ocrOpen"
      class="ov-panel"
      :style="panelPos"
      role="dialog"
      aria-label="文字识别结果"
      @mousedown.stop
      @mousemove.stop
      @mouseup.stop
      @contextmenu.stop
    >
      <div class="ov-panel-head">
        <b>文字识别</b>
        <span class="ov-tag">{{ ocrEngine === "windows-ocr" ? "系统 OCR · 本地" : (ocrEngine || "本地 OCR") }}</span>
        <span v-if="ocrLines.length" class="ov-tag">{{ ocrLines.length }} 行 · 可逐行修改</span>
        <span class="spacer"></span>
        <button class="ov-x" title="关闭" @click="ocrOpen = false">×</button>
      </div>
      <div v-if="ocrBusy" class="ov-loading">正在识别选区文字…</div>
      <template v-else>
        <div v-if="ocrLines.length" class="ov-lines">
          <div v-for="(_, i) in ocrLines" :key="i" class="ov-line-row">
            <span class="ov-ln">{{ i + 1 }}</span>
            <input v-model="ocrLines[i]" class="ov-line" :aria-label="'识别结果第 ' + (i + 1) + ' 行'" />
          </div>
        </div>
        <p v-if="ocrError" class="ov-err">{{ ocrError }}</p>
        <div class="ov-panel-foot">
          <button class="ov-mini p" @click="copyOcr">复制全部</button>
          <button class="ov-mini" :disabled="!ocrLines.length" @click="insertOcr">叠加到选区</button>
          <button class="ov-mini" @click="rerunOcr">重新识别</button>
        </div>
      </template>
    </div>

    <!-- 翻译面板：识别选区文字 → 翻译 → 可改 → 复制 / 叠加回选区 -->
    <div
      v-if="frozen && hasSel && trOpen"
      class="ov-panel"
      :style="panelPos"
      role="dialog"
      aria-label="翻译"
      @mousedown.stop
      @mousemove.stop
      @mouseup.stop
      @contextmenu.stop
    >
      <div class="ov-panel-head">
        <b>翻译</b>
        <span v-if="ocrLines.length" class="ov-tag">{{ ocrLines.length }} 行</span>
        <select v-model="trTo" class="ov-select" aria-label="目标语言" @change="doTranslate">
          <option value="en">→ 英文</option>
          <option value="zh">→ 中文</option>
          <option value="ja">→ 日语</option>
          <option value="ko">→ 韩语</option>
        </select>
        <span class="spacer"></span>
        <button class="ov-x" title="关闭" @click="trOpen = false">×</button>
      </div>
      <div v-if="trBusy" class="ov-loading">正在识别并翻译…</div>
      <template v-else>
        <textarea v-model="trResult" class="ov-textarea" rows="5" placeholder="译文会显示在这里，可手动修改" aria-label="译文"></textarea>
        <p v-if="trError" class="ov-err">{{ trError }}</p>
        <p v-if="trNote && !trError" class="ov-note">
          {{ trEngine === "tencent-tmt" ? "腾讯云机器翻译" : "备用接口 MyMemory（第三方免费）" }}{{ trNote && trEngine === "tencent-tmt" ? "" : "" }}
          <span v-if="trEngine !== 'tencent-tmt' && trNote">· {{ trNote }}</span>
        </p>
        <div class="ov-panel-foot">
          <button class="ov-mini p" @click="copyOut(trResult, '译文已复制')">复制译文</button>
          <button class="ov-mini" :disabled="!trResult.trim()" @click="insertTranslation">叠加到截图</button>
          <button class="ov-mini" @click="rerunTranslate">重新翻译</button>
        </div>
      </template>
    </div>

    <div v-if="ovMsg" class="ov-msg" role="status">{{ ovMsg }}</div>
  </div>
</template>

<style scoped>
.ov {
  position: fixed; inset: 0; cursor: crosshair; overflow: hidden;
  background: #0d1522; user-select: none;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
}
.ov-bg {
  position: fixed; inset: 0; width: 100vw; height: 100vh;
  object-fit: fill; pointer-events: none; user-select: none;
}
.ov-wait {
  position: fixed; inset: 0; display: flex; align-items: center; justify-content: center;
  color: #e6eefb; font-size: 14px; background: rgba(13, 21, 34, .88);
}
.ov-shade { position: fixed; background: rgba(10, 18, 32, .48); pointer-events: none; }
.ov-sel {
  position: fixed; border: 1.5px solid #2e7cf6; cursor: move;
  box-shadow: 0 0 0 1px rgba(255, 255, 255, .35) inset, 0 0 0 6px rgba(46, 124, 246, .12);
  background: rgba(46, 124, 246, .05); border-radius: 2px;
}
.ov-sel.moving { background: rgba(46, 124, 246, .12); }
.ov-edge-dir {
  position: fixed; z-index: 31; width: 38px; height: 38px; border-radius: 50%;
  transform: translate(-50%, -50%);
  display: grid; place-items: center; padding: 0;
  background: #2e7cf6; color: #fff; border: 2px solid #fff;
  font-size: 19px; font-weight: 700; line-height: 1; cursor: pointer; font-family: inherit;
  box-shadow: 0 8px 20px -6px rgba(20, 70, 160, .65), 0 0 0 4px rgba(46, 124, 246, .22);
  transition: transform .12s ease, background .12s ease;
}
.ov-edge-dir:hover { background: #1f6ae0; transform: translate(-50%, -50%) scale(1.14); }
.ov-edge-dir:active { transform: translate(-50%, -50%) scale(1.02); }
.ov-size {
  position: absolute; left: 0; background: #2e7cf6; color: #fff;
  padding: 2px 8px; border-radius: 8px; font-size: 12px; white-space: nowrap;
  font-variant-numeric: tabular-nums; pointer-events: none;
  box-shadow: 0 6px 14px -8px rgba(46, 124, 246, .8);
}
.ov-ink { position: fixed; inset: 0; width: 100vw; height: 100vh; pointer-events: none; }
.ov-hint {
  position: fixed; bottom: 20px; left: 50%; transform: translateX(-50%);
  background: rgba(18, 30, 48, .82); color: #e8eef8; padding: 8px 16px;
  -webkit-backdrop-filter: blur(16px) saturate(140%); backdrop-filter: blur(16px) saturate(140%);
  border-radius: 12px; font-size: 12px; pointer-events: none; white-space: nowrap;
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .12), 0 0 0 1px rgba(255, 255, 255, .08), 0 14px 30px -18px rgba(0, 0, 0, .6);
}
.ov-loupe {
  position: fixed; width: 128px; height: 128px; border-radius: 12px; z-index: 25;
  border: 1px solid rgba(255, 255, 255, .55); pointer-events: none;
  box-shadow: 0 8px 24px rgba(4, 12, 26, .5), 0 0 0 4px rgba(46, 124, 246, .16); background: #111;
  image-rendering: pixelated;
}
/* ===== 选区下方快捷工具条 ===== */
.ov-toolbar {
  position: fixed; z-index: 30;
  display: flex; align-items: center; gap: 2px;
  padding: 6px 8px; border-radius: 14px;
  background: rgba(255, 255, 255, .94);
  -webkit-backdrop-filter: blur(18px) saturate(150%); backdrop-filter: blur(18px) saturate(150%);
  box-shadow: 0 0 0 1px rgba(28, 52, 86, .08), 0 14px 34px -16px rgba(10, 26, 52, .45), inset 0 1px 0 rgba(255, 255, 255, .8);
  color: #2a3b50; cursor: default; white-space: nowrap;
}
.ov-tool {
  width: 32px; height: 32px; border-radius: 9px;
  display: inline-grid; place-items: center; flex: 0 0 auto;
  color: #33475e; background: transparent; border: 0; cursor: pointer;
  font-family: inherit; transition: background .12s ease, color .12s ease;
}
.ov-tool svg { width: 17px; height: 17px; display: block; }
.ov-tool:hover { background: rgba(46, 124, 246, .10); color: #1f5fd0; }
.ov-tool.on { background: rgba(46, 124, 246, .14); color: #1f5fd0; box-shadow: inset 0 0 0 1px rgba(46, 124, 246, .30); }
.ov-tool:disabled { opacity: .34; cursor: not-allowed; }
.ov-tool.ov-close:hover { background: rgba(212, 92, 92, .12); color: #b94949; }
.ov-swatches { display: inline-flex; align-items: center; gap: 4px; padding: 0 4px; }
.ov-swatch {
  width: 14px; height: 14px; border-radius: 50%; padding: 0; cursor: pointer;
  border: 1px solid rgba(28, 52, 86, .18); box-shadow: inset 0 0 0 1.5px rgba(255, 255, 255, .75);
}
.ov-swatch.on { box-shadow: 0 0 0 2px #fff, 0 0 0 3.5px #2e7cf6; }
.ov-sep { width: 1px; height: 18px; background: rgba(28, 52, 86, .12); margin: 0 4px; flex: 0 0 auto; }
.ov-done {
  display: inline-flex; align-items: center; gap: 4px; height: 32px; padding: 0 12px 0 9px;
  margin-left: 4px; border-radius: 10px; color: #fff; border: 0; cursor: pointer;
  font-family: inherit; font-size: 13px; font-weight: 600;
  background: linear-gradient(180deg, #34b98a 0%, #1f9f72 100%);
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .35), 0 8px 16px -10px rgba(31, 159, 114, .8);
}
.ov-done svg { width: 15px; height: 15px; }
.ov-done:hover { filter: brightness(1.04); }
.ov-done:disabled { opacity: .55; cursor: not-allowed; }
/* ===== 文字输入 ===== */
.ov-text-input {
  position: fixed; z-index: 35; min-width: 160px; max-width: 46vw;
  padding: 2px 6px; border-radius: 6px;
  border: 1.5px solid #2e7cf6; background: rgba(255, 255, 255, .96); color: #18273a;
  font-family: inherit; font-size: 20px; font-weight: 700; line-height: 1.3;
  box-shadow: 0 8px 20px -10px rgba(10, 26, 52, .5);
  user-select: text;
}
/* ===== 面板（OCR / 翻译） ===== */
.ov-panel {
  position: fixed; z-index: 36; width: min(390px, calc(100vw - 16px));
  max-height: min(320px, calc(100vh - 16px)); display: flex; flex-direction: column;
  padding: 12px; border-radius: 16px; background: rgba(255, 255, 255, .96);
  -webkit-backdrop-filter: blur(18px) saturate(150%); backdrop-filter: blur(18px) saturate(150%);
  box-shadow: 0 0 0 1px rgba(28, 52, 86, .08), 0 18px 44px -18px rgba(10, 26, 52, .5), inset 0 1px 0 rgba(255, 255, 255, .8);
  color: #2a3b50; font-size: 13px; cursor: default;
}
.ov-panel-head { display: flex; align-items: center; gap: 6px; margin-bottom: 8px; }
.ov-panel-head b { font-size: 13px; font-weight: 700; color: #18273a; }
.ov-tag {
  font-size: 11px; color: #4d5d70; background: #f2f6fb;
  padding: 1px 7px; border-radius: 999px; white-space: nowrap;
}
.ov-panel-head .spacer { flex: 1; }
.ov-x {
  width: 24px; height: 24px; border-radius: 8px; border: 0; background: transparent;
  color: #7f8da0; font-size: 17px; line-height: 1; cursor: pointer;
}
.ov-x:hover { background: rgba(28, 52, 86, .07); color: #18273a; }
.ov-lines { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; gap: 5px; padding-right: 2px; }
.ov-line-row { display: flex; align-items: center; gap: 6px; }
.ov-ln { width: 18px; flex: 0 0 18px; text-align: right; font-size: 11px; color: #7f8da0; font-variant-numeric: tabular-nums; }
.ov-line {
  flex: 1; min-width: 0; height: 30px; padding: 0 9px; border-radius: 9px;
  border: 1px solid rgba(28, 52, 86, .12); background: #f7f9fc; color: #18273a;
  font-family: inherit; font-size: 13px; user-select: text;
}
.ov-line:focus { outline: none; border-color: rgba(46, 124, 246, .6); background: #fff; box-shadow: 0 0 0 3px rgba(46, 124, 246, .12); }
.ov-textarea {
  width: 100%; min-height: 108px; resize: vertical; padding: 8px 10px; border-radius: 10px;
  border: 1px solid rgba(28, 52, 86, .12); background: #f7f9fc; color: #18273a;
  font-family: inherit; font-size: 13px; line-height: 1.55; user-select: text;
}
.ov-textarea:focus { outline: none; border-color: rgba(46, 124, 246, .6); background: #fff; box-shadow: 0 0 0 3px rgba(46, 124, 246, .12); }
.ov-select {
  height: 28px; padding: 0 6px; border-radius: 8px; border: 1px solid rgba(28, 52, 86, .12);
  background: #f7f9fc; color: #18273a; font-family: inherit; font-size: 12px; cursor: pointer;
}
.ov-loading { padding: 18px 4px; text-align: center; color: #4d5d70; font-size: 13px; }
.ov-err { margin-top: 6px; color: #b94949; font-size: 12px; line-height: 1.5; word-break: break-word; }
.ov-note { margin-top: 6px; color: #7f8da0; font-size: 11px; line-height: 1.5; word-break: break-word; }
.ov-panel-foot { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 10px; }
.ov-mini {
  height: 28px; padding: 0 11px; border-radius: 9px; border: 1px solid rgba(28, 52, 86, .14);
  background: #fff; color: #33475e; font-family: inherit; font-size: 12px; cursor: pointer;
}
.ov-mini:hover { background: #f2f6fb; }
.ov-mini.p { background: linear-gradient(180deg, #4a93ff 0%, #2e7cf6 100%); color: #fff; border-color: transparent; font-weight: 600; }
.ov-mini.p:hover { filter: brightness(1.04); }
.ov-mini:disabled { opacity: .45; cursor: not-allowed; }
.ov-msg {
  position: fixed; left: 50%; bottom: 62px; transform: translateX(-50%); z-index: 50;
  background: rgba(18, 30, 48, .9); color: #fff; padding: 7px 14px; border-radius: 10px;
  font-size: 12px; pointer-events: none; white-space: nowrap;
  box-shadow: 0 12px 26px -14px rgba(0, 0, 0, .6);
}
</style>
