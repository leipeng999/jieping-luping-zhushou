<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, defineAsyncComponent } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { emit, emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
// 内存优化：各窗口只加载自己那块组件（懒加载分包），不再每个小窗都把
// 整个工作台/小窗的代码解析进内存。ImageTextOverlay 仅框选层用且需 ref
// 方法调用，保持静态导入。
const Workbench = defineAsyncComponent(() => import("./components/Workbench.vue"));
const TrayPanel = defineAsyncComponent(() => import("./components/TrayPanel.vue"));
const RecordBar = defineAsyncComponent(() => import("./components/RecordBar.vue"));
const LongBar = defineAsyncComponent(() => import("./components/LongBar.vue"));
const PinWindow = defineAsyncComponent(() => import("./components/PinWindow.vue"));
const PinLockBadge = defineAsyncComponent(() => import("./components/PinLockBadge.vue"));
const RegionPreview = defineAsyncComponent(() => import("./components/RegionPreview.vue"));
const RegionFrame = defineAsyncComponent(() => import("./components/RegionFrame.vue"));
import ImageTextOverlay, { type TextBlock } from "./components/ImageTextOverlay.vue";
import { groupBlocksForTranslate } from "./translateGroups";
import { feedbackKind, feedbackIcon, feedbackDuration, type FeedbackKind } from "./feedback";

// 当前窗口 label：主窗口显示完整工作台，overlay 显示冻结画面选区层（框选 + 选区下方快捷工具条）
const label = getCurrentWindow().label;
const isOverlay = label === "overlay";
const isTray = label === "tray";
const isCountdown = label === "countdown";
const isFlash = label === "flash";
const isRecordBar = label === "recordbar";
const isLongBar = label === "longbar";
const isPin = /^pin\d+$/.test(label);
const isPinLock = /^pinlock\d+$/.test(label);
const isRegionPreview = label === "regionpreview";
const isRegionFrame = label === "regionframe";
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
// 长截图 QQ 式：框选后点「开始长截图」即自动向下小步滚采；方向键是藏起来的手动备用
const longConfirmed = ref(false);
const isLong = computed(() => ovMode.value === "long");
type LongScrollDir = "up" | "down" | "left" | "right";

// ===== 选区基础状态 =====
const frozen = ref<OverlayPayload | null>(null);
const imgRef = ref<HTMLImageElement | null>(null);
// 冻结图元素序号：换图时强制新建 <img>，不让浏览器把上一张截图当背景残留
const ovImgKey = ref(0);
const loupeRef = ref<HTMLCanvasElement | null>(null);
const imgReady = ref(false);

const box = ref({ x: 0, y: 0, w: 0, h: 0 });
const cursor = ref({ x: 0, y: 0 });
const loupeOn = ref(false);
let dragMode: "new" | "move" | "crop-new" | "edge" | null = null;
let edgeDir = "";
let edgeOrig = { x: 0, y: 0, w: 0, h: 0 };
// 固定区域微调：主窗传来的原区域框（逻辑坐标），覆盖层打开后直接显示在画面上拖边调整
let pendingAdjust: { x: number; y: number; w: number; h: number; name?: string } | null = null;
const adjustName = ref("");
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
const OV_COLORS = ["#ff3b3b", "#ff8a3d", "#ffd93d", "#7ed321", "#00d4aa", "#2e7cf6", "#a97bff", "#ff6bb5", "#ffffff", "#9aa7b8", "#5b4a3f", "#1c2230"];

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
const ovColorPop = ref(false);
const ovColorPopShift = ref(0);
function toggleOvColorPop(e: MouseEvent) {
  if (!ovColorPop.value) {
    // 弹框向右展开并钳制在窗口内：按按钮位置算偏移，12 色全部可见不裁切
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const popW = 220;
    const desired = Math.max(8, Math.min(r.left, window.innerWidth - popW - 8));
    ovColorPopShift.value = Math.round(desired - r.left);
  }
  ovColorPop.value = !ovColorPop.value;
}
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
const ovMsgKind = ref<FeedbackKind>("info");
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
const trTo = ref("zh");
const trResult = ref("");
const trEngine = ref("");
const trNote = ref("");
// SnipLite 借鉴：图上滑选 / 原位翻译 / 条码
const ocrBlocks = ref<TextBlock[]>([]);
const ocrCropSize = ref({ w: 0, h: 0 });
const ocrSelectedText = ref("");
const trBlocks = ref<string[]>([]);
// 翻译显示块：词级块合并成整句后的包围盒，译文整条贴其下方；滑选仍用原 ocrBlocks
const trDisplayBlocks = ref<TextBlock[]>([]);
const ocrLayerRef = ref<InstanceType<typeof ImageTextOverlay> | null>(null);
let ocrCacheKey = "";
function ocrKeyNow() {
  return [box.value.x, box.value.y, box.value.w, box.value.h,
    objects.value.length, JSON.stringify(objects.value).length].join("|");
}
const barcodeOpen = ref(false);
const barcodeBusy = ref(false);
const barcodeError = ref("");
const barcodeHits = ref<{ text: string; format: string; isUrl: boolean }[]>([]);

function clamp(v: number, lo: number, hi: number) { return Math.max(lo, Math.min(hi, v)); }

// 统一反馈条（第 8 项）：框选层底部居中，与主窗/小窗同一样式分类
function flashMsg(msg: string, kind?: FeedbackKind) {
  ovMsg.value = msg;
  ovMsgKind.value = kind ?? feedbackKind(msg);
  if (ovMsgTimer) clearTimeout(ovMsgTimer);
  ovMsgTimer = setTimeout(() => { ovMsg.value = ""; }, feedbackDuration(msg, ovMsgKind.value));
}
function dismissOvMsg() {
  ovMsg.value = "";
  if (ovMsgTimer) { clearTimeout(ovMsgTimer); ovMsgTimer = null; }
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
  ocrOpen.value = false; trOpen.value = false; ovColorPop.value = false;
  ocrError.value = ""; ocrEngine.value = ""; ocrLines.value = [];
  ocrBlocks.value = []; ocrSelectedText.value = ""; trBlocks.value = []; trDisplayBlocks.value = [];
  barcodeOpen.value = false; barcodeError.value = ""; barcodeHits.value = [];
  trError.value = ""; trResult.value = ""; trEngine.value = ""; trNote.value = "";
  ocrCacheKey = "";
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
  if (ovTool.value !== "select" && ovTool.value !== "text") { ocrOpen.value = false; trOpen.value = false; barcodeOpen.value = false; }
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

// OCR 行组装：优先用后端按行列组装好的 fullText（行内列间制表符/空格分隔），
// 只 trim 行首尾、保留行内分隔，表格粘贴才不粘连；fullText 为空才回退逐块拼行。
function ocrLinesFromResp(fullText?: string | null, blocks?: { text?: string }[] | null): string[] {
  const ft = String(fullText || "");
  if (ft.trim()) return ft.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
  return (blocks || []).map((b) => String(b?.text || "").trim()).filter(Boolean);
}
// 选区像素矩形；pad>0 时四边外扩（不超出冻结图），offX/offY 为外扩偏移，
// selW/selH 为原选区尺寸。条码等精确裁切走 pad=0，外扩只作用 OCR 路径，
// 避免选区贴边时首/末字被切掉半个（如 Approved 认成 pproved）。
function selPixelRect(pad = 0) {
  const p = frozen.value!;
  const rx = p.width / window.innerWidth, ry = p.height / window.innerHeight;
  const sx = Math.max(0, Math.min(p.width - 1, Math.round(box.value.x * rx)));
  const sy = Math.max(0, Math.min(p.height - 1, Math.round(box.value.y * ry)));
  const selW = Math.max(1, Math.min(p.width - sx, Math.round(box.value.w * rx)));
  const selH = Math.max(1, Math.min(p.height - sy, Math.round(box.value.h * ry)));
  const px = Math.max(0, sx - pad), py = Math.max(0, sy - pad);
  const px2 = Math.min(p.width, sx + selW + pad), py2 = Math.min(p.height, sy + selH + pad);
  return { px, py, pw: px2 - px, ph: py2 - py, offX: sx - px, offY: sy - py, selW, selH };
}
async function captureBasePng(): Promise<string> {
  const r = selPixelRect(0);
  return await invoke<string>("crop_frozen", { x: r.px, y: r.py, width: r.pw, height: r.ph });
}
async function captureOcrPng() {
  const r = selPixelRect(6);
  const dataUrl = await invoke<string>("crop_frozen", { x: r.px, y: r.py, width: r.pw, height: r.ph });
  return { dataUrl, ...r };
}
// 外扩图上的块坐标换回原选区坐标：先按后端返回尺寸缩放，再减外扩偏移并钳到选区内
function clampOcrBlocks(blocks: TextBlock[] | undefined, expW: number, expH: number,
  respW: number, respH: number, offX: number, offY: number, selW: number, selH: number): TextBlock[] {
  const kx = expW > 0 && respW > 0 ? expW / respW : 1;
  const ky = expH > 0 && respH > 0 ? expH / respH : 1;
  return (blocks || [])
    .filter((b) => (b.text || "").trim() && b.w > 0 && b.h > 0)
    .map((b) => {
      const x = Math.max(0, Math.min(selW, b.x * kx - offX));
      const y = Math.max(0, Math.min(selH, b.y * ky - offY));
      const x2 = Math.max(x, Math.min(selW, (b.x + b.w) * kx - offX));
      const y2 = Math.max(y, Math.min(selH, (b.y + b.h) * ky - offY));
      return { ...b, x, y, w: x2 - x, h: y2 - y };
    })
    .filter((b) => b.w > 0 && b.h > 0);
}

// 小字列放大预处理：补坐标时把选区图放大再识别，本机 OCR 对小英文列更易出块
async function upscalePng(dataUrl: string, factor: number): Promise<string> {
  if (factor <= 1) return dataUrl;
  const img = new Image();
  await new Promise<void>((res, rej) => { img.onload = () => res(); img.onerror = () => rej(new Error("放大预处理读图失败")); img.src = dataUrl; });
  const c = document.createElement("canvas");
  c.width = Math.max(1, Math.round(img.naturalWidth * factor));
  c.height = Math.max(1, Math.round(img.naturalHeight * factor));
  const ctx = c.getContext("2d");
  if (!ctx) return dataUrl;
  ctx.imageSmoothingEnabled = true; ctx.imageSmoothingQuality = "high";
  ctx.fillStyle = "#ffffff"; ctx.fillRect(0, 0, c.width, c.height);
  ctx.drawImage(img, 0, 0, c.width, c.height);
  return c.toDataURL("image/png");
}
// 实在拿不到文字坐标时的保底贴法：按识别行数把选区纵向均分，
// 每行一个合成块，译文逐行贴在对应行下方——绝不只进剪贴板
function synthLineBlocks(lines: string[], w: number, h: number): TextBlock[] {
  const rows = lines.map((s) => s.trim()).filter(Boolean);
  if (!rows.length || w <= 0 || h <= 0) return [];
  const rowH = h / rows.length;
  const bh = Math.max(9, Math.min(26, rowH * 0.4));
  return rows.map((text, i) => ({
    text, x: 4, y: Math.max(0, i * rowH + Math.max(0, (rowH - bh) / 2 - bh * 0.55)),
    w: Math.max(20, w - 8), h: bh,
  }));
}
async function ocrCore(engine?: string, upscale = 1): Promise<boolean> {
  ocrError.value = ""; ocrEngine.value = "";
  try {
    // 不传 engine 走设置里所选引擎，与主窗/小窗显式传 settings engine 等价
    const cap = await captureOcrPng();
    const sendUrl = upscale > 1 ? await upscalePng(cap.dataUrl, upscale) : cap.dataUrl;
    const r0 = await invoke<{ fullText: string; blocks: TextBlock[]; width: number; height: number; engine: string }>("ocr_image_base64", { dataUrl: sendUrl, engine: engine || null });
    // 放大送识别时把返回坐标折回原图尺寸，后面钳制换算不变
    const r = upscale > 1 ? { ...r0, width: (r0.width || 0) / upscale, height: (r0.height || 0) / upscale,
      blocks: (r0.blocks || []).map((b) => ({ ...b, x: b.x / upscale, y: b.y / upscale, w: b.w / upscale, h: b.h / upscale })) } : r0;
    const lines = ocrLinesFromResp(r.fullText, r.blocks);
    if (!lines.length) { ocrError.value = "未识别到文字：可调整选区，或确认系统已安装中文识别语言包"; return false; }
    ocrLines.value = lines;
    // 带坐标的块供图上滑选/原位翻译（通用接口 OCR 无坐标时为空，回退逐行面板）；
    // 坐标已减外扩偏移并钳到原选区，滑选位置与选区画面对齐
    ocrBlocks.value = clampOcrBlocks(r.blocks, cap.pw, cap.ph, r.width || 0, r.height || 0,
      cap.offX, cap.offY, cap.selW, cap.selH);
    ocrCacheKey = ocrKeyNow();
    ocrCropSize.value = { w: cap.selW, h: cap.selH };
    ocrSelectedText.value = "";
    ocrEngine.value = r.engine || "windows-ocr";
    return true;
  } catch (e) {
    ocrError.value = "识别失败：" + (typeof e === "string" ? e : String(e));
    return false;
  }
}
async function ensureOcr(): Promise<boolean> {
  // 选区移动/缩放或标注改过后旧 OCR 作废，必须重识别（防译文贴错位置）
  if (ocrLines.value.some((s) => s.trim()) && ocrCacheKey === ocrKeyNow()) return true;
  ocrBusy.value = true;
  const ok = await ocrCore();
  ocrBusy.value = false;
  return ok;
}
async function openOcr() {
  if (!hasSel.value || ocrBusy.value || trBusy.value) return;
  if (textDraft.value) commitText();
  if (ocrOpen.value) { ocrOpen.value = false; return; }
  trOpen.value = false; barcodeOpen.value = false; ocrOpen.value = true;
  await ensureOcr();
  if (!ocrOpen.value) return;
  if (ocrError.value) { flashMsg(ocrError.value); ocrOpen.value = false; return; }
  if (!ocrBlocks.value.length) {
    // 该引擎不返回文字坐标，没法贴到图上：直接复制全文，不弹窗逐行框
    ocrOpen.value = false;
    copyOcr();
    flashMsg("该识别引擎不返回文字位置，识别文字已复制（换本机/腾讯云引擎可在图上滑选）");
    return;
  }
  flashMsg("按住拖动滑选文字 · Ctrl+A 全选 · Ctrl+C 复制 · 右键取消");
}
async function openBarcode() {
  if (!hasSel.value || barcodeBusy.value) return;
  if (textDraft.value) commitText();
  ocrOpen.value = false; trOpen.value = false; barcodeOpen.value = true;
  barcodeBusy.value = true; barcodeError.value = ""; barcodeHits.value = [];
  try {
    const base = await captureBasePng();
    barcodeHits.value = await invoke<{ text: string; format: string; isUrl: boolean }[]>(
      "decode_barcode_image_base64", { dataUrl: base });
    if (!barcodeHits.value.length) barcodeError.value = "没识别到二维码/条形码：把码完整框进来再试";
  } catch (e) {
    barcodeError.value = "识别失败：" + (typeof e === "string" ? e : String(e));
  } finally { barcodeBusy.value = false; }
}
function openBarcodeUrl(url: string) {
  void invoke("open_url", { url }).catch((e) => flashMsg("打开链接失败：" + e));
}
async function pinSelection() {
  if (!hasSel.value || ovBusy.value) return;
  if (textDraft.value) commitText();
  ovBusy.value = true;
  try {
    const rendered = await renderSelection();
    if (!rendered) { flashMsg("贴图失败：选区为空"); return; }
    flashMsg("正在贴图置顶…");
    await invoke("pin_image", { dataUrl: rendered.dataUrl, width: rendered.width, height: rendered.height });
    flashMsg("已贴图置顶");
    await closeOverlayClean();
  } catch (e) {
    flashMsg("贴图失败：" + (typeof e === "string" ? e : String(e)));
  } finally { ovBusy.value = false; }
}
function copyOcr() {
  const t = ocrSelectedText.value.trim() || ocrLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
  void copyOut(t, ocrSelectedText.value.trim() ? "选中文字已复制" : "识别结果已复制");
}

interface TrBatchItem { text: string; error: string }
// 译文与原文相同时分清两种情况：原文确实已是目标语言才说「无需翻译」；
// 英文短词（Cash/Alipay 等）服务没译原样返回时不能误报无需翻译。
function sameTranslationNote(text: string, to: string): string {
  const cjk = (text.match(/[\u4e00-\u9fff]/g) || []).length;
  const latin = (text.match(/[A-Za-z]/g) || []).length;
  const kana = (text.match(/[\u3040-\u30ff]/g) || []).length;
  const hangul = (text.match(/[\uac00-\ud7af]/g) || []).length;
  const already =
    (to === "zh" && cjk > 0 && latin === 0) ||
    (to === "en" && latin > 0 && cjk === 0 && kana === 0 && hangul === 0) ||
    (to === "ja" && kana > 0) ||
    (to === "ko" && hangul > 0);
  if (already) {
    const name = to === "zh" ? "中文" : to === "ja" ? "日语" : to === "ko" ? "韩语" : "英文";
    return `原文已经是${name}，无需翻译（或换个目标语言）`;
  }
  return "这几个词翻译服务没译出来，稍后再试或到设置里换翻译引擎";
}
async function translateBlocks(blocks: TextBlock[], to: string) {
  // 去重后分 3 组并行、组内后端顺序翻译：不几十个请求同时打接口触发限流
  const uniq = [...new Set(blocks.map((b) => b.text.trim()).filter(Boolean))];
  const map = new Map<string, TrBatchItem>();
  const groups: string[][] = [[], [], []];
  uniq.forEach((t, i) => groups[i % 3].push(t));
  await Promise.all(groups.filter((g) => g.length).map(async (g) => {
    try {
      const out = await invoke<TrBatchItem[]>("translate_texts", { texts: g, to, from: null });
      g.forEach((t, i) => map.set(t, out[i] || { text: "", error: "翻译无返回" }));
    } catch (e) {
      g.forEach((t) => map.set(t, { text: "", error: String(e) }));
    }
  }));
  let ok = 0;
  let same = 0;
  let firstError = "";
  const out = blocks.map((b) => {
    const src = b.text.trim();
    const r = map.get(src);
    const t = (r?.text || "").trim();
    if (t && t !== src) { ok++; return t; }
    if (t === src) { same++; return ""; }
    if (r?.error && !firstError) firstError = r.error;
    return "";
  });
  return { out, ok, same, failed: blocks.length - ok - same, firstError };
}
async function doTranslateInner(): Promise<string> {
  trError.value = "";
  const text = ocrLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
  if (!text) { trError.value = "没有可翻译的文字"; return ""; }
  if (ocrBlocks.value.length) {
    // 整句翻译：同行词块先合并成整句一次翻译，译文整条贴整句下方，不逐词拆框
    const grouped = groupBlocksForTranslate(ocrBlocks.value);
    trDisplayBlocks.value = grouped;
    void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `覆盖层整句合并 blocks=${ocrBlocks.value.length} groups=${grouped.length} merged=${ocrBlocks.value.length - grouped.length}` }).catch(() => {});
    const r = await translateBlocks(grouped, trTo.value);
    trBlocks.value = r.out;
    trResult.value = r.out.filter(Boolean).join("\n");
    if (!r.ok) {
      trError.value = r.firstError
        ? "翻译失败：" + r.firstError
        : sameTranslationNote(grouped.map((b) => b.text).join(" "), trTo.value);
    } else if (r.failed > 0) {
      trError.value = `有 ${r.failed} 块没译出来（${r.firstError || "接口无返回"}），其余已贴图上`;
    }
    return trResult.value;
  }
  // 无坐标保底：按行合成块逐行翻译贴回选区下方，绝不只进剪贴板
  const synth = synthLineBlocks(ocrLines.value, ocrCropSize.value.w || box.value.w, ocrCropSize.value.h || box.value.h);
  if (synth.length) {
    if (!ocrCropSize.value.w) ocrCropSize.value = { w: box.value.w, h: box.value.h };
    ocrBlocks.value = synth;
    void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `覆盖层无坐标保底按行贴 lines=${synth.length}` }).catch(() => {});
    return doTranslateInner();
  }
  trError.value = "没有可翻译的文字";
  return "";
}
async function doTranslate() {
  if (trBusy.value) return;
  trBusy.value = true;
  try { await doTranslateInner(); } finally { trBusy.value = false; }
}
async function openTranslate() {
  void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `覆盖层点翻译 hasSel=${hasSel.value} trBusy=${trBusy.value} ocrBusy=${ocrBusy.value} cachedBlocks=${ocrBlocks.value.length}` }).catch(() => {});
  if (!hasSel.value || trBusy.value || ocrBusy.value) return;
  if (textDraft.value) commitText();
  if (trOpen.value) { trOpen.value = false; return; }
  ocrOpen.value = false; barcodeOpen.value = false; trOpen.value = true;
  trError.value = ""; trResult.value = ""; trEngine.value = ""; trNote.value = "";
  trBlocks.value = []; trDisplayBlocks.value = [];
  trBusy.value = true;
  try {
    const ok = await ensureOcr();
    let pasteFail = "";
    let synthPaste = false;
    if (ok && !ocrBlocks.value.length) {
      // 通用接口 OCR 不返回文字坐标，译文没法贴图上：翻译时必补带坐标识别，
      // 先本机 Windows、再腾讯云；只在真拿到坐标块时才采用，失败保留原识别文字
      // 并把原因说清（此前补识别失败被吞、只剩剪贴板兜底，用户看不出卡在哪）
      const keepLines = ocrLines.value; const keepEngine = ocrEngine.value;
      for (const [eng, up] of [["win", 1], ["win", 3], ["cloud", 1]] as [string, number][]) {
        const got = await ocrCore(eng, up);
        void invoke("write_app_log", { level: got && ocrBlocks.value.length ? "信息" : "错误", module: "翻译贴图", message: `覆盖层补坐标 eng=${eng} upscale=${up} ok=${got} blocks=${ocrBlocks.value.length} err=${ocrError.value || "-"}` }).catch(() => {});
        if (got && ocrBlocks.value.length) { pasteFail = ""; break; }
        pasteFail = ocrError.value || (eng === "win" ? "本机识别没拿到文字位置" : "腾讯云识别没拿到文字位置");
        ocrLines.value = keepLines; ocrEngine.value = keepEngine; ocrBlocks.value = [];
      }
      if (!ocrBlocks.value.length) {
        // 三路补坐标都没拿到：按行合成块保底贴图，不再只进剪贴板
        const r = selPixelRect(0);
        ocrCropSize.value = { w: r.selW, h: r.selH };
        ocrBlocks.value = synthLineBlocks(keepLines, r.selW, r.selH);
        synthPaste = ocrBlocks.value.length > 0;
        void invoke("write_app_log", { level: synthPaste ? "信息" : "错误", module: "翻译贴图", message: `覆盖层补坐标全失败保底按行贴 synth=${ocrBlocks.value.length} pasteFail=${pasteFail}` }).catch(() => {});
      }
    }
    void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `覆盖层翻译 engine=${ocrEngine.value} blocks=${ocrBlocks.value.length} ok=${ok}` }).catch(() => {});
    if (!ok) { flashMsg(ocrError.value || "未识别到文字，无法翻译"); trOpen.value = false; return; }
    const srcText = ocrLines.value.join("");
    const cjk = (srcText.match(/[\u4e00-\u9fff]/g) || []).length;
    trTo.value = cjk / Math.max(1, srcText.length) > 0.5 ? "en" : "zh";
    await doTranslateInner();
    if (!ocrBlocks.value.length) {
      trOpen.value = false;
      flashMsg(trError.value || "没能翻译出文字");
      return;
    }
    if (!trBlocks.value.some(Boolean)) {
      flashMsg(trError.value || "没能翻译出文字，图上不贴译文");
      trOpen.value = false;
      return;
    }
    flashMsg(trError.value || (synthPaste
      ? "没拿到文字位置，译文已按行贴在选区下方 · 右键或 Esc 关闭"
      : "译文已贴在原文下方对照（翻译需联网）· 右键或 Esc 关闭"));
  } catch (e) {
    flashMsg("翻译失败：" + (typeof e === "string" ? e : String(e)));
    trOpen.value = false;
  } finally {
    trBusy.value = false;
  }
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
    await emit("overlay-long-region", {
      x: Math.round(box.value.x),
      y: Math.round(box.value.y),
      width: Math.round(box.value.w),
      height: Math.round(box.value.h),
      direction: dir,
      monitorX: p.monitorX,
      monitorY: p.monitorY,
      scaleFactor: p.scaleFactor,
    }).catch(() => { /* ignore */ });
    await closeOverlayClean();
  } finally { ovBusy.value = false; }
}

