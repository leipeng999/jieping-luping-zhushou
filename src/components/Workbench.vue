<script setup lang="ts">
// 完整工作台：真实接入截屏/批注（文字/贴画/裁剪/马赛克/撤销重做）/长截图拼接/录音转写/历史库/导出
import { ref, computed, onMounted, onUnmounted, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen } from "@tauri-apps/api/event";
import HistoryPane from "./HistoryPane.vue";
import StickerPanel from "./StickerPanel.vue";
import { EditorObj, ObjKind, TextStyle, StickerChoice, DEFAULT_TEXT_STYLE, newObjId } from "../editor/types";
import { drawObject, drawSelectionUi, hitHandle, Handle, topObjectAt, moveObject, resizeObject, measureText, ensureImage } from "../editor/render";

interface MonitorInfo {
  index: number; name: string; x: number; y: number;
  width: number; height: number; scaleFactor: number; isPrimary: boolean;
}
interface AppPaths {
  root: string; captureDir: string; historyDir: string; exportDir: string; recordingDir: string;
}
interface AssetRecord {
  id: string; path: string; thumb: string; createdAt: string; width: number; height: number; bytes: number;
  pinned?: boolean; source?: string; meta?: string;
}
interface NoteItem { id: string; text: string; time: string; imagePath: string }
interface CaptureResult { path: string; width: number; height: number; monitorIndex: number }
interface SeamInfo { index: number; pos: number; overlap: number; autoOverlap: number; suspect: boolean }
interface GapRegion { x: number; y: number; w: number; h: number; kind: string }
interface StitchResult {
  dataUrl: string; savedPath: string; width: number; height: number; screens: number;
  overlaps: number[]; direction: "vertical" | "horizontal"; seams: SeamInfo[]; gaps: GapRegion[];
}
interface Segment { start: number; end: number; text: string }
interface TranscribeResult { transcript: string; segments: Segment[]; model: string }
interface WhisperStatus { ready: boolean; whisperBinOk: boolean; modelOk: boolean; message: string; suggestedBin?: string; suggestedModel?: string }
interface AsrConfig { engine: string; secretId: string; hasSecretKey: boolean; region: string; engineType: string }
interface MediaTranscript { text: string; engine: string; durationSec: number; chunks: number; message: string }
interface ExportResult { markdown: string; imageCount: number; path: string; outputDir: string }
interface Snapshot { data: ImageData; w: number; h: number }
interface HotkeyInfo { hotkey: string; registered: boolean; message: string }
interface RecordingStart { id: string; dir: string; videoPath: string; systemAudioPath: string | null; startedAtMs: number; systemAudioMessage: string }
interface RecordingStop { id: string; dir: string; videoPath: string; systemAudioPath: string | null; durationSec: number; videoBytes: number; message: string; micPath?: string | null }
interface RecordingEnv { ffmpegOk: boolean; ffmpegPath: string; systemAudioAvailable: boolean; message: string }
interface MarkItem { index: number; id: string; timeSec: number; fullPath: string; thumbPath: string; width: number; height: number; region: number[] | null; text: string }
interface MarkNote { index: number; id: string; timeSec: number; endSec: number; thumbPath: string; fullPath: string; region: number[] | null; text: string }
interface SessionTranscript { marks: MarkNote[]; intro: string; transcript: string; withheld: number; message: string }
interface NotesExport { markdown: string; outputDir: string; path: string; imageCount: number; videoCopied: boolean; message: string }
interface CaptureSettings { delaySec: number; saveHistory: boolean; flash: boolean; maskEnabled: boolean; maskOpacity: number; monitorMode: string }
interface StickerSettings { quality: string; defaultScale: number }
interface GifSettings { durationSec: number; fps: number; width: number }
interface OcrSettings { engine: string; lang: string }
interface TranslateSettings { engine: string; target: string }
interface ShortcutsSettings { overlay: string; delayShot: string; directOcr: string }
interface RegionPreset { id: string; name: string; monitor: number; x1: number; y1: number; x2: number; y2: number; hotkey: string }
interface AppSettings {
  capture: CaptureSettings; sticker: StickerSettings; gif: GifSettings; ocr: OcrSettings;
  translate: TranslateSettings; shortcuts: ShortcutsSettings; textStyle: TextStyle; regionPresets: RegionPreset[];
}
interface ActionHotkeyInfo { action: string; hotkey: string; registered: boolean; message: string }
interface GlobalHotkeyAction { action: string; hotkey: string }
interface GifEnv { ffmpegOk: boolean; ffmpegPath: string; message: string }
interface GifResult { path: string; dataUrl: string; width: number; height: number; bytes: number; fps: number; durationSec: number }
interface GifParams { durationSec: number; fps: number; width: number; region: number[] | null }
interface RegionCaptured { id: string; name: string; dataUrl: string; width: number; height: number }

const mode = ref<"shot" | "long" | "voice" | "history" | "gif">("shot");
const appSettings = ref<AppSettings | null>(null);
const historyPaneRef = ref<InstanceType<typeof HistoryPane> | null>(null);
const historyCount = ref(0);
function currentMonitorArg(): number | undefined {
  return appSettings.value && appSettings.value.capture.monitorMode === "cursor" ? -1 : undefined;
}
const tool = ref("cursor");
const toolName = ref("选择");
const colorIdx = ref(0);
const lineWidth = ref(3);
const monitors = ref<MonitorInfo[]>([]);
const monitorText = ref("检测中…");
const toastMsg = ref("");
const modal = ref<"set" | "export" | "edit" | "text" | "region" | "ocrResult" | null>(null);
const hotkeyReady = ref(false);
const hotkeyInfo = ref<HotkeyInfo>({ hotkey: "Alt+A", registered: false, message: "" });
const hotkeyRecording = ref(false);
let unlistenHotkey: (() => void) | null = null;
let unlistenCrop: (() => void) | null = null;
let unlistenOverlayAction: (() => void) | null = null;
let unlistenOverlaySaved: (() => void) | null = null;
let unlistenRecStop: (() => void) | null = null;
let unlistenRecErr: (() => void) | null = null;
let unlistenCountdownFire: (() => void) | null = null;
let unlistenCountdownCancel: (() => void) | null = null;
let unlistenRegionCaptured: (() => void) | null = null;
let unlistenOverlayOcr: (() => void) | null = null;
let unlistenHotkeyAction: (() => void) | null = null;
let toastTimer: ReturnType<typeof setTimeout> | null = null;

const COLORS = ["#ff3b3b", "#ff8a3d", "#ffd93d", "#00d4aa", "#4a9eff", "#a97bff", "#ffffff", "#1c2230"];
const COLOR_NAMES = ["红", "橙", "黄", "青", "蓝", "紫", "白", "黑"];
const LONG_FRAMES = 12;

const TOOLS = [
  { id: "cursor", name: "选择", svg: "M5 3l14 9-6 1-3 6z" },
  { id: "pen", name: "画笔", svg: "M4 20l4-1 11-11-3-3L5 16z" },
  { id: "line", name: "直线", svg: "M4 20L20 4" },
  { id: "rect", name: "矩形", svg: "M4 6h16v12H4z" },
  { id: "circle", name: "圆", svg: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16" },
  { id: "arrow", name: "箭头", svg: "M4 20L20 4M13 4h7v7" },
  { id: "text", name: "文字", svg: "M5 6h14M12 6v13" },
  { id: "seq", name: "序号", svg: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18M10 9l2-1v8" },
  { id: "mosaic", name: "马赛克", svg: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z" },
  { id: "sticker", name: "贴纸", svg: "M12 3l2.5 5.5L20 9l-4 4 1 6-5-3-5 3 1-6-4-4 5.5-.5z" },
  { id: "crop", name: "裁剪", svg: "M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 0 2 2v14" },
];

const notes = ref<NoteItem[]>([]);
const sessionId = ref(fmtSessionId());
const sessionStart = Date.now();

function fmtSessionId() {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}
function fmtClock(sec: number) {
  const s = Math.max(0, Math.floor(sec));
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}
function fmtSec(sec: number) { return fmtClock(sec); }
function fmtElapsed(sec: number) { return fmtClock(sec); }
function fmtBytes(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(2)} MB`;
}
function fmtDate(iso: string) {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso.slice(0, 16);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function toast(msg: string) {
  toastMsg.value = msg;
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (toastMsg.value = ""), 2600);
}
function setMode(m: "shot" | "long" | "voice" | "history" | "gif") {
  mode.value = m;
  if (m === "history") loadHistory();
  if (m === "voice") checkWhisper(true);
  if (m === "gif") {
    const g = appSettings.value?.gif;
    if (g) gifParams.value = { ...gifParams.value, durationSec: g.durationSec, fps: g.fps, width: g.width };
    const ps = appSettings.value?.regionPresets;
    if (ps && ps.length && !gifParams.value.presetId) gifParams.value.presetId = ps[0].id;
    void checkGifEnv();
  }
}
function toolTipFor(id: string): string {
  if (id === "text") return "点击画布输入文字（可调字号/描边/阴影）";
  if (id === "seq") return "点击画布放置序号气泡（自动递增）";
  if (id === "sticker") return "先在下方贴纸面板选贴纸，再点击画布放置";
  if (id === "crop") return "在画布上拖框裁剪（保留框内）";
  if (id === "cursor") return "点击选中对象后可拖动/拖角缩放/Delete 删除";
  return "在画布上拖动绘制";
}
function pickTool(id: string, name: string) {
  tool.value = id; toolName.value = name;
  const msg = toolTipFor(id);
  toast(`已选择工具：${name}（${msg}）`);
}
function pickColor(i: number) {
  colorIdx.value = i;
  const sel = objects.value.find((o) => o.id === selectedId.value);
  if (sel && tool.value === "cursor") {
    const before = clone(objects.value);
    if (sel.kind === "text" && sel.style) {
      sel.style.color = COLORS[i];
      sel.color = COLORS[i];
      textStyle.value = { ...textStyle.value, color: COLORS[i] };
      persistTextStyle();
    } else if (sel.kind !== "sticker") {
      sel.color = COLORS[i];
    }
    commitObjects(before);
    redraw();
    toast(`已选择颜色：${COLOR_NAMES[i]}（已应用到选中对象）`);
    return;
  }
  toast(`已选择颜色：${COLOR_NAMES[i]}`);
}
function closeModal() {
  if (modal.value === "region") { regionDrag = false; regionSrc.value = ""; regionRect.value = null; }
  modal.value = null; pendingTextPos = null; editingTextId = null;
}

// ===== 窗口按钮 =====
// 显示主窗口：优先用窗口 API，失败时回退到 Rust 命令（保证权限异常时也能把主窗口找回来）
async function showMainWindow() {
  try {
    const w = getCurrentWindow();
    await w.show();
    await w.setFocus();
  } catch {
    await invoke("show_main_window").catch(() => { /* ignore */ });
  }
}
function minimizeWindow() { getCurrentWindow().minimize().catch((e) => toast("最小化失败：" + e)); }
function toggleMaximize() { getCurrentWindow().toggleMaximize().catch((e) => toast("最大化失败：" + e)); }
function closeWindow() { getCurrentWindow().close(); }

// ===== 画布与绘制（位图底 + 可编辑对象层：序号/贴纸/文字样式/翻译叠加） =====
const canvasRef = ref<HTMLCanvasElement | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
const hasShot = ref(false);
const dirty = ref(false);
const lastSavedPath = ref("");
const undoCount = ref(0);
const redoCount = ref(0);
const textValue = ref("");
const objects = ref<EditorObj[]>([]);
const selectedId = ref<string | null>(null);
const textStyle = ref<TextStyle>({ ...DEFAULT_TEXT_STYLE });
const currentSticker = ref<StickerChoice | null>(null);
const textModalTitle = ref("添加文字标注");
let baseCanvas: HTMLCanvasElement | null = null;
let drawing = false;
let drawMode: "" | "shape" | "pen" | "mosaic" | "crop" | "move" | "resize" = "";
let activeTool = "";
let startX = 0, startY = 0, curX = 0, curY = 0;
let draftObj: EditorObj | null = null;
let dragOrig: EditorObj | null = null;
let dragObjId = "";
let dragHandle: Handle = "se";
let dragStart = { x: 0, y: 0 };
let dragBefore: EditorObj[] | null = null;
let mosaicBefore: ImageData | null = null;
let cropBefore: FullSnap | null = null;
let pendingTextPos: { x: number; y: number } | null = null;
let editingTextId: string | null = null;

// ---- 主画布缩放 / 平移（滚轮缩放、按钮、中键拖动）----
const SHOT_ZOOM_MAX = 8;
const shotViewRef = ref<HTMLElement | null>(null);     // .canvas-view（量可用宽度）
const shotScrollRef = ref<HTMLElement | null>(null);   // .canvas-scroll（真正滚动/平移的容器）
const shotNW = ref(0);      // 画布自然宽（图像像素）
const shotNH = ref(0);      // 画布自然高
const shotZoom = ref(0);    // 0 = 适应窗口；>0 = 相对自然像素的缩放倍数（1 = 100%）
const shotViewW = ref(0);
const winH = ref(typeof window !== "undefined" ? window.innerHeight : 800);
let shotPanning = false, shotPanX = 0, shotPanY = 0, shotPanSL = 0, shotPanST = 0;
let shotRO: ResizeObserver | null = null;

interface FullSnap { w: number; h: number; img: ImageData; objects: EditorObj[] }
type HistEntry =
  | { kind: "objects"; before: EditorObj[]; after: EditorObj[] }
  | { kind: "raster"; before: ImageData; after: ImageData; w: number; h: number }
  | { kind: "full"; before: FullSnap; after: FullSnap };
const undoStack: HistEntry[] = [];
const redoStack: HistEntry[] = [];

function getCtx() { return canvasRef.value!.getContext("2d")!; }
function baseCtx() { return baseCanvas!.getContext("2d")!; }
function curColor() { return COLORS[colorIdx.value]; }
function toCanvas(e: MouseEvent) {
  const c = canvasRef.value!;
  const rect = c.getBoundingClientRect();
  return {
    x: (e.clientX - rect.left) * (c.width / rect.width),
    y: (e.clientY - rect.top) * (c.height / rect.height),
  };
}
// 适应窗口的缩放倍数：小图不放大（最多 100%），大图按可用宽高等比缩小
const shotFitScale = computed(() => {
  const nw = shotNW.value, nh = shotNH.value;
  if (!nw || !nh) return 1;
  const availW = Math.max(120, shotViewW.value - 32);
  const availH = Math.max(180, winH.value - 360);
  return Math.min(1, availW / nw, availH / nh);
});
const shotScale = computed(() => (shotZoom.value > 0 ? shotZoom.value : shotFitScale.value));
const shotZoomText = computed(() => Math.round(shotScale.value * 100) + "%");
const shotAtMin = computed(() => shotScale.value <= shotFitScale.value + 0.001);
const shotAtMax = computed(() => shotScale.value >= SHOT_ZOOM_MAX - 0.001);
const shotCanvasStyle = computed(() => {
  const nw = shotNW.value, nh = shotNH.value;
  if (!nw || !nh) return {};
  const s = shotScale.value;
  return {
    width: Math.round(nw * s * 100) / 100 + "px",
    height: Math.round(nh * s * 100) / 100 + "px",
  };
});
/** 设置主画布缩放：z 为 "fit" 或倍数；anchor 为视口坐标（滚轮缩放时保持鼠标下的画面点不动） */
function applyShotZoom(z: number | "fit", anchor?: { x: number; y: number }) {
  const fit = shotFitScale.value;
  const target = z === "fit" || z <= fit + 0.001 ? 0 : Math.min(SHOT_ZOOM_MAX, Math.max(fit, z));
  const newScale = target > 0 ? target : fit;
  const view = shotScrollRef.value, cv = canvasRef.value;
  if (!view || !cv) { shotZoom.value = target; return; }
  const oldScale = shotScale.value || 1;
  const vr = view.getBoundingClientRect();
  const cr = cv.getBoundingClientRect();
  const ax = anchor ? anchor.x : vr.left + view.clientWidth / 2;
  const ay = anchor ? anchor.y : vr.top + view.clientHeight / 2;
  const nx = (ax - cr.left) / oldScale; // 锚点在画布上的自然像素坐标
  const ny = (ay - cr.top) / oldScale;
  shotZoom.value = target;
  void nextTick(() => {
    const v = shotScrollRef.value, c = canvasRef.value;
    if (!v || !c) return;
    if (target === 0) { v.scrollLeft = 0; v.scrollTop = 0; return; }
    // 画布尺寸更新后，滚到让同一个自然像素点仍停在锚点位置
    const vr2 = v.getBoundingClientRect();
    const wantX = Math.min(Math.max(ax, vr2.left), vr2.right);
    const wantY = Math.min(Math.max(ay, vr2.top), vr2.bottom);
    const cr2 = c.getBoundingClientRect();
    v.scrollLeft += cr2.left + nx * newScale - wantX;
    v.scrollTop += cr2.top + ny * newScale - wantY;
  });
}
function shotZoomStep(dir: number) {
  applyShotZoom(shotScale.value * (dir > 0 ? 1.25 : 1 / 1.25));
}
function shotZoomSet(z: number) { applyShotZoom(z); }
function shotZoomFit() { applyShotZoom("fit"); }
function onShotWheel(e: WheelEvent) {
  if (!hasShot.value || !e.deltaY) return;
  e.preventDefault();
  const dy = e.deltaMode === 1 ? e.deltaY * 40 : e.deltaY;
  const factor = Math.exp(-Math.max(-300, Math.min(300, dy)) * 0.0015);
  applyShotZoom(shotScale.value * factor, { x: e.clientX, y: e.clientY });
}
function onShotPanStart(e: MouseEvent) {
  if (e.button !== 1 || !hasShot.value) return;
  const v = shotScrollRef.value;
  if (!v) return;
  e.preventDefault();
  shotPanning = true;
  shotPanX = e.clientX; shotPanY = e.clientY;
  shotPanSL = v.scrollLeft; shotPanST = v.scrollTop;
}
function onShotPanMove(e: MouseEvent) {
  if (!shotPanning) return;
  const v = shotScrollRef.value;
  if (!v) return;
  v.scrollLeft = shotPanSL - (e.clientX - shotPanX);
  v.scrollTop = shotPanST - (e.clientY - shotPanY);
}
function onWinResize() {
  winH.value = window.innerHeight;
  shotViewW.value = shotViewRef.value?.clientWidth || 0;
}
function syncUndoCounts() { undoCount.value = undoStack.length; redoCount.value = redoStack.length; }
function clone<T>(v: T): T { return JSON.parse(JSON.stringify(v)) as T; }

function fullSnap(): FullSnap {
  const bc = baseCanvas!;
  return {
    w: bc.width,
    h: bc.height,
    img: baseCtx().getImageData(0, 0, bc.width, bc.height),
    objects: clone(objects.value),
  };
}
function restoreFull(s: FullSnap) {
  if (!baseCanvas) baseCanvas = document.createElement("canvas");
  baseCanvas.width = s.w;
  baseCanvas.height = s.h;
  baseCtx().putImageData(s.img, 0, 0);
  objects.value = clone(s.objects);
  selectedId.value = null;
  draftObj = null;
  redraw();
}
function commitObjects(before: EditorObj[]) {
  undoStack.push({ kind: "objects", before: clone(before), after: clone(objects.value) });
  if (undoStack.length > 50) undoStack.shift();
  redoStack.length = 0;
  dirty.value = true;
  syncUndoCounts();
}
function commitRaster(before: ImageData, after: ImageData) {
  undoStack.push({ kind: "raster", before, after, w: baseCanvas!.width, h: baseCanvas!.height });
  if (undoStack.length > 50) undoStack.shift();
  redoStack.length = 0;
  dirty.value = true;
  syncUndoCounts();
}
function commitFull(before: FullSnap) {
  undoStack.push({ kind: "full", before, after: fullSnap() });
  if (undoStack.length > 50) undoStack.shift();
  redoStack.length = 0;
  dirty.value = true;
  syncUndoCounts();
}
function applyEntry(e: HistEntry, which: "before" | "after") {
  if (e.kind === "objects") {
    objects.value = clone(which === "before" ? e.before : e.after);
    selectedId.value = null;
    draftObj = null;
    redraw();
  } else if (e.kind === "raster") {
    const img = which === "before" ? e.before : e.after;
    if (!baseCanvas) baseCanvas = document.createElement("canvas");
    if (baseCanvas.width !== e.w || baseCanvas.height !== e.h) {
      // 尺寸变化（裁剪）使用 full 记录，这里只处理同尺寸像素操作
      baseCanvas.width = e.w; baseCanvas.height = e.h;
    }
    baseCtx().putImageData(img, 0, 0);
    redraw();
  } else {
    restoreFull(which === "before" ? e.before : e.after);
  }
}
function undo() {
  if (!hasShot.value) return;
  const e = undoStack.pop();
  if (!e) { toast("已到最早一步"); return; }
  redoStack.push(e);
  applyEntry(e, "before");
  dirty.value = true;
  syncUndoCounts();
  toast("已撤销一步");
}
function redo() {
  if (!hasShot.value) return;
  const e = redoStack.pop();
  if (!e) { toast("没有可重做的步骤"); return; }
  undoStack.push(e);
  applyEntry(e, "after");
  dirty.value = true;
  syncUndoCounts();
  toast("已重做一步");
}

function loadImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject("图片加载失败");
    img.src = src;
  });
}
async function putImageToCanvas(img: HTMLImageElement, savedPath: string) {
  hasShot.value = true;
  await nextTick();
  const w = img.naturalWidth, h = img.naturalHeight;
  baseCanvas = document.createElement("canvas");
  baseCanvas.width = w; baseCanvas.height = h;
  baseCtx().drawImage(img, 0, 0);
  const c = canvasRef.value!;
  c.width = w; c.height = h;
  objects.value = [];
  selectedId.value = null;
  undoStack.length = 0; redoStack.length = 0; syncUndoCounts();
  lastSavedPath.value = savedPath;
  dirty.value = false;
  draftObj = null; drawing = false; drawMode = "";
  pendingTextPos = null; editingTextId = null;
  tool.value = "cursor"; toolName.value = "选择";
  shotZoom.value = 0;
  redraw();
  void nextTick(() => {
    const v = shotScrollRef.value;
    if (v) { v.scrollLeft = 0; v.scrollTop = 0; }
    onWinResize();
  });
}

/** 把位图底 + 所有对象烘焙到一个离屏 canvas（保存/复制/导出用，不含选中框等界面元素） */
function flattenCanvas(): HTMLCanvasElement {
  const bc = baseCanvas!;
  const out = document.createElement("canvas");
  out.width = bc.width; out.height = bc.height;
  const ctx = out.getContext("2d")!;
  ctx.drawImage(bc, 0, 0);
  for (const o of objects.value) drawObject(ctx, o);
  return out;
}
function canvasDataUrl(): string { return flattenCanvas().toDataURL("image/png"); }

function redraw() {
  const cv = canvasRef.value;
  if (!cv || !baseCanvas) return;
  if (cv.width !== baseCanvas.width) cv.width = baseCanvas.width;
  if (cv.height !== baseCanvas.height) cv.height = baseCanvas.height;
  if (shotNW.value !== cv.width) shotNW.value = cv.width;
  if (shotNH.value !== cv.height) shotNH.value = cv.height;
  const ctx = cv.getContext("2d")!;
  ctx.clearRect(0, 0, cv.width, cv.height);
  ctx.drawImage(baseCanvas, 0, 0);
  for (const o of objects.value) drawObject(ctx, o);
  if (draftObj) drawObject(ctx, draftObj);
  if (drawMode === "mosaic") {
    ctx.save();
    ctx.fillStyle = "rgba(74,158,255,0.12)";
    ctx.strokeStyle = "#ffffff"; ctx.lineWidth = 1.5; ctx.setLineDash([6, 4]);
    ctx.fillRect(startX, startY, curX - startX, curY - startY);
    ctx.strokeRect(startX, startY, curX - startX, curY - startY);
    ctx.restore();
  } else if (drawMode === "crop") {
    drawCropOverlay(startX, startY, curX, curY);
  }
  if (tool.value === "cursor" && selectedId.value) {
    const sel = objects.value.find((o) => o.id === selectedId.value);
    if (sel) drawSelectionUi(ctx, sel);
  }
}

// 真截屏：后端截屏 → base64 PNG → 画布
async function takeShot() {
  try {
    toast("正在截屏…");
    const dataUrl = await invoke<string>("capture_full_base64", { monitor: currentMonitorArg() });
    const img = await loadImage(dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, "");
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    toast(`截屏成功 ${img.naturalWidth}×${img.naturalHeight}，选工具后在图上拖动`);
  } catch (e) { toast("截屏失败：" + e); }
}

// 马赛克：16px 块取平均色，直接糊在位图底上（破坏性像素操作，撤销栈按 ImageData 快照）
function mosaicRegionOnBase(x: number, y: number, w: number, h: number) {
  const bc = baseCanvas!;
  const x0 = Math.max(0, Math.floor(Math.min(x, x + w)));
  const y0 = Math.max(0, Math.floor(Math.min(y, y + h)));
  const x1 = Math.min(bc.width, Math.ceil(Math.max(x, x + w)));
  const y1 = Math.min(bc.height, Math.ceil(Math.max(y, y + h)));
  const bw = x1 - x0, bh = y1 - y0;
  if (bw <= 0 || bh <= 0) return;
  const block = 16;
  const ctx = baseCtx();
  const img = ctx.getImageData(x0, y0, bw, bh);
  const d = img.data;
  for (let by = 0; by < bh; by += block) {
    for (let bx = 0; bx < bw; bx += block) {
      let r = 0, g = 0, b = 0, n = 0;
      const cw = Math.min(block, bw - bx), ch = Math.min(block, bh - by);
      for (let yy = by; yy < by + ch; yy++) {
        for (let xx = bx; xx < bx + cw; xx++) {
          const i = (yy * bw + xx) * 4;
          r += d[i]; g += d[i + 1]; b += d[i + 2]; n++;
        }
      }
      r = Math.round(r / n); g = Math.round(g / n); b = Math.round(b / n);
      for (let yy = by; yy < by + ch; yy++) {
        for (let xx = bx; xx < bx + cw; xx++) {
          const i = (yy * bw + xx) * 4;
          d[i] = r; d[i + 1] = g; d[i + 2] = b;
        }
      }
    }
  }
  ctx.putImageData(img, x0, y0);
}
function drawCropOverlay(x1: number, y1: number, x2: number, y2: number) {
  const c = canvasRef.value!;
  const ctx = getCtx();
  const sx = Math.min(x1, x2), sy = Math.min(y1, y2);
  const sw = Math.abs(x2 - x1), sh = Math.abs(y2 - y1);
  ctx.save();
  ctx.fillStyle = "rgba(0,0,0,0.45)";
  ctx.fillRect(0, 0, c.width, sy);
  ctx.fillRect(0, sy + sh, c.width, c.height - sy - sh);
  ctx.fillRect(0, sy, sx, sh);
  ctx.fillRect(sx + sw, sy, c.width - sx - sw, sh);
  ctx.strokeStyle = "#4a9eff"; ctx.lineWidth = 1.5; ctx.setLineDash([6, 4]);
  ctx.strokeRect(sx, sy, sw, sh);
  ctx.restore();
}
function applyCropRect(x: number, y: number, w: number, h: number) {
  const bc = baseCanvas!;
  const sx = Math.max(0, Math.floor(Math.min(x, x + w)));
  const sy = Math.max(0, Math.floor(Math.min(y, y + h)));
  const sw = Math.min(bc.width - sx, Math.floor(Math.abs(w)));
  const sh = Math.min(bc.height - sy, Math.floor(Math.abs(h)));
  if (sw < 4 || sh < 4) { toast("裁剪区域太小，已忽略"); return false; }
  const tmp = document.createElement("canvas");
  tmp.width = sw; tmp.height = sh;
  tmp.getContext("2d")!.drawImage(bc, sx, sy, sw, sh, 0, 0, sw, sh);
  bc.width = sw; bc.height = sh;
  baseCtx().drawImage(tmp, 0, 0);
  objects.value = [];
  selectedId.value = null;
  return true;
}
function addNote(text: string, imagePath = "") {
  notes.value.push({ id: `n_${Date.now()}_${notes.value.length}`, text, time: fmtClock((Date.now() - sessionStart) / 1000), imagePath });
  dirty.value = true;
}

// ---- 序号 ----
function nextSeqNumber(): number {
  let max = 0;
  for (const o of objects.value) if (o.kind === "seq") max = Math.max(max, o.number || 0);
  return max + 1;
}
function renumberSeq() {
  let n = 0;
  for (const o of objects.value) {
    if (o.kind === "seq") {
      n += 1;
      o.number = n;
    }
  }
}
function addSeqAt(p: { x: number; y: number }) {
  const r = Math.max(14, Math.min(60, 12 + Number(lineWidth.value) * 1.3));
  const num = nextSeqNumber();
  const before = clone(objects.value);
  const obj: EditorObj = {
    id: newObjId(), kind: "seq", number: num, color: curColor(), width: Number(lineWidth.value),
    x: p.x - r, y: p.y - r, w: r * 2, h: r * 2,
  };
  objects.value.push(obj);
  selectedId.value = obj.id;
  commitObjects(before);
  addNote(`序号 ${num}`);
  tool.value = "cursor"; toolName.value = "选择";
  redraw();
  toast(`已添加序号 ${num}（已切到选择工具，可拖动/缩放/换色/Delete 删除）`);
}

// ---- 贴纸 ----
function placeStickerAt(p: { x: number; y: number }) {
  const st = currentSticker.value;
  if (!st) { toast("请先在贴纸面板选择贴纸"); return; }
  const bc = baseCanvas!;
  const scale = appSettings.value?.sticker.defaultScale ?? 0.25;
  let w: number, h: number;
  if (st.kind === "emoji") {
    const side = Math.max(56, Math.min(220, Math.round(bc.width * Math.min(0.14, Math.max(0.06, scale * 0.55)))));
    w = side; h = side;
  } else {
    const maxSide = Math.max(48, Math.min(520, Math.round(bc.width * scale)));
    const aspect = st.naturalW / Math.max(1, st.naturalH);
    if (aspect >= 1) { w = maxSide; h = Math.round(maxSide / aspect); }
    else { h = maxSide; w = Math.round(maxSide * aspect); }
  }
  const before = clone(objects.value);
  const obj: EditorObj = {
    id: newObjId(), kind: "sticker", color: "#1c2230", width: 2,
    x: p.x - w / 2, y: p.y - h / 2, w, h,
    emoji: st.kind === "emoji" ? st.emoji : undefined,
    src: st.kind === "image" ? st.src : undefined,
    naturalW: st.naturalW, naturalH: st.naturalH, name: st.name,
  };
  objects.value.push(obj);
  if (obj.src) {
    const src = obj.src;
    ensureImage(src, () => redraw());
    invoke("list_custom_stickers").catch(() => { /* noop */ });
  }
  selectedId.value = obj.id;
  commitObjects(before);
  addNote(`贴纸：${st.name}`);
  tool.value = "cursor"; toolName.value = "选择";
  redraw();
  toast(`已贴贴纸「${st.name}」（${w}×${h}），可拖动/拖角缩放/Delete 删除`);
}

// ---- 文字 ----
function openTextModalAt(p: { x: number; y: number }, editId: string | null = null) {
  pendingTextPos = p;
  editingTextId = editId;
  if (editId) {
    const o = objects.value.find((x) => x.id === editId);
    textValue.value = o?.text || "";
    if (o?.style) textStyle.value = { ...o.style };
    textModalTitle.value = "编辑文字标注";
  } else {
    textValue.value = "";
    const st = textStyle.value;
    textStyle.value = { ...st, color: curColor() };
    textModalTitle.value = "添加文字标注";
  }
  modal.value = "text";
  nextTick(() => textInputRef.value?.focus());
}
function saveText() {
  const text = textValue.value.trim();
  if (!text) { closeModal(); toast("文字为空，未添加"); return; }
  const st: TextStyle = { ...textStyle.value };
  if (editingTextId) {
    const o = objects.value.find((x) => x.id === editingTextId);
    if (o) {
      const before = clone(objects.value);
      o.text = text;
      o.style = { ...st };
      o.color = st.color;
      const m = measureText(text, st);
      o.w = m.w; o.h = m.h;
      commitObjects(before);
      addNote(`编辑文字：「${text.split("\n")[0].slice(0, 24)}」`);
      toast("已更新文字标注");
    }
  } else if (pendingTextPos) {
    const pos = pendingTextPos;
    const before = clone(objects.value);
    const m = measureText(text, st);
    const obj: EditorObj = {
      id: newObjId(), kind: "text", text, style: { ...st }, color: st.color, width: Number(lineWidth.value),
      x: pos.x, y: pos.y, w: m.w, h: m.h,
    };
    objects.value.push(obj);
    selectedId.value = obj.id;
    commitObjects(before);
    addNote(`文字：「${text.split("\n")[0].slice(0, 24)}」`);
    tool.value = "cursor"; toolName.value = "选择";
    toast("已添加文字标注（已切到选择工具，可拖动/改样式）");
  }
  pendingTextPos = null; editingTextId = null; modal.value = null;
  persistTextStyle();
  redraw();
}
function cancelText() { pendingTextPos = null; editingTextId = null; closeModal(); }

/** 把当前文字样式应用到选中的文字对象（实时预览），不单独压入撤销栈 */
function applyTextStyleToSelected() {
  const sel = objects.value.find((o) => o.id === selectedId.value && o.kind === "text");
  if (!sel || !sel.style) return;
  sel.style = { ...textStyle.value };
  sel.color = textStyle.value.color;
  const m = measureText(sel.text || "", sel.style);
  sel.w = m.w; sel.h = m.h;
  redraw();
}
let styleSaveTimer: ReturnType<typeof setTimeout> | null = null;
function persistTextStyle() {
  if (styleSaveTimer) clearTimeout(styleSaveTimer);
  styleSaveTimer = setTimeout(() => {
    const patch = { textStyle: { ...textStyle.value } };
    invoke("set_settings", { patch })
      .then((s) => { if (s) appSettings.value = s as AppSettings; })
      .catch(() => { /* 设置保存失败不阻断标注 */ });
  }, 350);
}
function touchTextStyle() {
  applyTextStyleToSelected();
  persistTextStyle();
}
function setTextStylePreset(kind: "light" | "dark" | "shadow") {
  if (kind === "light") {
    textStyle.value = { ...textStyle.value, color: "#ffffff", strokeEnabled: true, strokeWidth: 3, strokeColor: "#000000", shadowEnabled: false };
  } else if (kind === "dark") {
    textStyle.value = { ...textStyle.value, color: "#ff3b3b", strokeEnabled: true, strokeWidth: 3, strokeColor: "#ffffff", shadowEnabled: false };
  } else {
    textStyle.value = { ...textStyle.value, color: "#ffd93d", strokeEnabled: true, strokeWidth: 3, strokeColor: "#1c2230", shadowEnabled: true, shadowBlur: 5, shadowX: 2, shadowY: 2 };
  }
  touchTextStyle();
}

// ---- 选择/拖动/缩放/删除 ----
function deleteSelectedObj() {
  const id = selectedId.value;
  if (!id) return;
  const idx = objects.value.findIndex((o) => o.id === id);
  if (idx < 0) return;
  const before = clone(objects.value);
  const [removed] = objects.value.splice(idx, 1);
  if (removed.kind === "seq") renumberSeq();
  selectedId.value = null;
  commitObjects(before);
  addNote(removed.kind === "seq" ? "删除序号（其余自动重排）" : removed.kind === "text" ? "删除文字" : "删除对象");
  redraw();
  toast(removed.kind === "seq" ? "已删除序号，剩余编号已自动重排" : "已删除选中对象");
}
function hitSelectedHandle(p: { x: number; y: number }): Handle | null {
  const sel = objects.value.find((o) => o.id === selectedId.value);
  if (!sel) return null;
  return hitHandle(sel, p.x, p.y);
}

function onDown(e: MouseEvent) {
  if (!hasShot.value) { toast("请先点「截屏」"); return; }
  if (e.button !== 0) return;
  const p = toCanvas(e);
  const t = tool.value;
  if (t === "cursor") {
    const sel = objects.value.find((o) => o.id === selectedId.value);
    if (sel) {
      const hd = hitHandle(sel, p.x, p.y);
      if (hd) {
        dragHandle = hd; dragObjId = sel.id; dragOrig = clone(sel);
        dragBefore = clone(objects.value); dragStart = p; drawMode = "resize";
        return;
      }
    }
    const hit = topObjectAt(objects.value, p.x, p.y);
    if (hit) {
      selectedId.value = hit.id;
      dragObjId = hit.id; dragOrig = clone(hit);
      dragBefore = clone(objects.value); dragStart = p; drawMode = "move";
      // 选中文字对象时把它的样式载入样式条
      if (hit.kind === "text" && hit.style) textStyle.value = { ...hit.style };
      redraw();
      return;
    }
    if (selectedId.value) { selectedId.value = null; redraw(); }
    return;
  }
  if (t === "text") { openTextModalAt(p); return; }
  if (t === "seq") { addSeqAt(p); return; }
  if (t === "sticker") { placeStickerAt(p); return; }
  if (t === "mosaic") {
    drawMode = "mosaic"; activeTool = t; drawing = true;
    dragStart = p; dragStartSet(p);
    mosaicBefore = baseCtx().getImageData(0, 0, baseCanvas!.width, baseCanvas!.height);
    redraw();
    return;
  }
  if (t === "crop") {
    drawMode = "crop"; activeTool = t; drawing = true;
    dragStart = p; dragStartSet(p);
    cropBefore = fullSnap();
    redraw();
    return;
  }
  if (["rect", "circle", "line", "arrow", "pen"].includes(t)) {
    activeTool = t; drawMode = t === "pen" ? "pen" : "shape"; drawing = true;
    dragStart = p; dragStartSet(p);
    dragBefore = clone(objects.value);
    if (t === "pen") {
      draftObj = { id: newObjId(), kind: "pen", color: curColor(), width: Number(lineWidth.value), x: p.x, y: p.y, w: 0, h: 0, points: [{ x: p.x, y: p.y }] };
    } else {
      draftObj = { id: newObjId(), kind: (t === "circle" ? "ellipse" : t) as ObjKind, color: curColor(), width: Number(lineWidth.value), x: p.x, y: p.y, w: 0, h: 0 };
    }
    redraw();
  }
}
function dragStartSet(p: { x: number; y: number }) { startX = p.x; startY = p.y; curX = p.x; curY = p.y; }

function onMove(e: MouseEvent) {
  if (!drawMode) return;
  const p = toCanvas(e);
  if (drawMode === "move") {
    const o = objects.value.find((x) => x.id === dragObjId);
    if (!o || !dragOrig) return;
    moveObject(o, dragOrig, p.x - dragStart.x, p.y - dragStart.y);
    redraw();
    return;
  }
  if (drawMode === "resize") {
    const o = objects.value.find((x) => x.id === dragObjId);
    if (!o || !dragOrig) return;
    resizeObject(o, dragOrig, dragHandle, p.x, p.y, e.shiftKey);
    redraw();
    return;
  }
  curX = p.x; curY = p.y;
  if (drawMode === "pen" && draftObj && draftObj.points) {
    const last = draftObj.points[draftObj.points.length - 1];
    if (Math.hypot(p.x - last.x, p.y - last.y) >= 2) {
      draftObj.points.push({ x: p.x, y: p.y });
      updateDraftBox(draftObj);
    }
    redraw();
    return;
  }
  if (drawMode === "shape" && draftObj) {
    if (draftObj.kind === "rect" || draftObj.kind === "ellipse") {
      draftObj.x = Math.min(startX, p.x); draftObj.y = Math.min(startY, p.y);
      draftObj.w = Math.abs(p.x - startX); draftObj.h = Math.abs(p.y - startY);
    } else {
      draftObj.x = startX; draftObj.y = startY;
      draftObj.w = p.x - startX; draftObj.h = p.y - startY;
    }
    redraw();
    return;
  }
  // mosaic / crop 预览
  redraw();
}
function updateDraftBox(o: EditorObj) {
  const pts = o.points || [];
  if (!pts.length) return;
  let x0 = pts[0].x, y0 = pts[0].y, x1 = x0, y1 = y0;
  for (const p of pts) { x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y); }
  o.x = x0; o.y = y0; o.w = Math.max(1, x1 - x0); o.h = Math.max(1, y1 - y0);
}
function finishDraw() {
  if (!drawMode) return;
  const modeNow = drawMode;
  drawMode = ""; drawing = false;
  if (modeNow === "move" || modeNow === "resize") {
    const o = objects.value.find((x) => x.id === dragObjId);
    if (o && dragOrig && dragBefore) {
      const changed = o.x !== dragOrig.x || o.y !== dragOrig.y || o.w !== dragOrig.w || o.h !== dragOrig.h
        || (o.style?.fontSize || 0) !== (dragOrig.style?.fontSize || 0);
      if (changed) {
        commitObjects(dragBefore);
        if (activeTool === "resize") { /* keep */ }
      }
    }
    dragOrig = null; dragBefore = null; dragObjId = "";
    redraw();
    return;
  }
  if (modeNow === "shape" || modeNow === "pen") {
    const o = draftObj;
    draftObj = null;
    if (!o || !dragBefore) { redraw(); return; }
    let ok = false;
    if (o.kind === "pen") ok = (o.points?.length || 0) >= 2 && o.w + o.h >= 3;
    else if (o.kind === "line" || o.kind === "arrow") ok = Math.hypot(o.w, o.h) >= 4;
    else ok = o.w >= 4 && o.h >= 4;
    if (ok) {
      objects.value.push(o);
      commitObjects(dragBefore);
      addNote(`${toolName.value}标注一处`);
    }
    dragBefore = null;
    redraw();
    return;
  }
  if (modeNow === "mosaic") {
    const x = startX, y = startY, w = curX - startX, h = curY - startY;
    if (Math.abs(w) >= 4 && Math.abs(h) >= 4 && mosaicBefore) {
      mosaicRegionOnBase(x, y, w, h);
      const after = baseCtx().getImageData(0, 0, baseCanvas!.width, baseCanvas!.height);
      commitRaster(mosaicBefore, after);
      addNote("马赛克遮挡一处");
      toast(`已打马赛克 ${Math.round(Math.abs(w))}×${Math.round(Math.abs(h))}`);
    }
    mosaicBefore = null;
    redraw();
    return;
  }
  if (modeNow === "crop") {
    const x = startX, y = startY, w = curX - startX, h = curY - startY;
    if (cropBefore) {
      if (Math.abs(w) >= 4 && Math.abs(h) >= 4) {
        const ok = applyCropRect(x, y, w, h);
        if (ok) {
          commitFull(cropBefore);
          selectedId.value = null;
          addNote(`裁剪为 ${baseCanvas!.width}×${baseCanvas!.height}`);
          toast(`已裁剪为 ${baseCanvas!.width}×${baseCanvas!.height}`);
        }
      } else {
        toast("裁剪区域太小，已忽略");
      }
    }
    cropBefore = null;
    drawMode = "";
    redraw();
  }
}
function onUp(e: MouseEvent) {
  if (!drawMode) return;
  if (drawMode === "mosaic" || drawMode === "crop" || drawMode === "shape" || drawMode === "pen") {
    const p = toCanvas(e);
    curX = p.x; curY = p.y;
    if (drawMode === "pen" && draftObj && draftObj.points) {
      const last = draftObj.points[draftObj.points.length - 1];
      if (Math.hypot(p.x - last.x, p.y - last.y) >= 1) { draftObj.points.push({ x: p.x, y: p.y }); updateDraftBox(draftObj); }
    } else if (drawMode === "shape" && draftObj) {
      if (draftObj.kind === "rect" || draftObj.kind === "ellipse") {
        draftObj.x = Math.min(startX, curX); draftObj.y = Math.min(startY, curY);
        draftObj.w = Math.abs(curX - startX); draftObj.h = Math.abs(curY - startY);
      } else {
        draftObj.x = startX; draftObj.y = startY; draftObj.w = curX - startX; draftObj.h = curY - startY;
      }
    }
  }
  finishDraw();
}
function onLeave() { if (drawMode) finishDraw(); }
// 鼠标移出画布后在窗口外松开：window 上兜底复位，避免卡在 move/resize/draw 状态
function onWinUp() { shotPanning = false; if (drawMode) finishDraw(); }
function onDblClick(e: MouseEvent) {
  if (!hasShot.value || tool.value !== "cursor") return;
  const p = toCanvas(e);
  const hit = topObjectAt(objects.value, p.x, p.y);
  if (hit && hit.kind === "text") {
    selectedId.value = hit.id;
    openTextModalAt({ x: hit.x, y: hit.y }, hit.id);
  }
}

// 保存 / 复制
async function saveShot(showToast = true, register = true, toBatch = true, source = "shot", meta = "{}"): Promise<string | null> {
  if (!hasShot.value) { if (showToast) toast("请先截屏"); return null; }
  try {
    const flat = flattenCanvas();
    const dataUrl = flat.toDataURL("image/png");
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    lastSavedPath.value = path;
    dirty.value = false;
    let batchCount = 0;
    const saveHistoryOn = appSettings.value ? appSettings.value.capture.saveHistory : true;
    if (register && saveHistoryOn) {
      try {
        await invoke("save_asset", { path, thumb: path, width: flat.width, height: flat.height, source, meta });
        await loadHistory();
      } catch (e) { toast("写入历史库失败：" + e); }
      if (toBatch) {
        try {
          await invoke("add_batch_item", { path, width: flat.width, height: flat.height, kind: "image" });
          const list = await invoke<unknown[]>("list_batch");
          batchCount = list.length;
          await invoke("show_tray").catch(() => { /* 托盘显示失败不阻断保存 */ });
        } catch (e) { toast("加入批次失败：" + e); }
      }
    } else if (register && !saveHistoryOn) {
      if (showToast) toast("已保存 PNG（设置中「保存历史」已关闭，未写入历史库）");
    }
    if (showToast) toast(batchCount ? `已保存并入库，已加入批次托盘（本批 ${batchCount} 项）` : "已保存并入库：" + path);
    return path;
  } catch (e) { toast("保存失败：" + e); return null; }
}
async function copyShot() {
  if (!hasShot.value) { toast("请先截屏"); return; }
  try {
    const dataUrl = flattenCanvas().toDataURL("image/png");
    const msg = await invoke<string>("copy_image_to_clipboard", { dataUrl });
    toast(msg);
  } catch (e) { toast("复制失败：" + e); }
}

// ===== 框选截屏 =====
const regionSrc = ref("");
const regionBusy = ref(false);
const regionImgRef = ref<HTMLImageElement | null>(null);
const regionRect = ref<{ x: number; y: number; w: number; h: number } | null>(null);
let regionDrag = false;
let regionStart = { x: 0, y: 0 };
let regionCur = { x: 0, y: 0 };

async function startOverlayShot() {
  if (regionBusy.value) return;
  regionBusy.value = true;
  try {
    const w = getCurrentWindow();
    await w.hide();
    await new Promise((r) => setTimeout(r, 180));
    await invoke("open_overlay");
  } catch (e) {
    toast("打开选区失败：" + e);
    await showMainWindow();
  } finally { regionBusy.value = false; }
}
async function startRegionShot() {
  await startOverlayShot();
}
function regionPoint(e: MouseEvent) {
  const img = regionImgRef.value!;
  const r = img.getBoundingClientRect();
  const x = Math.max(0, Math.min(r.width, e.clientX - r.left));
  const y = Math.max(0, Math.min(r.height, e.clientY - r.top));
  return { x, y };
}
function onRegionDown(e: MouseEvent) {
  if (e.button !== 0 || !regionImgRef.value) return;
  e.preventDefault();
  const p = regionPoint(e);
  regionDrag = true; regionStart = p; regionCur = p;
  regionRect.value = { x: p.x, y: p.y, w: 0, h: 0 };
}
function onRegionMove(e: MouseEvent) {
  if (!regionDrag) return;
  const p = regionPoint(e);
  regionCur = p;
  regionRect.value = {
    x: Math.min(regionStart.x, p.x), y: Math.min(regionStart.y, p.y),
    w: Math.abs(p.x - regionStart.x), h: Math.abs(p.y - regionStart.y),
  };
}
function onRegionUp() {
  if (!regionDrag) return;
  regionDrag = false;
  if (regionRect.value && (regionRect.value.w < 6 || regionRect.value.h < 6)) {
    regionRect.value = null;
    toast("选区太小，请重新拖动框选");
  }
}
function regionNaturalSize() {
  const img = regionImgRef.value, rect = regionRect.value;
  if (!img || !rect) return { w: 0, h: 0 };
  const r = img.getBoundingClientRect();
  return {
    w: Math.round(rect.w / Math.max(1, r.width) * img.naturalWidth),
    h: Math.round(rect.h / Math.max(1, r.height) * img.naturalHeight),
  };
}
async function confirmRegion() {
  const img = regionImgRef.value, rect = regionRect.value;
  if (!regionSrc.value || !img || !rect) { toast("请先在图上拖动框选区域"); return; }
  const r = img.getBoundingClientRect();
  const sx = Math.round(rect.x / Math.max(1, r.width) * img.naturalWidth);
  const sy = Math.round(rect.y / Math.max(1, r.height) * img.naturalHeight);
  const sw = Math.max(1, Math.round(rect.w / Math.max(1, r.width) * img.naturalWidth));
  const sh = Math.max(1, Math.round(rect.h / Math.max(1, r.height) * img.naturalHeight));
  if (sw < 4 || sh < 4) { toast("选区太小，请重新拖动框选"); return; }
  const tmp = document.createElement("canvas");
  tmp.width = sw; tmp.height = sh;
  tmp.getContext("2d")!.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
  try {
    const out = await loadImage(tmp.toDataURL("image/png"));
    modal.value = null; regionSrc.value = ""; regionRect.value = null;
    await putImageToCanvas(out, "");
    toast(`已框选 ${sw}×${sh} 并送入画布`);
  } catch (e) { toast("框选失败：" + e); }
}
async function confirmFullShot() {
  if (!regionSrc.value) return;
  try {
    const img = await loadImage(regionSrc.value);
    modal.value = null; regionSrc.value = ""; regionRect.value = null;
    await putImageToCanvas(img, "");
    toast(`已截取整屏 ${img.naturalWidth}×${img.naturalHeight}`);
  } catch (e) { toast("截取整屏失败：" + e); }
}
function cancelRegion() {
  regionDrag = false; regionSrc.value = ""; regionRect.value = null; modal.value = null;
}

// ===== 清单 =====
const editTarget = ref(0);
const editText = ref("");
// 输入法组合输入态：避免中文输入法选词回车被当成提交
const textComposing = ref(false);
const editComposing = ref(false);
function onTextEnter(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229 || textComposing.value) return;
  e.preventDefault();
  saveText();
}
function onEditEnter(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229 || editComposing.value) return;
  e.preventDefault();
  saveEdit();
}
function editNote(i: number) { editTarget.value = i; editText.value = notes.value[i].text; modal.value = "edit"; }
function saveEdit() {
  const t = editText.value.trim();
  if (t) notes.value[editTarget.value].text = t;
  closeModal(); toast("已保存修改");
}
function delNote(i: number) { notes.value.splice(i, 1); toast("已删除，编号已重排"); }
function mergeNote(i: number) {
  if (i >= notes.value.length - 1) { toast("已是最后一条，无可合并项"); return; }
  notes.value[i].text += " / " + notes.value[i + 1].text;
  notes.value.splice(i + 1, 1);
  toast("已合并两条，编号已重排");
}

// ===== 导出 =====
const exportBusy = ref(false);
const exportStage = ref("");
const exportError = ref("");
const exportResult = ref<ExportResult | null>(null);
function withTimeout<T>(p: Promise<T>, ms: number, msg: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const t = window.setTimeout(() => reject(new Error(msg)), ms);
    p.then((v) => { window.clearTimeout(t); resolve(v); }, (e) => { window.clearTimeout(t); reject(e); });
  });
}
async function doExport() {
  if (exportBusy.value) return;
  exportResult.value = null; exportError.value = "";
  modal.value = "export"; exportBusy.value = true;
  try {
    exportStage.value = "1/3 检查画布与清单…";
    if (!hasShot.value) throw new Error("请先截屏并添加讲解");
    if (notes.value.length === 0) throw new Error("清单为空：请先用「文字」工具点击画布，或画任意标注后再导出");
    let imgPath = lastSavedPath.value;
    if (dirty.value || !imgPath) {
      exportStage.value = "2/3 保存当前画布 PNG…";
      const flat = flattenCanvas();
      const dataUrl = flat.toDataURL("image/png");
      imgPath = await withTimeout(
        invoke<string>("save_canvas_png", { dataUrl }),
        20000,
        "保存画布超时（画布过大或传输失败）。可先点「保存」或裁剪画布后再导出",
      );
      lastSavedPath.value = imgPath;
      dirty.value = false;
      // 入库/缩略图在后台做，不阻塞导出流程
      invoke("save_asset", { path: imgPath, thumb: imgPath, width: flat.width, height: flat.height, source: "shot", meta: "{}" })
        .then(() => loadHistory())
        .catch(() => { /* 历史库失败不影响导出 */ });
    }
    exportStage.value = "3/3 写入《录屏说明.md》并复制截图…";
    const payloadNotes = notes.value.map((n, i) => ({
      index: i + 1, imagePath: n.imagePath || imgPath || "", text: n.text, time: n.time,
    }));
    const res = await withTimeout(
      invoke<ExportResult>("export_session", {
        params: {
          sessionId: sessionId.value,
          title: `录屏说明 · ${sessionId.value}`,
          notes: payloadNotes,
          includeImages: true,
          includeVideo: false,
          outputDir: "",
        },
      }),
      20000,
      "写入说明超时，请检查导出目录是否可写（设置里可打开导出目录）",
    );
    exportResult.value = res;
    toast(`已导出：${res.path}`);
  } catch (e) {
    exportError.value = e instanceof Error ? e.message : String(e);
  } finally {
    exportBusy.value = false;
    exportStage.value = "";
  }
}
async function copyText(text: string, okMsg: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast(okMsg);
  } catch {
    const ta = document.createElement("textarea");
    ta.value = text; ta.style.position = "fixed"; ta.style.opacity = "0";
    document.body.appendChild(ta); ta.select();
    let ok = false;
    try { ok = document.execCommand("copy"); } catch { ok = false; }
    document.body.removeChild(ta);
    toast(ok ? okMsg : "复制失败，请手动选择文本复制");
  }
}
function copyExportMd() {
  if (!exportResult.value) return;
  copyText(exportResult.value.markdown, "《录屏说明.md》全文已复制");
}
async function openFolder(path: string) {
  if (!path) return;
  try { const msg = await invoke<string>("open_folder", { path }); toast(msg); }
  catch (e) { toast("打开失败：" + e); }
}
function dirOf(p: string) {
  const i = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return i > 0 ? p.slice(0, i) : p;
}

// ===== 历史库（列表/置顶/另存/导入/批量删 由 HistoryPane 负责） =====
function onHistoryChanged() {
  invoke<AssetRecord[]>("list_assets")
    .then((l) => { historyCount.value = l.length; })
    .catch(() => { /* ignore */ });
}
async function loadHistory() {
  if (historyPaneRef.value) await historyPaneRef.value.reload(true);
  onHistoryChanged();
}
async function openAsset(a: AssetRecord) {
  try {
    const dataUrl = await invoke<string>("read_image_base64", { path: a.path });
    const img = await loadImage(dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, a.path);
    toast("已打开历史截图，可继续标注");
  } catch (e) { toast("打开失败：" + e); }
}

// ===== 长截图 =====
const longShots = ref<string[]>([]);
const longDataUrl = ref("");
const longResult = ref<StitchResult | null>(null);
const longBusy = ref(false);
const longRemain = ref(0);
const longDir = ref<"vertical" | "horizontal">("vertical");
const longAdjusts = ref<number[]>([]);
const longSeam = ref(0);
const longRestitchBusy = ref(false);
const longDockClosed = ref(false);
const showLongDock = computed(() => !!longResult.value && !longCropMode.value && !longRestitchBusy.value && !longDockClosed.value);
async function copyLong() {
  if (!longResult.value || !longDataUrl.value) return;
  try { toast(await invoke<string>("copy_image_to_clipboard", { dataUrl: longDataUrl.value })); }
  catch (e) { toast("复制长图失败：" + e); }
}
let longStitchSeq = 0;
let longNudgeTimer: ReturnType<typeof setTimeout> | null = null;
const longZoom = ref(0); // 0 = 适应宽度；>0 = 相对自然像素的缩放倍数
const longPreviewRef = ref<HTMLDivElement | null>(null);
const longImgRef = ref<HTMLImageElement | null>(null);
const longCropMode = ref(false);
const longCropRect = ref<{ x: number; y: number; w: number; h: number } | null>(null);
let longCropDrag = false;
let longCropStart = { x: 0, y: 0 };
let longPanning = false;
let longPanStart = { x: 0, y: 0, sl: 0, st: 0 };

const longSeams = computed<SeamInfo[]>(() => longResult.value?.seams || []);
const longGaps = computed<GapRegion[]>(() => longResult.value?.gaps || []);
const longSeamInfo = computed<SeamInfo | null>(() => longSeams.value[longSeam.value] || null);
const longAdjustText = computed(() => {
  const v = longAdjusts.value[longSeam.value] || 0;
  return (v >= 0 ? "+" : "") + v;
});
const longZoomText = computed(() => (longZoom.value === 0 ? "适应宽度" : Math.round(longZoom.value * 100) + "%"));
const longStageStyle = computed(() => {
  const r = longResult.value;
  if (!r || longZoom.value === 0) return { width: "100%" };
  return { width: Math.round(r.width * longZoom.value) + "px" };
});
const longGapText = computed(() => {
  const g = longGaps.value;
  const tr = g.filter((x) => x.kind === "transparent").length;
  const sm = g.filter((x) => x.kind === "seam").length;
  if (!tr && !sm) return "无缺口";
  const parts: string[] = [];
  if (tr) parts.push(`${tr} 处透明未覆盖区（已补底·高亮）`);
  if (sm) parts.push(`${sm} 处疑似漏滚拼缝带（高亮·可微调）`);
  return parts.join("、");
});
const longCropPxText = computed(() => {
  const r = longResult.value, c = longCropRect.value;
  if (!r || !c) return "";
  return `${Math.round(c.w * r.width)} × ${Math.round(c.h * r.height)} px`;
});

function sleep(ms: number) { return new Promise((r) => setTimeout(r, ms)); }
async function captureOne() {
  const r = await invoke<CaptureResult>("capture_full");
  longShots.value.push(r.path);
  return r;
}
async function captureOneManual() {
  if (longBusy.value) return;
  longBusy.value = true;
  try {
    await sleep(250);
    const r = await captureOne();
    toast(`已抓一屏：${r.width}×${r.height}（共 ${longShots.value.length} 屏）`);
  } catch (e) { toast("抓屏失败：" + e); }
  finally { longBusy.value = false; }
}
async function doRestitch(opts: { save?: boolean } = {}): Promise<StitchResult | undefined> {
  if (longShots.value.length < 2) return undefined;
  const seq = ++longStitchSeq;
  longRestitchBusy.value = true;
  try {
    const r = await invoke<StitchResult>("stitch_files", {
      paths: longShots.value,
      direction: longDir.value,
      adjusts: longAdjusts.value,
      save: opts.save !== false,
    });
    if (seq !== longStitchSeq) return undefined; // 已有更新的拼接请求，丢弃旧结果
    longResult.value = r;
    longDataUrl.value = r.dataUrl;
    longDockClosed.value = false;
    longSeam.value = Math.min(longSeam.value, Math.max(0, r.seams.length - 1));
    return r;
  } finally {
    if (seq === longStitchSeq) longRestitchBusy.value = false;
  }
}
async function stitchNow() {
  if (longBusy.value || longRestitchBusy.value) return;
  if (longShots.value.length < 2) { toast("至少需要 2 屏才能拼接"); return; }
  longBusy.value = true;
  try {
    longAdjusts.value = Array.from({ length: longShots.value.length - 1 }, () => 0);
    longSeam.value = 0;
    longZoom.value = 0;
    cancelLongCrop();
    const r = await doRestitch({ save: true });
    if (!r) return;
    const sus = r.seams.findIndex((x) => x.suspect);
    if (sus >= 0) longSeam.value = sus;
    toast(`拼接完成（${r.direction === "horizontal" ? "横向" : "竖向"}）：${r.screens} 屏 → ${r.width}×${r.height}${r.gaps.length ? ` · 检出 ${r.gaps.length} 处缺口已高亮` : ""}${sus >= 0 ? " · 有疑似拼缝，按方向键可 1px 微调" : ""}`);
  } catch (e) { toast("拼接失败：" + e); }
  finally { longBusy.value = false; }
}
function scheduleRestitch(delay = 70) {
  if (longNudgeTimer) clearTimeout(longNudgeTimer);
  longNudgeTimer = setTimeout(() => {
    longNudgeTimer = null;
    doRestitch({ save: false }).catch((e) => toast("微调拼接失败：" + e));
  }, delay);
}
function ensureAdjusts() {
  const n = Math.max(0, longShots.value.length - 1);
  if (longAdjusts.value.length !== n) {
    longAdjusts.value = Array.from({ length: n }, (_, i) => longAdjusts.value[i] || 0);
  }
}
function selectSeam(delta: number) {
  const n = longSeams.value.length;
  if (!n) return;
  longSeam.value = Math.max(0, Math.min(n - 1, longSeam.value + delta));
}
function nudgeSeam(delta: number) {
  if (!longResult.value || !longResult.value.seams.length) { toast("当前没有可微调的拼缝（请先拼接 ≥2 屏）"); return; }
  ensureAdjusts();
  const i = longSeam.value;
  if (!longSeamInfo.value) return;
  if (longCropMode.value) cancelLongCrop();
  longAdjusts.value[i] = Math.max(-9999, Math.min(9999, (longAdjusts.value[i] || 0) + delta));
  scheduleRestitch(60);
}
async function setLongDir(dir: "vertical" | "horizontal") {
  if (longDir.value === dir || longBusy.value) return;
  longDir.value = dir;
  longZoom.value = 0;
  longSeam.value = 0;
  cancelLongCrop();
  if (longShots.value.length >= 2 && longResult.value) {
    longAdjusts.value = Array.from({ length: longShots.value.length - 1 }, () => 0);
    try {
      const r = await doRestitch({ save: false });
      if (r) toast(`已切换为${dir === "horizontal" ? "横向 →" : "竖向 ↓"}拼接：${r.width}×${r.height}${r.gaps.length ? ` · ${r.gaps.length} 处缺口已高亮` : ""}（微调后点「保存长图」落盘）`);
    } catch (e) { toast("切换方向拼接失败：" + e); }
  } else {
    toast(`拼接方向：${dir === "horizontal" ? "横向 →（适合左右滚动页面）" : "竖向 ↓（适合上下滚动页面）"}`);
  }
}
async function startLongCapture() {
  if (longBusy.value) return;
  longBusy.value = true;
  longShots.value = []; longDataUrl.value = ""; longResult.value = null;
  longAdjusts.value = []; longSeam.value = 0; longZoom.value = 0;
  cancelLongCrop();
  const win = getCurrentWindow();
  let minimized = false;
  try {
    toast("1 秒后最小化并自动滚动截屏：请立刻切到目标页面，采集期间不要动鼠标");
    await sleep(1000);
    try { await win.minimize(); minimized = true; } catch { /* 最小化失败也继续 */ }
    await sleep(900);
    const first = await captureOne();
    let prev = first.path;
    let sameRun = 0;
    longRemain.value = LONG_FRAMES - 1;
    for (let i = 1; i < LONG_FRAMES; i++) {
      const st = await invoke<{ sent: boolean; message: string }>("auto_scroll_step", {
        direction: longDir.value,
        notches: 3,
      });
      if (!st.sent) throw new Error(st.message);
      await sleep(520);
      const r = await invoke<CaptureResult>("capture_full");
      const same = await invoke<boolean>("files_same", { a: prev, b: r.path });
      if (same) {
        sameRun += 1;
        if (sameRun >= 3) break;
      } else {
        sameRun = 0;
        longShots.value.push(r.path);
        prev = r.path;
      }
      longRemain.value = LONG_FRAMES - i - 1;
    }
    if (sameRun >= 3) {
      toast("画面连续 3 次未变化（已到底或目标窗口未响应自动滚动），提前结束；可补点「手动抓一屏」");
    }
  } catch (e) {
    toast("自动滚动截屏失败：" + e);
    longBusy.value = false;
    if (minimized) { try { await win.unminimize(); await win.setFocus(); } catch { /* ignore */ } }
    return;
  }
  longRemain.value = 0;
  if (minimized) {
    try { await win.unminimize(); await win.setFocus(); }
    catch (e) { toast("窗口恢复失败，请手动切回：" + e); }
  }
  longBusy.value = false;
  if (longShots.value.length >= 2) {
    await stitchNow();
  } else {
    toast("采集到 " + longShots.value.length + " 屏（目标页面可能未响应滚动），可切换手动抓屏或重试");
  }
}
function resetLong() {
  if (longBusy.value) return;
  if (longNudgeTimer) { clearTimeout(longNudgeTimer); longNudgeTimer = null; }
  longStitchSeq++;
  longShots.value = []; longDataUrl.value = ""; longResult.value = null;
  longAdjusts.value = []; longSeam.value = 0; longZoom.value = 0;
  cancelLongCrop();
  toast("长截图缓存已清空");
}
async function saveLongNow(silent = false): Promise<string | null> {
  const r = longResult.value;
  if (!r || !longDataUrl.value) return null;
  if (r.savedPath) {
    if (!silent) toast("长图已在磁盘：" + r.savedPath);
    return r.savedPath;
  }
  try {
    const path = await invoke<string>("save_canvas_png", { dataUrl: longDataUrl.value });
    longResult.value = { ...r, savedPath: path };
    if (!silent) toast("长图已保存：" + path);
    return path;
  } catch (e) {
    if (!silent) toast("保存长图失败：" + e);
    return null;
  }
}
async function openLongFolder() {
  const r = longResult.value;
  if (!r) return;
  let p = r.savedPath;
  if (!p) {
    const saved = await saveLongNow(true);
    if (!saved) { toast("保存长图失败，无法打开文件夹"); return; }
    p = saved;
  }
  openFolder(dirOf(p));
}
async function sendLongToCanvas(toolId?: string, toolLabel?: string) {
  if (!longDataUrl.value || !longResult.value) return;
  try {
    const saved = await saveLongNow(true);
    if (!saved) { toast("长图保存失败，未送入画布"); return; }
    const img = await loadImage(longDataUrl.value);
    mode.value = "shot";
    await putImageToCanvas(img, saved);
    try {
      await invoke("save_asset", { path: saved, thumb: saved, width: img.naturalWidth, height: img.naturalHeight, source: "long", meta: JSON.stringify({ screens: longResult.value?.screens, direction: longResult.value?.direction }) });
      await loadHistory();
    } catch (e) { toast("长图入库失败：" + e); }
    if (toolId) pickTool(toolId, toolLabel || toolId);
    toast("长图已送入画布，可继续标注（已入库）" + (toolId ? `，当前工具：${toolLabel || toolId}` : ""));
  } catch (e) { toast("送入画布失败：" + e); }
}
// ---- 长图编辑器：缩放 / 拖动 / 裁剪 ----
function zoomStep(dir: number) {
  let cur = longZoom.value;
  if (cur === 0) {
    const pv = longPreviewRef.value, r = longResult.value;
    cur = pv && r && r.width > 0 ? Math.min(1, pv.clientWidth / r.width) : 1;
  }
  longZoom.value = Math.max(0.1, Math.min(4, cur * (dir > 0 ? 1.25 : 1 / 1.25)));
}
function onLongWheel(e: WheelEvent) {
  if (!e.ctrlKey) return;
  e.preventDefault();
  zoomStep(e.deltaY < 0 ? 1 : -1);
}
function longPointFrac(e: MouseEvent) {
  const img = longImgRef.value;
  if (!img) return { x: 0, y: 0 };
  const r = img.getBoundingClientRect();
  const x = r.width > 0 ? (e.clientX - r.left) / r.width : 0;
  const y = r.height > 0 ? (e.clientY - r.top) / r.height : 0;
  return { x: Math.min(1, Math.max(0, x)), y: Math.min(1, Math.max(0, y)) };
}
function onLongPanMove(e: MouseEvent) {
  if (!longPanning) return;
  const pv = longPreviewRef.value;
  if (!pv) return;
  pv.scrollLeft = longPanStart.sl - (e.clientX - longPanStart.x);
  pv.scrollTop = longPanStart.st - (e.clientY - longPanStart.y);
}
function onLongPanUp() {
  longPanning = false;
  window.removeEventListener("mousemove", onLongPanMove);
  window.removeEventListener("mouseup", onLongPanUp);
}
function onLongCropMove(e: MouseEvent) {
  if (!longCropDrag) return;
  const p = longPointFrac(e);
  longCropRect.value = {
    x: Math.min(longCropStart.x, p.x), y: Math.min(longCropStart.y, p.y),
    w: Math.abs(p.x - longCropStart.x), h: Math.abs(p.y - longCropStart.y),
  };
}
function onLongCropUp() {
  if (!longCropDrag) return;
  longCropDrag = false;
  window.removeEventListener("mousemove", onLongCropMove);
  window.removeEventListener("mouseup", onLongCropUp);
  const c = longCropRect.value, r = longResult.value;
  if (c && r) {
    if (c.w * r.width < 4 || c.h * r.height < 4) { longCropRect.value = null; toast("裁剪选区太小，请重新拖动"); }
    else toast(`已选 ${Math.round(c.w * r.width)}×${Math.round(c.h * r.height)}，点「确认裁剪」应用`);
  }
}
function onLongStageDown(e: MouseEvent) {
  if (e.button !== 0) return;
  e.preventDefault();
  if (longCropMode.value) {
    const p = longPointFrac(e);
    longCropDrag = true;
    longCropStart = p;
    longCropRect.value = { x: p.x, y: p.y, w: 0, h: 0 };
    window.addEventListener("mousemove", onLongCropMove);
    window.addEventListener("mouseup", onLongCropUp);
  } else {
    const pv = longPreviewRef.value;
    if (!pv) return;
    longPanning = true;
    longPanStart = { x: e.clientX, y: e.clientY, sl: pv.scrollLeft, st: pv.scrollTop };
    window.addEventListener("mousemove", onLongPanMove);
    window.addEventListener("mouseup", onLongPanUp);
  }
}
function toggleLongCrop() {
  if (longCropMode.value) { cancelLongCrop(); return; }
  if (!longResult.value) return;
  longCropMode.value = true;
  longCropRect.value = null;
  toast("裁剪模式：在长图上拖动框选要保留的区域，再点「确认裁剪」");
}
function cancelLongCrop() {
  longCropMode.value = false;
  longCropRect.value = null;
  longCropDrag = false;
  window.removeEventListener("mousemove", onLongCropMove);
  window.removeEventListener("mouseup", onLongCropUp);
}
async function applyLongCrop() {
  const r = longResult.value, rect = longCropRect.value;
  if (!r || !rect) { toast("请先在长图上拖动框选裁剪区域"); return; }
  const sx = Math.round(rect.x * r.width), sy = Math.round(rect.y * r.height);
  const sw = Math.round(rect.w * r.width), sh = Math.round(rect.h * r.height);
  if (sw < 4 || sh < 4) { toast("裁剪区域太小，已忽略"); return; }
  try {
    const img = await loadImage(longDataUrl.value);
    const tmp = document.createElement("canvas");
    tmp.width = sw; tmp.height = sh;
    tmp.getContext("2d")!.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
    const dataUrl = tmp.toDataURL("image/png");
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    longDataUrl.value = dataUrl;
    longResult.value = { ...r, dataUrl, savedPath: path, width: sw, height: sh, seams: [], overlaps: [], gaps: [] };
    longAdjusts.value = [];
    longSeam.value = 0;
    longZoom.value = 0;
    cancelLongCrop();
    toast(`已裁剪长图为 ${sw}×${sh} 并保存：${path}`);
  } catch (e) { toast("裁剪失败：" + e); }
}
function longRectStyle(g: { x: number; y: number; w: number; h: number }) {
  const r = longResult.value;
  if (!r) return {};
  return {
    left: (g.x / r.width) * 100 + "%",
    top: (g.y / r.height) * 100 + "%",
    width: (g.w / r.width) * 100 + "%",
    height: (g.h / r.height) * 100 + "%",
  };
}
function longSeamStyle(s: SeamInfo) {
  const r = longResult.value;
  if (!r) return {};
  const len = Math.max(s.overlap, 8);
  if (r.direction === "horizontal") {
    return {
      left: (s.pos / r.width) * 100 + "%",
      top: "0%",
      width: Math.max(0.4, (len / r.width) * 100) + "%",
      height: "100%",
    };
  }
  return {
    left: "0%",
    top: (s.pos / r.height) * 100 + "%",
    width: "100%",
    height: Math.max(0.4, (len / r.height) * 100) + "%",
  };
}
function longPctStyle(c: { x: number; y: number; w: number; h: number }) {
  return { left: c.x * 100 + "%", top: c.y * 100 + "%", width: c.w * 100 + "%", height: c.h * 100 + "%" };
}

// ===== 录音与本地转写 =====
const recState = ref<"idle" | "recording" | "transcribing">("idle");
const recElapsed = ref(0);
const wave = ref<number[]>(Array.from({ length: 64 }, () => 4));
const segments = ref<Segment[]>([]);
const transcript = ref("");
const recMessage = ref("");
const lastWavPath = ref("");
const whisperBin = ref(localStorage.getItem("annot.whisperBin") || "");
const whisperModel = ref(localStorage.getItem("annot.whisperModel") || "");
const whisperMsg = ref("");
const whisperReady = ref(false);
// ===== 转写引擎：本地 whisper / 腾讯云 ASR（可选）+ 任意音视频转文字 =====
const asrEngine = ref<"local" | "cloud">("local");
const asrSecretId = ref("");
const asrSecretKey = ref("");
const asrRegion = ref("ap-guangzhou");
const asrHasKey = ref(false);
const asrEngineType = ref("16k_zh");
const mediaPath = ref("");
const mediaBusy = ref(false);
const mediaResult = ref<MediaTranscript | null>(null);
const mediaMsg = ref("");
async function loadAsrConfig() {
  try {
    const c = await invoke<AsrConfig>("get_asr_config");
    asrEngine.value = c.engine === "cloud" ? "cloud" : "local";
    asrSecretId.value = c.secretId || "";
    asrHasKey.value = !!c.hasSecretKey;
    asrRegion.value = c.region || "ap-guangzhou";
    asrEngineType.value = c.engineType || "16k_zh";
  } catch { /* 读取失败按默认本地引擎 */ }
}
async function saveAsrConfig() {
  try {
    const c = await invoke<AsrConfig>("set_asr_config", {
      engine: asrEngine.value,
      secretId: asrSecretId.value,
      secretKey: asrSecretKey.value,
      region: asrRegion.value,
      engineType: asrEngineType.value,
    });
    asrHasKey.value = !!c.hasSecretKey;
    asrSecretKey.value = "";
  } catch (e) { toast("保存转写引擎设置失败：" + e); }
}
function useLastRecordingPath() {
  const p = recVideoResult.value?.videoPath || (sessionDir.value ? sessionDir.value + "\\video.mp4" : "");
  if (!p) { toast("还没有录屏：先录一段，或直接粘贴视频/音频路径"); return; }
  mediaPath.value = p;
}
async function transcribeMediaNow() {
  if (mediaBusy.value) return;
  const p = mediaPath.value.trim();
  if (!p) { toast("先填写视频/音频路径，或点「用上次录屏」"); return; }
  mediaBusy.value = true;
  mediaResult.value = null;
  mediaMsg.value = asrEngine.value === "cloud" ? "正在上传音频片段到腾讯云识别（55 秒切段）…" : "正在本地 whisper 转写…";
  try {
    const r = await invoke<MediaTranscript>("transcribe_media", {
      path: p,
      engine: asrEngine.value,
      whisperBin: whisperBin.value,
      model: whisperModel.value,
      language: "zh",
    });
    mediaResult.value = r;
    mediaMsg.value = r.message;
    toast("转文字完成：" + r.message);
  } catch (e) {
    mediaMsg.value = "转写失败：" + e;
    toast("转写失败");
  } finally {
    mediaBusy.value = false;
  }
}
async function copyMediaText() {
  if (!mediaResult.value?.text) return;
  try { await navigator.clipboard.writeText(mediaResult.value.text); toast("文字已复制到剪贴板"); }
  catch (e) { toast("复制失败：" + e); }
}

let mediaStream: MediaStream | null = null;
let audioCtx: AudioContext | null = null;
let processor: ScriptProcessorNode | null = null;
let sourceNode: MediaStreamAudioSourceNode | null = null;
let recChunks: Float32Array[] = [];
let recSampleRate = 44100;
let recTimer: number | null = null;
let recStartAt = 0;

async function checkWhisper(silent: boolean) {
  try {
    const s = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
    // 未填时若自动探测到常见位置，直接帮用户填入并记住（省去手找路径）
    let filled = false;
    if (!whisperBin.value.trim() && s.suggestedBin) { whisperBin.value = s.suggestedBin; filled = true; }
    if (!whisperModel.value.trim() && s.suggestedModel) { whisperModel.value = s.suggestedModel; filled = true; }
    if (filled) {
      localStorage.setItem("annot.whisperBin", whisperBin.value.trim());
      localStorage.setItem("annot.whisperModel", whisperModel.value.trim());
      const again = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
      whisperReady.value = again.ready;
      whisperMsg.value = again.ready ? "已自动找到并填入：whisper.cpp 与模型已就位" : again.message;
    } else {
      whisperReady.value = s.ready;
      whisperMsg.value = s.message;
    }
    if (!silent) toast(whisperMsg.value);
  } catch (e) { whisperMsg.value = "检测失败：" + e; if (!silent) toast("检测失败：" + e); }
}
async function autoFindWhisper() {
  try {
    const s = await invoke<WhisperStatus>("check_whisper", { whisperBin: "", model: "" });
    let hit = 0;
    if (s.suggestedBin) { whisperBin.value = s.suggestedBin; hit++; }
    if (s.suggestedModel) { whisperModel.value = s.suggestedModel; hit++; }
    localStorage.setItem("annot.whisperBin", whisperBin.value.trim());
    localStorage.setItem("annot.whisperModel", whisperModel.value.trim());
    toast(hit === 2 ? "已自动找到 whisper-cli.exe 与 ggml 模型并填入" : hit === 1 ? "只找到一个文件，另一个请按上方 3 步说明手动填写" : "常见位置没找到：请按上方 3 步说明下载后手动填入路径");
    await checkWhisper(true);
  } catch (e) { toast("自动查找失败：" + e); }
}
function saveWhisperPaths() {
  localStorage.setItem("annot.whisperBin", whisperBin.value.trim());
  localStorage.setItem("annot.whisperModel", whisperModel.value.trim());
  whisperBin.value = whisperBin.value.trim();
  whisperModel.value = whisperModel.value.trim();
  checkWhisper(true);
}
function cleanupAudio() {
  if (recTimer !== null) { clearInterval(recTimer); recTimer = null; }
  try { processor?.disconnect(); } catch { /* ignore */ }
  try { sourceNode?.disconnect(); } catch { /* ignore */ }
  try { mediaStream?.getTracks().forEach((t) => t.stop()); } catch { /* ignore */ }
  try { audioCtx?.close(); } catch { /* ignore */ }
  processor = null; sourceNode = null; mediaStream = null; audioCtx = null;
}
async function startRecording() {
  if (recState.value !== "idle") return;
  recMessage.value = ""; segments.value = []; transcript.value = "";
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
    });
    mediaStream = stream;
    const AC: typeof AudioContext = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    audioCtx = new AC();
    recSampleRate = audioCtx.sampleRate;
    sourceNode = audioCtx.createMediaStreamSource(stream);
    processor = audioCtx.createScriptProcessor(4096, 1, 1);
    recChunks = [];
    (processor as unknown as { onaudioprocess: (ev: { inputBuffer: AudioBuffer }) => void }).onaudioprocess = (ev) => {
      const input = ev.inputBuffer.getChannelData(0);
      recChunks.push(new Float32Array(input));
      let sum = 0;
      for (let i = 0; i < input.length; i++) sum += input[i] * input[i];
      const rms = Math.sqrt(sum / input.length);
      const bar = Math.max(4, Math.min(58, Math.round(rms * 260)));
      const arr = wave.value.slice(1);
      arr.push(bar);
      wave.value = arr;
    };
    sourceNode.connect(processor);
    const mute = audioCtx.createGain();
    mute.gain.value = 0;
    processor.connect(mute);
    mute.connect(audioCtx.destination);
    recStartAt = Date.now();
    recElapsed.value = 0;
    recTimer = window.setInterval(() => { recElapsed.value = Math.floor((Date.now() - recStartAt) / 1000); }, 250);
    recState.value = "recording";
    recMessage.value = "正在录音（麦克风，全程本地）… 讲完后点「停止并转写」";
  } catch (e) {
    cleanupAudio();
    recState.value = "idle";
    recMessage.value = "无法打开麦克风：" + e;
    toast("无法打开麦克风，请检查系统麦克风权限");
  }
}
function resampleTo16k(input: Float32Array, inRate: number): Float32Array {
  if (inRate === 16000) return input;
  const ratio = inRate / 16000;
  const outLen = Math.max(1, Math.floor(input.length / ratio));
  const out = new Float32Array(outLen);
  for (let i = 0; i < outLen; i++) {
    const pos = i * ratio;
    const i0 = Math.floor(pos);
    const i1 = Math.min(input.length - 1, i0 + 1);
    const f = pos - i0;
    out[i] = input[i0] * (1 - f) + input[i1] * f;
  }
  return out;
}
function encodeWavBase64(pcm: Float32Array, rate: number): string {
  const dataSize = pcm.length * 2;
  const buf = new ArrayBuffer(44 + dataSize);
  const dv = new DataView(buf);
  const wstr = (off: number, s: string) => { for (let i = 0; i < s.length; i++) dv.setUint8(off + i, s.charCodeAt(i)); };
  wstr(0, "RIFF"); dv.setUint32(4, 36 + dataSize, true); wstr(8, "WAVE");
  wstr(12, "fmt "); dv.setUint32(16, 16, true); dv.setUint16(20, 1, true); dv.setUint16(22, 1, true);
  dv.setUint32(24, rate, true); dv.setUint32(28, rate * 2, true); dv.setUint16(32, 2, true); dv.setUint16(34, 16, true);
  wstr(36, "data"); dv.setUint32(40, dataSize, true);
  for (let i = 0; i < pcm.length; i++) {
    const s = Math.max(-1, Math.min(1, pcm[i]));
    dv.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  const bytes = new Uint8Array(buf);
  let bin = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return "data:audio/wav;base64," + btoa(bin);
}
async function stopRecording() {
  if (recState.value !== "recording") return;
  recState.value = "transcribing";
  cleanupAudio();
  wave.value = Array.from({ length: 64 }, () => 4);
  await sleep(60);
  const sampleRate = recSampleRate;
  let total = 0;
  for (const ch of recChunks) total += ch.length;
  if (total < sampleRate * 0.2) {
    recChunks = [];
    recState.value = "idle";
    recMessage.value = "录音太短（不足 0.2 秒），未保存";
    return;
  }
  const merged = new Float32Array(total);
  let off = 0;
  for (const ch of recChunks) { merged.set(ch, off); off += ch.length; }
  recChunks = [];
  const pcm = resampleTo16k(merged, sampleRate);
  const wav = encodeWavBase64(pcm, 16000);
  try {
    const path = await invoke<string>("save_audio_wav", { dataUrl: wav });
    lastWavPath.value = path;
    recMessage.value = `录音已保存：${path}（${(pcm.length / 16000).toFixed(1)} 秒）`;
    const status = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
    whisperReady.value = status.ready; whisperMsg.value = status.message;
    if (!status.ready) {
      recMessage.value += `；${status.message}`;
      toast("录音已保存，但未配置 whisper.cpp，未转写");
      return;
    }
    recMessage.value += "；正在本地转写（whisper.cpp 子进程）…";
    const res = await invoke<TranscribeResult>("transcribe_audio", {
      whisperBin: whisperBin.value, model: whisperModel.value, audio: path, language: "zh",
    });
    segments.value = res.segments;
    transcript.value = res.transcript;
    recMessage.value = `转写完成：${res.segments.length} 段 · 模型 ${res.model.split(/[\\/]/).pop()}`;
    toast("本地转写完成");
  } catch (e) {
    recMessage.value = "转写失败：" + e;
    toast("转写失败");
  } finally {
    recState.value = "idle";
  }
}

// ===== 录屏讲解：屏幕视频 + 系统声 + 麦克风分轨 =====
const recVideoState = ref<"idle" | "recording">("idle");
const recVideoElapsed = ref(0);
const recVideoMsg = ref("");
const recVideoResult = ref<RecordingStop | null>(null);
let recVideoSession: RecordingStart | null = null;
let recVideoTimer: number | null = null;
let recVideoStartAt = 0;

let recMicStream: MediaStream | null = null;
let recMicCtx: AudioContext | null = null;
let recMicProc: ScriptProcessorNode | null = null;
let recMicSource: MediaStreamAudioSourceNode | null = null;
let recMicChunks: Float32Array[] = [];
let recMicRate = 44100;

function cleanupRecMic() {
  try { recMicProc?.disconnect(); } catch { /* ignore */ }
  try { recMicSource?.disconnect(); } catch { /* ignore */ }
  try { recMicStream?.getTracks().forEach((t) => t.stop()); } catch { /* ignore */ }
  try { recMicCtx?.close(); } catch { /* ignore */ }
  recMicProc = null; recMicSource = null; recMicStream = null; recMicCtx = null;
}
async function startRecMic(): Promise<boolean> {
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
    });
    recMicStream = stream;
    const AC: typeof AudioContext = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    recMicCtx = new AC();
    recMicRate = recMicCtx.sampleRate;
    recMicSource = recMicCtx.createMediaStreamSource(stream);
    recMicProc = recMicCtx.createScriptProcessor(4096, 1, 1);
    recMicChunks = [];
    (recMicProc as unknown as { onaudioprocess: (ev: { inputBuffer: AudioBuffer }) => void }).onaudioprocess = (ev) => {
      recMicChunks.push(new Float32Array(ev.inputBuffer.getChannelData(0)));
    };
    recMicSource.connect(recMicProc);
    const mute = recMicCtx.createGain();
    mute.gain.value = 0;
    recMicProc.connect(mute);
    mute.connect(recMicCtx.destination);
    return true;
  } catch (e) {
    cleanupRecMic();
    recVideoMsg.value = "麦克风不可用（视频/系统声继续录制）：" + e;
    return false;
  }
}
async function stopRecMicToWav(): Promise<string | null> {
  if (!recMicCtx) return null;
  const chunks = recMicChunks;
  const rate = recMicRate;
  recMicChunks = [];
  cleanupRecMic();
  if (!chunks.length) return null;
  let total = 0;
  for (const c of chunks) total += c.length;
  const pcm = new Float32Array(total);
  let off = 0;
  for (const c of chunks) { pcm.set(c, off); off += c.length; }
  const pcm16 = resampleTo16k(pcm, rate);
  return encodeWavBase64(pcm16, 16000);
}
async function startScreenRecording() {
  if (recVideoState.value === "recording") return;
  recVideoResult.value = null;
  resetSessionNotes();
  recVideoMsg.value = "正在准备录屏…";
  const micOk = await startRecMic();
  try {
    const win = getCurrentWindow();
    await win.hide();
    await new Promise((r) => setTimeout(r, 260));
    const st = await invoke<RecordingStart>("start_recording", { systemAudio: true, fps: 12 });
    recVideoSession = st;
    recVideoStartAt = Date.now();
    recVideoElapsed.value = 0;
    recVideoState.value = "recording";
    recVideoMsg.value = (micOk ? "麦克风录制中；" : "麦克风未开启；") + st.systemAudioMessage +
      " —— 停止：托盘右键「停止录屏」，或重新打开主窗口点「停止录屏」";
    if (recVideoTimer) clearInterval(recVideoTimer);
    recVideoTimer = window.setInterval(() => {
      recVideoElapsed.value = Math.floor((Date.now() - recVideoStartAt) / 1000);
    }, 500);
  } catch (e) {
    cleanupRecMic();
    recVideoState.value = "idle";
    recVideoMsg.value = "启动录屏失败：" + e;
    await showMainWindow();
  }
}
async function completeScreenRecording(res: RecordingStop, forceSession?: RecordingStart | null) {
  if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
  const session = forceSession || recVideoSession;
  recVideoState.value = "idle";
  let micPath: string | null = null;
  const wav = await stopRecMicToWav();
  if (wav && (res.dir || session)) {
    try {
      micPath = await invoke<string>("save_audio_wav_in", {
        dataUrl: wav,
        dir: res.dir || session?.dir,
        name: "mic.wav",
      });
    } catch (e) { recVideoMsg.value = "麦克风保存失败：" + e; }
  }
  recVideoResult.value = { ...res, micPath };
  recVideoMsg.value = res.message + (micPath ? "；麦克风已保存 mic.wav" : "；无麦克风音频");
  recVideoSession = null;
  // 进入标记/转写/导出阶段：读取本次会话已有标记
  notesExport.value = null;
  await loadSessionMarks(res.dir);
  await showMainWindow();
  toast(res.message + (micPath ? "（含麦克风轨）" : ""));
}
async function stopScreenRecording() {
  if (recVideoState.value !== "recording") return;
  recVideoMsg.value = "正在停止并封装视频…";
  try {
    const res = await invoke<RecordingStop>("stop_recording");
    await completeScreenRecording(res);
  } catch (e) {
    recVideoState.value = "idle";
    recVideoMsg.value = "停止录屏失败：" + e;
    cleanupRecMic();
  }
}

// ===== Q8/Q9/Q10：录屏标记列表、按标记分段转写、导出《录屏说明》 =====
const sessionDir = ref("");
const sessionMarks = ref<MarkItem[]>([]);
const markThumbs = ref<Record<string, string>>({});
const sessionAsr = ref<SessionTranscript | null>(null);
const sessionBusy = ref<"" | "marks" | "asr" | "export">("");
const sessionMsg = ref("");
const exportWithVideo = ref(true);
const notesExport = ref<NotesExport | null>(null);
const editingMarkId = ref("");
const editingMarkText = ref("");
let unlistenMark: (() => void) | null = null;
let unlistenTrayToast: (() => void) | null = null;

async function loadMarkThumbs(list: MarkItem[], reset = false) {
  const next: Record<string, string> = reset ? {} : { ...markThumbs.value };
  for (const m of list) {
    if (next[m.id]) continue;
    try {
      next[m.id] = await invoke<string>("read_image_base64", { path: m.thumbPath || m.fullPath });
    } catch { /* 单张缩略图失败不影响列表 */ }
  }
  markThumbs.value = next;
}
async function loadSessionMarks(dir?: string) {
  const d = dir || sessionDir.value;
  if (!d) return;
  sessionDir.value = d;
  try {
    const list = await invoke<MarkItem[]>("list_marks", { dir: d });
    sessionMarks.value = list;
    await loadMarkThumbs(list);
  } catch (e) {
    sessionMsg.value = "读取标记失败：" + e;
  }
}
function resetSessionNotes() {
  sessionDir.value = "";
  sessionMarks.value = [];
  markThumbs.value = {};
  sessionAsr.value = null;
  sessionMsg.value = "";
  notesExport.value = null;
  editingMarkId.value = "";
}
async function transcribeSessionNotes() {
  if (!sessionDir.value) { toast("先完成一次录屏"); return; }
  if (sessionBusy.value) return;
  if (asrEngine.value === "local" && (!whisperBin.value.trim() || !whisperModel.value.trim())) {
    toast("请先在「设置」里填写 whisper-cli.exe 与 ggml 模型路径，或把转写引擎切到腾讯云 ASR");
    return;
  }
  sessionBusy.value = "asr";
  editingMarkId.value = "";
  sessionMsg.value = asrEngine.value === "cloud"
    ? "正在用腾讯云 ASR 按标记分段识别（音频片段出网）…"
    : "正在本地转写并按标记切分（whisper.cpp 子进程，离线）…";
  try {
    const res = await invoke<SessionTranscript>("transcribe_session", {
      dir: sessionDir.value,
      whisperBin: whisperBin.value,
      model: whisperModel.value,
      language: "zh",
      engine: asrEngine.value,
    });
    sessionAsr.value = res;
    sessionMsg.value = res.message;
    await loadSessionMarks(sessionDir.value);
    toast("分段转写完成：" + res.message);
  } catch (e) {
    sessionMsg.value = "分段转写失败：" + e;
    toast("分段转写失败");
  } finally {
    sessionBusy.value = "";
  }
}
async function exportNotesNow() {
  if (!sessionDir.value) { toast("先完成一次录屏"); return; }
  if (sessionBusy.value) return;
  sessionBusy.value = "export";
  sessionMsg.value = "正在生成《录屏说明.md》…";
  try {
    const res = await invoke<NotesExport>("export_recording_notes", {
      dir: sessionDir.value,
      includeVideo: exportWithVideo.value,
    });
    notesExport.value = res;
    sessionMsg.value = res.message;
    toast("已导出《录屏说明》");
  } catch (e) {
    sessionMsg.value = "导出失败：" + e;
    toast("导出失败");
  } finally {
    sessionBusy.value = "";
  }
}
function startEditMark(m: MarkItem) {
  editingMarkId.value = m.id;
  editingMarkText.value = m.text;
}
async function saveEditMark(id: string) {
  try {
    sessionMarks.value = await invoke<MarkItem[]>("update_mark_text", {
      dir: sessionDir.value, id, text: editingMarkText.value,
    });
    editingMarkId.value = "";
    sessionMsg.value = "标记文字已保存";
  } catch (e) { toast("保存失败：" + e); }
}
async function mergeMark(id: string) {
  try {
    sessionMarks.value = await invoke<MarkItem[]>("merge_mark", { dir: sessionDir.value, id });
    await loadMarkThumbs(sessionMarks.value, true);
    toast("已并入上一条（本标记截图已删除）");
  } catch (e) { toast("合并失败：" + e); }
}
async function removeMark(id: string) {
  try {
    sessionMarks.value = await invoke<MarkItem[]>("delete_mark", { dir: sessionDir.value, id });
    toast("已删除该标记");
  } catch (e) { toast("删除失败：" + e); }
}
async function openNotesFolder() {
  if (!notesExport.value?.outputDir) return;
  try { const msg = await invoke<string>("open_folder", { path: notesExport.value.outputDir }); toast(msg); }
  catch (e) { toast("打开导出文件夹失败：" + e); }
}
async function copyMarkdown() {
  if (!notesExport.value?.markdown) return;
  try { await navigator.clipboard.writeText(notesExport.value.markdown); toast("Markdown 已复制到剪贴板"); }
  catch (e) { toast("复制失败：" + e); }
}

// ===== 延时截图 =====
const delayOpen = ref(false);
const delayBusy = ref(false);
const customDelaySec = ref(5);
async function runDelayShot(sec: number) {
  if (delayBusy.value) return;
  const s = Math.max(1, Math.min(60, Math.round(sec)));
  delayBusy.value = true;
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await invoke("open_countdown", { seconds: s });
    toast(`延时 ${s} 秒截图：倒计时结束后自动抓屏并入库`);
  } catch (e) {
    delayBusy.value = false;
    toast("启动延时截图失败：" + e);
    await showMainWindow();
  }
}
async function pickDelay(s: number) {
  delayOpen.value = false;
  const sec = Math.max(0, Math.min(60, Math.round(Number(s) || 0)));
  if (appSettings.value) {
    appSettings.value.capture.delaySec = sec;
    void saveAppSettings(true);
  }
  if (sec === 0) { await takeShot(); return; }
  await runDelayShot(sec);
}
/** 截屏后落盘 + 入库 + 加入批次（source/meta 记录来源，供历史库标签显示） */
async function completeShotFlow(img: HTMLImageElement, source: string, meta: Record<string, unknown> = {}): Promise<string> {
  try {
    const dataUrl = canvasDataUrl();
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    lastSavedPath.value = path;
    dirty.value = false;
    const saveHistoryOn = appSettings.value ? appSettings.value.capture.saveHistory : true;
    if (saveHistoryOn) {
      await invoke("save_asset", {
        path, thumb: path, width: img.naturalWidth, height: img.naturalHeight,
        source, meta: JSON.stringify(meta),
      });
      await invoke("add_batch_item", { path, width: img.naturalWidth, height: img.naturalHeight, kind: "image" }).catch(() => { /* ignore */ });
      await invoke("show_tray").catch(() => { /* ignore */ });
      await loadHistory();
    }
    return path;
  } catch (e) {
    toast("保存并入库失败：" + e);
    return "";
  }
}
async function onCountdownFire(secs: number) {
  delayBusy.value = true;
  try {
    await new Promise((r) => setTimeout(r, 140));
    const dataUrl = await invoke<string>("capture_full_base64", { monitor: currentMonitorArg() });
    const img = await loadImage(dataUrl);
    await showMainWindow();
    mode.value = "shot";
    await putImageToCanvas(img, "");
    await completeShotFlow(img, "delay", { delaySec: secs });
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    toast(`延时 ${secs}s 截图已进画布并入库（${img.naturalWidth}×${img.naturalHeight}）`);
  } catch (e) {
    toast("延时截图失败：" + e);
    await showMainWindow();
  } finally { delayBusy.value = false; }
}

// ===== 固定区域预设快截 =====
const regionPresets = computed<RegionPreset[]>(() => appSettings.value?.regionPresets || []);
const regionListOpen = ref(false);
async function grabRegionPreset(p: RegionPreset) {
  if (regionBusy.value) return;
  regionBusy.value = true;
  regionListOpen.value = false;
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await invoke<RegionCaptured>("capture_region_preset", { id: p.id });
    // 结果由 region-captured 事件送回（后端已隐藏自身窗口并抓取）
  } catch (e) {
    toast("固定区域截取失败：" + e);
    await showMainWindow();
  } finally { regionBusy.value = false; }
}
let regionHandling = false;
async function onRegionCaptured(r: RegionCaptured) {
  // 防重入：同一时刻只处理一个 region-captured，避免重复保存/入库
  if (regionHandling) return;
  regionHandling = true;
  try {
    const img = await loadImage(r.dataUrl);
    await showMainWindow();
    mode.value = "shot";
    await putImageToCanvas(img, "");
    await completeShotFlow(img, "region", { preset: r.name });
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    delayBusy.value = false;
    toast(`固定区域「${r.name}」已截取 ${r.width}×${r.height} 并入库`);
  } catch (e) {
    delayBusy.value = false;
    toast("接收固定区域截图失败：" + e);
  } finally {
    regionHandling = false;
  }
}

// ===== 覆盖层直接取字（OCR） =====
async function openOverlayOcr() {
  if (regionBusy.value) return;
  regionBusy.value = true;
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await new Promise((r) => setTimeout(r, 160));
    await invoke("open_overlay", { mode: "ocr" });
  } catch (e) {
    toast("打开取字框选失败：" + e);
    await showMainWindow();
  } finally { regionBusy.value = false; }
}
interface OcrResp { fullText?: string; blocks?: { text?: string }[]; engine?: string; note?: string }
const ocrResultSource = ref<{ dataUrl: string; width: number; height: number } | null>(null);
const ocrResultLines = ref<string[]>([]);
const ocrResultEngine = ref("");
const ocrResultNote = ref("");
const ocrResultBusy = ref(false);
const ocrResultSaving = ref(false);
function ocrResultText(): string {
  return ocrResultLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
}
async function runOcrOnCrop() {
  const src = ocrResultSource.value;
  if (!src || ocrResultBusy.value) return;
  ocrResultBusy.value = true;
  ocrResultLines.value = [];
  ocrResultEngine.value = "";
  ocrResultNote.value = "";
  try {
    const r = await invoke<OcrResp>("ocr_image_base64", { dataUrl: src.dataUrl, engine: appSettings.value?.ocr.engine || null });
    const raw = r.blocks && r.blocks.length ? r.blocks.map((b) => String(b?.text || "")) : String(r.fullText || "").split(/\r?\n/);
    const lines = raw.map((s) => s.trim()).filter(Boolean);
    ocrResultLines.value = lines.length ? lines : [""];
    ocrResultEngine.value = r.engine || "windows-ocr";
    ocrResultNote.value = r.note || "";
    if (!lines.length) toast("未识别到文字：可重试或到设置里切换 OCR 引擎");
  } catch (e) {
    ocrResultLines.value = [""];
    ocrResultNote.value = "识别失败：" + e;
    toast("OCR 识别失败：" + e);
  } finally { ocrResultBusy.value = false; }
}
async function onOverlayOcrCrop(p: { dataUrl: string; width: number; height: number }) {
  try {
    await showMainWindow();
    const img = await loadImage(p.dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, "");
    ocrResultSource.value = { dataUrl: p.dataUrl, width: p.width, height: p.height };
    ocrResultLines.value = [];
    ocrResultEngine.value = "";
    ocrResultNote.value = "";
    modal.value = "ocrResult";
    await runOcrOnCrop();
  } catch (e) { toast("接收取字选区失败：" + e); }
}
function copyOcrResult() { copyText(ocrResultText(), "识别文字已复制到剪贴板"); }
function applyOcrToCanvasText() {
  const t = ocrResultText();
  if (!t) { toast("没有可送入画布的文字"); return; }
  if (!baseCanvas) { toast("画布为空，请先取字"); return; }
  const st: TextStyle = { ...textStyle.value };
  const before = clone(objects.value);
  const m = measureText(t, st);
  const obj: EditorObj = {
    id: newObjId(), kind: "text", text: t, style: { ...st }, color: st.color, width: Number(lineWidth.value),
    x: Math.max(8, Math.round((baseCanvas.width - m.w) / 2)), y: 16, w: m.w, h: m.h,
  };
  objects.value.push(obj);
  selectedId.value = obj.id;
  commitObjects(before);
  addNote(`取字：${t.split("\n")[0].slice(0, 24)}`);
  closeModal();
  tool.value = "cursor"; toolName.value = "选择";
  redraw();
  toast("识别文字已作为文字对象送入画布（可拖动/改样式）");
}
async function saveOcrCropToHistory() {
  const src = ocrResultSource.value;
  if (!src || ocrResultSaving.value) return;
  ocrResultSaving.value = true;
  try {
    const img = await loadImage(src.dataUrl);
    const path = await completeShotFlow(img, "ocr", { engine: ocrResultEngine.value || "local", chars: ocrResultText().length });
    if (path) toast("取字截图已保存并入库：" + path);
  } catch (e) { toast("保存失败：" + e); }
  finally { ocrResultSaving.value = false; }
}

// ===== GIF 截图 =====
const gifEnv = ref<GifEnv | null>(null);
const gifEnvBusy = ref(false);
const gifParams = ref<{ durationSec: number; fps: number; width: number; scope: "full" | "region"; presetId: string }>({
  durationSec: 5, fps: 10, width: 720, scope: "full", presetId: "",
});
const gifBusy = ref(false);
const gifResult = ref<GifResult | null>(null);
const gifError = ref("");
async function checkGifEnv() {
  if (gifEnvBusy.value) return;
  gifEnvBusy.value = true;
  try {
    gifEnv.value = await invoke<GifEnv>("check_gif_env");
  } catch (e) {
    gifEnv.value = { ffmpegOk: false, ffmpegPath: "", message: "检测 ffmpeg 失败：" + e };
  } finally { gifEnvBusy.value = false; }
}
function gifWidthOptions() { return [{ v: 0, label: "原始宽度" }, { v: 720, label: "720 px" }, { v: 540, label: "540 px" }, { v: 480, label: "480 px" }]; }
async function startGifRecord() {
  if (gifBusy.value) return;
  const g = gifParams.value;
  const dur = Math.max(1, Math.min(15, Math.round(Number(g.durationSec) || 5)));
  const fps = Math.max(5, Math.min(20, Math.round(Number(g.fps) || 10)));
  const width = g.width === 0 ? 0 : Math.max(160, Math.min(3840, Math.round(Number(g.width) || 720)));
  if (g.width !== 0 && width !== g.width) { gifError.value = "GIF 宽度需为 0（原始）或 160–3840"; toast(gifError.value); return; }
  let region: number[] | null = null;
  if (g.scope === "region") {
    const p = regionPresets.value.find((x) => x.id === g.presetId) || regionPresets.value[0];
    if (!p) { gifError.value = "没有固定区域预设：请先到设置里添加，或改为全屏录制"; toast(gifError.value); return; }
    if (p.monitor !== 0) { gifError.value = "GIF 固定区域目前仅支持主屏（显示器 0）的预设"; toast(gifError.value); return; }
    region = [p.x1, p.y1, p.x2 - p.x1, p.y2 - p.y1];
  }
  gifBusy.value = true; gifResult.value = null; gifError.value = "";
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await new Promise((r) => setTimeout(r, 200));
    const res = await invoke<GifResult>("start_gif_recording", {
      params: { durationSec: dur, fps, width, region },
    });
    gifResult.value = res;
    await showMainWindow();
    toast(`GIF 录制完成：${res.width}×${res.height} · ${(res.bytes / 1024).toFixed(1)} KB · ${res.fps}fps ${res.durationSec}s`);
  } catch (e) {
    gifError.value = String(e);
    toast("GIF 录制失败：" + e);
    await showMainWindow();
  } finally { gifBusy.value = false; }
}
async function saveGifToHistory() {
  const r = gifResult.value;
  if (!r) return;
  try {
    await invoke("save_asset", {
      path: r.path, thumb: r.path, width: r.width, height: r.height,
      source: "gif", meta: JSON.stringify({ fps: r.fps, durationSec: r.durationSec, bytes: r.bytes }),
    });
    await invoke("add_batch_item", { path: r.path, width: r.width, height: r.height, kind: "image" }).catch(() => { /* ignore */ });
    await loadHistory();
    toast("GIF 已入库并加入批次托盘");
  } catch (e) { toast("GIF 入库失败：" + e); }
}

// ===== 界面辅助（贴纸选择 / 颜色输入 / 长图快捷） =====
const SET_TABS: { id: SetTab; name: string }[] = [
  { id: "general", name: "常规" },
  { id: "capture", name: "截屏" },
  { id: "annot", name: "标注与贴纸" },
  { id: "ocr", name: "OCR 与翻译" },
  { id: "voice", name: "转写" },
  { id: "region", name: "固定区域" },
  { id: "gif", name: "GIF" },
];
function onPickSticker(s: StickerChoice) { currentSticker.value = s; }
const selectedIsText = computed(() => !!selectedId.value && objects.value.some((o) => o.id === selectedId.value && o.kind === "text"));
function hexColor(c: string): string {
  if (/^#[0-9a-fA-F]{6}$/.test(c)) return c;
  if (/^#[0-9a-fA-F]{3}$/.test(c)) return "#" + c[1] + c[1] + c[2] + c[2] + c[3] + c[3];
  return "#000000";
}
function setStrokeColor(e: Event) { textStyle.value.strokeColor = (e.target as HTMLInputElement).value; touchTextStyle(); }
function setShadowColor(e: Event) { textStyle.value.shadowColor = (e.target as HTMLInputElement).value; touchTextStyle(); }

// ===== 设置中心 =====
const appPaths = ref<AppPaths | null>(null);
const autostartOn = ref(false);
type SetTab = "general" | "capture" | "annot" | "ocr" | "voice" | "region" | "gif";
const setTab = ref<SetTab>("general");
const actionHotkeys = ref<ActionHotkeyInfo[]>([]);
const hotkeyTarget = ref("overlay");
async function showTrayPanel() {
  try {
    const msg = await invoke<string>("show_tray");
    toast(msg);
  } catch (e) { toast("打开托盘失败：" + e); }
}
async function loadHotkeyInfo() {
  try {
    const info = await invoke<HotkeyInfo>("get_hotkey_info");
    hotkeyInfo.value = info;
    hotkeyReady.value = info.registered;
  } catch { /* ignore */ }
}
async function loadSettings() {
  try {
    const s = await invoke<AppSettings>("get_settings");
    appSettings.value = s;
    if (s.textStyle) textStyle.value = { ...DEFAULT_TEXT_STYLE, ...s.textStyle };
    if (s.gif) gifParams.value = { ...gifParams.value, durationSec: s.gif.durationSec, fps: s.gif.fps, width: s.gif.width };
    if (s.regionPresets && s.regionPresets.length && !gifParams.value.presetId) gifParams.value.presetId = s.regionPresets[0].id;
  } catch (e) { toast("读取设置失败：" + e); }
}
async function refreshActionStatus() {
  try { actionHotkeys.value = await invoke<ActionHotkeyInfo[]>("get_action_hotkeys"); } catch { /* ignore */ }
  await loadHotkeyInfo();
}
function actionHotkeyLabel(action: string): string {
  if (action === "overlay") return "框选截屏";
  if (action === "delayShot") return "延时截图";
  if (action === "directOcr") return "直接取字";
  if (action.startsWith("region:")) {
    const p = regionPresets.value.find((x) => x.id === action.slice("region:".length));
    return "固定区域·" + (p?.name || action);
  }
  return action;
}
function actionHotkeyInfo(action: string): ActionHotkeyInfo | null {
  return actionHotkeys.value.find((x) => x.action === action) || null;
}
function actionHotkeyText(action: string): string {
  const a = actionHotkeyInfo(action);
  if (a) return a.hotkey || "未设置";
  if (action === "overlay") return hotkeyInfo.value.hotkey || "Alt+A";
  if (action === "delayShot") return appSettings.value?.shortcuts.delayShot || "未设置";
  if (action === "directOcr") return appSettings.value?.shortcuts.directOcr || "未设置";
  if (action.startsWith("region:")) return regionPresets.value.find((x) => x.id === action.slice("region:".length))?.hotkey || "未设置";
  return "未设置";
}
function startHotkeyRecord(action = "overlay") {
  hotkeyTarget.value = action;
  hotkeyRecording.value = true;
  toast(`请为「${actionHotkeyLabel(action)}」按下新组合键（需带 Ctrl/Alt/Shift/Win，Esc 取消）`);
}
async function applyHotkey(combo: string) {
  const action = hotkeyTarget.value || "overlay";
  try {
    // 固定区域热键按预设 id 绑定：先把当前（可能是刚添加/改过坐标的）预设保存落库，
    // 否则后端找不到该预设，且随后的 loadSettings 会冲掉未保存的编辑。
    if (action.startsWith("region:")) {
      const ok = await saveAppSettings(true);
      if (!ok) return;
    }
    const list = await invoke<ActionHotkeyInfo[]>("set_action_hotkey", { action, hotkey: combo });
    actionHotkeys.value = list;
    await loadSettings();
    await loadHotkeyInfo();
    const a = list.find((x) => x.action === action);
    toast(`热键已更新：${actionHotkeyLabel(action)} = ${a?.hotkey || combo}${a && !a.registered ? "（注册失败，可能被占用）" : ""}`);
  } catch (e) {
    toast(String(e));
    await refreshActionStatus();
    await loadSettings();
  }
}
async function saveAppSettings(silent = false): Promise<boolean> {
  if (!appSettings.value) return false;
  const patch = { ...appSettings.value, textStyle: { ...textStyle.value } };
  try {
    const s = await invoke<AppSettings>("set_settings", { patch });
    appSettings.value = s;
    textStyle.value = { ...DEFAULT_TEXT_STYLE, ...s.textStyle };
    gifParams.value = { ...gifParams.value, durationSec: s.gif.durationSec, fps: s.gif.fps, width: s.gif.width };
    await refreshActionStatus();
    if (!silent) toast("设置已保存并生效");
    return true;
  } catch (e) {
    toast("设置保存失败：" + e);
    await loadSettings();
    return false;
  }
}
function newPreset() {
  if (!appSettings.value) return;
  const mon = monitors.value[0];
  const w = mon?.width || 1920, h = mon?.height || 1080;
  const sw = Math.max(80, Math.round(w / 3)), sh = Math.max(80, Math.round(h / 3));
  const x1 = Math.round(w / 6), y1 = Math.round(h / 6);
  appSettings.value.regionPresets.push({
    id: `rp_${Date.now().toString(36)}`,
    name: `区域 ${appSettings.value.regionPresets.length + 1}`,
    monitor: 0, x1, y1, x2: x1 + sw, y2: y1 + sh, hotkey: "",
  });
  toast("已添加固定区域预设（可改名称/坐标/热键，保存后生效）");
}
function removePreset(i: number) {
  if (!appSettings.value) return;
  const p = appSettings.value.regionPresets[i];
  if (!window.confirm(`删除固定区域「${p.name || "未命名"}」？`)) return;
  appSettings.value.regionPresets.splice(i, 1);
  toast("已移除预设（保存设置后生效）");
}
async function clearRegionHotkey(p: RegionPreset) {
  const ok = await saveAppSettings(true);
  if (!ok) return;
  try {
    actionHotkeys.value = await invoke<ActionHotkeyInfo[]>("set_action_hotkey", { action: "region:" + p.id, hotkey: "" });
    await loadSettings();
    await loadHotkeyInfo();
    toast(`已清除固定区域「${p.name}」热键`);
  } catch (e) { toast(String(e)); }
}
async function testPreset(p: RegionPreset) {
  if (!appSettings.value) return;
  const ok = await saveAppSettings(true);
  if (!ok) return;
  const saved = regionPresets.value.find((x) => x.id === p.id) || p;
  await grabRegionPreset(saved);
}
function openSettings() {
  modal.value = "set";
  setTab.value = "general";
  void loadSettings();
  void refreshActionStatus();
  void loadAsrConfig();
  invoke<boolean>("get_autostart").then((v) => (autostartOn.value = v)).catch(() => { /* ignore */ });
  checkWhisper(true);
  void checkGifEnv();
}
async function saveSettings() {
  saveWhisperPaths();
  void saveAsrConfig();
  const ok = await saveAppSettings(true);
  if (ok) { toast("设置已保存并生效"); closeModal(); }
}
async function setAutostart(want: boolean) {
  try {
    const msg = await invoke<string>("set_autostart", { enabled: want });
    autostartOn.value = await invoke<boolean>("get_autostart");
    toast(msg);
  } catch (err) {
    autostartOn.value = await invoke<boolean>("get_autostart").catch(() => false);
    toast("设置开机自启失败：" + err);
  }
}

// ===== 键盘快捷键（应用内） =====
function onKeydown(e: KeyboardEvent) {
  if (hotkeyRecording.value) {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") { hotkeyRecording.value = false; toast("已取消修改热键"); return; }
    if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
    const mods: string[] = [];
    if (e.ctrlKey) mods.push("Ctrl");
    if (e.altKey) mods.push("Alt");
    if (e.shiftKey) mods.push("Shift");
    if (e.metaKey) mods.push("Win");
    let key = e.key.toUpperCase();
    const isF = /^F([1-9]|1[0-2])$/.test(key);
    if (!isF && !/^[A-Z0-9]$/.test(key)) { toast("仅支持字母、数字、F1–F12"); return; }
    if (!mods.length && !isF) { toast("请加上 Ctrl / Alt / Shift / Win 修饰键"); return; }
    hotkeyRecording.value = false;
    void applyHotkey([...mods, key].join("+"));
    return;
  }
  const t = e.target as HTMLElement | null;
  const typing = !!t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA");
  if (typing) {
    if (e.key === "Escape") closeModal();
    return;
  }
  if (delayOpen.value && e.key === "Escape") { delayOpen.value = false; return; }
  if (modal.value) {
    if (e.key === "Escape") closeModal();
    return;
  }
  if (mode.value === "long" && longResult.value) {
    if (longCropMode.value) {
      if (e.key === "Escape") { e.preventDefault(); cancelLongCrop(); }
      return;
    }
    const vertical = longDir.value === "vertical";
    if ((vertical && e.key === "ArrowUp") || (!vertical && e.key === "ArrowLeft")) { e.preventDefault(); nudgeSeam(e.shiftKey ? 10 : 1); return; }
    if ((vertical && e.key === "ArrowDown") || (!vertical && e.key === "ArrowRight")) { e.preventDefault(); nudgeSeam(e.shiftKey ? -10 : -1); return; }
    if (e.key === "[") { e.preventDefault(); selectSeam(-1); return; }
    if (e.key === "]") { e.preventDefault(); selectSeam(1); return; }
    if (e.key === "+" || e.key === "=") { e.preventDefault(); zoomStep(1); return; }
    if (e.key === "-" || e.key === "_") { e.preventDefault(); zoomStep(-1); return; }
    if (e.key === "0") { e.preventDefault(); longZoom.value = 0; return; }
  }
  // 主画布缩放：+ / - 缩放，0 适应窗口，1 原始 100%
  if (mode.value === "shot" && hasShot.value) {
    if (e.key === "+" || e.key === "=") { e.preventDefault(); shotZoomStep(1); return; }
    if (e.key === "-" || e.key === "_") { e.preventDefault(); shotZoomStep(-1); return; }
    if (e.key === "0") { e.preventDefault(); shotZoomFit(); return; }
    if (e.key === "1") { e.preventDefault(); shotZoomSet(1); return; }
  }
  // 主画布：选中对象后 Delete 删除 / 方向键微移（Shift 10px）
  if (mode.value === "shot" && hasShot.value && selectedId.value && tool.value === "cursor") {
    if (e.key === "Delete" || e.key === "Backspace") { e.preventDefault(); deleteSelectedObj(); return; }
    const step = e.shiftKey ? 10 : 1;
    let dx = 0, dy = 0;
    if (e.key === "ArrowLeft") dx = -step;
    else if (e.key === "ArrowRight") dx = step;
    else if (e.key === "ArrowUp") dy = -step;
    else if (e.key === "ArrowDown") dy = step;
    if (dx || dy) {
      e.preventDefault();
      const sel = objects.value.find((o) => o.id === selectedId.value);
      if (sel) {
        const before = clone(objects.value);
        sel.x += dx; sel.y += dy;
        if (sel.points) sel.points = sel.points.map((pt) => ({ x: pt.x + dx, y: pt.y + dy }));
        commitObjects(before);
        redraw();
      }
      return;
    }
  }
  const ctrl = e.ctrlKey || e.metaKey;
  const k = e.key.toLowerCase();
  if (ctrl && k === "z") { e.preventDefault(); if (e.shiftKey) redo(); else undo(); }
  else if (ctrl && k === "y") { e.preventDefault(); redo(); }
  else if (ctrl && k === "c") { if (hasShot.value && mode.value === "shot") { e.preventDefault(); copyShot(); } }
  else if (ctrl && k === "s") { e.preventDefault(); saveShot(); }
  else if (e.altKey && k === "a") { e.preventDefault(); if (mode.value === "shot") takeShot(); }
  else if (e.key === "Escape") {
    if (mode.value === "shot" && selectedId.value && tool.value === "cursor") { selectedId.value = null; redraw(); }
    else if (mode.value === "shot") pickTool("cursor", "选择");
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  window.addEventListener("mouseup", onWinUp);
  window.addEventListener("mousemove", onShotPanMove);
  window.addEventListener("resize", onWinResize);
  if (typeof ResizeObserver !== "undefined" && shotViewRef.value) {
    shotRO = new ResizeObserver(() => { shotViewW.value = shotViewRef.value?.clientWidth || 0; });
    shotRO.observe(shotViewRef.value);
  }
  onWinResize();
  // 恢复 100% 缩放；若 WebView 渲染宽度与窗口物理宽度不一致（高 DPI 环境），按比例用 CSS zoom 适配
  getCurrentWebview().setZoom(1).catch(() => { /* ignore */ });
  try {
    monitors.value = await invoke<MonitorInfo[]>("list_monitors");
    monitorText.value = `已检测 ${monitors.value.length} 个显示器${monitors.value[0] ? ` · 主屏 ${monitors.value[0].width}×${monitors.value[0].height}` : ""}`;
  } catch (e) { monitorText.value = `显示器检测失败：${e}`; }
  try { appPaths.value = await invoke<AppPaths>("get_app_paths"); } catch { /* ignore */ }
  try { await invoke("clean_orphans"); } catch { /* ignore */ }
  await loadSettings();
  void checkGifEnv();
  await loadHistory();
  checkWhisper(true);
  invoke<boolean>("get_autostart").then((v) => (autostartOn.value = v)).catch(() => { /* ignore */ });
  // 全局热键：触发后直接打开冻结画面选区层（main 已由后端隐藏）
  try {
    unlistenHotkey = await listen("global-hotkey-shot", async () => {
      await startOverlayShot();
    });
  } catch { /* ignore */ }
  // 覆盖层确认选区后回传裁剪结果 → 进入画布
  try {
    unlistenCrop = await listen<{ dataUrl: string; width: number; height: number }>("overlay-cropped", async (ev) => {
      try {
        const img = await loadImage(ev.payload.dataUrl);
        await showMainWindow();
        mode.value = "shot";
        await putImageToCanvas(img, "");
        toast(`已截取选区 ${ev.payload.width}×${ev.payload.height}，可继续标注，Ctrl+S 保存并入库`);
      } catch (e) { toast("接收选区失败：" + e); }
    });
  } catch { /* ignore */ }
  // 快捷工具条「长截图 / 历史库」：主窗回来并切到对应页面
  try {
    unlistenOverlayAction = await listen<{ action: string }>("overlay-action", async (ev) => {
      await showMainWindow();
      if (ev.payload.action === "long") {
        mode.value = "long";
        toast("已切到长截图，点「开始自动滚动截屏」继续");
      } else if (ev.payload.action === "history") {
        mode.value = "history";
        await loadHistory();
        toast("已打开历史库");
      }
    });
  } catch { /* ignore */ }
  // 快捷工具条「保存」：已写入历史与批次，主窗回来刷新列表
  try {
    unlistenOverlaySaved = await listen<{ path: string; width: number; height: number }>("overlay-saved", async (ev) => {
      await showMainWindow();
      lastSavedPath.value = ev.payload.path;
      await loadHistory();
      toast(`已保存并入库（${ev.payload.width}×${ev.payload.height}）：${ev.payload.path}`);
    });
  } catch { /* ignore */ }
  // 托盘菜单停止录屏 / 停止失败
  try {
    unlistenRecStop = await listen<RecordingStop>("recording-stopped", async (ev) => {
      if (recVideoState.value === "recording") await completeScreenRecording(ev.payload);
    });
    unlistenRecErr = await listen<string>("recording-stop-error", (ev) => {
      recVideoMsg.value = "停止录屏失败：" + ev.payload;
    });
  } catch { /* ignore */ }
  // 托盘菜单「打标记（录制中）」→ 后端广播 mark-added / tray-toast
  try {
    unlistenMark = await listen<MarkItem>("mark-added", async (ev) => {
      const m = ev.payload;
      const d = recVideoResult.value?.dir || recVideoSession?.dir || sessionDir.value;
      recVideoMsg.value = `已打标记 #${m.index}（${m.timeSec.toFixed(1)}s）`;
      if (d) await loadSessionMarks(d);
      toast(`已打标记 #${m.index}（${m.timeSec.toFixed(1)}s）`);
    });
    unlistenTrayToast = await listen<string>("tray-toast", (ev) => { toast(ev.payload); });
  } catch { /* ignore */ }
  try {
    const env = await invoke<RecordingEnv>("check_recording_env", { ffmpegPath: null });
    if (!recVideoMsg.value) recVideoMsg.value = env.message;
  } catch { /* ignore */ }
  // 延时截图：倒计时结束 → 抓屏进画布并入库
  try {
    unlistenCountdownFire = await listen<number>("countdown-fire", (ev) => {
      void onCountdownFire(Number(ev.payload) || 1);
    });
    unlistenCountdownCancel = await listen("countdown-cancelled", () => {
      delayBusy.value = false;
      toast("已取消延时截图");
    });
  } catch { /* ignore */ }
  // 固定区域快捷截取结果
  try {
    unlistenRegionCaptured = await listen<RegionCaptured>("region-captured", (ev) => {
      void onRegionCaptured(ev.payload);
    });
  } catch { /* ignore */ }
  // 覆盖层取字选区 → OCR 面板
  try {
    unlistenOverlayOcr = await listen<{ dataUrl: string; width: number; height: number }>("overlay-ocr-crop", (ev) => {
      void onOverlayOcrCrop(ev.payload);
    });
  } catch { /* ignore */ }
  // 多热键：延时截图 / 直接取字（固定区域走 region-captured）
  try {
    unlistenHotkeyAction = await listen<GlobalHotkeyAction>("global-hotkey-action", (ev) => {
      const p = ev.payload;
      if (p.action === "delayShot") void runDelayShot(Math.max(1, appSettings.value?.capture.delaySec ?? 3));
      else if (p.action === "directOcr") void openOverlayOcr();
    });
  } catch { /* ignore */ }
  await refreshActionStatus();
});
onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  window.removeEventListener("mouseup", onWinUp);
  window.removeEventListener("mousemove", onShotPanMove);
  window.removeEventListener("resize", onWinResize);
  if (shotRO) { shotRO.disconnect(); shotRO = null; }
  if (unlistenHotkey) { try { unlistenHotkey(); } catch { /* ignore */ } }
  if (unlistenCrop) { try { unlistenCrop(); } catch { /* ignore */ } }
  if (unlistenOverlayAction) { try { unlistenOverlayAction(); } catch { /* ignore */ } }
  if (unlistenOverlaySaved) { try { unlistenOverlaySaved(); } catch { /* ignore */ } }
  if (unlistenRecStop) { try { unlistenRecStop(); } catch { /* ignore */ } }
  if (unlistenRecErr) { try { unlistenRecErr(); } catch { /* ignore */ } }
  if (unlistenMark) { try { unlistenMark(); } catch { /* ignore */ } }
  if (unlistenTrayToast) { try { unlistenTrayToast(); } catch { /* ignore */ } }
  if (unlistenCountdownFire) { try { unlistenCountdownFire(); } catch { /* ignore */ } }
  if (unlistenCountdownCancel) { try { unlistenCountdownCancel(); } catch { /* ignore */ } }
  if (unlistenRegionCaptured) { try { unlistenRegionCaptured(); } catch { /* ignore */ } }
  if (unlistenOverlayOcr) { try { unlistenOverlayOcr(); } catch { /* ignore */ } }
  if (unlistenHotkeyAction) { try { unlistenHotkeyAction(); } catch { /* ignore */ } }
  if (longNudgeTimer) { clearTimeout(longNudgeTimer); longNudgeTimer = null; }
  window.removeEventListener("mousemove", onLongPanMove);
  window.removeEventListener("mouseup", onLongPanUp);
  window.removeEventListener("mousemove", onLongCropMove);
  window.removeEventListener("mouseup", onLongCropUp);
  cleanupAudio();
});