async function finishToCanvas() {
  if (ovBusy.value || !frozen.value) return;
  if (textDraft.value) commitText();
  // 区域长截图模式：只回传选区矩形（逻辑坐标，相对本显示器）+ 方向 + 显示器物理原点/缩放，
  // 主窗据此逐屏抓该区域、在选区中心发滚轮、再拼接；不在覆盖层烘焙标注
  // 固定区域鼠标画：只回传选区矩形（逻辑坐标，相对本显示器）+ 显示器原点，主窗回填预设
  if (ovMode.value === "preset") {
    const p = frozen.value;
    if (!p || !hasSel.value) { flashMsg("请先拖动框选要保存为固定区域的范围"); return; }
    ovBusy.value = true;
    try {
      await emit("overlay-preset-region", {
        x: Math.round(box.value.x),
        y: Math.round(box.value.y),
        width: Math.round(box.value.w),
        height: Math.round(box.value.h),
        monitorX: p.monitorX,
        monitorY: p.monitorY,
        scaleFactor: p.scaleFactor,
      }).catch(() => { /* ignore */ });
      await closeOverlayClean();
    } finally { ovBusy.value = false; }
    return;
  }
  if (isLong.value) {
    if (!hasSel.value) { flashMsg("请先框选要长截取的区域"); return; }
    // QQ/微信式：点一下就自动截。默认向下；更多菜单预选了方向才按预选方向。
    let preset: LongScrollDir = "down";
    try {
      const v = localStorage.getItem("annot.longPresetDir");
      if (v === "up" || v === "down" || v === "left" || v === "right") preset = v;
    } catch { /* ignore */ }
    await startLongDir(preset);
    return;
  }
  // 取字模式：只裁出选区并回传主窗做 OCR，不烘焙标注
  if (ovMode.value === "ocr") {
    const p = frozen.value;
    if (!p || !hasSel.value) { flashMsg("请先框选要识别的文字区域"); return; }
    ovBusy.value = true;
    try {
      // 原选区图给主窗画布显示；另附四边外扩 6px 的图专供 OCR（贴边不切字），
      // 接收方用 ocrOffX/ocrOffY 把块坐标换回原选区
      const exact = selPixelRect(0);
      const dataUrl = await invoke<string>("crop_frozen",
        { x: exact.px, y: exact.py, width: exact.pw, height: exact.ph });
      const cap = await captureOcrPng();
      await emit("overlay-ocr-crop", {
        dataUrl, width: exact.selW, height: exact.selH,
        ocrDataUrl: cap.dataUrl, ocrWidth: cap.pw, ocrHeight: cap.ph,
        ocrOffX: cap.offX, ocrOffY: cap.offY,
      }).catch(() => { /* ignore */ });
      await closeOverlayClean();
    } catch (e) {
      flashMsg("取字失败：" + (typeof e === "string" ? e : String(e)));
    } finally { ovBusy.value = false; }
    return;
  }
  const out = await renderSelection();
  if (!out) return;
  ovBusy.value = true;
  try {
    await emit("overlay-cropped", { dataUrl: out.dataUrl, width: out.width, height: out.height, quick: true, annotated: objects.value.length > 0 }).catch(() => { /* ignore */ });
    await closeOverlayClean();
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
    const original = objects.value.length === 0; // 覆盖层没画标注=原图，画过=编辑后
    await invoke("save_asset", { path, thumb: path, width: out.width, height: out.height, source: "overlay", meta: JSON.stringify({ original }) });
    await invoke("add_batch_item", { path, width: out.width, height: out.height, kind: "image", original }).catch(() => { /* ignore */ });
    await invoke("show_tray", { expand: false }).catch(() => { /* 截屏后只静默更新右侧悬浮标徽标 */ });
    await emit("overlay-saved", { path, width: out.width, height: out.height }).catch(() => { /* ignore */ });
    await closeOverlayClean();
  } catch (e) {
    flashMsg("保存失败：" + (typeof e === "string" ? e : String(e)));
  } finally { ovBusy.value = false; }
}