const engineLabel = computed(() => (asrEngine.value === "cloud" ? "腾讯云 ASR · 音频片段出网" : "本地 whisper.cpp · 离线"));
const transcriptItems = computed(() => {
  const out: { label: string; meta: string; text: string }[] = [];
  if (mediaResult.value?.text) {
    out.push({
      label: "视频 / 音频",
      meta: `${mediaResult.value.engine === "cloud" ? "腾讯云 ASR" : "本地 whisper"} · ${mediaResult.value.durationSec.toFixed(1)}s · ${mediaResult.value.chunks} 段`,
      text: mediaResult.value.text,
    });
  }
  if (sessionAsr.value?.intro) out.push({ label: "录屏 · 开场", meta: "按标记分段", text: sessionAsr.value.intro });
  if (sessionAsr.value?.transcript) out.push({ label: "录屏 · 口述", meta: "按标记分段", text: sessionAsr.value.transcript });
  if (transcript.value) out.push({ label: "麦克风录音", meta: `${segments.value.length} 段`, text: transcript.value });
  return out;
});
function copyAllTranscripts() {
  const text = transcriptItems.value.map((t) => `【${t.label}】\n${t.text}`).join("\n\n");
  if (!text) { toast("还没有可复制的转写文字"); return; }
  copyText(text, "转写全文已复制到剪贴板");
}
</script>