async function actionToMain(action: "long" | "history") {
  if (ovBusy.value) return;
  ovBusy.value = true;
  try {
    await emit("overlay-action", { action }).catch(() => { /* ignore */ });
    await closeOverlayClean();
  } finally { ovBusy.value = false; }
}

// ===== 选区交互 =====
function clampBox() {
  const maxX = window.innerWidth - box.value.w;
  const maxY = window.innerHeight - box.value.h;
  box.value.x = Math.max(0, Math.min(box.value.x, Math.max(0, maxX)));
  box.value.y = Math.max(0, Math.min(box.value.y, Math.max(0, maxY)));
}

// 冻结图上屏序号：新一轮打开/清理后，旧一轮的异步解码结果作废
let loadSeq = 0;

/// 清掉上一轮冻结图与标注（重影根因：覆盖层窗口复用，关闭时不清旧图，
/// 下次打开先闪上一张截图）。关闭覆盖层、后端 overlay-clear 都走这里。
let ovWatchdog: ReturnType<typeof setTimeout> | null = null;
let ovFingerprint = "";
function stopOvWatchdog() {
  if (ovWatchdog) { clearTimeout(ovWatchdog); ovWatchdog = null; }
}
/// 冻结图 3 秒没就绪：自动关覆盖层、恢复主窗并提示，绝不无限卡在「正在准备」
async function failPrepare() {
  stopOvWatchdog();
  loadSeq++;
  await closeOverlayClean();
  await invoke("show_main_window").catch(() => { /* ignore */ });
  await emit("tray-toast", "截屏准备失败，已取消").catch(() => { /* ignore */ });
}

function clearFrozen() {
  loadSeq++;
  stopOvWatchdog();
  ovFingerprint = "";
  ovImgKey.value++;
  frozen.value = null;
  imgReady.value = false;
  loupeOn.value = false;
  dragMode = null;
  draft.value = null;
  textDraft.value = null;
  box.value = { x: 0, y: 0, w: 0, h: 0 };
  longConfirmed.value = false;
  pendingAdjust = null;
  adjustName.value = "";
  resetAnnotations();
  undoStack.value = []; redoStack.value = [];
  redrawInk();
}

/// 关覆盖层统一入口：后端先隐藏窗口，再清旧图，下次打开干净无重影
async function closeOverlayClean() {
  try {
    await invoke("close_overlay");
  } catch { /* ignore */ } finally {
    clearFrozen();
  }
}

function loadPayload(p: OverlayPayload) {
  // 后端显示前后各发一次防丢事件：同一张冻结图重复到达直接忽略，不重置选区
  const fp = p.dataUrl.length + ":" + p.width + "x" + p.height + ":" + (p.mode || "") + ":" + p.dataUrl.slice(0, 64) + p.dataUrl.slice(-64);
  if (fp === ovFingerprint && frozen.value) return;
  ovFingerprint = fp;
  const seq = ++loadSeq;
  imgReady.value = false;
  ovMode.value =
    p.mode === "ocr" || p.mode === "preset" ? p.mode
    : p.mode === "long" || p.mode === "long-vertical" || p.mode === "long-horizontal" ? "long"
    : "crop";
  longConfirmed.value = false;
  dragMode = null;
  box.value = { x: 0, y: 0, w: 0, h: 0 };
  ovTool.value = "select";
  toolbarW.value = 760;
  resetAnnotations();
  undoStack.value = []; redoStack.value = [];
  redrawInk();
  // 冻结图立刻上屏（新建 img 元素防旧图残留），不再等整图解码完才显示：
  // 解码期间覆盖层半透明能看见桌面，不会出现全屏黑把人困住
  ovImgKey.value++;
  frozen.value = p;
  if (ovMode.value === "preset" && pendingAdjust) applyPendingAdjust();
  nextTick(() => {
    const img = imgRef.value;
    if (img && img.complete && img.naturalWidth > 0) onImgLoad();
    redrawInk();
  });
  // 看门狗：3 秒内图片没就绪就自动取消恢复（后端另有 4 秒兜底）
  stopOvWatchdog();
  ovWatchdog = setTimeout(() => {
    if (seq === loadSeq && !imgReady.value) void failPrepare();
  }, 3000);
  getCurrentWindow().setFocus().catch(() => { /* ignore */ });
}