<template>
  <div class="app">
    <!-- ================= 侧边栏（毛玻璃） ================= -->
    <aside class="side">
      <div class="brand">
        <span class="brand-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.2"/></svg>
        </span>
        <span class="brand-name">截屏标注</span>
      </div>

      <nav class="nav" aria-label="主导航">
        <button class="nav-item" :class="{ on: mode === 'shot' }" :aria-current="mode === 'shot' ? 'page' : undefined" @click="setMode('shot')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.2"/></svg>
          <span>截屏批注</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'long' }" :aria-current="mode === 'long' ? 'page' : undefined" @click="setMode('long')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="3" width="12" height="18" rx="2"/><path d="M9 8h6M9 12h6M9 16h4"/></svg>
          <span>长截图</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'voice' }" :aria-current="mode === 'voice' ? 'page' : undefined" @click="setMode('voice')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3"/></svg>
          <span>录音转写</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'history' }" :aria-current="mode === 'history' ? 'page' : undefined" @click="setMode('history')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6.5A2.5 2.5 0 0 1 6.5 4H9l1.5 2H18a2 2 0 0 1 2 2v9.5a2 2 0 0 1-2 2H6.5A2.5 2.5 0 0 1 4 17z"/></svg>
          <span>历史库</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'gif' }" :aria-current="mode === 'gif' ? 'page' : undefined" @click="setMode('gif')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="5.5" width="17" height="13" rx="2.5"/><path d="M8 10h3M8 14h2M13.5 10h3v4h-3z"/></svg>
          <span>GIF 截图</span>
        </button>
      </nav>

      <div class="nav-sep"></div>
      <button class="nav-item sub" title="显示 / 聚焦浮动批次托盘" @click="showTrayPanel">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h16v11H4zM8 19h8M9 9h6M9 12h4"/></svg>
        <span>批次托盘</span>
      </button>

      <div class="side-foot">
        <div class="side-stat"><span class="side-dot"></span>本机保存 {{ historyCount }} 张</div>
      </div>
    </aside>

    <!-- ================= 主区 ================= -->
    <div class="main">
      <div class="scroll">
        <!-- 顶栏：液态玻璃 -->
        <header class="topbar">
          <div class="top-note">
            <span class="top-dot" :class="{ cloud: asrEngine === 'cloud' }" aria-hidden="true"></span>
            <span>{{ asrEngine === 'cloud' ? '腾讯云 ASR 引擎' : '本地离线' }}</span>
            <span class="top-sep" aria-hidden="true"></span>
            <span class="top-muted wide">{{ monitorText }}</span>
            <span class="top-sep wide" aria-hidden="true"></span>
            <span class="top-muted">已保存 {{ historyCount }} 张</span>
          </div>
          <div class="top-right">
            <span class="hotkey" :title="hotkeyInfo.registered ? '全局热键已注册' : '全局热键未注册（窗口内仍可用）'">
              <span class="kbd">{{ hotkeyInfo.hotkey }}</span>框选截屏
            </span>
            <button class="icon-btn" aria-label="设置" aria-haspopup="dialog" title="设置" @click="openSettings">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
            </button>
            <span class="top-sep" aria-hidden="true"></span>
            <button class="icon-btn win-btn" aria-label="最小化" title="最小化" @click="minimizeWindow">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 12h12"/></svg>
            </button>
            <button class="icon-btn win-btn" aria-label="最大化" title="最大化 / 还原" @click="toggleMaximize">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><rect x="6" y="6" width="12" height="12" rx="1.5"/></svg>
            </button>
            <button class="icon-btn win-btn close" aria-label="隐藏到托盘" title="隐藏到托盘" @click="closeWindow">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M7 7l10 10M17 7L7 17"/></svg>
            </button>
          </div>
        </header>

        <!-- ========== 视图 1：截屏批注 ========== -->
        <section v-show="mode === 'shot'" class="view" :class="{ on: mode === 'shot' }" aria-label="截屏批注">
          <div class="page-head">
            <div>
              <h1>截屏批注</h1>
              <p class="page-sub">框选后可在选区下方用快捷工具直接标注（形状/文字/马赛克/识别/翻译），点「完成」或按 Enter 进画布继续编辑。</p>
            </div>
            <div class="head-actions">
              <button class="btn" title="截取当前主屏直接进画布" @click="takeShot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="5" width="17" height="12" rx="2"/><path d="M8 20h8"/></svg>
                截取整屏
              </button>
              <div class="dropdown">
                <button class="btn" :disabled="delayBusy" title="延时截图：倒计时结束后自动抓屏并入库" @click="delayOpen = !delayOpen">{{ delayBusy ? '延时截屏中…' : '延时截图 ▾' }}</button>
                <div v-if="delayOpen" class="dropdown-menu">
                  <button
                    v-for="s in [0, 3, 5, 10]"
                    :key="s"
                    class="dropdown-item"
                    :class="{ on: (appSettings?.capture.delaySec ?? 3) === s }"
                    @click="pickDelay(s)"
                  >{{ s === 0 ? '不延时（立即截取整屏）' : `延时 ${s} 秒` }}</button>
                  <div class="dropdown-custom">
                    <input type="number" min="1" max="60" v-model.number="customDelaySec" aria-label="自定义延时秒数" /> 秒
                    <button class="btn sm p" @click="pickDelay(customDelaySec)">按此延时</button>
                  </div>
                </div>
              </div>
              <div class="dropdown">
                <button class="btn" :disabled="regionBusy || !regionPresets.length" :title="regionPresets.length ? '一键截取固定区域（全局热键也可触发）' : '先在设置 → 固定区域里添加预设'" @click="regionListOpen = !regionListOpen">固定区域 ▾</button>
                <div v-if="regionListOpen" class="dropdown-menu">
                  <button v-for="(p, i) in regionPresets" :key="p.id" class="dropdown-item col" @click="grabRegionPreset(p)">
                    <b>{{ p.name || ('区域 ' + (i + 1)) }}</b>
                    <em>{{ p.x1 }},{{ p.y1 }} → {{ p.x2 }},{{ p.y2 }} · 显示器 {{ p.monitor + 1 }}{{ p.hotkey ? ' · ' + p.hotkey : '' }}</em>
                  </button>
                  <div class="dropdown-custom"><button class="btn sm" @click="regionListOpen = false; openSettings()">管理固定区域…</button></div>
                </div>
              </div>
              <button class="btn" :disabled="regionBusy" title="框选取字：框选后直接识别文字，可复制或送入画布" @click="openOverlayOcr">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6"/></svg>
                取字识别
              </button>
              <button class="liquid" :disabled="regionBusy" :title="'打开冻结画面拖动框选区域（全局热键 ' + hotkeyInfo.hotkey + '）'" @click="startRegionShot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/></svg>
                框选截屏
              </button>
            </div>
          </div>

          <div class="grid">
            <!-- 画布卡 -->
            <section class="card">
              <div class="card-head">
                <h2>画布</h2>
                <span class="card-meta">{{ hasShot ? (canvasRef?.width || 0) + ' × ' + (canvasRef?.height || 0) + ' · PNG' : '等待截屏' }}</span>
                <span class="spacer"></span>
                <button class="icon-btn" title="撤销 Ctrl+Z" aria-label="撤销" :disabled="undoCount === 0" @click="undo">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3"/></svg>
                </button>
                <button class="icon-btn" title="重做 Ctrl+Y" aria-label="重做" :disabled="redoCount === 0" @click="redo">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3"/></svg>
                </button>
              </div>

              <!-- 工具栏：卡片内保持安静平板（无玻璃） -->
              <div class="toolbar" role="toolbar" aria-label="标注工具">
                <div class="tool-group">
                  <button
                    v-for="t in TOOLS"
                    :key="t.id"
                    class="tool"
                    :class="{ on: tool === t.id }"
                    :title="toolTipFor(t.id)"
                    :aria-label="t.name"
                    :aria-pressed="tool === t.id"
                    @click="pickTool(t.id, t.name)"
                  >
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path :d="t.svg"/></svg>
                  </button>
                </div>

                <span class="spacer"></span>

                <div class="swatches" role="group" aria-label="颜色">
                  <button
                    v-for="(c, i) in COLORS"
                    :key="c"
                    class="swatch"
                    :class="{ on: colorIdx === i }"
                    :style="{ background: c }"
                    :title="'颜色：' + COLOR_NAMES[i]"
                    :aria-label="'颜色：' + COLOR_NAMES[i]"
                    @click="pickColor(i)"
                  ></button>
                </div>

                <div class="width-ctl">
                  线宽
                  <input class="range" type="range" min="1" max="12" v-model.number="lineWidth" aria-label="线宽" />
                  <b>{{ lineWidth }}</b> px
                </div>
              </div>

              <!-- 文字样式条：文字工具激活或选中文字对象时可调字号 / 描边 / 阴影 -->
              <div v-if="tool === 'text' || selectedIsText" class="style-bar" role="group" aria-label="文字样式">
                <span class="sb-lbl">文字样式</span>
                <span class="sb-lbl">字号</span>
                <input class="range" type="range" min="10" max="120" step="1" v-model.number="textStyle.fontSize" aria-label="字号" @input="touchTextStyle" />
                <b class="sb-val">{{ textStyle.fontSize }}</b>
                <button class="btn sm" :class="{ on: textStyle.bold }" title="粗体" @click="textStyle.bold = !textStyle.bold; touchTextStyle()">B</button>
                <span class="sb-sep"></span>
                <label class="sb-chk"><input type="checkbox" v-model="textStyle.strokeEnabled" @change="touchTextStyle" /> 描边</label>
                <input class="range" type="range" min="0" max="12" step="0.5" v-model.number="textStyle.strokeWidth" :disabled="!textStyle.strokeEnabled" aria-label="描边宽度" @input="touchTextStyle" />
                <b class="sb-val">{{ textStyle.strokeWidth }}</b>
                <input type="color" class="sb-color" :value="hexColor(textStyle.strokeColor)" :disabled="!textStyle.strokeEnabled" title="描边颜色" aria-label="描边颜色" @input="setStrokeColor" />
                <span class="sb-sep"></span>
                <label class="sb-chk"><input type="checkbox" v-model="textStyle.shadowEnabled" @change="touchTextStyle" /> 阴影</label>
                <input class="range" type="range" min="0" max="24" step="1" v-model.number="textStyle.shadowBlur" :disabled="!textStyle.shadowEnabled" aria-label="阴影模糊" @input="touchTextStyle" />
                <input type="color" class="sb-color" :value="hexColor(textStyle.shadowColor)" :disabled="!textStyle.shadowEnabled" title="阴影颜色" aria-label="阴影颜色" @input="setShadowColor" />
                <span class="sb-sep"></span>
                <button class="btn sm" title="浅底浅字 + 深色描边预设" @click="setTextStylePreset('light')">浅底白描边</button>
                <button class="btn sm" title="红字白描边预设" @click="setTextStylePreset('dark')">红字白描边</button>
                <button class="btn sm" title="描边 + 阴影预设" @click="setTextStylePreset('shadow')">描边+阴影</button>
              </div>

              <!-- 贴纸面板：选择「贴纸」工具后展开；内置分类 + 自定义导入 -->
              <StickerPanel v-if="tool === 'sticker'" :selected="currentSticker" @pick="onPickSticker" @toast="toast" />

              <!-- 画布展示区（滚轮缩放 / 中键拖动平移 / 右上角缩放条） -->
              <div ref="shotViewRef" class="canvas-view">
                <div v-if="hasShot" class="canvas-zoom" role="group" aria-label="画布缩放">
                  <button class="cz-btn" :disabled="shotAtMin" title="缩小（快捷键 -）" aria-label="缩小画布" @click="shotZoomStep(-1)">−</button>
                  <button class="cz-pct" :title="'当前缩放 ' + shotZoomText + '，点击切到 100% 原始像素（快捷键 1）'" @click="shotZoomSet(1)">{{ shotZoomText }}</button>
                  <button class="cz-btn" :disabled="shotAtMax" title="放大（快捷键 +）" aria-label="放大画布" @click="shotZoomStep(1)">+</button>
                  <button class="cz-fit" :class="{ on: shotZoom === 0 }" title="适应窗口（快捷键 0）" @click="shotZoomFit()">适应</button>
                </div>
                <div v-if="hasShot" ref="shotScrollRef" class="canvas-scroll" @wheel="onShotWheel" @mousedown="onShotPanStart">
                  <div class="canvas-wrap">
                    <canvas ref="canvasRef" :style="shotCanvasStyle" @mousedown="onDown" @mousemove="onMove" @mouseup="onUp" @mouseleave="onLeave"></canvas>
                  </div>
                </div>
                <div v-else class="canvas-empty">
                  <span class="ce-icon" aria-hidden="true">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.2"/></svg>
                  </span>
                  <h3>把屏幕抓到画布</h3>
                  <p>点右上「截取整屏」或「框选截屏」（全局热键 {{ hotkeyInfo.hotkey }}）。框选后先出现选区下方快捷工具条，可直接画形状/写字/识别/翻译；点「完成」进入画布继续用 10 种工具编辑。</p>
                  <span class="ce-keys"><span class="kbd">Ctrl + S</span>保存并入库<span class="kbd">Ctrl + C</span>复制</span>
                </div>
              </div>

              <div class="canvas-foot">
                <span>当前工具：{{ toolName }}<span class="dot-sep"></span>Ctrl + S 保存<span class="dot-sep"></span>Ctrl + C 复制<span class="dot-sep"></span>滚轮缩放 · 放大后中键拖动平移</span>
                <span class="canvas-foot-ops">
                  <span class="save-state">{{ dirty ? '有未保存修改' : lastSavedPath ? '已保存：' + lastSavedPath : '尚未保存' }}</span>
                  <button class="btn sm" :disabled="!hasShot" title="复制 PNG 到剪贴板（Ctrl+C）" @click="copyShot">复制 PNG</button>
                  <button class="btn sm p" :disabled="!hasShot" title="保存并写入历史库（Ctrl+S）" @click="saveShot()">保存并入库</button>
                </span>
              </div>
            </section>

            <!-- 清单卡 -->
            <aside class="card notes-card">
              <div class="card-head">
                <h2>标记 · 讲解清单</h2>
                <span class="count">{{ notes.length }} 条</span>
                <span class="spacer"></span>
                <span class="card-meta">按编号导出</span>
              </div>
              <div class="notes">
                <div v-if="notes.length === 0" class="empty-state">还没有讲解条目。选「文字」工具点画布输入，或画任意标注自动添加。</div>
                <article v-for="(n, i) in notes" :key="n.id" class="note">
                  <div class="note-meta">
                    <span class="note-idx">{{ String(i + 1).padStart(2, '0') }}</span>
                    <span class="note-time">{{ n.time }}</span>
                    <span class="note-ops">
                      <button @click="editNote(i)">编辑</button>
                      <button @click="mergeNote(i)">合并</button>
                      <button class="danger" @click="delNote(i)">删除</button>
                    </span>
                  </div>
                  <p class="note-text">{{ n.text }}</p>
                </article>
              </div>
              <div class="notes-foot">
                <button class="liquid full" @click="doExport">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 20h14"/></svg>
                  导出《录屏说明》
                </button>
                <p class="foot-note">按编号引用截图 · 相对路径不裂图 · 写入导出目录</p>
              </div>
            </aside>
          </div>
        </section>

        <!-- ========== 视图 2：长截图 ========== -->
        <section v-show="mode === 'long'" class="view" :class="{ on: mode === 'long' }" data-mode="long" aria-label="长截图">
          <div class="page-head">
            <div>
              <h1>长截图</h1>
              <p class="page-sub">连续抓屏 + 重叠检测 + 自动拼接，拼缝与缺口可逐处微调。</p>
            </div>
            <div class="head-actions">
              <button class="btn" :disabled="longBusy" @click="resetLong">清空</button>
              <button class="btn" :disabled="longBusy" @click="captureOneManual">手动抓一屏</button>
              <button class="liquid" :disabled="longBusy || longRestitchBusy" @click="startLongCapture">
                {{ longBusy ? (longRemain > 0 ? `自动采集中… 还剩 ${longRemain} 屏` : '处理中…') : '开始自动滚动截屏' }}
              </button>
            </div>
          </div>

          <div class="stack">
            <section class="card">
              <div class="card-head">
                <h2>采集与拼接</h2>
                <span class="card-meta">已抓 {{ longShots.length }} 屏</span>
                <span class="spacer"></span>
                <div class="seg seg-inline" role="group" aria-label="拼接方向">
                  <button class="seg-btn" :class="{ on: longDir === 'vertical' }" :disabled="longBusy" title="适合上下滚动的页面" @click="setLongDir('vertical')">竖向 ↓</button>
                  <button class="seg-btn" :class="{ on: longDir === 'horizontal' }" :disabled="longBusy" title="适合左右横向滚动的页面" @click="setLongDir('horizontal')">横向 →</button>
                </div>
                <button class="btn sm p" :disabled="longBusy || longRestitchBusy || longShots.length < 2" @click="stitchNow">拼接当前屏</button>
              </div>

              <div v-if="longBusy || longRestitchBusy" class="ls-progress"><i></i></div>
              <div v-if="longShots.length" class="ls-files">
                <span v-for="(p, i) in longShots" :key="p" class="chip">屏 {{ i + 1 }} ✓</span>
              </div>
              <details class="ls-tip">
                <summary>使用说明（自动滚动原理 · 微调快捷键）</summary>
                <div>点「开始自动滚动截屏」后窗口会在 1 秒内最小化，请立刻切到目标页面并保持前台：程序会向该窗口发送滚轮（每次 3 档、间隔约 0.5 秒）并自动抓帧去重，最多 12 屏；画面连续 3 次不变或到底会自动提前结束。若目标窗口不响应滚轮，可改用「手动抓一屏」分次抓取。</div>
                <div style="margin-top:8px"><b>微调</b>：选中拼缝后按方向键（↑/← 加大重叠、↓/→ 减小重叠）每次 <b>1px</b>，按住 Shift 一次 10px，[ / ] 切换拼缝；高亮带 / 斜纹框即缺口或疑似漏滚位置；+ / − 缩放、0 适应宽度、拖动画面平移。</div>
              </details>
            </section>

            <section v-if="longResult" class="card">
              <div class="card-head">
                <h2>长图结果</h2>
                <span class="card-meta">{{ longResult.screens }} 屏 → {{ longResult.width }} × {{ longResult.height }} px（{{ longResult.direction === 'horizontal' ? '横向 →' : '竖向 ↓' }}）</span>
              </div>

              <div class="ls-meta">相邻重叠 {{ longResult.overlaps.join(' / ') }} px · {{ longGapText }}</div>
              <div class="ls-meta" :class="{ warn: !longResult.savedPath }">{{ longResult.savedPath ? '已保存 ' + longResult.savedPath : '当前为微调预览，尚未落盘（点「保存长图」或「送入画布」会自动保存）' }}</div>

              <div v-if="longResult.seams.length" class="ls-editorbar">
                <div class="ls-row">
                  <span class="ls-lbl">拼缝</span>
                  <button class="btn sm" :disabled="longSeam <= 0" title="上一处拼缝（[）" @click="selectSeam(-1)">‹ 上一处</button>
                  <span class="ls-seamidx">{{ longSeam + 1 }} / {{ longResult.seams.length }}<template v-if="longSeamInfo"> · 第 {{ longSeamInfo.pos }} px 处</template></span>
                  <button class="btn sm" :disabled="longSeam >= longResult.seams.length - 1" title="下一处拼缝（]）" @click="selectSeam(1)">下一处 ›</button>
                  <span v-if="longSeamInfo" class="chip" :class="{ warn: longSeamInfo.suspect }">{{ longSeamInfo.suspect ? '疑似漏滚 / 自动匹配不可靠' : '自动匹配可信' }}</span>
                </div>
                <div class="ls-row">
                  <span class="ls-lbl">1px 微调</span>
                  <button class="btn sm" title="重叠 -1px（↓ 或 →）" @click="nudgeSeam(-1)">−1px</button>
                  <button class="btn sm" title="重叠 +1px（↑ 或 ←）" @click="nudgeSeam(1)">+1px</button>
                  <button class="btn sm" title="重叠 -10px（Shift+↓/→）" @click="nudgeSeam(-10)">−10px</button>
                  <button class="btn sm" title="重叠 +10px（Shift+↑/←）" @click="nudgeSeam(10)">+10px</button>
                  <span v-if="longSeamInfo" class="ls-ovtext">实际重叠 <b>{{ longSeamInfo.overlap }} px</b> · 自动 {{ longSeamInfo.autoOverlap }} px · 手动 {{ longAdjustText }} px</span>
                </div>
              </div>

              <div class="ls-editorbar">
                <div class="ls-row">
                  <span class="ls-lbl">长图编辑</span>
                  <button class="btn sm" :class="{ on: longZoom === 0 }" title="适合预览宽度（0）" @click="longZoom = 0">适应宽度</button>
                  <button class="btn sm" title="缩小（Ctrl+滚轮 / −）" @click="zoomStep(-1)">− 缩小</button>
                  <button class="btn sm" title="放大（Ctrl+滚轮 / +）" @click="zoomStep(1)">+ 放大</button>
                  <span class="ls-zoomtext">缩放 {{ longZoomText }} · 按住拖动可平移</span>
                  <button class="btn sm" :class="{ on: longCropMode }" title="拖动框选后裁剪长图" @click="toggleLongCrop">{{ longCropMode ? '退出裁剪' : '裁剪长图' }}</button>
                </div>
                <div v-if="longCropMode" class="ls-row">
                  <span class="ls-croptext">{{ longCropRect ? ('裁剪选区 ' + longCropPxText) : '在长图上拖动框选要保留的区域（Esc 取消）' }}</span>
                  <button class="btn sm p" :disabled="!longCropRect" @click="applyLongCrop">确认裁剪</button>
                  <button class="btn sm" @click="cancelLongCrop">取消</button>
                </div>
              </div>

              <div ref="longPreviewRef" class="ls-preview" @wheel="onLongWheel">
                <div class="ls-stage" :class="{ cropping: longCropMode }" :style="longStageStyle" @mousedown="onLongStageDown">
                  <img ref="longImgRef" :src="longDataUrl" class="ls-img" alt="长截图结果" draggable="false" />
                  <div v-for="(g, i) in longGaps" :key="'gap' + i" class="ls-gapbox" :class="g.kind" :style="longRectStyle(g)" :title="g.kind === 'transparent' ? '透明未覆盖区（已补底，位置高亮）' : '疑似漏滚/未覆盖拼缝带（可选中该拼缝微调）'"></div>
                  <div v-for="s in longResult.seams" :key="'seam' + s.index" class="ls-seamband" :class="{ on: s.index === longSeam, suspect: s.suspect }" :style="longSeamStyle(s)" :title="'拼缝 ' + (s.index + 1) + '：重叠 ' + s.overlap + 'px'"></div>
                  <div v-if="longCropMode && longCropRect" class="ls-cropbox" :style="longPctStyle(longCropRect)"><span>{{ longCropPxText }}</span></div>
                </div>
              </div>
              <div class="ls-legend2">
                <span><i class="sw seamband"></i>拼缝重叠带（选中为蓝色）</span>
                <span><i class="sw gap"></i>缺口 / 疑似漏滚（斜纹高亮）</span>
                <span><i class="sw crop"></i>裁剪选区</span>
              </div>
              <div class="ls-actions">
                <button class="btn" @click="openLongFolder">打开所在文件夹</button>
                <button class="btn" :disabled="longRestitchBusy" @click="saveLongNow()">保存长图</button>
                <button class="liquid sm" @click="sendLongToCanvas()">送入画布继续标注</button>
              </div>
            </section>

            <div v-else class="ls-empty">还没有拼接结果。抓取 ≥2 屏后点「拼接当前屏」，或直接点「开始自动滚动截屏」。</div>
          </div>

          <!-- 长截图底部固定工具条：长图出来后直接带工具进画布 -->
          <div v-if="showLongDock" class="long-dock" role="toolbar" aria-label="长图快捷操作">
            <button class="liquid sm" title="把长图保存并送入画布继续标注" @click="sendLongToCanvas()">送入画布继续标注</button>
            <span class="ld-sep"></span>
            <span class="ld-lbl">带工具进画布</span>
            <button class="btn sm" title="带入「画笔」工具并进入画布" @click="sendLongToCanvas('pen', '画笔')">画笔</button>
            <button class="btn sm" title="带入「矩形」工具并进入画布" @click="sendLongToCanvas('rect', '矩形')">矩形</button>
            <button class="btn sm" title="带入「文字」工具并进入画布" @click="sendLongToCanvas('text', '文字')">文字</button>
            <button class="btn sm" title="带入「箭头」工具并进入画布" @click="sendLongToCanvas('arrow', '箭头')">箭头</button>
            <span class="ld-sep"></span>
            <button class="btn sm" :disabled="longRestitchBusy" @click="saveLongNow()">保存长图</button>
            <button class="btn sm" @click="copyLong">复制长图</button>
            <button class="btn sm" title="收起底部工具条" @click="longDockClosed = true">关闭</button>
          </div>
        </section>

        <!-- ========== 视图 3：录音转写 ========== -->
        <section v-show="mode === 'voice'" class="view" :class="{ on: mode === 'voice' }" aria-label="录音转写">
          <div class="page-head">
            <div>
              <h1>录音转写</h1>
              <p class="page-sub">录音、录屏、视频都能转成文字，默认全程在本机完成。</p>
            </div>
            <div class="head-actions">
              <button class="btn" @click="openSettings">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
                转写引擎设置
              </button>
              <button v-if="recVideoState !== 'recording'" class="liquid" @click="startScreenRecording">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="7"/></svg>
                开始录屏
              </button>
              <button v-else class="liquid danger" @click="stopScreenRecording">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="7" y="7" width="10" height="10" rx="2"/></svg>
                停止录屏（{{ fmtElapsed(recVideoElapsed) }}）
              </button>
            </div>
          </div>

          <div class="voice-grid">
            <div class="stack">
              <!-- 呼吸环：麦克风录音转写 -->
              <section class="card">
                <div class="card-head">
                  <h2>录音转写</h2>
                  <span class="card-meta">麦克风录音 · 固定走本地 whisper.cpp（离线）</span>
                  <span class="spacer"></span>
                  <span class="chip">{{ recState === 'recording' ? '录音中 ' + fmtElapsed(recElapsed) : recState === 'transcribing' ? '转写中…' : '待机' }}</span>
                </div>
                <div class="voice-stage">
                  <div class="breathe" :class="{ live: recState === 'recording' }" aria-hidden="true">
                    <span class="b-ring r1"><i></i></span>
                    <span class="b-ring r2"><i></i></span>
                    <span class="b-ring r3"><i></i></span>
                    <span class="b-label">{{ recState === 'recording' ? fmtElapsed(recElapsed) : recState === 'transcribing' ? '转写中' : '待命中' }}</span>
                  </div>
                  <div class="voice-actions">
                    <button class="btn" @click="openSettings">改文字 / 选引擎</button>
                    <button v-if="recState !== 'recording'" class="liquid sm" :disabled="recState !== 'idle'" @click="startRecording">{{ recState === 'transcribing' ? '转写中…' : '开始录音' }}</button>
                    <button v-else class="liquid sm danger" @click="stopRecording">停止并转写</button>
                  </div>
                  <div class="wave" :class="{ live: recState === 'recording' }" aria-hidden="true">
                    <i v-for="(h, i) in wave" :key="i" :style="{ height: h + 'px' }"></i>
                  </div>
                  <p class="voice-meta">{{ recMessage || '点「开始录音」用麦克风讲解；停止时音频存成 16k WAV，再交给所选引擎转写。' }}</p>
                </div>
                <div class="env-line" :class="{ ok: whisperReady }">
                  whisper 环境：{{ whisperMsg || '未检测' }}
                  <button class="link" @click="openSettings">到设置里填路径</button>
                </div>
                <div v-if="segments.length" class="seg-list">
                  <div v-for="(s, i) in segments" :key="i" class="seg-row">
                    <div class="seg-t">{{ fmtSec(s.start) }} → {{ fmtSec(s.end) }}</div>
                    <div class="seg-x">{{ s.text }}</div>
                  </div>
                </div>
                <div v-else-if="transcript" class="seg-row" style="margin-top:12px">
                  <div class="seg-t">全文</div>
                  <div class="seg-x">{{ transcript }}</div>
                </div>
              </section>

              <!-- 录屏讲解 -->
              <section class="card">
                <div class="card-head">
                  <h2>录屏讲解</h2>
                  <span class="card-meta">全屏视频 + 系统声 + 麦克风</span>
                  <span class="spacer"></span>
                  <span v-if="recVideoState === 'recording'" class="chip warn">录制中 {{ fmtElapsed(recVideoElapsed) }}</span>
                </div>
                <p class="field-note" style="margin-bottom:0">{{ recVideoMsg || '录屏会隐藏主窗口；停止可点右上「停止录屏」或托盘右键「停止录屏」' }}</p>
                <p v-if="recVideoState === 'recording'" class="field-note" style="margin-top:8px;margin-bottom:0">
                  录制中打标记：系统托盘图标右键 →「打标记（录制中）」，自动截当前主屏全帧 + 320px 缩略图 + 录制时间戳。
                </p>
                <div v-if="recVideoResult" class="rv-info">
                  <div><b>视频</b>　{{ recVideoResult.videoPath }}（{{ fmtBytes(recVideoResult.videoBytes) }} · {{ recVideoResult.durationSec.toFixed(1) }}s）</div>
                  <div><b>系统声轨</b>　{{ recVideoResult.systemAudioPath || '未产出' }}</div>
                  <div><b>麦克风轨</b>　{{ recVideoResult.micPath || '未产出' }}</div>
                  <div class="op">{{ recVideoResult.message }}</div>
                </div>

                <div v-if="sessionDir" class="sess">
                  <div class="sess-bar">
                    <span class="chip">标记 {{ sessionMarks.length }} 处</span>
                    <button class="btn sm" :disabled="!!sessionBusy" @click="loadSessionMarks()">刷新标记</button>
                    <button class="btn sm p" :disabled="!!sessionBusy" @click="transcribeSessionNotes">{{ sessionBusy === 'asr' ? '转写中…' : '分段转写（按标记切分）' }}</button>
                    <label class="sess-chk"><input v-model="exportWithVideo" type="checkbox" /> 附 video.mp4</label>
                    <button class="btn sm" :disabled="!!sessionBusy" @click="exportNotesNow">{{ sessionBusy === 'export' ? '导出中…' : '导出本次录屏说明' }}</button>
                  </div>
                  <div v-if="sessionMsg" class="sess-msg">{{ sessionMsg }}</div>
                  <div v-if="sessionAsr && sessionAsr.intro" class="sess-intro"><b>开场：</b>{{ sessionAsr.intro }}</div>
                  <div v-if="sessionMarks.length === 0" class="ls-empty" style="margin-top:8px">
                    还没有标记。录制中可通过托盘右键「打标记（录制中）」添加；不打算标记也可以直接「分段转写」，全文会作为「录屏口述」导出。
                  </div>
                  <div v-for="m in sessionMarks" :key="m.id" class="mk-row">
                    <img v-if="markThumbs[m.id]" :src="markThumbs[m.id]" class="mk-thumb" alt="标记缩略图" />
                    <div class="mk-main">
                      <div class="mk-head">
                        <span class="mk-no">#{{ m.index }}</span>
                        <span class="mk-time">{{ fmtSec(m.timeSec) }}</span>
                        <span v-if="m.region" class="mk-tag">框选 {{ m.region[2] }}×{{ m.region[3] }}</span>
                        <span class="mk-btns">
                          <button class="btn sm" :disabled="!!sessionBusy" @click="startEditMark(m)">改文字</button>
                          <button class="btn sm" :disabled="!!sessionBusy || m.index <= 1" :title="m.index <= 1 ? '第一条没有上一条可合并' : '把本标记文字并入上一条，并删除本标记截图'" @click="mergeMark(m.id)">并入上一条</button>
                          <button class="btn sm" :disabled="!!sessionBusy" @click="removeMark(m.id)">删除</button>
                        </span>
                      </div>
                      <div v-if="editingMarkId === m.id" class="mk-edit">
                        <textarea v-model="editingMarkText" rows="2" placeholder="这一段的讲解文字（可留空）"></textarea>
                        <button class="btn sm p" :disabled="!!sessionBusy" @click="saveEditMark(m.id)">保存</button>
                        <button class="btn sm" @click="editingMarkId = ''">取消</button>
                      </div>
                      <div v-else class="mk-text">{{ m.text || '（尚未识别到讲解文字）' }}</div>
                    </div>
                  </div>
                  <div v-if="sessionAsr && sessionMarks.length === 0 && sessionAsr.transcript" class="sess-intro">
                    <b>口述全文：</b>{{ sessionAsr.transcript }}
                  </div>
                  <div v-if="notesExport" class="sess-export">
                    已导出：{{ notesExport.path }}（图片 {{ notesExport.imageCount }} 张{{ notesExport.videoCopied ? '，含 video.mp4' : '' }}）<br />
                    <button class="btn sm" @click="openNotesFolder">打开导出文件夹</button>
                    <button class="btn sm" @click="copyMarkdown">复制 Markdown</button>
                    <details style="margin-top:4px">
                      <summary>预览 Markdown</summary>
                      <pre class="md-pre">{{ notesExport.markdown }}</pre>
                    </details>
                  </div>
                </div>
              </section>

              <!-- 录音 / 视频转文字 -->
              <section class="card">
                <div class="card-head">
                  <h2>录音 / 视频转文字</h2>
                  <span class="chip">{{ engineLabel }}</span>
                </div>
                <p class="field-note" style="margin-bottom:0">任何本机视频 / 音频，先由 ffmpeg 抽成 16k 单声道 WAV，再交给所选引擎转写。</p>
                <div class="input-row">
                  <input v-model="mediaPath" placeholder="本机 mp4 / mov / avi / mkv / wav / mp3 / m4a 的完整路径" />
                  <button class="btn sm" @click="useLastRecordingPath">用上次录屏</button>
                  <button class="btn sm p" :disabled="mediaBusy" @click="transcribeMediaNow">{{ mediaBusy ? '转写中…' : '开始转文字' }}</button>
                </div>
                <p v-if="mediaMsg" class="field-note" style="margin-top:8px;margin-bottom:0">{{ mediaMsg }}</p>
                <template v-if="mediaResult">
                  <textarea readonly class="result-box" rows="5" :value="mediaResult.text"></textarea>
                  <div class="media-meta">
                    <button class="btn sm" @click="copyMediaText">复制文字</button>
                    <span>{{ mediaResult.engine === 'cloud' ? '腾讯云 ASR' : '本地 whisper' }} · {{ mediaResult.durationSec.toFixed(1) }}s · {{ mediaResult.chunks }} 段 · {{ mediaResult.text.length }} 字</span>
                  </div>
                </template>
              </section>
            </div>

            <!-- 最近转写 -->
            <aside class="card">
              <div class="card-head">
                <h2>转写记录</h2>
                <span class="count">{{ transcriptItems.length }} 条</span>
              </div>
              <div v-if="transcriptItems.length" class="notes">
                <article v-for="(t, i) in transcriptItems" :key="i" class="note">
                  <div class="note-meta">
                    <span class="note-idx">{{ t.label }}</span>
                    <span class="note-time">{{ t.meta }}</span>
                  </div>
                  <p class="note-text">{{ t.text }}</p>
                </article>
              </div>
              <div v-else class="empty-state">还没有转写结果。录一段音、录一次屏，或用左侧「录音 / 视频转文字」转一个本地文件。</div>
              <div class="notes-foot">
                <button class="liquid full" :disabled="!transcriptItems.length" @click="copyAllTranscripts">复制全文</button>
                <p class="foot-note">文字只保存到本机</p>
              </div>
            </aside>
          </div>
        </section>

        <!-- ========== 视图 5：GIF 截图 ========== -->
        <section v-show="mode === 'gif'" class="view" :class="{ on: mode === 'gif' }" aria-label="GIF 截图">
          <div class="page-head">
            <div>
              <h1>GIF 截图</h1>
              <p class="page-sub">把一段屏幕操作录成 GIF（内置 ffmpeg，无需另装），可选全屏或固定区域；录完可入库、加入批次。</p>
            </div>
            <div class="head-actions">
              <button class="btn" :disabled="gifEnvBusy" @click="checkGifEnv">{{ gifEnvBusy ? '检测中…' : '检测 ffmpeg' }}</button>
            </div>
          </div>

          <div class="stack">
            <section class="card">
              <div class="card-head">
                <h2>录制参数</h2>
                <span class="chip" :class="{ warn: !!(gifEnv && !gifEnv.ffmpegOk) }">{{ gifEnv ? (gifEnv.ffmpegOk ? 'ffmpeg 就绪 · 可录制' : 'ffmpeg 不可用') : '检测 ffmpeg 中…' }}</span>
              </div>
              <div class="env-line" :class="{ ok: !!(gifEnv && gifEnv.ffmpegOk) }">{{ gifEnv?.message || '正在检测内置 ffmpeg…' }}</div>
              <div class="gif-form">
                <label class="field"><span>录制时长（1–15 秒）</span><input type="number" min="1" max="15" v-model.number="gifParams.durationSec" /></label>
                <label class="field"><span>帧率 fps（5–20）</span><input type="number" min="5" max="20" v-model.number="gifParams.fps" /></label>
                <label class="field"><span>输出宽度</span>
                  <select v-model.number="gifParams.width">
                    <option v-for="o in gifWidthOptions()" :key="o.v" :value="o.v">{{ o.label }}</option>
                  </select>
                </label>
                <label class="field"><span>录制范围</span>
                  <select v-model="gifParams.scope">
                    <option value="full">全屏</option>
                    <option value="region">固定区域（主屏预设）</option>
                  </select>
                </label>
                <label v-if="gifParams.scope === 'region'" class="field"><span>固定区域预设</span>
                  <select v-model="gifParams.presetId">
                    <option v-for="p in regionPresets" :key="p.id" :value="p.id">{{ p.name || p.id }}（{{ p.x1 }},{{ p.y1 }} → {{ p.x2 }},{{ p.y2 }}）</option>
                  </select>
                </label>
              </div>
              <div class="ls-actions">
                <button class="liquid sm" :disabled="gifBusy || !!(gifEnv && !gifEnv.ffmpegOk)" @click="startGifRecord">{{ gifBusy ? '正在录制并编码 GIF…' : '开始录制 GIF' }}</button>
              </div>
              <p v-if="gifBusy" class="field-note" style="margin-top:8px">录制中会隐藏主窗口与托盘，持续 {{ gifParams.durationSec }} 秒后自动生成 GIF；请提前切到目标窗口并不要遮挡。</p>
              <p v-if="gifError" class="gif-err">{{ gifError }}</p>
            </section>

            <section v-if="gifResult" class="card">
              <div class="card-head">
                <h2>GIF 结果</h2>
                <span class="card-meta">{{ gifResult.width }}×{{ gifResult.height }} · {{ fmtBytes(gifResult.bytes) }} · {{ gifResult.fps }} fps · {{ gifResult.durationSec }}s</span>
              </div>
              <div class="gif-preview"><img :src="gifResult.dataUrl" alt="GIF 录制结果预览" /></div>
              <div class="ls-actions">
                <button class="btn" @click="openFolder(dirOf(gifResult.path))">打开所在文件夹</button>
                <button class="liquid sm" @click="saveGifToHistory">保存到历史库并加入批次</button>
              </div>
            </section>
          </div>
        </section>

        <!-- ========== 视图 4：历史库 ========== -->
        <section v-show="mode === 'history'" class="view" :class="{ on: mode === 'history' }" aria-label="历史库">
          <div class="page-head">
            <div>
              <h1>历史库</h1>
              <p class="page-sub">截屏 / 延时 / 长图 / 固定区域 / GIF / 取字 / 本地导入统一入库：置顶、另存、批量删除；双击或「重新编辑」可载入画布继续标注。</p>
            </div>
            <div class="head-actions">
              <button class="btn" @click="openFolder(appPaths?.root || '')">打开保存目录</button>
            </div>
          </div>
          <HistoryPane
            ref="historyPaneRef"
            :root-dir="appPaths?.root"
            :active="mode === 'history'"
            @edit="openAsset"
            @toast="toast"
            @changed="onHistoryChanged"
          />
        </section>
      </div>
    </div>

    <!-- ================= 弹窗 ================= -->
    <div v-if="modal" class="overlay-mask on" @click.self="closeModal">
      <!-- 设置：毛玻璃单层 + 分组 tab -->
      <div v-if="modal === 'set'" class="modal set-modal" role="dialog" aria-modal="true" aria-label="设置">
        <div class="modal-h">
          <h3>设置</h3>
          <span class="modal-sub">保存路径 / 截屏 / 标注 / OCR / 转写 / 固定区域 / GIF</span>
          <button class="icon-btn modal-x" aria-label="关闭设置" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="set-tabs" role="tablist" aria-label="设置分组">
          <button v-for="t in SET_TABS" :key="t.id" class="seg-btn" :class="{ on: setTab === t.id }" role="tab" :aria-selected="setTab === t.id" @click="setTab = t.id">{{ t.name }}</button>
        </div>
        <div class="modal-b">
          <div v-if="!appSettings" class="h-empty sm">正在读取设置…</div>

          <!-- 常规 -->
          <template v-else-if="setTab === 'general'">
            <div class="field-label">保存目录（真实路径，只读）</div>
            <div class="path-row">
              <input :value="appPaths?.root || '读取中…'" readonly />
              <button class="btn sm" @click="openFolder(appPaths?.root || '')">打开保存目录</button>
              <button class="btn sm" @click="openFolder(appPaths?.exportDir || '')">打开导出目录</button>
            </div>
            <div class="switch-row">
              <span>开机自动启动（写当前用户 Run 项，无需管理员）</span>
              <button class="switch" role="switch" :aria-checked="autostartOn" aria-label="开机自动启动" @click="setAutostart(!autostartOn)"><i></i></button>
            </div>
            <div class="field-label">全局热键（可多槽位；需带 Ctrl/Alt/Shift/Win 或 F1–F12）</div>
            <div
              v-for="a in [{ action: 'overlay', label: '框选截屏', desc: '冻结全屏后拖框选区，进选区下方快捷工具条' }, { action: 'delayShot', label: '延时截图', desc: '倒计时结束后自动抓屏并入库（秒数用「截屏」分组的默认延时）' }, { action: 'directOcr', label: '直接取字', desc: '直接打开框选取字（OCR）' }]"
              :key="a.action"
              class="hk-row"
            >
              <div class="hk-main"><b>{{ a.label }}</b><em>{{ a.desc }}</em></div>
              <span class="row-end">
                <span class="kbd">{{ actionHotkeyText(a.action) }}</span>
                <button class="btn sm" :class="{ on: hotkeyRecording && hotkeyTarget === a.action }" @click="startHotkeyRecord(a.action)">{{ hotkeyRecording && hotkeyTarget === a.action ? '请按下组合键…（Esc 取消）' : '修改' }}</button>
              </span>
            </div>
            <div class="env-line" :class="{ ok: hotkeyInfo.registered }">{{ hotkeyInfo.message || (hotkeyInfo.registered ? '框选截屏热键已注册' : '框选截屏热键未注册（可能被其它程序占用，窗口内快捷键仍可用）') }}</div>
            <div class="shortcut-box">
              <b>窗口内快捷键</b>：Ctrl+Z 撤销 · Ctrl+Y / Ctrl+Shift+Z 重做 · Ctrl+C 复制 PNG 到系统剪贴板 · Ctrl+S 保存并入库 · Delete 删除选中对象 · 方向键微移选中对象（Shift 10px）· Esc 取消选中 / 回到选择工具<br />
              <span class="dim-note">关闭主窗口会隐藏到系统托盘，右键托盘图标选「退出」才真正退出；固定区域热键在「固定区域」分组里逐个设置。</span>
            </div>
          </template>

          <!-- 截屏 -->
          <template v-else-if="setTab === 'capture'">
            <label class="field"><span>延时截图默认秒数（0–60；0 表示不延时）</span><input type="number" min="0" max="60" v-model.number="appSettings.capture.delaySec" /></label>
            <label class="field"><span>抓屏显示器</span>
              <select v-model="appSettings.capture.monitorMode">
                <option value="cursor">光标所在显示器（多屏推荐）</option>
                <option value="primary">固定主显示器</option>
              </select>
            </label>
            <div class="switch-row">
              <span>保存 / 延时 / 固定区域截图时写入历史库与批次托盘（关闭则只落 PNG 文件）</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.saveHistory" aria-label="保存历史" @click="appSettings.capture.saveHistory = !appSettings.capture.saveHistory"><i></i></button>
            </div>
            <div class="switch-row">
              <span>截图白闪提示（截屏瞬间闪一下）</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.flash" aria-label="截图白闪" @click="appSettings.capture.flash = !appSettings.capture.flash"><i></i></button>
            </div>
            <div class="switch-row">
              <span>框选时选区外暗化</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.maskEnabled" aria-label="框选暗化" @click="appSettings.capture.maskEnabled = !appSettings.capture.maskEnabled"><i></i></button>
            </div>
            <label class="field"><span>暗化强度（0–0.9）</span>
              <span class="range-row"><input class="range" type="range" min="0" max="0.9" step="0.05" v-model.number="appSettings.capture.maskOpacity" aria-label="暗化强度" /><b>{{ (appSettings.capture.maskOpacity ?? 0).toFixed(2) }}</b></span>
            </label>
            <p class="field-note">说明：暗化开关与强度已写入本机 config.json；覆盖层本批沿用固定暗化样式，下一批（决策 5）接入覆盖层时生效。</p>
          </template>

          <!-- 标注与贴纸 -->
          <template v-else-if="setTab === 'annot'">
            <div class="field-label">贴纸</div>
            <label class="field"><span>放置贴纸时默认最大边占画布宽度的比例（0.05–1.00）</span>
              <span class="range-row"><input class="range" type="range" min="0.05" max="1" step="0.01" v-model.number="appSettings.sticker.defaultScale" aria-label="贴纸默认缩放" /><b>{{ (appSettings.sticker.defaultScale ?? 0.25).toFixed(2) }}</b></span>
            </label>
            <label class="field"><span>贴纸缩放采样质量</span>
              <select v-model="appSettings.sticker.quality">
                <option value="high">高（平滑，观感最好）</option>
                <option value="medium">中</option>
                <option value="low">低（像素风）</option>
              </select>
            </label>
            <div class="field-label">默认文字样式（新建文字时使用；选中文字对象后可在画布上方样式条继续调）</div>
            <label class="field"><span>字号（10–160）</span><input type="number" min="10" max="160" v-model.number="textStyle.fontSize" /></label>
            <div class="switch-row">
              <span>文字描边</span>
              <button class="switch" role="switch" :aria-checked="textStyle.strokeEnabled" aria-label="文字描边" @click="textStyle.strokeEnabled = !textStyle.strokeEnabled"><i></i></button>
            </div>
            <label class="field"><span>描边宽度（0–12）与颜色</span>
              <span class="range-row"><input class="range" type="range" min="0" max="12" step="0.5" v-model.number="textStyle.strokeWidth" aria-label="默认描边宽度" /><input type="color" class="sb-color" :value="hexColor(textStyle.strokeColor)" aria-label="默认描边颜色" @input="setStrokeColor" /></span>
            </label>
            <div class="switch-row">
              <span>文字阴影</span>
              <button class="switch" role="switch" :aria-checked="textStyle.shadowEnabled" aria-label="文字阴影" @click="textStyle.shadowEnabled = !textStyle.shadowEnabled"><i></i></button>
            </div>
            <label class="field"><span>阴影模糊（0–24）与颜色</span>
              <span class="range-row"><input class="range" type="range" min="0" max="24" step="1" v-model.number="textStyle.shadowBlur" aria-label="默认阴影模糊" /><input type="color" class="sb-color" :value="hexColor(textStyle.shadowColor)" aria-label="默认阴影颜色" @input="setShadowColor" /></span>
            </label>
            <p class="field-note">自定义贴纸保存在本机图片目录的 stickers 文件夹，可在画布「贴纸」工具面板里导入 / 管理 / 删除。</p>
          </template>

          <!-- OCR 与翻译 -->
          <template v-else-if="setTab === 'ocr'">
            <div class="field-label">OCR 引擎（选区取字 / 覆盖层识别共用）</div>
            <div class="seg" role="group" aria-label="OCR 引擎">
              <button class="seg-btn" :class="{ on: appSettings.ocr.engine === 'win' }" @click="appSettings.ocr.engine = 'win'">本机 Windows OCR</button>
              <button class="seg-btn" :class="{ on: appSettings.ocr.engine === 'cloud' }" @click="appSettings.ocr.engine = 'cloud'">腾讯云 OCR</button>
              <button class="seg-btn" :class="{ on: appSettings.ocr.engine === 'auto' }" @click="appSettings.ocr.engine = 'auto'">自动（云端优先）</button>
            </div>
            <p class="field-note">「本机 Windows OCR」离线、默认；「腾讯云 OCR」（GeneralBasicOCR）复用 config.json 里已有的腾讯云密钥，失败会自动回退本机 Windows OCR 并在结果里注明原因。</p>
            <label class="field"><span>OCR 语言（本机 Windows OCR 语言标记，如 zh-Hans / en-US）</span><input v-model="appSettings.ocr.lang" placeholder="zh-Hans" /></label>
            <div class="field-label">翻译引擎</div>
            <div class="seg" role="group" aria-label="翻译引擎">
              <button class="seg-btn" :class="{ on: appSettings.translate.engine === 'tencent' }" @click="appSettings.translate.engine = 'tencent'">腾讯云 TMT（推荐）</button>
              <button class="seg-btn" :class="{ on: appSettings.translate.engine === 'mymemory' }" @click="appSettings.translate.engine = 'mymemory'">MyMemory 备用</button>
            </div>
            <p class="field-note">腾讯云机器翻译优先，失败自动回退 MyMemory 备用接口；无网络或离线环境可切换为 MyMemory。</p>
            <label class="field"><span>默认目标语言</span>
              <select v-model="appSettings.translate.target">
                <option value="en">英文</option>
                <option value="zh">中文</option>
                <option value="ja">日语</option>
                <option value="ko">韩语</option>
              </select>
            </label>
          </template>

          <!-- 转写 -->
          <template v-else-if="setTab === 'voice'">
            <div class="field-label">转写引擎</div>
            <div class="seg" role="group" aria-label="转写引擎">
              <button class="seg-btn" :class="{ on: asrEngine === 'local' }" :aria-pressed="asrEngine === 'local'" @click="asrEngine = 'local'">本地 whisper.cpp</button>
              <button class="seg-btn" :class="{ on: asrEngine === 'cloud' }" :aria-pressed="asrEngine === 'cloud'" @click="asrEngine = 'cloud'">腾讯云 ASR</button>
            </div>
            <p class="field-note">只有「转文字 / 分段转写」用到；录屏、打标记、导出《录屏说明》都不需要。</p>

            <template v-if="asrEngine === 'cloud'">
              <div class="whisper-help">
                <b>腾讯云 ASR（一句话识别）</b>：和转录助手同一条链路——ffmpeg 抽 16k 单声道音频，按 55 秒切段上传（单句上限 60 秒、上传大小有限），逐段识别后拼接。<br />
                1) 打开腾讯云控制台 → 访问管理 → API 密钥管理，复制 SecretId 与 SecretKey（也可直接沿用转录助手 <code>config.json</code> 里的那一对）；<br />
                2) 填到下面几行 → 点「保存」；<br />
                3) 改回「本地 whisper.cpp」即全程离线。<br />
                <span class="dim">密钥只写入本机 <code>config.json</code>，不回显完整 SecretKey，也不会随导出文件带出；云端识别会把音频片段发到腾讯云。</span>
              </div>
              <label class="field"><span>腾讯云 SecretId</span><input v-model="asrSecretId" placeholder="AKID..." /></label>
              <label class="field"><span>腾讯云 SecretKey（留空 = 保持已保存的密钥{{ asrHasKey ? '（已保存）' : '（未保存）' }}）</span><input v-model="asrSecretKey" type="password" placeholder="留空则不修改" /></label>
              <label class="field"><span>地域 Region（默认 ap-guangzhou，可留空）</span><input v-model="asrRegion" placeholder="ap-guangzhou" /></label>
            </template>

            <template v-else>
              <div class="whisper-help">
                <b>whisper 是什么？需要装吗？（仅「本地 whisper.cpp」引擎需要）</b><br />
                · 只有「录音转写 / 分段转写」（语音自动变文字）需要它；<b>录屏、打标记、导出《录屏说明》都不需要 whisper</b>，不填也能用。<br />
                · 它是开源的本地语音识别程序（whisper.cpp），在本机离线跑，不联网、不上传录音。<br />
                <b>3 步配置：</b><br />
                1) 下载 Windows 版 whisper.cpp（GitHub 搜 <code>ggml-org/whisper.cpp</code> → Releases → 下载 <code>whisper-blas-bin-x64.zip</code>），解压后找到 <code>whisper-cli.exe</code>，把它的完整路径填到下面第一行；<br />
                2) 下载中文模型 <code>ggml-base.bin</code>（约 142MB，<code>https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin</code>），把文件完整路径填到下面第二行（放哪个文件夹都行）；<br />
                3) 点「自动查找常见位置」或「检测 whisper 环境」确认变成“已就位”。<br />
                <span class="dim">不想手动找路径？把 <code>whisper-cli.exe</code> 和 <code>ggml-base.bin</code> 放到本软件 exe 同目录（或同目录的 <code>models</code> 子文件夹）里，点「自动查找常见位置」会自动填入。</span>
              </div>
              <label class="field"><span>① whisper-cli.exe 路径（可留空）</span><input v-model="whisperBin" placeholder="例如 D:\whisper.cpp\build\bin\Release\whisper-cli.exe" /></label>
              <label class="field"><span>② ggml 模型路径（如 ggml-base.bin，可留空）</span><input v-model="whisperModel" placeholder="例如 D:\whisper.cpp\models\ggml-base.bin" /></label>
              <div class="env-line" :class="{ ok: whisperReady }">{{ whisperMsg || '尚未检测 whisper 环境' }}</div>
              <div class="row-btns">
                <button class="btn sm" @click="autoFindWhisper">自动查找常见位置</button>
                <button class="btn sm" @click="checkWhisper(false)">检测 whisper 环境</button>
              </div>
            </template>
          </template>

          <!-- 固定区域 -->
          <template v-else-if="setTab === 'region'">
            <p class="field-note">固定区域用于一键截取屏幕上固定位置（如行情角标 / 聊天窗口）：主界面「固定区域 ▾」、全局热键、托盘菜单「固定区域」子菜单与 GIF 区域录制都会用到。坐标是逻辑像素，相对所选显示器左上角；修改后点「保存并生效」。</p>
            <div v-if="!appSettings.regionPresets.length" class="ls-empty">还没有固定区域预设。点下方「＋ 添加预设」创建，填写名称、显示器、x1 / y1 / x2 / y2 与可选全局热键。</div>
            <div v-for="(p, i) in appSettings.regionPresets" :key="p.id || i" class="rp-card">
              <div class="rp-line">
                <input v-model="p.name" placeholder="预设名称（如：左上角行情）" aria-label="预设名称" />
                <select v-model.number="p.monitor" aria-label="显示器">
                  <option v-for="(m, mi) in monitors" :key="mi" :value="mi">显示器 {{ mi + 1 }}{{ m.isPrimary ? '（主屏）' : '' }} · {{ m.width }}×{{ m.height }}</option>
                  <option v-if="!monitors.length" :value="0">显示器 1</option>
                </select>
                <button class="btn sm" @click="testPreset(p)">截取测试</button>
                <button class="btn sm danger" @click="removePreset(i)">删除</button>
              </div>
              <div class="rp-line coords">
                <label>x1<input type="number" v-model.number="p.x1" /></label>
                <label>y1<input type="number" v-model.number="p.y1" /></label>
                <label>x2<input type="number" v-model.number="p.x2" /></label>
                <label>y2<input type="number" v-model.number="p.y2" /></label>
                <span class="rp-size">{{ Math.max(0, (p.x2 || 0) - (p.x1 || 0)) }} × {{ Math.max(0, (p.y2 || 0) - (p.y1 || 0)) }} px</span>
              </div>
              <div class="rp-line">
                <span class="field-note" style="margin:0">全局热键</span>
                <span class="kbd">{{ actionHotkeyText('region:' + p.id) }}</span>
                <button class="btn sm" :class="{ on: hotkeyRecording && hotkeyTarget === 'region:' + p.id }" @click="startHotkeyRecord('region:' + p.id)">{{ hotkeyRecording && hotkeyTarget === 'region:' + p.id ? '请按下组合键…（Esc 取消）' : '设置热键' }}</button>
                <button v-if="p.hotkey" class="btn sm" @click="clearRegionHotkey(p)">清除热键</button>
                <span v-if="actionHotkeyInfo('region:' + p.id)?.registered" class="chip">已注册</span>
              </div>
            </div>
            <div class="row-btns">
              <button class="btn sm p" @click="newPreset">＋ 添加预设</button>
            </div>
          </template>

          <!-- GIF -->
          <template v-else-if="setTab === 'gif'">
            <div class="env-line" :class="{ ok: !!(gifEnv && gifEnv.ffmpegOk) }">{{ gifEnv?.message || '正在检测内置 ffmpeg…' }}</div>
            <label class="field"><span>默认录制时长（1–15 秒）</span><input type="number" min="1" max="15" v-model.number="appSettings.gif.durationSec" /></label>
            <label class="field"><span>默认帧率 fps（5–20）</span><input type="number" min="5" max="20" v-model.number="appSettings.gif.fps" /></label>
            <label class="field"><span>默认输出宽度（0 = 原始宽度，或 160–3840）</span><input type="number" min="0" max="3840" v-model.number="appSettings.gif.width" /></label>
            <p class="field-note">这里设置的是「GIF 截图」页面打开时的默认参数；每次录制仍可在页面上临时修改。安装包已内置 ffmpeg.exe，无需另装。</p>
          </template>
        </div>
        <div class="modal-f">
          <button class="btn" @click="closeModal">关闭</button>
          <button class="liquid sm" :disabled="!appSettings" @click="saveSettings">保存并生效</button>
        </div>
      </div>

      <!-- OCR 取字结果 -->
      <div v-else-if="modal === 'ocrResult'" class="modal" style="width:min(620px,100%)" role="dialog" aria-modal="true" aria-label="文字识别结果">
        <div class="modal-h">
          <h3>文字识别结果</h3>
          <span class="modal-sub">{{ ocrResultEngine || '本机 OCR' }}<template v-if="ocrResultSource"> · {{ ocrResultSource.width }}×{{ ocrResultSource.height }}</template></span>
          <button class="icon-btn modal-x" aria-label="关闭" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <div v-if="ocrResultNote" class="env-line" :class="{ ok: !ocrResultNote.startsWith('识别失败') }">{{ ocrResultNote }}</div>
          <div v-if="ocrResultBusy" class="ov-loading">正在识别选区文字…</div>
          <template v-else>
            <p class="field-note">逐行可修改：可复制全部，或把识别文字作为可编辑文字对象送入画布；取字截图也可保存到历史库。</p>
            <div class="ocr-editor">
              <div v-for="(_, i) in ocrResultLines" :key="i" class="ocr-line-row">
                <span>{{ i + 1 }}</span>
                <input v-model="ocrResultLines[i]" :aria-label="'识别结果第 ' + (i + 1) + ' 行'" placeholder="未识别到文字" />
              </div>
            </div>
            <div class="row-btns">
              <button class="btn sm" :disabled="ocrResultBusy" @click="runOcrOnCrop">重新识别</button>
            </div>
          </template>
        </div>
        <div class="modal-f">
          <button class="btn" @click="closeModal">关闭</button>
          <span class="spacer"></span>
          <button class="btn sm" :disabled="!ocrResultText()" @click="copyOcrResult">复制全部</button>
          <button class="btn sm" :disabled="!ocrResultText()" @click="applyOcrToCanvasText">送入画布（文字对象）</button>
          <button class="liquid sm" :disabled="ocrResultSaving || !ocrResultSource" @click="saveOcrCropToHistory">{{ ocrResultSaving ? '保存中…' : '保存取字截图到历史' }}</button>
        </div>
      </div>

      <!-- 导出说明 -->
      <div v-else-if="modal === 'export'" class="modal" style="width:min(640px,100%)" role="dialog" aria-modal="true" aria-label="导出录屏说明">
        <div class="modal-h">
          <h3>导出《录屏说明.md》</h3>
          <button class="icon-btn modal-x" aria-label="关闭" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <div v-if="exportBusy" class="md-hint">正在导出… {{ exportStage }}（超过 20 秒会自动报错，不会一直等）</div>
          <div v-else-if="exportError" class="md-err">导出失败：{{ exportError }}</div>
          <template v-else-if="exportResult">
            <div class="md-info">已写入：{{ exportResult.path }}<br />截图 {{ exportResult.imageCount }} 张已复制到同级 shots/ 目录（相对路径引用，拖进 AI 对话框不裂图）</div>
            <div class="mdbox">{{ exportResult.markdown }}</div>
          </template>
        </div>
        <div class="modal-f">
          <button v-if="exportResult" class="btn" @click="openFolder(exportResult.outputDir)">打开导出文件夹</button>
          <span class="spacer"></span>
          <button class="btn" @click="closeModal">关闭</button>
          <button v-if="exportResult" class="liquid sm" @click="copyExportMd">复制全文</button>
        </div>
      </div>

      <!-- 框选截屏（工作台内） -->
      <div v-else-if="modal === 'region'" class="modal" style="width:min(960px,100%)" role="dialog" aria-modal="true" aria-label="框选截屏">
        <div class="modal-h">
          <h3>框选截屏</h3>
          <span class="modal-sub">在图上拖动鼠标框选</span>
          <button class="icon-btn modal-x" aria-label="关闭" @click="cancelRegion">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <div class="region-wrap" @mousedown="onRegionDown" @mousemove="onRegionMove" @mouseup="onRegionUp" @mouseleave="onRegionUp">
            <img ref="regionImgRef" :src="regionSrc" class="region-img" draggable="false" alt="全屏预览" />
            <div v-if="regionRect" class="region-rect" :style="{ left: regionRect.x + 'px', top: regionRect.y + 'px', width: regionRect.w + 'px', height: regionRect.h + 'px' }">
              <span class="region-size">{{ regionNaturalSize().w }} × {{ regionNaturalSize().h }}</span>
            </div>
          </div>
        </div>
        <div class="modal-f">
          <span class="field-note" style="margin:0 auto 0 0">拖动框选后点「确认框选」；不选可截取整屏</span>
          <button class="btn" @click="cancelRegion">取消</button>
          <button class="btn" @click="confirmFullShot">截取整屏</button>
          <button class="liquid sm" @click="confirmRegion">确认框选</button>
        </div>
      </div>

      <!-- 编辑讲解 -->
      <div v-else-if="modal === 'edit'" class="modal" style="width:min(460px,100%)" role="dialog" aria-modal="true" aria-label="编辑标记讲解">
        <div class="modal-h">
          <h3>编辑标记 · 讲解</h3>
          <button class="icon-btn modal-x" aria-label="关闭" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <label class="field"><span>讲解文字</span><input v-model="editText" @keydown.enter="onEditEnter" @compositionstart="editComposing = true" @compositionend="editComposing = false" /></label>
          <label class="field"><span>时间戳</span><input :value="notes[editTarget]?.time" readonly /></label>
        </div>
        <div class="modal-f">
          <button class="btn" @click="closeModal">取消</button>
          <button class="liquid sm" @click="saveEdit">保存</button>
        </div>
      </div>

      <!-- 文字标注 -->
      <div v-else-if="modal === 'text'" class="modal" style="width:min(430px,100%)" role="dialog" aria-modal="true" aria-label="添加文字标注">
        <div class="modal-h">
          <h3>添加文字标注</h3>
          <button class="icon-btn modal-x" aria-label="关闭" @click="cancelText">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <label class="field"><span>文字内容（将画在点击位置，并加入右侧清单）</span><input ref="textInputRef" v-model="textValue" @keydown.enter="onTextEnter" @compositionstart="textComposing = true" @compositionend="textComposing = false" placeholder="例如：点这里下单" /></label>
        </div>
        <div class="modal-f">
          <button class="btn" @click="cancelText">取消</button>
          <button class="liquid sm" @click="saveText">画到画布</button>
        </div>
      </div>
    </div>

    <div class="toast" :class="{ on: toastMsg }" role="status" aria-live="polite">{{ toastMsg }}</div>
  </div>
</template>