function onImgLoad() {
  imgReady.value = true;
  stopOvWatchdog();
  // 通知后端冻结图已上屏，停掉后端看门狗
  invoke("overlay_ready").catch(() => { /* ignore */ });
  nextTick(() => redrawInk());
}
function onImgError() {
  if (!imgReady.value) void failPrepare();
}

function applyPendingAdjust() {
  const a = pendingAdjust;
  if (!a) return;
  pendingAdjust = null;
  const w = Math.max(16, Math.min(a.w, window.innerWidth));
  const h = Math.max(16, Math.min(a.h, window.innerHeight));
  box.value = {
    x: Math.max(0, Math.min(a.x, window.innerWidth - w)),
    y: Math.max(0, Math.min(a.y, window.innerHeight - h)),
    w, h,
  };
  ovTool.value = "select";
  measureToolbar();
  redrawInk();
  flashMsg(`微调「${adjustName.value || "固定区域"}」：拖四边/四角改大小，拖框内移位置，Enter/双击保存，Esc 取消`);
}
function pointInBox(x: number, y: number) {
  const b = box.value;
  return hasSel.value && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
}
function isUiTarget(e: MouseEvent) {
  const t = e.target as HTMLElement | null;
  return !!t && typeof t.closest === "function" && !!t.closest(".ov-toolbar,.ov-panel,.ov-text-input,.ov-edge-dir,.ov-text-layer");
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
  // 右键在任何阶段（包括准备阶段）都能取消，绝不把人困在覆盖层里；
  // 例外：固定区域微调/画区域时右键不取消（免得误触丢框），用 Esc 或工具条 × 取消
  if (e.button === 2) { if (ovMode.value !== "preset") void cancel(); return; }
  if (e.button !== 0 || !frozen.value || !imgReady.value || isUiTarget(e)) return;
  if (textDraft.value) commitText();
  if (!hasSel.value) { startNewSelection(e); return; }
  const t = ovTool.value;
  if (t === "select") {
    // 固定区域微调：先判四边/四角拖拽改大小，再判框内移动
    if (ovMode.value === "preset" && hasSel.value) {
      const b = box.value, T = 9;
      const nearL = Math.abs(e.clientX - b.x) <= T, nearR = Math.abs(e.clientX - (b.x + b.w)) <= T;
      const nearT = Math.abs(e.clientY - b.y) <= T, nearB = Math.abs(e.clientY - (b.y + b.h)) <= T;
      const inX = e.clientX >= b.x - T && e.clientX <= b.x + b.w + T;
      const inY = e.clientY >= b.y - T && e.clientY <= b.y + b.h + T;
      const dir = (nearT && inX ? "n" : nearB && inX ? "s" : "") + (nearL && inY ? "w" : nearR && inY ? "e" : "");
      if (dir) {
        dragMode = "edge"; edgeDir = dir; edgeOrig = { ...b };
        dragStart = { x: e.clientX, y: e.clientY };
        return;
      }
    }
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

  if (dragMode === "edge") {
    const dx = e.clientX - dragStart.x, dy = e.clientY - dragStart.y;
    let { x, y, w, h } = edgeOrig;
    if (edgeDir.includes("e")) w = edgeOrig.w + dx;
    if (edgeDir.includes("s")) h = edgeOrig.h + dy;
    if (edgeDir.includes("w")) { x = edgeOrig.x + dx; w = edgeOrig.w - dx; }
    if (edgeDir.includes("n")) { y = edgeOrig.y + dy; h = edgeOrig.h - dy; }
    if (w < 16) { if (edgeDir.includes("w")) x -= 16 - w; w = 16; }
    if (h < 16) { if (edgeDir.includes("n")) y -= 16 - h; h = 16; }
    x = Math.max(0, Math.min(x, window.innerWidth - 16));
    y = Math.max(0, Math.min(y, window.innerHeight - 16));
    w = Math.min(w, window.innerWidth - x);
    h = Math.min(h, window.innerHeight - y);
    box.value = { x, y, w, h };
    redrawInk();
    return;
  }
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
  if (dragMode === "edge") { dragMode = null; edgeDir = ""; measureToolbar(); redrawInk(); return; }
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

function onRootContextMenu() {
  if (ocrOpen.value || trOpen.value) { ocrOpen.value = false; trOpen.value = false; return; }
  if (ovMode.value === "preset") return; // 微调模式右键不取消
  void cancel();
}
async function cancel() {
  stopOvWatchdog();
  // 固定区域鼠标画取消：通知主窗回设置页（不改原坐标）
  if (ovMode.value === "preset") {
    await emit("overlay-preset-cancelled", {}).catch(() => { /* ignore */ });
  } else {
    // 框选取消不弹主窗：回到小窗（截后不打断当前工作的同一口径）
    await invoke("show_tray", { expand: true }).catch(() => { /* ignore */ });
  }
  dragMode = null;
  draft.value = null; textDraft.value = null;
  box.value = { x: 0, y: 0, w: 0, h: 0 };
  loupeOn.value = false;
  resetAnnotations();
  undoStack.value = []; redoStack.value = [];
  redrawInk();
  await closeOverlayClean();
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
  if ((e.ctrlKey || e.metaKey) && ocrOpen.value && ocrBlocks.value.length) {
    const kk = e.key.toLowerCase();
    if (kk === "a") {
      e.preventDefault();
      if (ocrLayerRef.value) ocrLayerRef.value.selectAll();
      else ocrSelectedText.value = ocrLines.value.join("\n")
        || ocrBlocks.value.map((b) => b.text.trim()).filter(Boolean).join("\n");
      flashMsg("已全选 " + ocrBlocks.value.length + " 块文字，Ctrl+C 复制");
      return;
    }
    if (kk === "c") {
      e.preventDefault();
      if (ocrLayerRef.value) void ocrLayerRef.value.copySelected();
      else copyOcr();
      return;
    }
  }
  if (e.key === "Escape") {
    e.preventDefault();
    if (ovColorPop.value) { ovColorPop.value = false; return; }
    if (ocrOpen.value || trOpen.value || barcodeOpen.value) { ocrOpen.value = false; trOpen.value = false; barcodeOpen.value = false; return; }
    if (textDraft.value) { textDraft.value = null; return; }
    void cancel();
    return;
  }
  if (isLong.value && hasSel.value && e.key.startsWith("Arrow")) { // 手动方向备用：框选后按方向键按该方向截（明面不摆箭头）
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

async function pullPayload() {
  for (let i = 0; i < 6 && !frozen.value; i++) {
    try {
      const p = await invoke<OverlayPayload>("overlay_payload");
      if (p) { loadPayload(p); return; }
    } catch { /* 还没准备好，稍后重试；后端看门狗会兜底关闭 */ }
    await new Promise((r) => setTimeout(r, 500));
  }
}

onMounted(async () => {
  if (isRecordBar || isLongBar || isPin || isPinLock || isRegionPreview || isRegionFrame) return; // 悬浮条/贴图/区域预览/区域录屏框组件自己监听/轮询状态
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
  // 捕获阶段听键盘：Esc 在准备阶段也要能取消，不依赖焦点落在哪个元素上
  window.addEventListener("keydown", onKeydown, true);
  window.addEventListener("blur", () => { loupeOn.value = false; });
  // 事件若丢了，窗口拿到焦点时主动拉一次冻结图兜底
  window.addEventListener("focus", () => { if (!frozen.value) void pullPayload(); });
  try {
    unlistenShow = await listen<OverlayPayload>("overlay-show", (ev) => loadPayload(ev.payload));
    await listen("overlay-clear", () => clearFrozen());
    await listen<{ x: number; y: number; w: number; h: number; name?: string }>("overlay-preset-adjust", (ev) => {
      pendingAdjust = ev.payload;
      adjustName.value = ev.payload.name || "";
      if (frozen.value && ovMode.value === "preset") applyPendingAdjust();
    });
  } catch { /* ignore */ }
  await pullPayload();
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
  window.removeEventListener("keydown", onKeydown, true);
  stopOvWatchdog();
  if (unlistenShow) { try { unlistenShow(); } catch { /* ignore */ } }
  if (ovMsgTimer) clearTimeout(ovMsgTimer);
});
</script>

<template>
  <!-- 主窗口：完整工作台 -->
  <Workbench v-if="!isOverlay && !isTray && !isCountdown && !isFlash && !isEditor && !isRecordBar && !isLongBar && !isPin && !isPinLock && !isRegionPreview && !isRegionFrame" />

  <!-- 浮动批次托盘 -->
  <TrayPanel v-else-if="isTray" />

  <!-- 录屏控制悬浮条 -->
  <RecordBar v-else-if="isRecordBar" />

  <!-- 长截图控制悬浮条 -->
  <LongBar v-else-if="isLongBar" />

  <!-- 锁定贴图的小锁入口（独立小窗，贴图本体鼠标穿透时靠它解锁） -->
  <PinLockBadge v-else-if="isPinLock" />

  <!-- 贴图置顶小窗 -->
  <PinWindow v-else-if="isPin" />
    <RegionPreview v-else-if="isRegionPreview" />

  <!-- 区域录屏边框框（纯穿透，只画框） -->
  <RegionFrame v-else-if="isRegionFrame" />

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
    @contextmenu.prevent="onRootContextMenu"
    @dblclick="ovMode === 'preset' && hasSel ? finishToCanvas() : undefined"
  >
    <img v-if="frozen" :key="ovImgKey" ref="imgRef" :src="frozen.dataUrl" class="ov-bg" draggable="false" alt="冻结画面" @load="onImgLoad" @error="onImgError" />
    <div v-if="!frozen || !imgReady" class="ov-wait"><span class="ov-wait-pill">正在准备选区…</span></div>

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
      <!-- 固定区域微调：四边四角把手 -->
      <template v-if="ovMode === 'preset'">
        <span v-for="hd in ['nw','n','ne','e','se','s','sw','w']" :key="hd" class="ov-adjust-handle"
          :style="{ left: (hd.includes('w') ? box.x : hd.includes('e') ? box.x + box.w : box.x + box.w / 2) + 'px', top: (hd.includes('n') ? box.y : hd.includes('s') ? box.y + box.h : box.y + box.h / 2) + 'px', cursor: hd === 'n' || hd === 's' ? 'ns-resize' : hd === 'e' || hd === 'w' ? 'ew-resize' : hd === 'nw' || hd === 'se' ? 'nwse-resize' : 'nesw-resize' }"></span>
      </template>
      <!-- 长截图四边方向钮已撤下明面（QQ 式点一下自动截）；手动方向走方向键/更多菜单备用 -->
      <template v-if="false">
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
      <!-- 图上滑选文字层 / 原位翻译覆盖层（坐标按选区裁图比例铺满选区） -->
      <div
        v-if="ocrOpen || trOpen"
        class="ov-text-layer"
        :style="{ left: box.x + 'px', top: box.y + 'px', width: box.w + 'px', height: box.h + 'px' }"
        @mousedown.stop
        @mousemove.stop
        @mouseup.stop
        @contextmenu.stop.prevent="ocrOpen = false; trOpen = false"
      >
        <ImageTextOverlay
          v-if="ocrBlocks.length && ocrCropSize.w"
          ref="ocrLayerRef"
          :img-width="ocrCropSize.w"
          :img-height="ocrCropSize.h"
          :blocks="trOpen && trDisplayBlocks.length ? trDisplayBlocks : ocrBlocks"
          :mode="trOpen ? 'translate' : 'select'"
          :translations="trBlocks"
          :show-image="false"
          @selection="ocrSelectedText = $event"
          @copied="flashMsg('已复制')"
          @copy-failed="flashMsg('复制失败，请重新滑选后再试')"
          @close="ocrOpen = false; trOpen = false"
        />
        <div v-if="ocrBusy || trBusy" class="ov-text-busy">
          {{ trOpen ? '正在识别并翻译，译文会直接贴到图上…' : '正在识别选区文字…' }}
        </div>
      </div>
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
        ? (hasSel ? 'Enter 确认识别 · Esc 取消' : '拖动框选文字区域 · Esc 取消')
        : ovMode === 'preset'
          ? (hasSel ? '拖四边/四角微调 · 拖框内移动 · Enter/双击保存 · Esc 取消' : '拖动框选固定区域 · Esc 取消')
          : ovMode === 'long'
          ? (!hasSel ? '拖动框选长截图区域 · Esc 取消'
            : '点「开始长截图」自动向下滚截，滚不动自动停 · Esc 取消')
            : (hasSel ? '可直接标注 · Enter 完成 · Esc 取消' : '拖动框选截取区域 · Esc 取消') }}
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

      <span class="ov-color-picker">
        <button type="button" class="ov-color-btn" title="选择颜色" aria-label="选择颜色" :aria-expanded="ovColorPop" @click="toggleOvColorPop">
          <span class="ov-color-dot" :style="{ background: ovColor }"></span>
          <span class="ov-color-caret" aria-hidden="true">▾</span>
        </button>
        <span v-if="ovColorPop" class="ov-color-pop" :class="{ up: !barPos.below }" :style="{ left: ovColorPopShift + 'px' }" role="dialog" aria-label="颜色选择">
          <span class="ov-color-title">常用颜色</span>
          <span class="ov-color-grid">
            <button
              v-for="c in OV_COLORS"
              :key="c"
              type="button"
              class="ov-swatch lg"
              :class="{ on: ovColor === c }"
              :style="{ background: c }"
              :title="'颜色 ' + c"
              :aria-label="'颜色 ' + c"
              @click="ovColor = c; ovColorPop = false"
            ></button>
          </span>
          <label class="ov-color-custom">
            <span>自定义取色</span>
            <input type="color" :value="ovColor" aria-label="自定义颜色" @input="ovColor = ($event.target as HTMLInputElement).value" @change="ovColorPop = false" />
            <b>{{ ovColor.toUpperCase() }}</b>
          </label>
        </span>
      </span>

      <span class="ov-sep"></span>

      <button class="ov-tool" title="长截图" aria-label="长截图" @click="actionToMain('long')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="7" y="3" width="10" height="18" rx="2" /><path d="M12 7v7M9.5 11.5L12 14l2.5-2.5" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: ovTool === 'crop' }" title="裁剪（重新框选范围）" aria-label="裁剪" @click="pickOvTool('crop')">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 1 2 2v14" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: ocrOpen }" title="文字识别" aria-label="文字识别" @click="openOcr">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16" /><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6" /></svg>
      </button>
      <button class="ov-tool" :class="{ on: trOpen }" title="翻译（先识别再翻译）" aria-label="翻译" @click="openTranslate">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h9M8.5 4v2M6 6c.6 3 2.6 5.4 5.5 6.8M11 6c-.8 3.4-3 6-6.5 7.6M13 20l4-9 4 9M14.4 17h5.2" /></svg>
      </button>

      <button class="ov-tool" :class="{ on: barcodeOpen }" title="二维码/条形码识别" aria-label="二维码条形码识别" @click="openBarcode">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h3v3h-3zM20 14v.01M14 20v.01M20 20v.01" /></svg>
      </button>
      <button class="ov-tool" title="贴图置顶（把选区贴到桌面）" aria-label="贴图置顶" :disabled="ovBusy" @click="pinSelection">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4h6l-1 7 3 3H7l3-3zM12 14v7" /></svg>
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
      <button class="ov-done" :disabled="ovBusy" :title="ovMode === 'ocr' ? '识别框选区域文字（Enter）' : ovMode === 'preset' ? '确定区域，回填到固定区域预设（Enter）' : ovMode === 'crop' ? '完成，进入主画布继续编辑（Enter）' : '开始自动向下滚动长截图，滚不动自动停拼接（Enter）'" @click="finishToCanvas">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>
        {{ ovMode === 'ocr' ? '识别文字' : ovMode === 'preset' ? '确定区域' : ovMode === 'crop' ? '完成' : '开始长截图' }}
      </button>
    </div>

    <!-- 二维码/条形码结果面板 -->
    <div
      v-if="frozen && hasSel && barcodeOpen"
      class="ov-panel"
      :style="panelPos"
      role="dialog"
      aria-label="二维码条形码识别结果"
      @mousedown.stop
      @mousemove.stop
      @mouseup.stop
      @contextmenu.stop
    >
      <div class="ov-panel-head">
        <b>二维码 / 条形码</b>
        <span v-if="barcodeHits.length" class="ov-tag">{{ barcodeHits.length }} 个</span>
        <span class="spacer"></span>
        <button class="ov-x" title="关闭" @click="barcodeOpen = false">×</button>
      </div>
      <div v-if="barcodeBusy" class="ov-loading">正在识别选区中的码…</div>
      <template v-else>
        <div v-if="barcodeHits.length" class="ov-lines">
          <div v-for="(hit, i) in barcodeHits" :key="i" class="ov-barcode-row">
            <span class="ov-tag">{{ hit.format }}</span>
            <span class="ov-barcode-text" :title="hit.text">{{ hit.text }}</span>
            <button class="ov-mini p" @click="copyOut(hit.text, '码内容已复制')">复制</button>
            <button v-if="hit.isUrl" class="ov-mini" @click="openBarcodeUrl(hit.text)">打开链接</button>
          </div>
        </div>
        <p v-if="barcodeError" class="ov-err">{{ barcodeError }}</p>
        <div class="ov-panel-foot">
          <button class="ov-mini" @click="openBarcode">重新识别</button>
        </div>
      </template>
    </div>

    <div v-if="ovMsg" class="feedback-stack ov-feedback">
      <div class="feedback-toast" :class="ovMsgKind" :role="ovMsgKind === 'err' ? 'alert' : 'status'" aria-live="polite" @pointerdown.stop>
        <span class="feedback-icon" aria-hidden="true">{{ feedbackIcon(ovMsgKind) }}</span>
        <span class="feedback-text">{{ ovMsg }}</span>
        <button class="feedback-close" title="关闭提示" @click="dismissOvMsg">×</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ov {
  position: fixed; inset: 0; cursor: crosshair; overflow: hidden;
  /* 底必须透明：冻结图没上屏时能看见桌面，绝不全屏不透明黑把人困住 */
  background: transparent; user-select: none;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
}
.ov-bg {
  position: fixed; inset: 0; width: 100vw; height: 100vh;
  object-fit: fill; pointer-events: none; user-select: none;
}
.ov-wait {
  position: fixed; inset: 0; display: flex; align-items: center; justify-content: center;
  color: #e6eefb; font-size: 14px; background: rgba(13, 21, 34, .32); pointer-events: none;
}
.ov-wait-pill {
  padding: 8px 18px; border-radius: 999px;
  background: rgba(13, 21, 34, .78); box-shadow: 0 4px 18px rgba(0, 0, 0, .35);
}
.ov-shade { position: fixed; background: rgba(10, 18, 32, .48); pointer-events: none; }
.ov-sel {
  position: fixed; border: 1.5px solid #2e7cf6; cursor: move;
  box-shadow: 0 0 0 1px rgba(255, 255, 255, .35) inset, 0 0 0 6px rgba(46, 124, 246, .12);
  background: rgba(46, 124, 246, .05); border-radius: 2px;
}
.ov-sel.moving { background: rgba(46, 124, 246, .12); }
.ov-adjust-handle {
  position: fixed; z-index: 32; width: 12px; height: 12px; border-radius: 3px;
  transform: translate(-50%, -50%); background: #fff; border: 2px solid #2e7cf6;
  box-shadow: 0 2px 8px rgba(10, 26, 52, .35); pointer-events: none;
}
.ov-edge-dir {
  position: fixed; z-index: 31; width: 38px; height: 38px; border-radius: 50%;
  transform: translate(-50%, -50%);
  display: grid; place-items: center; padding: 0;
  background: #2e7cf6; color: #fff; border: 2px solid #fff;
  font-size: 19px; font-weight: 700; line-height: 1; cursor: pointer; font-family: inherit;
  box-shadow: 0 4px 12px rgba(20, 70, 160, .35);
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
  background: #16263c; color: #e8eef8; padding: 8px 16px;
  
  border-radius: 12px; font-size: 12px; pointer-events: none; white-space: nowrap;
  border: 1px solid #2c425f; box-shadow: 0 6px 18px rgba(0, 0, 0, .35);
}
.ov-loupe {
  position: fixed; width: 128px; height: 128px; border-radius: 12px; z-index: 25;
  border: 1px solid rgba(255, 255, 255, .55); pointer-events: none;
  box-shadow: 0 6px 18px rgba(4, 12, 26, .4); background: #111;
  image-rendering: pixelated;
}
/* ===== 选区下方快捷工具条 ===== */
.ov-toolbar {
  position: fixed; z-index: 30;
  display: flex; align-items: center; gap: 2px;
  padding: 6px 8px; border-radius: 14px;
  background: #ffffff;
  
  border: 1px solid #d4dbe4; box-shadow: 0 8px 24px rgba(10, 26, 52, .18);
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
.ov-color-picker { position: relative; display: inline-flex; align-items: center; }
.ov-color-btn { display: inline-flex; align-items: center; gap: 3px; height: 32px; padding: 0 7px; border: 0; border-radius: 9px; background: transparent; cursor: pointer; font-family: inherit; }
.ov-color-btn:hover { background: rgba(46, 124, 246, .10); }
.ov-color-dot { width: 16px; height: 16px; border-radius: 50%; box-shadow: inset 0 0 0 1px rgba(28,52,86,.18), 0 0 0 2px #fff; }
.ov-color-caret { font-size: 10px; color: #7f8da0; }
.ov-color-pop { position: absolute; left: 0; transform: none; max-width: calc(100vw - 16px); box-sizing: border-box; top: calc(100% + 10px); z-index: 40; display: block; width: 196px; padding: 12px; border-radius: 14px; background: #ffffff; border: 1px solid #d4dbe4; box-shadow: 0 8px 24px rgba(10,26,52,.18); white-space: normal; }
.ov-color-pop.up { top: auto; bottom: calc(100% + 10px); }
.ov-color-title { display: block; font-size: 12px; font-weight: 600; color: #33475e; margin-bottom: 9px; }
.ov-color-grid { display: grid; grid-template-columns: repeat(6, 1fr); gap: 9px; }
.ov-swatch.lg { width: 22px; height: 22px; }
.ov-color-custom { display: flex; align-items: center; gap: 8px; margin-top: 12px; padding-top: 11px; border-top: 1px solid rgba(28,52,86,.09); font-size: 12px; color: #33475e; cursor: pointer; }
.ov-color-custom input[type="color"] { width: 30px; height: 24px; padding: 0; border: 1px solid rgba(28,52,86,.16); border-radius: 6px; background: #fff; cursor: pointer; }
.ov-color-custom b { font-size: 11.5px; color: #7f8da0; font-variant-numeric: tabular-nums; }
.ov-sep { width: 1px; height: 18px; background: rgba(28, 52, 86, .12); margin: 0 4px; flex: 0 0 auto; }
.ov-done {
  display: inline-flex; align-items: center; gap: 4px; height: 32px; padding: 0 12px 0 9px;
  margin-left: 4px; border-radius: 10px; color: #fff; border: 0; cursor: pointer;
  font-family: inherit; font-size: 13px; font-weight: 600;
  background: #1f9f72;
}
.ov-done svg { width: 15px; height: 15px; }
.ov-done:hover { filter: brightness(1.04); }
.ov-done:disabled { opacity: .55; cursor: not-allowed; }
/* ===== 文字输入 ===== */
.ov-text-input {
  position: fixed; z-index: 35; min-width: 160px; max-width: 46vw;
  padding: 2px 6px; border-radius: 6px;
  border: 1.5px solid #2e7cf6; background: #ffffff; color: #18273a;
  font-family: inherit; font-size: 20px; font-weight: 700; line-height: 1.3;
  box-shadow: 0 4px 12px rgba(10, 26, 52, .22);
  user-select: text;
}
/* ===== 面板（OCR / 翻译） ===== */
.ov-panel {
  position: fixed; z-index: 36; width: min(390px, calc(100vw - 16px));
  max-height: min(320px, calc(100vh - 16px)); display: flex; flex-direction: column;
  padding: 12px; border-radius: 16px; background: #ffffff;
  
  border: 1px solid #d4dbe4; box-shadow: 0 8px 24px rgba(10, 26, 52, .18);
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
.ov-mini.p { background: #2563eb; color: #fff; border-color: transparent; font-weight: 600; }
.ov-mini.p:hover { filter: brightness(1.04); }
.ov-mini:disabled { opacity: .45; cursor: not-allowed; }
.ov-text-layer { position: fixed; z-index: 30; }
.ov-text-busy {
  position: absolute; left: 50%; top: 10px; transform: translateX(-50%);
  padding: 5px 14px; border-radius: 999px; white-space: nowrap;
  background: #0d1522; color: #e8eef8; font-size: 12px;
  pointer-events: none; z-index: 6;
}
.ov-barcode-row { display: flex; align-items: center; gap: 8px; padding: 4px 0; }
.ov-barcode-text { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; color: #18273a; }
/* 框选层反馈条：全局统一反馈样式，只抬高避开选区工具条 */
.ov-feedback { bottom: 62px; z-index: 50; }
</style>
