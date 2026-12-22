<script setup lang="ts">
// 完整工作台：真实接入截屏/批注（文字/贴画/裁剪/马赛克/撤销重做）/长截图拼接/录音转写/历史库/导出
import { ref, computed, onMounted, onUnmounted, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen, emit as tauriEmit } from "@tauri-apps/api/event";
import AppConfirm from "./AppConfirm.vue";
import HistoryPane from "./HistoryPane.vue";
import StickerPanel from "./StickerPanel.vue";
import { EditorObj, ObjKind, TextStyle, StickerChoice, DEFAULT_TEXT_STYLE, newObjId } from "../editor/types";
import { drawObject, drawSelectionUi, hitHandle, Handle, topObjectAt, moveObject, resizeObject, measureText, ensureImage } from "../editor/render";

interface MonitorInfo {
  index: number; name: string; x: number; y: number;
  width: number; height: number; scaleFactor: number; isPrimary: boolean;
}
interface AppPaths {
  root: string; captureDir: string; historyDir: string; exportDir: string; recordingDir: string; stickerDir?: string;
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
interface AiPackResult { dir: string; imagePath: string; notePath: string; promptText: string }
interface StorageSettings { endpoint: string; region: string; bucket: string; accessKey: string; secretKey: string; publicBaseUrl: string; expireDays: number }
interface AiLinkStatus { configured: boolean; missing: string[]; expireDays: number }
interface AiLinkResult { promptText: string; noteUrl: string; fileUrl: string; manifestUrl: string; expireAt: string; dir: string; uploadedBytes: number; warning?: string }
interface AiLinkProgress { stage: string; file: string; uploadedBytes: number; totalBytes: number; percent: number }
interface Snapshot { data: ImageData; w: number; h: number }
interface HotkeyInfo { hotkey: string; registered: boolean; message: string }
interface RecordingStart { id: string; dir: string; videoPath: string; systemAudioPath: string | null; micPath: string | null; startedAtMs: number; systemAudioMessage: string; micMessage: string }
interface RecordingStop { id: string; dir: string; videoPath: string; savedPath?: string | null; systemAudioPath: string | null; micPath: string | null; durationSec: number; videoBytes: number; message: string }
interface AudioStart { id: string; dir: string; startedAtMs: number; micPath: string | null; systemAudioPath: string | null; message: string }
interface AudioStop { id: string; dir: string; wavPath: string; durationSec: number; micPath: string | null; systemAudioPath: string | null; message: string }
interface AudioLevel { mic: number; system: number }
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
interface ShortcutsSettings { overlay: string; delayShot: string; directOcr: string; recordMark: string; fullShot: string; recordToggle: string; longShot: string }
interface RegionPreset { id: string; name: string; monitor: number; x1: number; y1: number; x2: number; y2: number; hotkey: string }
interface AppSettings {
  capture: CaptureSettings; sticker: StickerSettings; gif: GifSettings; ocr: OcrSettings;
  translate: TranslateSettings; shortcuts: ShortcutsSettings; textStyle: TextStyle; regionPresets: RegionPreset[];
  storage: StorageSettings;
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
let unlistenTrayStartRec: (() => void) | null = null;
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
// 录制标记位置：写成人话，如「录制到 1 分 23 秒处」
function fmtMarkTime(sec: number) {
  const s = Math.max(0, Math.round(sec));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), ss = s % 60;
  if (h > 0) return `录制到 ${h} 小时 ${m} 分 ${ss} 秒处`;
  if (m > 0) return `录制到 ${m} 分 ${ss} 秒处`;
  return `录制到第 ${ss} 秒处`;
}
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
// 应用内确认（替代系统 confirm 大弹窗，尺寸贴合主窗）
const confirmMsg = ref("");
let confirmResolve: ((v: boolean) => void) | null = null;
function askConfirm(message: string): Promise<boolean> {
  confirmMsg.value = message;
  return new Promise((resolve) => { confirmResolve = resolve; });
}
function settleConfirm(v: boolean) {
  confirmMsg.value = "";
  const r = confirmResolve; confirmResolve = null;
  if (r) r(v);
}
// 三处同步广播：截屏/录屏/删除/撤销后通知小窗与历史库一起刷新
function broadcastAssetsChanged() { void tauriEmit("assets-changed").catch(() => {}); }
// 删除撤销条：60 秒倒计时；点 × 只关提示，暂存保留到到期真删（防误点）
interface TrashResult { ok: boolean; message: string; trashId: string | null; count: number; expiresInSec: number }
interface UndoEntry { trashId: string; count: number; left: number }
const undoList = ref<UndoEntry[]>([]);
let undoTimer: ReturnType<typeof setInterval> | null = null;
function pushUndo(trashId: string | null, count: number) {
  if (!trashId) return;
  undoList.value = [...undoList.value, { trashId, count, left: 60 }];
  if (!undoTimer) {
    undoTimer = setInterval(() => {
      undoList.value = undoList.value
        .map((u) => ({ ...u, left: u.left - 1 }))
        .filter((u) => u.left > 0);
      if (!undoList.value.length && undoTimer) { clearInterval(undoTimer); undoTimer = null; }
    }, 1000);
  }
}
async function doUndo(u: UndoEntry) {
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
  try {
    const r = await invoke<{ ok: boolean; message: string }>("undo_trash", { trashId: u.trashId });
    toast(r.message);
    await loadHistory();
    await loadRecordings();
    broadcastAssetsChanged();
  } catch (e) { toast("撤销失败：" + e); }
}
function dismissUndo(u: UndoEntry) {
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
}
function onHistoryUndo(r: TrashResult) {
  pushUndo(r.trashId, r.count);
}
function setMode(m: "shot" | "long" | "voice" | "history" | "gif") {
  mode.value = m;
  if (m === "history") loadHistory();
  if (m === "voice") { checkWhisper(true); void loadRecordings(); }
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
  // 优先 Rust show_main_window：unminimize+show+focus。只用 JS show() 时，
  // 主窗处于最小化状态不会还原，看起来像「点了没弹窗」（小窗添加区域即此坑）。
  try {
    await invoke("show_main_window");
  } catch {
    try {
      const w = getCurrentWindow();
      await w.unminimize();
      await w.show();
      await w.setFocus();
    } catch { /* ignore */ }
  }
}
function minimizeWindow() { getCurrentWindow().minimize().catch((e) => toast("最小化失败：" + e)); }
function toggleMaximize() { getCurrentWindow().toggleMaximize().catch((e) => toast("最大化失败：" + e)); }
function closeWindow() { getCurrentWindow().close(); }
// 画布放大：收起侧栏/顶栏/标记卡 + 窗口最大化，画布占满；还原恢复原布局与窗口大小
const canvasFull = ref(false);
let canvasFullMaximizedByUs = false;
async function toggleCanvasFull() {
  const win = getCurrentWindow();
  if (!canvasFull.value) {
    canvasFull.value = true;
    try {
      if (!(await win.isMaximized())) { await win.maximize(); canvasFullMaximizedByUs = true; }
    } catch { /* 最大化失败也只收起栏位 */ }
    toast("画布已放大占满窗口：点「还原画布」或按 Esc 恢复");
  } else {
    canvasFull.value = false;
    if (canvasFullMaximizedByUs) {
      canvasFullMaximizedByUs = false;
      try { await win.unmaximize(); } catch { /* ignore */ }
    }
  }
}

// ===== 画布与绘制（位图底 + 可编辑对象层：序号/贴纸/文字样式/翻译叠加） =====
const canvasRef = ref<HTMLCanvasElement | null>(null);
const textInputRef = ref<HTMLInputElement | null>(null);
let textCursorPos: number | null = null;
function rememberTextCursor() {
  const el = textInputRef.value;
  if (el && typeof el.selectionStart === "number") textCursorPos = el.selectionStart;
}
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

// ---- 主画布缩放 / 平移（滚轮缩放、按钮、选择工具左键/中键拖动）----
const SHOT_ZOOM_MAX = 8;
const shotViewRef = ref<HTMLElement | null>(null);     // .canvas-view（量可用宽度）
const shotScrollRef = ref<HTMLElement | null>(null);   // .canvas-scroll（真正滚动/平移的容器）
const shotNW = ref(0);      // 画布自然宽（图像像素）
const shotNH = ref(0);      // 画布自然高
const shotZoom = ref(0);    // 0 = 适应窗口；>0 = 相对自然像素的缩放倍数（1 = 100%）
const shotViewW = ref(0);
const winH = ref(typeof window !== "undefined" ? window.innerHeight : 800);
let shotPanning = false, shotPanX = 0, shotPanY = 0, shotPanSL = 0, shotPanST = 0;
let shotObjDrag = false; // 本次按下点中了对象/手柄（拖对象），不要同时平移画布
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
  // 中键随时拖；左键在「选择」工具且没点中对象时拖动画布平移（放大后最顺手）
  const leftPan = e.button === 0 && tool.value === "cursor" && !shotObjDrag;
  if ((e.button !== 1 && !leftPan) || !hasShot.value) return;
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

// 截取整屏 = 截当前画面原样：不藏主窗、不藏小窗、不最小化，
// 屏幕上现在是什么样就截什么样（主窗/小窗在画面里也照截）。
// 主窗按钮、左侧快捷操作、小窗「截取整屏」共用；截完再把主窗带到前面进画布标注。
let takeShotBusy = false;
async function takeShot() {
  if (takeShotBusy) return;
  takeShotBusy = true;
  try {
    const dataUrl = await invoke<string>("capture_full_base64", { monitor: currentMonitorArg() });
    const img = await loadImage(dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, "");
    // 截后不弹主窗打断当前工作：画布后台载入，只进小窗+右侧预览同步
    // 整屏截完立即落盘入批次（小窗实时同步，连截后回窗口统一编辑）
    await completeShotFlow(img, "full");
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    toast(`已截取当前画面 ${img.naturalWidth}×${img.naturalHeight} 并加入小窗，选工具后在图上拖动`);
  } catch (e) { toast("截屏失败：" + e); }
  finally { takeShotBusy = false; }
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
/** 文字标注边界钳制：按图片剩余宽度自动换行测高，位置钳制在图片范围内，不溢出画面 */
function clampTextObj(o: EditorObj) {
  if (!baseCanvas || !o.style) return;
  const W = baseCanvas.width, H = baseCanvas.height;
  o.x = Math.max(0, Math.min(o.x, Math.max(0, W - 120)));
  o.y = Math.max(0, o.y);
  const maxW = Math.max(120, W - o.x);
  const m = measureText(o.text || "", o.style, maxW);
  o.w = Math.min(m.w, maxW); o.h = m.h;
  if (o.x + o.w > W) o.x = Math.max(0, W - o.w);
  if (o.y + o.h > H) o.y = Math.max(0, H - o.h);
}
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
  textCursorPos = null;
  textVoiceMsg.value = "";
  modal.value = "text";
  nextTick(() => textInputRef.value?.focus());
}
function saveText() {
  if (textVoiceState.value !== "idle") { toast("语音输入进行中：先点「停止并转写」再保存"); return; }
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
      clampTextObj(o);
      commitObjects(before);
      addNote(`编辑文字：「${text.split("\n")[0].slice(0, 24)}」`);
      toast("已更新文字标注");
    }
  } else if (pendingTextPos) {
    const pos = pendingTextPos;
    const before = clone(objects.value);
    const obj: EditorObj = {
      id: newObjId(), kind: "text", text, style: { ...st }, color: st.color, width: Number(lineWidth.value),
      x: pos.x, y: pos.y, w: 0, h: 0,
    };
    clampTextObj(obj);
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
function cancelText() {
  if (textVoiceState.value !== "idle") { toast("语音输入进行中：先点「停止并转写」再取消"); return; }
  pendingTextPos = null; editingTextId = null; closeModal();
}

/** 把当前文字样式应用到选中的文字对象（实时预览），不单独压入撤销栈 */
function applyTextStyleToSelected() {
  const sel = objects.value.find((o) => o.id === selectedId.value && o.kind === "text");
  if (!sel || !sel.style) return;
  sel.style = { ...textStyle.value };
  sel.color = textStyle.value.color;
  clampTextObj(sel);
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
        dragBefore = clone(objects.value); dragStart = p; drawMode = "resize"; shotObjDrag = true;
        return;
      }
    }
    const hit = topObjectAt(objects.value, p.x, p.y);
    if (hit) {
      selectedId.value = hit.id;
      dragObjId = hit.id; dragOrig = clone(hit);
      dragBefore = clone(objects.value); dragStart = p; drawMode = "move"; shotObjDrag = true;
      // 选中文字对象时把它的样式载入样式条；双击可改内容
      if (hit.kind === "text" && hit.style) { textStyle.value = { ...hit.style }; toast("已选中文字标注：双击改内容，可拖动/拖角缩放/Delete 删除，Ctrl+Z 回退"); }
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
    if (o && o.kind === "text") clampTextObj(o);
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
function onWinUp() { shotPanning = false; shotObjDrag = false; if (drawMode) finishDraw(); }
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
    } else if (register && !saveHistoryOn) {
      if (showToast) toast("已保存 PNG（设置中「保存历史」已关闭，未写入历史库）");
    }
    // 入批次与「保存历史」开关解耦：保存即进小窗
    if (register && toBatch) {
      try {
        await invoke("add_batch_item", { path, width: flat.width, height: flat.height, kind: "image" });
        const list = await invoke<unknown[]>("list_batch");
        batchCount = list.length;
        await invoke("show_tray").catch(() => { /* 托盘显示失败不阻断保存 */ });
      } catch (e) { toast("加入小窗失败：" + e); }
      await refreshSideAssets();
      broadcastAssetsChanged();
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
    await completeShotFlow(out, "overlay");
    toast(`已框选 ${sw}×${sh} 并送入画布、加入小窗`);
  } catch (e) { toast("框选失败：" + e); }
}
async function confirmFullShot() {
  if (!regionSrc.value) return;
  try {
    const img = await loadImage(regionSrc.value);
    modal.value = null; regionSrc.value = ""; regionRect.value = null;
    await putImageToCanvas(img, "");
    await completeShotFlow(img, "full");
    toast(`已截取整屏 ${img.naturalWidth}×${img.naturalHeight} 并加入小窗`);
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
/** 设置页傻瓜链接：用系统默认浏览器打开官方控制台/下载页 */
async function openExternal(url: string) {
  try { const msg = await invoke<string>("open_url", { url }); toast(msg); }
  catch (e) { toast("打开链接失败：" + e); }
}
const EXT_LINKS = {
  camKey: "https://console.cloud.tencent.com/cam/capi",
  camUser: "https://console.cloud.tencent.com/cam/user",
  cos: "https://console.cloud.tencent.com/cos5",
  ocr: "https://console.cloud.tencent.com/ocr",
  asr: "https://console.cloud.tencent.com/asr",
  tmt: "https://console.cloud.tencent.com/tmt",
  whisperReleases: "https://github.com/ggml-org/whisper.cpp/releases",
  whisperModel: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
};
// ===== AI 链接包：配置了对象存储就上传生成直链；未配置保留本地打包并提示去设置 =====
const packBusy = ref(false);
const lastPackDir = ref("");
const packProgress = ref<AiLinkProgress | null>(null);
let unlistenAiLink: (() => void) | null = null;
async function ensureAiLinkListener() {
  if (unlistenAiLink) return;
  unlistenAiLink = await listen<AiLinkProgress>("ai-link-progress", (e) => { packProgress.value = e.payload; });
}
/** 公开访问域名是否明显填错（像是控制台登录地址）：带 login 路径 / username 参数 / 查询串 */
function publicBaseLooksWrong(v: string): boolean {
  const s = (v || "").trim().toLowerCase();
  return !!s && (s.includes("cloud.tencent.com/login") || s.includes("username=") || s.includes("?"));
}
/** COS 桶名后缀应是 10 位 APPID；填错返回人话提示，非 COS 存储不校验 */
function bucketSuffixProblem(): string {
  const st = appSettings.value?.storage;
  if (!st || !st.endpoint.toLowerCase().includes("myqcloud.com")) return "";
  const b = st.bucket.trim();
  if (!b) return "";
  const suffix = b.slice(b.lastIndexOf("-") + 1);
  return /^\d{10}$/.test(suffix)
    ? ""
    : "Bucket 后缀应是 10 位 APPID，不是主账号 ID，去 COS 控制台存储桶列表复制完整桶名";
}
async function cancelAiLink() {
  try { toast(await invoke<string>("cancel_ai_link_upload")); } catch (e) { toast("取消失败：" + e); }
}
async function uploadAiLink(params: Record<string, unknown>): Promise<boolean> {
  const st = await invoke<AiLinkStatus>("ai_link_status");
  if (!st.configured) return false;
  await ensureAiLinkListener();
  packProgress.value = null;
  const res = await invoke<AiLinkResult>("upload_ai_link_pack", { params });
  lastPackDir.value = res.dir;
  await copyText(res.promptText, `AI 链接包已生成并复制提示文本（${res.expireAt} 过期），粘贴到任意 AI 对话即可`);
  toast("链接包完成：" + res.noteUrl);
  if (res.warning) toast(res.warning);
  return true;
}
async function packForAi() {
  if (!hasShot.value) { toast("请先截屏"); return; }
  if (packBusy.value) return;
  packBusy.value = true;
  try {
    const flat = flattenCanvas();
    const annotations = objects.value
      .filter((o) => o.kind === "text" && (o.text || "").trim())
      .map((o) => (o.text || "").trim());
    const done = await uploadAiLink({
      title: "截图",
      imageDataUrl: flat.toDataURL("image/png"),
      width: flat.width,
      height: flat.height,
      annotations,
      notes: notes.value.map((n) => n.text),
      ocrText: ocrResultText(),
      transcript: "",
    });
    if (!done) {
      const res = await withTimeout(
        invoke<AiPackResult>("pack_for_ai", {
          params: {
            dataUrl: flat.toDataURL("image/png"),
            width: flat.width,
            height: flat.height,
            annotations,
            notes: notes.value.map((n) => n.text),
            ocrText: ocrResultText(),
          },
        }),
        30000,
        "打包超时：画布过大或导出目录不可写，可先裁剪画布或在设置里打开导出目录检查",
      );
      lastPackDir.value = res.dir;
      await copyText(res.promptText, "已本地打包并复制提示文本（本地路径，非公网链接）");
      toast("想生成能发给 AI 的链接：到设置 → AI 链接包填对象存储配置");
    }
  } catch (e) {
    toast("打包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}
// 录屏结果生成链接包：原视频 + 转写稿 + 标记讲解，视频自动抽关键帧拼图
async function packRecordingForAi() {
  const r = recVideoResult.value;
  if (!r) { toast("还没有录屏结果"); return; }
  if (packBusy.value) return;
  packBusy.value = true;
  try {
    const parts: string[] = [];
    if (sessionAsr.value?.intro) parts.push("【开场】\n" + sessionAsr.value.intro);
    if (sessionAsr.value?.transcript) parts.push("【口述全文】\n" + sessionAsr.value.transcript);
    const done = await uploadAiLink({
      title: "录屏",
      filePath: r.savedPath || r.videoPath,
      annotations: [],
      notes: sessionMarks.value.map((m) => `#${m.index} ${m.text}`),
      ocrText: "",
      transcript: parts.join("\n\n"),
    });
    if (!done) {
      toast("未配置对象存储：到设置 → AI 链接包填写后，就能把录屏生成链接发给 AI");
      openSettings("ailink");
    }
  } catch (e) {
    toast("生成链接包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}
// 任意大文件生成链接包（设置页入口）
async function packAnyFileForAi() {
  if (packBusy.value) return;
  const problem = bucketSuffixProblem();
  if (problem) { toast(problem); return; }
  if (!(await saveAppSettings(true))) return;
  const file = await invoke<string | null>("pick_any_file");
  if (!file) return;
  packBusy.value = true;
  try {
    const done = await uploadAiLink({
      title: "",
      filePath: file,
      annotations: [],
      notes: [],
      ocrText: "",
      transcript: "",
    });
    if (!done) toast("未配置对象存储：先在本页填好配置并保存");
  } catch (e) {
    toast("生成链接包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}
// ===== AI 链接包：一键粘贴填入（整段文本解析到七个框，不自动保存） =====
const aiLinkPasteText = ref("");
const aiLinkPasteMsg = ref("");
const AI_LINK_TEMPLATE = [
  "Endpoint: https://cos.ap-guangzhou.myqcloud.com",
  "Region: ap-guangzhou",
  "Bucket: ai-link-pack-1250000000",
  "AccessKey: AKIDxxxx",
  "SecretKey: xxxx",
  "公开访问域名:",
  "过期天数: 7",
].join("\n");
async function copyAiLinkTemplate() {
  await copyText(AI_LINK_TEMPLATE, "填写模板已复制，改成你的值再整段粘回来");
}
function parseAiLinkPaste() {
  const st = appSettings.value?.storage;
  if (!st) { toast("设置还没加载好，稍等再试"); return; }
  const text = aiLinkPasteText.value.trim();
  if (!text) { toast("先把整段配置粘进上面的框，再点解析"); return; }
  type Key = "endpoint" | "region" | "bucket" | "accessKey" | "secretKey" | "publicBaseUrl" | "expireDays";
  const defs: { key: Key; name: string; aliases: string[] }[] = [
    { key: "endpoint", name: "Endpoint", aliases: ["endpoint", "端点", "访问端点", "服务地址", "s3endpoint"] },
    { key: "region", name: "Region", aliases: ["region", "地域", "区域", "地区"] },
    { key: "bucket", name: "Bucket", aliases: ["bucket", "bucketname", "存储桶", "存储桶名称", "桶", "桶名"] },
    { key: "accessKey", name: "AccessKey", aliases: ["accesskey", "accesskeyid", "secretid", "访问密钥id", "密钥id"] },
    { key: "secretKey", name: "SecretKey", aliases: ["secretkey", "访问密钥", "密钥"] },
    { key: "publicBaseUrl", name: "公开访问域名", aliases: ["publicbaseurl", "公开访问域名", "公开域名", "自定义域名", "访问域名", "cdn域名"] },
    { key: "expireDays", name: "过期天数", aliases: ["expiredays", "过期天数", "链接过期天数", "有效天数"] },
  ];
  const norm = (v: string) => v.toLowerCase().replace(/[\s_-]/g, "");
  const found = new Map<Key, string>();
  for (const line of text.split(/\r?\n/)) {
    const m = line.match(/^\s*([^:=：＝]{1,30}?)\s*[:=：＝]\s*(.*?)\s*$/);
    if (!m) continue;
    const label = norm(m[1].replace(/^[-*•\d.、\s]+/, ""));
    const def = defs.find((d) => d.aliases.some((a) => norm(a) === label));
    if (!def) continue;
    const value = m[2].replace(/^["'`]|["'`,;；]$/g, "").trim();
    if (value || def.key === "publicBaseUrl") found.set(def.key, value);
  }
  // 没写标签时尽量从整段里认：COS 桶域名 / 地域代码 / 桶名 / AKID
  if (!found.has("bucket") || !found.has("region") || !found.has("endpoint")) {
    const cos = text.match(/([a-z0-9][a-z0-9-]*)\.cos\.([a-z]{2}-[a-z]+)\.myqcloud\.com/i);
    if (cos) {
      if (!found.has("bucket")) found.set("bucket", cos[1]);
      if (!found.has("region")) found.set("region", cos[2]);
      if (!found.has("endpoint")) found.set("endpoint", `https://cos.${cos[2]}.myqcloud.com`);
    }
  }
  if (!found.has("endpoint") || !found.has("region")) {
    const ep = text.match(/cos\.([a-z]{2}-[a-z]+)\.myqcloud\.com/i);
    if (ep) {
      if (!found.has("endpoint")) found.set("endpoint", `https://cos.${ep[1]}.myqcloud.com`);
      if (!found.has("region")) found.set("region", ep[1]);
    }
  }
  if (!found.has("region")) {
    const r = text.match(/\b(ap-[a-z]+|auto)\b/i);
    if (r) found.set("region", r[1].toLowerCase());
  }
  if (!found.has("bucket")) {
    const b = text.match(/\b([a-z0-9][a-z0-9-]*-\d{10})\b/i);
    if (b) found.set("bucket", b[1]);
  }
  if (!found.has("accessKey")) {
    const ak = text.match(/\b(AKID[A-Za-z0-9]{16,})\b/);
    if (ak) found.set("accessKey", ak[1]);
  }
  if (!found.size) {
    aiLinkPasteMsg.value = "没识别到任何一项。点「复制填写模板」，照模板格式改好再整段粘进来。";
    toast("没识别到配置项，检查一下格式");
    return;
  }
  const warnings: string[] = [];
  for (const def of defs) {
    if (!found.has(def.key)) continue;
    let v = found.get(def.key) || "";
    if (def.key === "expireDays") {
      const n = parseInt(v, 10);
      if (Number.isFinite(n)) st.expireDays = Math.min(90, Math.max(1, n));
      continue;
    }
    if (def.key === "endpoint" && v && !/^https?:\/\//i.test(v)) v = "https://" + v;
    if (def.key === "endpoint" || def.key === "publicBaseUrl") v = v.replace(/\/+$/, "");
    st[def.key] = v;
  }
  if (/\d{12}$/.test(st.bucket)) warnings.push("Bucket 以 12 位数字结尾，像主账号 ID 不是桶的 APPID（正常是 10 位），去 COS 控制台存储桶列表核对完整桶名");
  if (/login|subaccount/i.test(st.publicBaseUrl)) warnings.push("公开访问域名里有登录地址字样，这是错的，应该清空这一项");
  const filled = defs.filter((d) => found.has(d.key)).map((d) => d.name);
  const missing = defs.filter((d) => !found.has(d.key)).map((d) => d.name);
  aiLinkPasteText.value = "";
  aiLinkPasteMsg.value = `已填入：${filled.join("、")}。` +
    (missing.length ? `没识别到：${missing.join("、")}（保持原值，公开访问域名可留空）。` : "七项全识别到了。") +
    (warnings.length ? "注意：" + warnings.join("；") + "。" : "") +
    "检查无误后点右下角「保存并生效」，再点「测试连接」。粘贴框已清空，免得密钥留在屏幕上。";
  toast(`已填入 ${filled.length} 项，确认后记得保存`);
}
const aiLinkTestMsg = ref("");
async function testAiLink() {
  const problem = bucketSuffixProblem();
  if (problem) { aiLinkTestMsg.value = "测试失败：" + problem; return; }
  aiLinkTestMsg.value = "正在保存设置并测试连接…";
  if (!(await saveAppSettings(true))) { aiLinkTestMsg.value = "设置保存失败，先点右下角「保存并生效」再测试"; return; }
  try {
    aiLinkTestMsg.value = await invoke<string>("ai_link_test");
  } catch (e) {
    aiLinkTestMsg.value = "测试失败：" + (e instanceof Error ? e.message : String(e));
  }
}
function dirOf(p: string) {
  const i = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return i > 0 ? p.slice(0, i) : p;
}

// ===== 历史库（列表/置顶/另存/导入/批量删 由 HistoryPane 负责） =====
function onHistoryChanged() {
  void refreshSideAssets();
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
    currentAssetId.value = a.id;
    toast("已打开历史截图，可继续标注（Ctrl+Z 回退，双击文字改内容）");
  } catch (e) { toast("打开失败：" + e); }
}

// ===== 右侧「截图历史预览」面板（替代原标记·讲解清单）=====
const sideAssets = ref<AssetRecord[]>([]);
const sideThumbs = ref<Record<string, string>>({});
const sideChecked = ref<string[]>([]);
const currentAssetId = ref("");
const sideBusy = ref(false);
let sideFingerprint = "";
async function refreshSideAssets() {
  try {
    const list = await invoke<AssetRecord[]>("list_assets");
    // 防闪：指纹（id+路径）没变就不换数组、不重渲染，只补缺的缩略图
    const fp = list.map((a) => a.id + "|" + a.path).join("\n");
    if (fp !== sideFingerprint) { sideFingerprint = fp; sideAssets.value = list; }
    historyCount.value = list.length;
    const alive = new Set(list.map((a) => a.id));
    sideChecked.value = sideChecked.value.filter((id) => alive.has(id));
    // 缩略图逐张懒加载（只补缺的，避免每次刷新全量重读）
    for (const a of list.slice(0, 60)) {
      if (sideThumbs.value[a.id]) continue;
      try {
        const url = await invoke<string>("read_image_base64", { path: a.thumb || a.path });
        sideThumbs.value = { ...sideThumbs.value, [a.id]: url };
      } catch { /* 文件丢失留占位 */ }
    }
  } catch { /* 历史库读取失败不阻断画布 */ }
}
function toggleSideCheck(id: string) {
  sideChecked.value = sideChecked.value.includes(id)
    ? sideChecked.value.filter((x) => x !== id)
    : [...sideChecked.value, id];
}
// 勾选框按住下拉扫过一排：连续多选（起点在勾选框，扫过缩略图即按起点状态勾/取消）
let sideDragSel: { value: boolean; visited: Set<string> } | null = null;
function applySideDragSel(id: string) {
  if (!sideDragSel || sideDragSel.visited.has(id)) return;
  sideDragSel.visited.add(id);
  const has = sideChecked.value.includes(id);
  if (sideDragSel.value && !has) sideChecked.value = [...sideChecked.value, id];
  if (!sideDragSel.value && has) sideChecked.value = sideChecked.value.filter((x) => x !== id);
}
function onSideCheckPointerDown(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  sideDragSel = { value: !sideChecked.value.includes(id), visited: new Set() };
  applySideDragSel(id);
  const up = () => {
    sideDragSel = null;
    window.removeEventListener("pointerup", up);
  };
  window.addEventListener("pointerup", up);
}
function onSideThumbPointerEnter(id: string) {
  applySideDragSel(id);
}
/** 批量删除：勾选图原文件进暂存区，60 秒内可撤销 */
async function batchDeleteSide() {
  const sel = sideCheckedAssets();
  if (!sel.length) { toast("先在右侧历史预览里勾选要删除的截图"); return; }
  if (sideBusy.value) return;
  if (!(await askConfirm(`删除选中的 ${sel.length} 张截图原文件？\n60 秒内可撤销，超时真删。`))) return;
  sideBusy.value = true;
  try {
    const r = await invoke<TrashResult>("delete_assets", { ids: sel.map((a) => a.id) });
    toast(r.message);
    pushUndo(r.trashId, r.count);
    sideChecked.value = [];
    if (sel.some((a) => a.id === currentAssetId.value)) currentAssetId.value = "";
    await loadHistory();
    broadcastAssetsChanged();
  } catch (e) { toast("批量删除失败：" + e); }
  finally { sideBusy.value = false; }
}
function sideCheckedAssets(): AssetRecord[] {
  return sideAssets.value.filter((a) => sideChecked.value.includes(a.id));
}
function assetFileName(path: string) {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i >= 0 ? path.slice(i + 1) : path;
}
/** 批量下载本地：勾选截图复制到导出目录，完成后打开目录定位第一张 */
async function batchDownloadLocal() {
  const sel = sideCheckedAssets();
  if (!sel.length) { toast("先在右侧历史预览里勾选要下载的截图"); return; }
  if (sideBusy.value) return;
  sideBusy.value = true;
  try {
    const paths = appPaths.value || await invoke<AppPaths>("get_app_paths");
    appPaths.value = paths;
    const sep = paths.exportDir.includes("\\") ? "\\" : "/";
    let ok = 0; let firstOut = "";
    const used = new Set<string>();
    for (const a of sel) {
      let name = assetFileName(a.path) || `${a.id}.png`;
      if (used.has(name)) name = `${a.id.slice(0, 8)}-${name}`;
      used.add(name);
      try {
        const out = await invoke<string>("save_asset_as", { id: a.id, dest: paths.exportDir + sep + name });
        ok += 1; if (!firstOut) firstOut = out;
      } catch (e) { toast(`下载失败（${name}）：${e}`); }
    }
    if (ok) {
      toast(`已批量下载 ${ok} 张到导出目录`);
      if (firstOut) await openFolder(firstOut);
    }
  } catch (e) { toast("批量下载失败：" + e); }
  finally { sideBusy.value = false; }
}
/** 批量 AI 打包链接：勾选截图打成一个链接包上传；未配置存储时提示去设置 */
async function batchPackForAi() {
  const sel = sideCheckedAssets();
  if (!sel.length) { toast("先在右侧历史预览里勾选要打包的截图"); return; }
  if (packBusy.value || sideBusy.value) return;
  packBusy.value = true;
  try {
    const annotations = objects.value
      .filter((o) => o.kind === "text" && (o.text || "").trim())
      .map((o) => (o.text || "").trim());
    const done = await uploadAiLink({
      title: `批量截图（${sel.length} 张）`,
      filePaths: sel.map((a) => a.path),
      annotations,
      notes: notes.value.map((n) => n.text),
      ocrText: "",
      transcript: "",
    });
    if (!done) {
      toast("未配置对象存储：到设置 → AI 链接包填写后，就能批量生成链接发给 AI");
      openSettings("ailink");
    }
  } catch (e) {
    toast("批量打包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}

// ===== 多选自由拼接：小窗/右侧预览/历史库勾选 ≥2 张，画布上自由拖动/缩放/层级 =====
interface CollageItem { id: string; path: string; src: string; img: HTMLImageElement; nw: number; nh: number; x: number; y: number; w: number }
const collageOpen = ref(false);
const collageItems = ref<CollageItem[]>([]);
const collageSel = ref("");
const collageBg = ref<"white" | "black" | "transparent">("white");
const collageBusy = ref(false);
const collageView = ref(0.5);
const collageStageRef = ref<HTMLElement | null>(null);
function collageH(it: CollageItem) { return it.w * it.nh / Math.max(1, it.nw); }
function collageBBox() {
  const items = collageItems.value;
  if (!items.length) return { x: 0, y: 0, w: 1, h: 1 };
  const x = Math.min(...items.map((i) => i.x)), y = Math.min(...items.map((i) => i.y));
  const r = Math.max(...items.map((i) => i.x + i.w)), b = Math.max(...items.map((i) => i.y + collageH(i)));
  return { x, y, w: Math.max(1, r - x), h: Math.max(1, b - y) };
}
function collageFit() {
  const stage = collageStageRef.value;
  const bb = collageBBox();
  const sw = stage?.clientWidth || 900, sh = stage?.clientHeight || 560;
  collageView.value = Math.min(1.5, Math.max(0.02, Math.min((sw - 48) / bb.w, (sh - 48) / bb.h)));
}
function collageArrange(kind: "grid" | "vertical" | "horizontal") {
  const items = collageItems.value;
  const gap = 16;
  if (kind === "vertical") {
    const w = Math.min(1400, Math.max(...items.map((i) => i.w)));
    let y = 0;
    for (const it of items) { it.w = w; it.x = 0; it.y = y; y += collageH(it) + gap; }
  } else if (kind === "horizontal") {
    const h = Math.min(1400, Math.max(...items.map((i) => collageH(i))));
    let x = 0;
    for (const it of items) { it.w = h * it.nw / Math.max(1, it.nh); it.x = x; it.y = 0; x += it.w + gap; }
  } else {
    const cols = Math.ceil(Math.sqrt(items.length));
    const colW = Math.min(900, Math.max(...items.map((i) => i.w)));
    const colY = Array.from({ length: cols }, () => 0);
    items.forEach((it, idx) => {
      const c = idx % cols;
      it.w = colW; it.x = c * (colW + gap); it.y = colY[c];
      colY[c] += collageH(it) + gap;
    });
  }
  collageItems.value = [...items];
  void nextTick(collageFit);
}
async function openCollage(paths: string[]) {
  const uniq = [...new Set(paths)].filter(Boolean);
  if (uniq.length < 2) { toast("先勾选至少 2 张图片再拼接"); return; }
  collageBusy.value = true;
  try {
    const items: CollageItem[] = [];
    for (const path of uniq) {
      const src = await invoke<string>("read_image_base64", { path });
      const img = await loadImage(src);
      items.push({
        id: path + "#" + items.length, path, src, img,
        nw: img.naturalWidth, nh: img.naturalHeight,
        x: 0, y: 0, w: Math.min(900, img.naturalWidth),
      });
    }
    collageItems.value = items;
    collageSel.value = items[0]?.id || "";
    collageOpen.value = true;
    await nextTick();
    collageArrange("grid");
    toast(`自由拼接：${items.length} 张已上画布，拖动摆放、拖右下角缩放、滚轮缩放选中图`);
  } catch (e) { toast("打开拼接失败：" + e); }
  finally { collageBusy.value = false; }
}
function closeCollage() { collageOpen.value = false; collageItems.value = []; collageSel.value = ""; }
function collageLayer(dir: 1 | -1) {
  const items = [...collageItems.value];
  const i = items.findIndex((x) => x.id === collageSel.value);
  const j = i + dir;
  if (i < 0 || j < 0 || j >= items.length) return;
  [items[i], items[j]] = [items[j], items[i]];
  collageItems.value = items;
}
function collageRemove() {
  collageItems.value = collageItems.value.filter((x) => x.id !== collageSel.value);
  collageSel.value = collageItems.value[collageItems.value.length - 1]?.id || "";
  if (!collageItems.value.length) closeCollage();
}
let collageDrag: { id: string; mode: "move" | "resize"; sx: number; sy: number; x: number; y: number; w: number } | null = null;
function onCollagePointerDown(e: PointerEvent, it: CollageItem, mode: "move" | "resize") {
  e.preventDefault(); e.stopPropagation();
  collageSel.value = it.id;
  collageDrag = { id: it.id, mode, sx: e.clientX, sy: e.clientY, x: it.x, y: it.y, w: it.w };
  const move = (ev: PointerEvent) => {
    if (!collageDrag) return;
    const target = collageItems.value.find((x) => x.id === collageDrag!.id);
    if (!target) return;
    const dx = (ev.clientX - collageDrag.sx) / collageView.value;
    const dy = (ev.clientY - collageDrag.sy) / collageView.value;
    if (collageDrag.mode === "move") { target.x = collageDrag.x + dx; target.y = collageDrag.y + dy; }
    else target.w = Math.max(40, collageDrag.w + dx);
    collageItems.value = [...collageItems.value];
  };
  const up = () => {
    collageDrag = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
}
function onCollageWheel(e: WheelEvent, it: CollageItem) {
  e.preventDefault();
  collageSel.value = it.id;
  it.w = Math.max(40, Math.min(8000, it.w * (e.deltaY < 0 ? 1.08 : 0.92)));
  collageItems.value = [...collageItems.value];
}
async function exportCollage() {
  if (collageItems.value.length < 1 || collageBusy.value) return;
  const bb = collageBBox();
  const W = Math.round(bb.w), H = Math.round(bb.h);
  if (W > 30000 || H > 30000 || W * H > 120_000_000) { toast(`拼图 ${W}×${H} 太大了，请缩小图片再导出`); return; }
  collageBusy.value = true;
  try {
    const canvas = document.createElement("canvas");
    canvas.width = W; canvas.height = H;
    const ctx = canvas.getContext("2d")!;
    if (collageBg.value !== "transparent") {
      ctx.fillStyle = collageBg.value === "black" ? "#000000" : "#ffffff";
      ctx.fillRect(0, 0, W, H);
    }
    for (const it of collageItems.value) {
      ctx.drawImage(it.img, it.x - bb.x, it.y - bb.y, it.w, collageH(it));
    }
    const dataUrl = canvas.toDataURL("image/png");
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    const count = collageItems.value.length;
    try {
      await invoke("save_asset", {
        path, thumb: path, width: W, height: H, source: "merge",
        meta: JSON.stringify({ count, mode: "free", bg: collageBg.value }),
      });
    } catch (e) { toast("拼图已保存但写入历史库失败：" + e); }
    await invoke("add_batch_item", { path, width: W, height: H, kind: "image" }).catch(() => { /* ignore */ });
    await loadHistory();
    await refreshSideAssets();
    broadcastAssetsChanged();
    sideChecked.value = [];
    closeCollage();
    toast(`已拼好 ${count} 张为 ${W}×${H}，已入库并同步小窗：${path}`);
  } catch (e) { toast("导出拼图失败：" + e); }
  finally { collageBusy.value = false; }
}

// ===== 长截图 =====
const longShots = ref<string[]>([]);
const longDataUrl = ref("");
const longResult = ref<StitchResult | null>(null);
const longBusy = ref(false);
let longBatchPath = ""; // 已入批次的长图路径，防重复入批次
const longRemain = ref(0);
const longStopRequested = ref(false);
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
// 区域长截图选区：逻辑坐标（相对所在显示器）+ 显示器物理原点/缩放（算选区中心物理坐标发滚轮）
interface LongRegion { x: number; y: number; width: number; height: number; monitorX: number; monitorY: number; scaleFactor: number }
async function captureOne(region?: LongRegion) {
  const r = region
    ? await invoke<CaptureResult>("capture_region", { x: region.x, y: region.y, width: region.width, height: region.height })
    : await invoke<CaptureResult>("capture_full");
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
  if (longShots.value.length < 2) { toast(`还不能拼接：已抓 ${longShots.value.length} 屏，至少要 2 屏。先点「开始自动滚动截屏」，或「手动抓一屏」抓满 2 屏再拼`); return; }
  longBusy.value = true;
  try {
    longAdjusts.value = Array.from({ length: longShots.value.length - 1 }, () => 0);
    longSeam.value = 0;
    longZoom.value = 0;
    cancelLongCrop();
    const r = await doRestitch({ save: true });
    if (!r) return;
    if (r.savedPath && r.savedPath !== longBatchPath) {
      longBatchPath = r.savedPath;
      await invoke("add_batch_item", { path: r.savedPath, width: r.width, height: r.height, kind: "image" }).catch(() => { /* ignore */ });
      await invoke("show_tray").catch(() => { /* ignore */ });
    }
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
function stopLongCapture() {
  if (!longBusy.value) return;
  longStopRequested.value = true;
  toast("正在停止采集，抓完当前屏就回来拼接…");
}
type LongScrollDir = "up" | "down" | "left" | "right";
async function startLongCapture(region?: LongRegion, scroll?: LongScrollDir) {
  // 框边箭头定的方向：上下=纵向拼接、左右=横向拼接；上/左滚轮档位为负
  if (scroll) longDir.value = scroll === "left" || scroll === "right" ? "horizontal" : "vertical";
  const scrollSign = scroll === "up" || scroll === "left" ? -1 : 1;
  const scrollArrow = scroll === "up" ? "向上 ↑" : scroll === "left" ? "向左 ←" : scroll === "right" ? "向右 →" : "向下 ↓";
  if (longBusy.value) return;
  longBusy.value = true;
  longStopRequested.value = false;
  longShots.value = []; longDataUrl.value = ""; longResult.value = null;
  longAdjusts.value = []; longSeam.value = 0; longZoom.value = 0;
  cancelLongCrop();
  const win = getCurrentWindow();
  let minimized = false;
  try {
    toast(region
      ? `开始区域长截图（${scrollArrow}滚动）：后台在选区中心滚动逐屏抓取；想提前停就切回本窗口点「停止采集」`
      : "开始采集：窗口马上最小化，后台自动滚动抓屏；想提前停就切回本窗口点「停止采集」");
    try { await win.minimize(); minimized = true; } catch { /* 最小化失败也继续 */ }
    await sleep(350); // 只等最小化动画落定，不读秒
    const first = await captureOne(region);
    let prev = first.path;
    let sameRun = 0;
    longRemain.value = LONG_FRAMES - 1;
    for (let i = 1; i < LONG_FRAMES; i++) {
      if (longStopRequested.value) break;
      const st = await invoke<{ sent: boolean; message: string }>("auto_scroll_step", {
        direction: longDir.value,
        notches: 3 * scrollSign,
        // 区域长截图把滚轮发到选区中心（物理坐标）；整屏不传，后端用前台窗口中心
        x: region ? Math.round(region.monitorX + (region.x + region.width / 2) * region.scaleFactor) : null,
        y: region ? Math.round(region.monitorY + (region.y + region.height / 2) * region.scaleFactor) : null,
      });
      if (!st.sent) throw new Error(st.message);
      await sleep(520);
      if (longStopRequested.value) break;
      const r = region
        ? await invoke<CaptureResult>("capture_region", { x: region.x, y: region.y, width: region.width, height: region.height })
        : await invoke<CaptureResult>("capture_full");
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
  // 向上/向左采集的帧序是逆的（先抓到的是下/右段），倒转成上→下、左→右再拼接
  if (scrollSign < 0 && longShots.value.length >= 2) longShots.value = [...longShots.value].reverse();
  if (longShots.value.length >= 2) {
    await stitchNow();
  } else {
    toast("采集到 " + longShots.value.length + " 屏（目标页面可能未响应滚动），可切换手动抓屏或重试");
  }
}
// 小窗「长截图」：先框选区域→确认区域→点框边箭头定方向，选区回传后走 startLongCapture(region, 方向)
async function startLongRegionShot() {
  if (longBusy.value || regionBusy.value) return;
  regionBusy.value = true;
  try {
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await new Promise((r) => setTimeout(r, 180));
    await invoke("open_overlay", { mode: "long" });
  } catch (e) {
    toast("打开长截图选区失败：" + e);
    await showMainWindow();
  } finally { regionBusy.value = false; }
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
  openFolder(p);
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
      if (saved !== longBatchPath) {
        longBatchPath = saved;
        await invoke("add_batch_item", { path: saved, width: img.naturalWidth, height: img.naturalHeight, kind: "image" }).catch(() => { /* ignore */ });
        await invoke("show_tray").catch(() => { /* ignore */ });
      }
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
const asrPasteText = ref("");
const asrPasteMsg = ref("");
const asrSecretKey = ref("");
const asrRegion = ref("ap-guangzhou");
const asrHasKey = ref(false);
const asrEngineType = ref("16k_zh");
const mediaPath = ref("");
const mediaBusy = ref(false);
const mediaResult = ref<MediaTranscript | null>(null);
const mediaMsg = ref("");
/** 腾讯云密钥整段粘贴解析：认 SecretId/SecretKey 标签或裸 AKID+密钥，不自动保存 */
function parseAsrPaste() {
  const text = asrPasteText.value;
  if (!text.trim()) { asrPasteMsg.value = "先把控制台复制的整段粘进来"; return; }
  const idM = text.match(/SecretId\s*[:：=]\s*(AKID[A-Za-z0-9]+)/i) || text.match(/\b(AKID[A-Za-z0-9]{16,})\b/);
  const keyM = text.match(/SecretKey\s*[:：=]\s*([A-Za-z0-9+/=_-]{16,})/i);
  const got: string[] = [];
  if (idM) { asrSecretId.value = idM[1]; got.push("SecretId"); }
  if (keyM && keyM[1] !== asrSecretId.value) { asrSecretKey.value = keyM[1]; got.push("SecretKey"); }
  asrPasteMsg.value = got.length ? `已填入 ${got.join("、")}，核对后点右下角「保存并生效」` : "没认出密钥：请粘贴带 SecretId / SecretKey 字样的整段，或分别复制到下面两个框";
  if (got.length) asrPasteText.value = "";
}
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
  const p = recVideoResult.value?.savedPath || recVideoResult.value?.videoPath || (sessionDir.value ? sessionDir.value + "\\video.mp4" : "");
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

// ===== 历史录音/录屏：扫描 recordings 目录，之前录的都在这里 =====
interface RecordingItem {
  id: string; kind: "audio" | "video"; name: string; path: string; dir: string;
  sizeBytes: number; modifiedMs: number; durationSec: number | null;
}
const recordingItems = ref<RecordingItem[]>([]);
const recordingBusy = ref(false);
async function loadRecordings() {
  recordingBusy.value = true;
  try { recordingItems.value = await invoke<RecordingItem[]>("list_recordings"); }
  catch (e) { toast("读取历史录音失败：" + e); }
  finally { recordingBusy.value = false; }
}
async function openRecordingDir() {
  const paths = appPaths.value || await invoke<AppPaths>("get_app_paths").catch(() => null);
  if (paths) { appPaths.value = paths; await openFolder(paths.recordingDir); }
}
function fmtRecTime(ms: number) {
  const d = new Date(ms);
  if (isNaN(d.getTime()) || !ms) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}
async function playRecording(it: RecordingItem) {
  try { toast(await invoke<string>("open_file", { path: it.path })); }
  catch (e) { toast("播放失败：" + e); }
}
async function retranscribeRecording(it: RecordingItem) {
  mediaPath.value = it.path;
  toast(`已选「${it.name}」，正在重新转写…`);
  await transcribeMediaNow();
}
async function deleteRecordingItem(it: RecordingItem) {
  if (!(await askConfirm(`删除「${it.name}」整条${it.kind === "audio" ? "录音" : "录屏"}（含分轨文件）？\n60 秒内可撤销，超时真删。`))) return;
  try {
    const r = await invoke<TrashResult>("delete_recording", { id: it.id });
    toast(r.message);
    pushUndo(r.trashId, r.count);
    await loadRecordings();
    broadcastAssetsChanged();
  } catch (e) { toast("删除失败：" + e); }
}

// 录音转写：声音由后端 WASAPI 采集（系统声音 + 麦克风按开关），前端只负责计时/波形/转写
let recTimer: number | null = null;
let recStartAt = 0;
// 声音来源开关（「录音转写」与「录屏讲解」共用；默认都打开，记在本机）
const micOn = ref(localStorage.getItem("annot.recMic") !== "0");
const sysOn = ref(localStorage.getItem("annot.recSys") !== "0");
function toggleMic() {
  micOn.value = !micOn.value;
  localStorage.setItem("annot.recMic", micOn.value ? "1" : "0");
  toast(micOn.value ? "已打开麦克风" : "已关闭麦克风");
}
function toggleSys() {
  sysOn.value = !sysOn.value;
  localStorage.setItem("annot.recSys", sysOn.value ? "1" : "0");
  toast(sysOn.value ? "已打开系统声音" : "已关闭系统声音");
}
function anySourceOn(): boolean {
  if (micOn.value || sysOn.value) return true;
  toast("至少打开一个声音来源（打开麦克风或打开系统声音）");
  return false;
}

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
}
async function startRecording() {
  if (recState.value !== "idle") return;
  if (!anySourceOn()) return;
  recMessage.value = ""; segments.value = []; transcript.value = "";
  try {
    const st = await invoke<AudioStart>("start_audio_recording", { mic: micOn.value, systemAudio: sysOn.value });
    recStartAt = Date.now();
    recElapsed.value = 0;
    recState.value = "recording";
    recMessage.value = `正在录音：${st.message}… 讲完后点「停止并转写」`;
    wave.value = Array.from({ length: 64 }, () => 4);
    cleanupAudio();
    recTimer = window.setInterval(() => {
      recElapsed.value = Math.floor((Date.now() - recStartAt) / 1000);
      invoke<AudioLevel>("audio_input_level").then((lv) => {
        if (recState.value !== "recording") return;
        const rms = Math.max(lv.mic || 0, lv.system || 0);
        const bar = Math.max(4, Math.min(58, Math.round(rms * 260)));
        const arr = wave.value.slice(1);
        arr.push(bar);
        wave.value = arr;
      }).catch(() => { /* 电平读取失败不打断录音 */ });
    }, 120);
  } catch (e) {
    cleanupAudio();
    recState.value = "idle";
    recMessage.value = "无法开始录音：" + e;
    toast("无法开始录音：" + e);
  }
}
async function stopRecording() {
  if (recState.value !== "recording") return;
  recState.value = "transcribing";
  cleanupAudio();
  wave.value = Array.from({ length: 64 }, () => 4);
  try {
    const res = await invoke<AudioStop>("stop_audio_recording");
    lastWavPath.value = res.wavPath;
    recMessage.value = `${res.message}：${res.wavPath}`;
    if (res.durationSec < 0.2) {
      recMessage.value = "录音太短（不足 0.2 秒），未转写";
      return;
    }
    if (asrEngine.value === "cloud") {
      recMessage.value += "；正在用腾讯云 ASR 转写（音频片段出网）…";
      const r = await invoke<MediaTranscript>("transcribe_media", {
        path: res.wavPath,
        engine: "cloud",
        whisperBin: whisperBin.value,
        model: whisperModel.value,
        language: "zh",
      });
      segments.value = [];
      transcript.value = r.text;
      recMessage.value = `转写完成（腾讯云 ASR）：${r.message}`;
      toast("腾讯云转写完成");
      return;
    }
    const status = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
    whisperReady.value = status.ready; whisperMsg.value = status.message;
    if (!status.ready) {
      recMessage.value += `；${status.message}`;
      toast("录音已保存，但未配置 whisper.cpp，未转写");
      return;
    }
    recMessage.value += "；正在本地转写（whisper.cpp 子进程）…";
    const res2 = await invoke<TranscribeResult>("transcribe_audio", {
      whisperBin: whisperBin.value, model: whisperModel.value, audio: res.wavPath, language: "zh",
    });
    segments.value = res2.segments;
    transcript.value = res2.transcript;
    recMessage.value = `转写完成：${res2.segments.length} 段 · 模型 ${res2.model.split(/[\\/]/).pop()}`;
    toast("本地转写完成");
  } catch (e) {
    recMessage.value = "停止录音或转写失败：" + e;
    toast("停止录音失败");
  } finally {
    recState.value = "idle";
    void loadRecordings();
  }
}

// ===== 文字标注语音输入：复用后端录音 + 转写链路（只录麦克风），转写文字插入输入框光标处 =====
const textVoiceState = ref<"idle" | "recording" | "transcribing">("idle");
const textVoiceMsg = ref("");
const textVoiceElapsed = ref(0);
let textVoiceTimer: number | null = null;
let textVoiceStartAt = 0;
function stopTextVoiceTimer() {
  if (textVoiceTimer !== null) { clearInterval(textVoiceTimer); textVoiceTimer = null; }
}
function insertVoiceText(t: string) {
  const clean = t.trim();
  if (!clean) return;
  const cur = textValue.value;
  const pos = textCursorPos !== null && textCursorPos <= cur.length ? textCursorPos : cur.length;
  const before = cur.slice(0, pos);
  const after = cur.slice(pos);
  const sep = before && !/[\s，。！？、；：,.!?;:]/.test(before.slice(-1)) ? "，" : "";
  textValue.value = before + sep + clean + after;
  textCursorPos = (before + sep + clean).length;
  nextTick(() => {
    const el = textInputRef.value;
    if (el) { el.focus(); try { el.setSelectionRange(textCursorPos, textCursorPos); } catch { /* ignore */ } }
  });
}
async function toggleTextVoice() {
  if (textVoiceState.value === "transcribing") return;
  if (textVoiceState.value === "recording") {
    textVoiceState.value = "transcribing";
    stopTextVoiceTimer();
    textVoiceMsg.value = asrEngine.value === "cloud" ? "正在用腾讯云 ASR 转写…" : "正在本地 whisper 转写…";
    try {
      const res = await invoke<AudioStop>("stop_audio_recording");
      if (res.durationSec < 0.2) {
        textVoiceMsg.value = "录音太短（不足 0.2 秒），未转写，请再说一次";
        return;
      }
      let text = "";
      if (asrEngine.value === "cloud") {
        const r = await invoke<MediaTranscript>("transcribe_media", {
          path: res.wavPath, engine: "cloud",
          whisperBin: whisperBin.value, model: whisperModel.value, language: "zh",
        });
        text = r.text;
      } else {
        const status = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
        if (!status.ready) {
          textVoiceMsg.value = "未转写：" + status.message + "（可在设置「转写」页切腾讯云 ASR 或填 whisper 路径）";
          toast("语音输入未转写：本地 whisper 未配置");
          return;
        }
        const r2 = await invoke<TranscribeResult>("transcribe_audio", {
          whisperBin: whisperBin.value, model: whisperModel.value, audio: res.wavPath, language: "zh",
        });
        text = r2.transcript;
      }
      if (!text.trim()) {
        textVoiceMsg.value = "没听清（转写为空），请靠近麦克风再说一次";
        return;
      }
      insertVoiceText(text);
      textVoiceMsg.value = "已填入转写文字，可继续说话追加，或点「画到画布」";
    } catch (e) {
      textVoiceMsg.value = "语音输入失败：" + e;
      toast("语音输入失败：" + e);
    } finally {
      textVoiceState.value = "idle";
      textVoiceElapsed.value = 0;
    }
    return;
  }
  if (recState.value !== "idle" || recVideoState.value !== "idle") {
    toast("录音/录屏进行中，先停止后再用语音输入");
    return;
  }
  try {
    await loadAsrConfig();
    const st = await invoke<AudioStart>("start_audio_recording", { mic: true, systemAudio: false });
    textVoiceStartAt = Date.now();
    textVoiceElapsed.value = 0;
    textVoiceState.value = "recording";
    textVoiceMsg.value = `正在录音（只录麦克风，${asrEngine.value === "cloud" ? "腾讯云 ASR" : "本地 whisper"} 转写）：${st.message}，说完再点一次停止`;
    stopTextVoiceTimer();
    textVoiceTimer = window.setInterval(() => {
      textVoiceElapsed.value = Math.floor((Date.now() - textVoiceStartAt) / 1000);
    }, 500);
  } catch (e) {
    stopTextVoiceTimer();
    textVoiceState.value = "idle";
    textVoiceMsg.value = "无法开始录音：" + e + "（检查麦克风是否被占用/权限）";
    toast("无法开始录音：" + e);
  }
}

// ===== 录屏讲解：屏幕视频 + 系统声音 + 麦克风（都由后端采集，按开关混入 mp4）=====
const recVideoState = ref<"idle" | "recording" | "stopping">("idle");
const recVideoElapsed = ref(0);
const recVideoMsg = ref("");
const recVideoResult = ref<RecordingStop | null>(null);
let recVideoSession: RecordingStart | null = null;
let recVideoTimer: number | null = null;
let recVideoStartAt = 0;

async function startScreenRecording(preset?: RegionPreset) {
  if (recVideoState.value === "recording") return;
  if (!anySourceOn()) return;
  recVideoResult.value = null;
  resetSessionNotes();
  recVideoMsg.value = "正在准备录屏…";
  try {
    const win = getCurrentWindow();
    await win.hide();
    await new Promise((r) => setTimeout(r, 260));
    const region = preset
      ? { monitor: preset.monitor, x: preset.x1, y: preset.y1, width: preset.x2 - preset.x1, height: preset.y2 - preset.y1 }
      : null;
    const st = await invoke<RecordingStart>("start_recording", { systemAudio: sysOn.value, mic: micOn.value, fps: 12, region });
    recVideoSession = st;
    recVideoStartAt = Date.now();
    recVideoElapsed.value = 0;
    recVideoState.value = "recording";
    recVideoMsg.value = (preset ? `区域录屏「${preset.name}」${preset.x2 - preset.x1}×${preset.y2 - preset.y1}；` : "") + st.systemAudioMessage + "；" + st.micMessage +
      " —— 停止：托盘右键「停止录屏」，或重新打开主窗口点「停止录屏」";
    if (recVideoTimer) clearInterval(recVideoTimer);
    recVideoTimer = window.setInterval(() => {
      recVideoElapsed.value = Math.floor((Date.now() - recVideoStartAt) / 1000);
    }, 500);
  } catch (e) {
    recVideoState.value = "idle";
    recVideoMsg.value = "启动录屏失败：" + e;
    toast("启动录屏失败：" + e);
    await showMainWindow();
  }
}
async function completeScreenRecording(res: RecordingStop) {
  if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
  recVideoState.value = "idle";
  recVideoResult.value = res;
  recVideoMsg.value = res.message;
  recVideoSession = null;
  // 录屏成品加入批次托盘（视频类），小窗可按图片/视频筛选预览与拖出
  const vp = res.savedPath || res.videoPath;
  if (vp) {
    try {
      await invoke("add_batch_item", { path: vp, width: 0, height: 0, kind: "video" });
      await invoke("show_tray").catch(() => { /* ignore */ });
    } catch (e) { toast("录屏加入小窗失败：" + e); }
  }
  // 进入标记/转写/导出阶段：读取本次会话已有标记
  notesExport.value = null;
  await loadSessionMarks(res.dir);
  void loadRecordings();
  // 录屏停止不弹主窗打断：视频进小窗，三处同步；要转写/导出再点主窗回来
  broadcastAssetsChanged();
  toast(res.message);
}
async function stopScreenRecording() {
  if (recVideoState.value !== "recording") return;
  recVideoState.value = "stopping";
  recVideoMsg.value = "正在停止并保存视频（合轨中，请稍等）…";
  try {
    const res = await invoke<RecordingStop>("stop_recording");
    await completeScreenRecording(res);
  } catch (e) {
    recVideoState.value = "idle";
    recVideoMsg.value = "停止录屏失败：" + e;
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
let unlistenSync: (() => void)[] = [];
let sideSyncTimer: ReturnType<typeof setInterval> | null = null;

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
    // 先入批次（小窗实时同步）：不依赖「保存历史」开关，历史入库失败也不能挡住入批次；
    // 入批次失败必须报出来，不再静默吞掉（曾因此小窗一直空着还查不到原因）
    try {
      await invoke("add_batch_item", { path, width: img.naturalWidth, height: img.naturalHeight, kind: "image" });
    } catch (e) { toast("加入小窗失败：" + e); }
    await invoke("show_tray").catch(() => { /* ignore */ });
    const saveHistoryOn = appSettings.value ? appSettings.value.capture.saveHistory : true;
    if (saveHistoryOn) {
      try {
        await invoke("save_asset", {
          path, thumb: path, width: img.naturalWidth, height: img.naturalHeight,
          source, meta: JSON.stringify(meta),
        });
        await loadHistory();
      } catch (e) { toast("写入历史库失败：" + e); }
    } else {
      // 「保存历史」关着也要刷右侧预览/历史库计数，三处保持一致
      await refreshSideAssets();
    }
    broadcastAssetsChanged();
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
    // 延时截完不弹主窗，只进小窗+右侧预览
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
/** 固定区域区域录屏：只录框内，音频/标记/停止保存/入批次与整屏录屏一致 */
async function startRegionRecording(p: RegionPreset) {
  regionListOpen.value = false;
  if (recVideoState.value !== "idle") { toast("已有录屏正在进行，请先停止"); return; }
  if (p.x2 - p.x1 < 16 || p.y2 - p.y1 < 16) { toast(`固定区域「${p.name}」太小，请在设置里用鼠标重新画大一点`); return; }
  mode.value = "voice";
  await startScreenRecording(p);
}
let regionHandling = false;
async function onRegionCaptured(r: RegionCaptured) {
  // 防重入：同一时刻只处理一个 region-captured，避免重复保存/入库
  if (regionHandling) return;
  regionHandling = true;
  try {
    const img = await loadImage(r.dataUrl);
    // 固定区域截完不弹主窗，只进小窗+右侧预览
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
  const m = measureText(t, st, Math.max(120, baseCanvas.width - 16));
  const obj: EditorObj = {
    id: newObjId(), kind: "text", text: t, style: { ...st }, color: st.color, width: Number(lineWidth.value),
    x: Math.max(8, Math.round((baseCanvas.width - m.w) / 2)), y: 16, w: m.w, h: m.h,
  };
  clampTextObj(obj);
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
    // GIF 录完自动进小窗（同截屏口径，不用再手动入库）
    try {
      await invoke("add_batch_item", { path: res.path, width: res.width, height: res.height, kind: "image" });
      await invoke("show_tray").catch(() => { /* ignore */ });
    } catch (e) { toast("GIF 加入小窗失败：" + e); }
    await showMainWindow();
    toast(`GIF 录制完成并已加入小窗：${res.width}×${res.height} · ${(res.bytes / 1024).toFixed(1)} KB · ${res.fps}fps ${res.durationSec}s`);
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
  { id: "ailink", name: "AI 链接包" },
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
type SetTab = "general" | "capture" | "annot" | "ocr" | "voice" | "region" | "gif" | "ailink";
const setTab = ref<SetTab>("general");
const actionHotkeys = ref<ActionHotkeyInfo[]>([]);
const hotkeyTarget = ref("overlay");
const hotkeyHighlight = ref("");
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
    if (s.shortcuts && s.shortcuts.recordMark == null) s.shortcuts.recordMark = "Alt+M";
    // 整屏/录屏/长截图旧配置没有这三个键：默认空 = 未设置，不预置虚幻快捷键
    if (s.shortcuts) {
      if (s.shortcuts.fullShot == null) s.shortcuts.fullShot = "";
      if (s.shortcuts.recordToggle == null) s.shortcuts.recordToggle = "";
      if (s.shortcuts.longShot == null) s.shortcuts.longShot = "";
    }
    if (!s.storage) s.storage = { endpoint: "", region: "", bucket: "", accessKey: "", secretKey: "", publicBaseUrl: "", expireDays: 7 };
    appSettings.value = s;
    if (s.textStyle) textStyle.value = { ...DEFAULT_TEXT_STYLE, ...s.textStyle };
    if (s.gif) gifParams.value = { ...gifParams.value, durationSec: s.gif.durationSec, fps: s.gif.fps, width: s.gif.width };
    if (s.regionPresets && s.regionPresets.length && !gifParams.value.presetId) gifParams.value.presetId = s.regionPresets[0].id;
  } catch (e) { toast("读取设置失败：" + e); }
}
let lastHotkeyWarn = "";
async function refreshActionStatus() {
  try { actionHotkeys.value = await invoke<ActionHotkeyInfo[]>("get_action_hotkeys"); } catch { /* ignore */ }
  await loadHotkeyInfo();
  const bad = actionHotkeys.value.filter((a) => a.hotkey && !a.registered);
  const warn = bad.map((a) => `${actionHotkeyLabel(a.action)} ${a.hotkey}`).join("、");
  if (warn && warn !== lastHotkeyWarn) {
    toast(`全局热键未注册（可能被其他程序占用）：${warn}。请在设置→常规→全局热键里改绑`);
  }
  lastHotkeyWarn = warn;
}
function actionHotkeyBad(action: string): boolean {
  const a = actionHotkeyInfo(action);
  return !!a && !!a.hotkey && !a.registered;
}
function actionHotkeyLabel(action: string): string {
  if (action === "overlay") return "框选截屏";
  if (action === "delayShot") return "延时截图";
  if (action === "directOcr") return "直接取字";
  if (action === "recordMark") return "打标记";
  if (action === "fullShot") return "截取整屏";
  if (action === "recordToggle") return "开始/停止录屏";
  if (action === "longShot") return "长截图";
  if (action.startsWith("region:")) {
    const p = regionPresets.value.find((x) => x.id === action.slice("region:".length));
    return "固定区域·" + (p?.name || action);
  }
  return action;
}
function actionHotkeyInfo(action: string): ActionHotkeyInfo | null {
  return actionHotkeys.value.find((x) => x.action === action) || null;
}
function actionHotkeyBound(action: string): boolean {
  const t = actionHotkeyText(action);
  return !!t && t !== "未设置";
}
function actionHotkeyText(action: string): string {
  const a = actionHotkeyInfo(action);
  if (a) return a.hotkey || "未设置";
  if (action === "overlay") return hotkeyInfo.value.hotkey || "Alt+A";
  if (action === "delayShot") return appSettings.value?.shortcuts.delayShot || "未设置";
  if (action === "directOcr") return appSettings.value?.shortcuts.directOcr || "未设置";
  if (action === "recordMark") return appSettings.value?.shortcuts.recordMark || "未设置";
  if (action === "fullShot") return appSettings.value?.shortcuts.fullShot || "未设置";
  if (action === "recordToggle") return appSettings.value?.shortcuts.recordToggle || "未设置";
  if (action === "longShot") return appSettings.value?.shortcuts.longShot || "未设置";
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
async function clearActionHotkey(action: string) {
  try {
    actionHotkeys.value = await invoke<ActionHotkeyInfo[]>("set_action_hotkey", { action, hotkey: "" });
    await loadSettings();
    await loadHotkeyInfo();
    toast(`已清除「${actionHotkeyLabel(action)}」热键`);
  } catch (e) { toast(String(e)); }
}
// 一键设置：自动分配不冲突的默认组合键并真实注册；被其它程序占用就自动换下一个候选，
// 全部失败明确提示改用「修改」自己按。候选避开已有 Alt+A/D/Q/M 与系统常用键。
const HOTKEY_CANDIDATES: Record<string, string[]> = {
  overlay: ["Alt+A", "Ctrl+Alt+A", "Alt+Shift+A"],
  fullShot: ["Alt+S", "Ctrl+Alt+S", "Alt+Shift+S"],
  delayShot: ["Alt+D", "Ctrl+Alt+D", "Alt+Shift+D"],
  directOcr: ["Alt+Q", "Ctrl+Alt+Q", "Alt+Shift+Q"],
  recordToggle: ["Alt+R", "Ctrl+Alt+R", "Alt+Shift+R"],
  recordMark: ["Alt+M", "Ctrl+Alt+M", "Alt+Shift+M"],
  longShot: ["Alt+L", "Ctrl+Alt+L", "Alt+Shift+L"],
};
function hotkeyCandidates(action: string): string[] {
  if (action.startsWith("region:")) {
    const nums = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    return [...nums.map((n) => "Ctrl+Alt+" + n), ...nums.map((n) => "Alt+" + n), ...nums.map((n) => "Ctrl+Shift+" + n)];
  }
  return HOTKEY_CANDIDATES[action] || [];
}
const oneClickBusy = ref("");
async function oneClickHotkey(action: string) {
  if (oneClickBusy.value) return;
  oneClickBusy.value = action;
  try {
    if (action.startsWith("region:")) {
      const ok = await saveAppSettings(true);
      if (!ok) return;
    }
    const current = actionHotkeyText(action);
    const used = new Set<string>();
    for (const a of actionHotkeys.value) if (a.hotkey && a.action !== action) used.add(a.hotkey.toLowerCase());
    const sc = appSettings.value?.shortcuts;
    if (sc) for (const v of Object.values(sc)) if (v) used.add(String(v).toLowerCase());
    for (const p of regionPresets.value) if (p.hotkey && "region:" + p.id !== action) used.add(p.hotkey.toLowerCase());
    const tried: string[] = [];
    for (const cand of hotkeyCandidates(action)) {
      if (cand.toLowerCase() === current.toLowerCase()) continue; // 当前键已被占用，换一个
      if (used.has(cand.toLowerCase())) continue; // 与本工具其它动作冲突，跳过
      tried.push(cand);
      try {
        const list = await invoke<ActionHotkeyInfo[]>("set_action_hotkey", { action, hotkey: cand });
        const a = list.find((x) => x.action === action);
        if (a && a.registered) {
          actionHotkeys.value = list;
          await loadSettings();
          await loadHotkeyInfo();
          toast(`已一键设置：${actionHotkeyLabel(action)} = ${a.hotkey}（已真实注册，现在就能按）`);
          return;
        }
      } catch { /* 被占用已回滚，试下一个候选 */ }
    }
    await refreshActionStatus();
    await loadSettings();
    toast(`一键设置失败：候选键 ${tried.join("、") || "无"} 都被占用或冲突，请点「修改」自己按一个组合键`);
  } finally { oneClickBusy.value = ""; }
}
async function saveAppSettings(silent = false): Promise<boolean> {
  if (!appSettings.value) return false;
  // 公开访问域名填成登录地址时自动清空，链接改用存储桶默认域名，避免生成打不开的假链接
  const storage = appSettings.value.storage;
  if (storage && publicBaseLooksWrong(storage.publicBaseUrl)) {
    storage.publicBaseUrl = "";
    toast("公开访问域名填错了（像是登录地址），已自动清空，链接会用存储桶默认域名");
  }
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
// ===== 固定区域鼠标画：覆盖层 preset 模式回填坐标 =====
let presetDrawId = "";
let presetDrawIsNew = false;
async function drawPreset(p?: RegionPreset) {
  if (!appSettings.value || regionBusy.value) return;
  let target = p;
  presetDrawIsNew = false;
  if (!target) {
    newPreset();
    target = appSettings.value.regionPresets[appSettings.value.regionPresets.length - 1];
    presetDrawIsNew = true;
  }
  if (!target) return;
  presetDrawId = target.id;
  regionBusy.value = true;
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await new Promise((r) => setTimeout(r, 180));
    await invoke("open_overlay", { mode: "preset" });
  } catch (e) {
    toast("打开画区域失败：" + e);
    presetDrawId = "";
    await showMainWindow();
    modal.value = "set"; setTab.value = "region";
  } finally { regionBusy.value = false; }
}
function backToRegionSettings(msg: string) {
  // 回设置页但不重载配置，避免冲掉未保存的预设编辑/刚回填的坐标
  modal.value = "set";
  setTab.value = "region";
  toast(msg);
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
async function removePreset(i: number) {
  if (!appSettings.value) return;
  const p = appSettings.value.regionPresets[i];
  if (!(await askConfirm(`删除固定区域「${p.name || "未命名"}」？`))) return;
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
/** 工作台点快捷键小字 /「设快捷键」直达：打开设置→常规→全局热键，并定位高亮对应行 */
async function openHotkeySettings(action = "") {
  openSettings("general");
  hotkeyHighlight.value = action;
  await nextTick();
  window.setTimeout(() => {
    const el = action ? document.getElementById("hk-row-" + action) : null;
    if (el) el.scrollIntoView({ block: "center", behavior: "smooth" });
  }, 80);
  window.setTimeout(() => { if (hotkeyHighlight.value === action) hotkeyHighlight.value = ""; }, 3000);
}
function openSettings(tab: SetTab = "general") {
  modal.value = "set";
  setTab.value = tab;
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
  if (collageOpen.value && e.key === "Escape") { closeCollage(); return; }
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
  else if (e.key === "Escape") {
    if (canvasFull.value) { void toggleCanvasFull(); }
    else if (mode.value === "shot" && selectedId.value && tool.value === "cursor") { selectedId.value = null; redraw(); }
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
        // 框选截完不弹主窗：后台进画布+小窗，用户点小窗「主窗编辑」才回来
        mode.value = "shot";
        await putImageToCanvas(img, "");
        await completeShotFlow(img, "overlay");
        toast(`已截取选区 ${ev.payload.width}×${ev.payload.height} 并加入小窗，可继续标注`);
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
      // 快捷工具条保存后不弹主窗，只同步三处预览
      lastSavedPath.value = ev.payload.path;
      await loadHistory();
      broadcastAssetsChanged();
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
    // 托盘菜单「开始录屏」→ 走前端原有启动流程（音频开关/隐藏主窗/计时同步）
    unlistenTrayStartRec = await listen("tray-start-recording", async () => {
      if (recVideoState.value === "idle") await startScreenRecording();
    });
    await listen<string>("tray-start-region-recording", async (ev) => {
      const preset = regionPresets.value.find((x) => x.id === ev.payload);
      if (preset) await startRegionRecording(preset);
      else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
    });
    // 固定区域鼠标画：选区回传 → 回填预设坐标并回设置页（保存并生效照常）
    await listen<{ x: number; y: number; width: number; height: number; monitorX: number; monitorY: number }>("overlay-preset-region", async (ev) => {
      const r = ev.payload;
      const p = appSettings.value?.regionPresets.find((x) => x.id === presetDrawId);
      presetDrawId = "";
      await showMainWindow();
      if (!p) { backToRegionSettings("画区域的预设已不存在，未回填"); return; }
      const mi = monitors.value.findIndex((m) => m.x === r.monitorX && m.y === r.monitorY);
      if (mi >= 0) p.monitor = mi;
      p.x1 = Math.round(r.x); p.y1 = Math.round(r.y);
      p.x2 = Math.round(r.x + r.width); p.y2 = Math.round(r.y + r.height);
      backToRegionSettings(`已画好「${p.name}」${r.width}×${r.height}，点「保存并生效」后可用`);
    });
    await listen("overlay-preset-cancelled", async () => {
      if (presetDrawIsNew && appSettings.value) {
        appSettings.value.regionPresets = appSettings.value.regionPresets.filter((x) => x.id !== presetDrawId);
      }
      presetDrawId = ""; presetDrawIsNew = false;
      await showMainWindow();
      backToRegionSettings("已取消画区域，原坐标未改");
    });
    // 批次小窗快捷操作：框选 / 截取整屏 / 固定区域 / 录屏开关 / 区域长截图，全部复用主窗现有流程
    await listen<{ action: string; direction?: string; presetId?: string }>("tray-quick-action", async (ev) => {
      const a = ev.payload.action;
      if (a === "overlay") await startOverlayShot();
      else if (a === "full") {
        // 小窗「截取整屏」：截当前画面原样，小窗不隐藏（会出现在截图里），
        // 截完主窗带到前面进画布
        await takeShot();
      }
      else if (a === "record") {
        if (recVideoState.value === "idle") await startScreenRecording();
        else if (recVideoState.value === "recording") await stopScreenRecording();
      } else if (a === "long") {
        await startLongRegionShot();
      } else if (a === "fixed") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        if (preset) await grabRegionPreset(preset);
        else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
      } else if (a === "fixed-rec") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        if (preset) await startRegionRecording(preset);
        else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
      } else if (a === "fixed-manage") {
        // 需主窗界面：先直达设置→固定区域，再弹主窗（小窗侧另有 show_main_window 兜底）
        openSettings("region");
        await showMainWindow();
      }
    });
    // 覆盖层区域长截图选区回传 → 切长截图页并开始区域滚动采集
    await listen<LongRegion & { direction: string }>("overlay-long-region", async (ev) => {
      const r = ev.payload;
      const scroll: LongScrollDir =
        r.direction === "up" || r.direction === "left" || r.direction === "right" ? r.direction
        : r.direction === "horizontal" ? "right" : "down";
      mode.value = "long";
      await startLongCapture(r, scroll);
    });
    // 批次小窗点开图片 → 主窗载入画布编辑
    await listen<{ path: string; kind: string }>("tray-open-item", async (ev) => {
      try {
        const dataUrl = await invoke<string>("read_image_base64", { path: ev.payload.path });
        const img = await loadImage(dataUrl);
        await showMainWindow();
        mode.value = "shot";
        await putImageToCanvas(img, ev.payload.path);
        toast("已从小窗打开，可继续标注（Ctrl+Z 回退，双击文字改内容）");
      } catch (e) { toast("打开失败：" + e); }
    });
  } catch { /* ignore */ }
  // 小窗多选「拼接」→ 主窗打开自由拼接画布
  try {
    await listen<{ paths: string[] }>("tray-collage", async (ev) => {
      await showMainWindow();
      await openCollage(ev.payload.paths || []);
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
      else if (p.action === "fullShot") void takeShot();
      else if (p.action === "recordToggle") {
        if (recVideoState.value === "idle") void startScreenRecording();
        else if (recVideoState.value === "recording") void stopScreenRecording();
      } else if (p.action === "longShot") void startLongRegionShot();
    });
  } catch { /* ignore */ }
  await refreshActionStatus();
  // 三处同步：小窗/历史库的删除、撤销、截屏入批次后，右侧预览与历史库同时刷新
  try {
    const onSync = () => { void refreshSideAssets(); if (historyPaneRef.value) void historyPaneRef.value.reload(true); };
    unlistenSync.push(await listen("batch-changed", onSync));
    unlistenSync.push(await listen("assets-changed", onSync));
  } catch { /* ignore */ }
  // 兜底轮询（同小窗 3 秒）：事件漏收时右侧预览也能跟上；只在条数/首项变化时刷历史库
  sideSyncTimer = setInterval(async () => {
    const before = sideAssets.value.length + ":" + (sideAssets.value[0]?.id || "");
    await refreshSideAssets();
    const after = sideAssets.value.length + ":" + (sideAssets.value[0]?.id || "");
    if (before !== after && historyPaneRef.value) void historyPaneRef.value.reload(true);
  }, 3000);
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
  if (unlistenTrayStartRec) { try { unlistenTrayStartRec(); } catch { /* ignore */ } }
  if (unlistenMark) { try { unlistenMark(); } catch { /* ignore */ } }
  if (unlistenTrayToast) { try { unlistenTrayToast(); } catch { /* ignore */ } }
  if (unlistenCountdownFire) { try { unlistenCountdownFire(); } catch { /* ignore */ } }
  if (unlistenCountdownCancel) { try { unlistenCountdownCancel(); } catch { /* ignore */ } }
  if (unlistenRegionCaptured) { try { unlistenRegionCaptured(); } catch { /* ignore */ } }
  if (unlistenOverlayOcr) { try { unlistenOverlayOcr(); } catch { /* ignore */ } }
  if (unlistenHotkeyAction) { try { unlistenHotkeyAction(); } catch { /* ignore */ } }
  unlistenSync.forEach((u) => { try { u(); } catch { /* ignore */ } });
  if (sideSyncTimer) clearInterval(sideSyncTimer);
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
  if (transcript.value) out.push({ label: "录音", meta: `${segments.value.length} 段`, text: transcript.value });
  return out;
});
function copyAllTranscripts() {
  const text = transcriptItems.value.map((t) => `【${t.label}】\n${t.text}`).join("\n\n");
  if (!text) { toast("还没有可复制的转写文字"); return; }
  copyText(text, "转写全文已复制到剪贴板");
}
</script>

<template>
  <div class="app" :class="{ 'canvas-full': canvasFull }">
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

      <div class="nav-sep"></div>
      <div class="side-quick-label">快捷操作</div>
      <nav class="nav" aria-label="快捷操作">
        <button class="nav-item sub" :disabled="regionBusy" title="冻结全屏后拖框选区" @click="startRegionShot">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/></svg>
          <span>框选截屏</span><span v-if="actionHotkeyBound('overlay')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('overlay') }" :title="actionHotkeyBad('overlay') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('overlay')">{{ actionHotkeyBad('overlay') ? actionHotkeyText('overlay') + ' 被占用' : actionHotkeyText('overlay') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('overlay')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="截取当前画面原样，直接进画布标注" @click="setMode('shot'); takeShot()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="5" width="17" height="12" rx="2"/><path d="M8 20h8"/></svg>
          <span>截取整屏</span><span v-if="actionHotkeyBound('fullShot')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('fullShot') }" :title="actionHotkeyBad('fullShot') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('fullShot')">{{ actionHotkeyBad('fullShot') ? actionHotkeyText('fullShot') + ' 被占用' : actionHotkeyText('fullShot') }}</span><span v-else class="nav-kbd hk-link set-hk" title="未设置，去设置一键设置；不设也能直接点击使用" @click.stop="openHotkeySettings('fullShot')">设快捷键</span>
        </button>
        <button class="nav-item sub" :disabled="delayBusy" title="按设置里的默认延时倒计时后抓屏" @click="pickDelay(appSettings?.capture.delaySec ?? 3)">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="13" r="7.5"/><path d="M12 9.5V13l2.5 1.5M9.5 2.5h5"/></svg>
          <span>延时截图</span><span v-if="actionHotkeyBound('delayShot')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('delayShot') }" :title="actionHotkeyBad('delayShot') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('delayShot')">{{ actionHotkeyBad('delayShot') ? actionHotkeyText('delayShot') + ' 被占用' : actionHotkeyText('delayShot') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('delayShot')">设快捷键</span>
        </button>
        <button class="nav-item sub" :disabled="regionBusy" title="框选后直接识别文字" @click="openOverlayOcr">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6"/></svg>
          <span>取字识别</span><span v-if="actionHotkeyBound('directOcr')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('directOcr') }" :title="actionHotkeyBad('directOcr') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('directOcr')">{{ actionHotkeyBad('directOcr') ? actionHotkeyText('directOcr') + ' 被占用' : actionHotkeyText('directOcr') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('directOcr')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="开始或停止录屏（与小窗/托盘同一流程）" @click="recVideoState === 'recording' ? stopScreenRecording() : startScreenRecording()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="6" fill="currentColor" stroke="none"/></svg>
          <span>{{ recVideoState === 'recording' ? '停止录屏' : '开始录屏' }}</span><span v-if="actionHotkeyBound('recordToggle')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('recordToggle') }" :title="actionHotkeyBad('recordToggle') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('recordToggle')">{{ actionHotkeyBad('recordToggle') ? actionHotkeyText('recordToggle') + ' 被占用' : actionHotkeyText('recordToggle') }}</span><span v-else class="nav-kbd hk-link set-hk" title="未设置，去设置一键设置；不设也能直接点击使用" @click.stop="openHotkeySettings('recordToggle')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="框选区域后点框边箭头定滚动方向" @click="startLongRegionShot">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="3" width="14" height="18" rx="2"/><path d="M12 8v8M9 13l3 3 3-3"/></svg>
          <span>长截图</span><span v-if="actionHotkeyBound('longShot')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('longShot') }" :title="actionHotkeyBad('longShot') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('longShot')">{{ actionHotkeyBad('longShot') ? actionHotkeyText('longShot') + ' 被占用' : actionHotkeyText('longShot') }}</span><span v-else class="nav-kbd hk-link set-hk" title="未设置，去设置一键设置；不设也能直接点击使用" @click.stop="openHotkeySettings('longShot')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="录屏中按全局热键打标记（也可用托盘右键「打标记」）" @click="toast('录制中按 ' + actionHotkeyText('recordMark') + ' 打标记，未录制时按下无动作')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4h12v16l-6-4-6 4z"/></svg>
          <span>打标记</span><span v-if="actionHotkeyBound('recordMark')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('recordMark') }" :title="actionHotkeyBad('recordMark') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('recordMark')">{{ actionHotkeyBad('recordMark') ? actionHotkeyText('recordMark') + ' 被占用' : actionHotkeyText('recordMark') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('recordMark')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="打开设置，查看/修改快捷键（可选，不设也能用）" @click="openHotkeySettings()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
          <span>快捷键设置</span>
        </button>
      </nav>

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
            <button class="icon-btn" aria-label="设置" aria-haspopup="dialog" title="设置" @click="openSettings()">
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
              <button class="btn" title="截取当前画面原样，直接进画布标注" @click="takeShot">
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
                  <template v-for="(p, i) in regionPresets" :key="p.id">
                    <button class="dropdown-item col" @click="grabRegionPreset(p)">
                      <b>截取：{{ p.name || ('区域 ' + (i + 1)) }}</b>
                      <em>{{ p.x1 }},{{ p.y1 }} → {{ p.x2 }},{{ p.y2 }} · 显示器 {{ p.monitor + 1 }}{{ p.hotkey ? ' · ' + p.hotkey : '' }}</em>
                    </button>
                    <button class="dropdown-item col" :disabled="recVideoState !== 'idle'" :title="recVideoState !== 'idle' ? '已有录屏正在进行' : '只录这个固定区域框内画面'" @click="startRegionRecording(p)">
                      <b>● 区域录屏：{{ p.name || ('区域 ' + (i + 1)) }}</b>
                      <em>{{ Math.max(0, p.x2 - p.x1) }}×{{ Math.max(0, p.y2 - p.y1) }} · 显示器 {{ p.monitor + 1 }}</em>
                    </button>
                  </template>
                  <div class="dropdown-custom"><button class="btn sm" @click="regionListOpen = false; openSettings('region')">管理固定区域…</button></div>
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
                <button class="btn sm" :class="{ on: canvasFull }" :title="canvasFull ? '还原画布布局（Esc）' : '画布放大占满窗口，收起左右栏'" @click="toggleCanvasFull">{{ canvasFull ? '还原画布' : '画布放大' }}</button>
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

              <!-- 画布展示区（滚轮缩放 / 左键或中键拖动平移 / 右上角缩放条） -->
              <div ref="shotViewRef" class="canvas-view">
                <div v-if="hasShot" class="canvas-zoom" role="group" aria-label="画布缩放">
                  <button class="cz-btn" :disabled="shotAtMin" title="缩小（快捷键 -）" aria-label="缩小画布" @click="shotZoomStep(-1)">−</button>
                  <button class="cz-pct" :title="'当前缩放 ' + shotZoomText + '，点击切到 100% 原始像素（快捷键 1）'" @click="shotZoomSet(1)">{{ shotZoomText }}</button>
                  <button class="cz-btn" :disabled="shotAtMax" title="放大（快捷键 +）" aria-label="放大画布" @click="shotZoomStep(1)">+</button>
                  <button class="cz-fit" :class="{ on: shotZoom === 0 }" title="适应窗口（快捷键 0）" @click="shotZoomFit()">适应</button>
                </div>
                <div v-if="hasShot" ref="shotScrollRef" class="canvas-scroll" @wheel="onShotWheel" @mousedown="onShotPanStart">
                  <div class="canvas-wrap">
                    <canvas ref="canvasRef" :style="shotCanvasStyle" @mousedown="onDown" @mousemove="onMove" @mouseup="onUp" @mouseleave="onLeave" @dblclick="onDblClick"></canvas>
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
                <span>当前工具：{{ toolName }}<span class="dot-sep"></span>Ctrl + S 保存<span class="dot-sep"></span>Ctrl + C 复制<span class="dot-sep"></span>滚轮缩放 · 放大后用「选择」工具左键拖动平移（或中键拖动）</span>
                <span class="canvas-foot-ops">
                  <span class="save-state">{{ dirty ? '有未保存修改' : lastSavedPath ? '已保存：' + lastSavedPath : '尚未保存' }}</span>
                  <button v-if="lastSavedPath" class="btn sm" title="在资源管理器中定位已保存的截图" @click="openFolder(lastSavedPath)">打开所在目录</button>
                  <button class="btn sm" :disabled="!hasShot || packBusy" title="把标注成品图+说明打包：配置了对象存储就上传生成直链，未配置则本地打包" @click="packForAi">{{ packBusy ? (packProgress ? `上传中 ${packProgress.percent}%` : '打包中…') : '打包发 AI（生成链接）' }}</button>
                  <button v-if="packBusy && packProgress" class="btn sm danger" title="取消正在进行的上传" @click="cancelAiLink">取消上传</button>
                  <button v-if="lastPackDir" class="btn sm" title="打开刚打包的文件夹" @click="openFolder(lastPackDir)">打开打包目录</button>
                  <button class="btn sm" :disabled="!hasShot" title="复制 PNG 到剪贴板（Ctrl+C）" @click="copyShot">复制 PNG</button>
                  <button class="btn sm p" :disabled="!hasShot" title="保存并写入历史库（Ctrl+S）" @click="saveShot()">保存并入库</button>
                </span>
              </div>
            </section>

            <!-- 截图历史预览卡（替代原标记·讲解清单）：缩略图排列，点图载入画布编辑，勾选后批量下载/打包 -->
            <aside class="card notes-card">
              <div class="card-head">
                <h2>截图历史预览</h2>
                <span class="count">{{ sideAssets.length }} 张</span>
                <span class="spacer"></span>
                <button class="btn sm" title="刷新历史截图列表" @click="refreshSideAssets">刷新</button>
              </div>
              <div class="side-hist">
                <div v-if="sideAssets.length === 0" class="empty-state">还没有历史截图。截屏后点「保存并入库」，这里会出现预览图。</div>
                <div v-for="(a, i) in sideAssets" :key="a.id" class="side-thumb" :class="{ on: a.id === currentAssetId, checked: sideChecked.includes(a.id) }" :title="'点击载入画布编辑：' + assetFileName(a.path)" @pointerenter="onSideThumbPointerEnter(a.id)">
                  <img v-if="sideThumbs[a.id]" :src="sideThumbs[a.id]" :alt="assetFileName(a.path)" @click="openAsset(a)" />
                  <div v-else class="side-thumb-empty" @click="openAsset(a)">{{ String(i + 1).padStart(2, '0') }}</div>
                  <span class="side-thumb-idx">{{ String(i + 1).padStart(2, '0') }}</span>
                  <label class="side-thumb-check" title="勾选后可批量操作；按住下拉扫过可一键多选" @pointerdown="onSideCheckPointerDown($event, a.id)" @click.stop.prevent>
                    <input type="checkbox" :checked="sideChecked.includes(a.id)" @change="toggleSideCheck(a.id)" />
                  </label>
                </div>
              </div>
              <div class="notes-foot">
                <p class="foot-note">点图载入编辑 · 勾选框按住下拉一键多选 · 已勾选 {{ sideChecked.length }} 张</p>
                <div class="side-hist-ops">
                  <button class="liquid" :disabled="sideChecked.length < 2 || collageBusy" title="勾选至少 2 张，打开画布自由拖动拼接" @click="openCollage(sideCheckedAssets().map((a) => a.path))">拼接{{ sideChecked.length ? `(${sideChecked.length})` : '' }}</button>
                  <button class="btn" :disabled="sideBusy" title="把勾选截图复制到导出目录并打开定位" @click="batchDownloadLocal">{{ sideBusy ? '下载中…' : '批量下载本地' }}</button>
                  <button class="liquid" :disabled="packBusy" title="把勾选截图打成一个 AI 链接包上传，复制提示文本" @click="batchPackForAi">{{ packBusy ? (packProgress ? `上传中 ${packProgress.percent}%` : '打包中…') : '批量 AI 打包链接' }}</button>
                  <button class="btn danger" :disabled="sideBusy" title="删除勾选截图的原文件（60 秒内可撤销）" @click="batchDeleteSide">批量删除{{ sideChecked.length ? `(${sideChecked.length})` : '' }}</button>
                </div>
                <button v-if="packBusy && packProgress" class="btn sm danger" title="取消正在进行的上传" @click="cancelAiLink">取消上传</button>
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
              <button v-if="longBusy" class="liquid danger" title="停止采集，已抓的屏会直接拼接" @click="stopLongCapture">
                停止采集（已抓 {{ longShots.length }} 屏）
              </button>
              <button v-else class="liquid" :disabled="longRestitchBusy" title="点开始立即最小化到后台自动滚动抓屏，不读秒" @click="startLongCapture()">
                开始自动滚动截屏
              </button>
            </div>
          </div>

          <div class="stack">
            <section class="card">
              <div class="card-head">
                <h2>采集与拼接</h2>
                <span class="card-meta">{{ longBusy ? `正在后台抓屏：已抓 ${longShots.length} 屏（最多 ${LONG_FRAMES} 屏，抓完自动回来拼接；提前停切回本窗口点「停止采集」）` : `已抓 ${longShots.length} 屏` }}</span>
                <span class="spacer"></span>
                <div class="seg seg-inline" role="group" aria-label="拼接方向">
                  <button class="seg-btn" :class="{ on: longDir === 'vertical' }" :disabled="longBusy" title="适合上下滚动的页面" @click="setLongDir('vertical')">竖向 ↓</button>
                  <button class="seg-btn" :class="{ on: longDir === 'horizontal' }" :disabled="longBusy" title="适合左右横向滚动的页面" @click="setLongDir('horizontal')">横向 →</button>
                </div>
                <button class="btn sm p" :disabled="longBusy || longRestitchBusy" :title="longShots.length < 2 ? '至少抓 2 屏才能拼接（先点「开始自动滚动截屏」或「手动抓一屏」）' : '把已抓的屏拼成长图'" @click="stitchNow">拼接当前屏</button>
                <button v-if="!longResult" class="btn sm" title="拼出长图后可拖动框选裁剪" @click="toast('裁剪在拼接之后：先抓满 2 屏点「拼接当前屏」拼出长图，再点长图上方的「裁剪长图」框选')">裁剪长图</button>
              </div>

              <div v-if="longBusy || longRestitchBusy" class="ls-progress"><i></i></div>
              <div v-if="longShots.length" class="ls-files">
                <span v-for="(p, i) in longShots" :key="p" class="chip">屏 {{ i + 1 }} ✓</span>
              </div>
              <details class="ls-tip">
                <summary>使用说明（自动滚动原理 · 微调快捷键）</summary>
                <div>先切到目标页面再回来点「开始自动滚动截屏」：不读秒，窗口立刻最小化到后台抓屏（目标页面保持前台）：程序会向该窗口发送滚轮（每次 3 档、间隔约 0.5 秒）并自动抓帧去重，最多 12 屏；画面连续 3 次不变或到底会自动提前结束，想提前停就切回本窗口点「停止采集」，已抓的屏会直接拼接。若目标窗口不响应滚轮，可改用「手动抓一屏」分次抓取。</div>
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
              <button class="btn" title="打开之前录音/录屏所在的文件夹（图片\\截屏标注工具\\recordings）" @click="openRecordingDir">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h9A1.5 1.5 0 0 1 21 10v7.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/></svg>
                打开录音文件夹
              </button>
              <button class="btn" @click="openSettings('voice')">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
                转写引擎设置
              </button>
              <button v-if="recVideoState === 'idle'" class="liquid" @click="startScreenRecording()">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="7"/></svg>
                开始录屏
              </button>
              <button v-else class="liquid danger" :disabled="recVideoState === 'stopping'" @click="stopScreenRecording">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="7" y="7" width="10" height="10" rx="2"/></svg>
                {{ recVideoState === 'stopping' ? '正在停止保存…' : '停止录屏（' + fmtElapsed(recVideoElapsed) + '）' }}
              </button>
            </div>
          </div>

          <!-- 声音来源开关：录音转写与录屏讲解共用 -->
          <div class="src-bar" role="group" aria-label="声音来源开关">
            <span class="src-label">声音来源</span>
            <button class="src-toggle" :class="{ on: micOn }" :aria-pressed="micOn" @click="toggleMic">
              <i class="dot"></i>打开麦克风<em>{{ micOn ? '已开' : '已关' }}</em>
            </button>
            <button class="src-toggle" :class="{ on: sysOn }" :aria-pressed="sysOn" @click="toggleSys">
              <i class="dot"></i>打开系统声音<em>{{ sysOn ? '已开' : '已关' }}</em>
            </button>
            <span class="src-tip">{{ micOn && sysOn ? '两路都录：系统声音 + 麦克风自动混成一条音轨' : micOn ? '只录麦克风' : sysOn ? '只录系统声音' : '至少打开一个声音来源' }}</span>
          </div>

          <!-- 历史录音/录屏：之前录的都在这里（recordings 目录扫描，最新在前） -->
          <section class="card rec-history">
            <div class="card-head">
              <h2>历史录音 / 录屏</h2>
              <span class="count">{{ recordingItems.length }} 条</span>
              <span class="card-meta">之前录的都在这里 · 文件在「图片\\截屏标注工具\\recordings」</span>
              <span class="spacer"></span>
              <button class="btn sm" :disabled="recordingBusy" @click="loadRecordings">{{ recordingBusy ? '刷新中…' : '刷新' }}</button>
              <button class="btn sm p" @click="openRecordingDir">打开录音文件夹</button>
            </div>
            <div v-if="recordingItems.length" class="rec-list">
              <div v-for="it in recordingItems" :key="it.id" class="rec-row">
                <span class="rec-kind" :class="it.kind">{{ it.kind === 'audio' ? '录音' : '录屏' }}</span>
                <div class="rec-main">
                  <div class="rec-name">{{ it.name }}</div>
                  <div class="rec-meta">{{ fmtRecTime(it.modifiedMs) }}<template v-if="it.durationSec"> · {{ fmtElapsed(Math.round(it.durationSec)) }}</template> · {{ fmtBytes(it.sizeBytes) }}</div>
                </div>
                <span class="rec-btns">
                  <button class="btn sm" title="用系统默认播放器播放" @click="playRecording(it)">播放</button>
                  <button class="btn sm" :disabled="mediaBusy" title="用当前转写引擎重新转成文字" @click="retranscribeRecording(it)">重新转写</button>
                  <button class="btn sm" title="在资源管理器中定位这个文件" @click="openFolder(it.path)">定位</button>
                  <button class="btn sm danger" title="删除整条（60 秒内可撤销）" @click="deleteRecordingItem(it)">删除</button>
                </span>
              </div>
            </div>
            <div v-else class="empty-state">还没有历史录音。点下方「开始录音」录一段，停止后就会出现在这里；录屏保存后也会出现在这里。</div>
          </section>

          <div class="voice-grid">
            <div class="stack">
              <!-- 呼吸环：麦克风录音转写 -->
              <section class="card">
                <div class="card-head">
                  <h2>录音转写</h2>
                  <span class="card-meta">系统声音/麦克风按上方开关采集 · {{ asrEngine === 'cloud' ? '腾讯云 ASR 转写（音频片段出网）' : '本地 whisper.cpp 转写（离线）' }}</span>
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
                    <button class="btn" @click="openSettings('voice')">改文字 / 选引擎</button>
                    <button v-if="recState !== 'recording'" class="liquid sm" :disabled="recState !== 'idle'" @click="startRecording">{{ recState === 'transcribing' ? '转写中…' : '开始录音' }}</button>
                    <button v-else class="liquid sm danger" @click="stopRecording">停止并转写</button>
                  </div>
                  <div class="wave" :class="{ live: recState === 'recording' }" aria-hidden="true">
                    <i v-for="(h, i) in wave" :key="i" :style="{ height: h + 'px' }"></i>
                  </div>
                  <p class="voice-meta">{{ recMessage || (asrEngine === 'cloud' ? '点「开始录音」后按上方开关录系统声音和/或麦克风；停止时混成 16k WAV，再交给腾讯云 ASR 转写。' : '点「开始录音」后按上方开关录系统声音和/或麦克风；停止时混成 16k WAV，再交给本地 whisper.cpp 转写。') }}</p>
                </div>
                <div v-if="asrEngine === 'cloud'" class="env-line ok">
                  转写引擎：腾讯云 ASR{{ asrHasKey ? '（密钥已保存）' : '（未保存密钥）' }}
                  <button class="link" @click="openSettings('voice')">到设置里改引擎</button>
                </div>
                <div v-else class="env-line" :class="{ ok: whisperReady }">
                  whisper 环境：{{ whisperMsg || '未检测' }}
                  <button class="link" @click="openSettings('voice')">到设置里填路径</button>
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
                  <span class="card-meta">全屏视频 + 系统声音 + 麦克风（按上方开关）</span>
                  <span class="spacer"></span>
                  <span v-if="recVideoState === 'recording'" class="chip warn">录制中 {{ fmtElapsed(recVideoElapsed) }}</span>
                </div>
                <p class="field-note" style="margin-bottom:0">{{ recVideoMsg || '录屏会隐藏主窗口；停止可点右上「停止录屏」或托盘右键「停止录屏」' }}</p>
                <p v-if="recVideoState === 'recording'" class="field-note" style="margin-top:8px;margin-bottom:0">
                  录制中打标记：按全局热键 {{ actionHotkeyText('recordMark') }}（成功响提示音），或系统托盘图标右键 →「打标记」；自动截当前主屏全帧 + 320px 缩略图 + 录制时间戳。
                </p>
                <div v-if="recVideoResult" class="rv-info">
                  <div><b>视频</b>　{{ recVideoResult.savedPath || recVideoResult.videoPath }}（{{ fmtBytes(recVideoResult.videoBytes) }} · {{ recVideoResult.durationSec.toFixed(1) }}s）
                    <button class="btn sm" @click="openFolder(recVideoResult.savedPath || recVideoResult.videoPath)">打开所在目录</button>
                    <button class="btn sm" :disabled="packBusy" title="把录屏原视频+转写稿+关键帧拼图上传生成直链，复制提示文本发给 AI" @click="packRecordingForAi">{{ packBusy ? (packProgress ? `上传中 ${packProgress.percent}%` : '打包中…') : '生成 AI 链接包' }}</button>
                    <button v-if="packBusy && packProgress" class="btn sm danger" @click="cancelAiLink">取消上传</button>
                  </div>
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
                    还没有标记。录制中按 {{ actionHotkeyText('recordMark') }} 或托盘右键「打标记」添加；不打算标记也可以直接「分段转写」，全文会作为「录屏口述」导出。
                  </div>
                  <div v-for="m in sessionMarks" :key="m.id" class="mk-row">
                    <img v-if="markThumbs[m.id]" :src="markThumbs[m.id]" class="mk-thumb" alt="标记缩略图" />
                    <div class="mk-main">
                      <div class="mk-head">
                        <span class="mk-no">#{{ m.index }}</span>
                        <span class="mk-time">{{ fmtMarkTime(m.timeSec) }}</span>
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
                <button class="btn" @click="openFolder(gifResult.path)">打开所在文件夹</button>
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
            @undo="onHistoryUndo"
            @collage="openCollage"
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
            <div class="row-btns">
              <button class="btn sm" @click="openFolder(appPaths?.captureDir || '')">打开截图目录</button>
              <button class="btn sm" @click="openFolder(appPaths?.historyDir || '')">打开历史库目录</button>
              <button class="btn sm" @click="openFolder(appPaths?.recordingDir || '')">打开录音/录屏目录</button>
              <button class="btn sm" @click="openFolder(appPaths?.stickerDir || ((appPaths?.root || '') + '\\stickers'))">打开贴纸目录</button>
            </div>
            <div class="switch-row">
              <span>开机自动启动（写当前用户 Run 项，无需管理员）</span>
              <button class="switch" role="switch" :aria-checked="autostartOn" aria-label="开机自动启动" @click="setAutostart(!autostartOn)"><i></i></button>
            </div>
            <div class="field-label">全局热键（可多槽位；需带 Ctrl/Alt/Shift/Win 或 F1–F12）</div>
            <div
              v-for="a in [{ action: 'overlay', label: '框选截屏', desc: '冻结全屏后拖框选区，进选区下方快捷工具条' }, { action: 'delayShot', label: '延时截图', desc: '倒计时结束后自动抓屏并入库（秒数用「截屏」分组的默认延时）' }, { action: 'directOcr', label: '直接取字', desc: '直接打开框选取字（OCR）' }, { action: 'fullShot', label: '截取整屏', desc: '截当前画面原样进小窗，不弹主窗' }, { action: 'recordToggle', label: '开始/停止录屏', desc: '按一次开始录屏，再按一次停止并保存进小窗' }, { action: 'longShot', label: '长截图', desc: '框选区域后点框边箭头定滚动方向，自动滚动拼接' }, { action: 'recordMark', label: '打标记', desc: '录屏中按下记一个标记点（成功响提示音；未录制时按下无动作）' }]"
              :key="a.action"
              :id="'hk-row-' + a.action"
              class="hk-row"
              :class="{ hl: hotkeyHighlight === a.action }"
            >
              <div class="hk-main"><b>{{ a.label }}</b><em>{{ a.desc }}</em></div>
              <span class="row-end">
                <span class="kbd" :class="{ bad: actionHotkeyBad(a.action) }">{{ actionHotkeyText(a.action) }}{{ actionHotkeyBad(a.action) ? ' 被占用' : '' }}</span>
                <button v-if="!actionHotkeyBound(a.action) || actionHotkeyBad(a.action)" class="btn sm p" :disabled="oneClickBusy === a.action" title="自动分配一个不冲突的组合键并真实注册；被占用自动换下一个" @click="oneClickHotkey(a.action)">{{ oneClickBusy === a.action ? '设置中…' : actionHotkeyBad(a.action) ? '一键换一个' : '一键设置' }}</button>
                <button class="btn sm" :class="{ on: hotkeyRecording && hotkeyTarget === a.action }" @click="startHotkeyRecord(a.action)">{{ hotkeyRecording && hotkeyTarget === a.action ? '请按下组合键…（Esc 取消）' : actionHotkeyBound(a.action) ? '修改' : '自己按' }}</button>
                <button v-if="a.action !== 'overlay' && actionHotkeyBound(a.action)" class="btn sm" @click="clearActionHotkey(a.action)">清除</button>
              </span>
            </div>
            <div class="env-line" :class="{ ok: hotkeyInfo.registered }">{{ hotkeyInfo.message || (hotkeyInfo.registered ? '框选截屏热键已注册' : '框选截屏热键未注册（可能被其它程序占用，窗口内快捷键仍可用）') }}</div>
            <div class="dim-note">上面显示的每个快捷键都是真实注册的：没设置的显示「未设置」，点「一键设置」自动分配（整屏 Alt+S、录屏 Alt+R、长截图 Alt+L，被占用自动换），也可以点「自己按」改绑。Ctrl+A 是各软件通用的「全选」，不绑全局截屏；快捷键都是可选的，不设不影响点击使用。</div>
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
            <div class="whisper-help">
              <b>用腾讯云 OCR 三步：</b>① 点下面「打开 OCR 控制台」登录并开通文字识别（通用印刷体）；② 密钥不用在这里填——到「转写」页选「腾讯云 ASR」填一次 SecretId/SecretKey，OCR、翻译、ASR 三处共用；③ 回这里选「腾讯云 OCR」或「自动」，点「保存并生效」。
              <div class="row-btns">
                <button class="btn sm" @click="openExternal(EXT_LINKS.ocr)">打开 OCR 控制台开通 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
                <button class="btn sm" @click="setTab = 'voice'; asrEngine = 'cloud'">去「转写」页填密钥</button>
              </div>
            </div>
            <label class="field"><span>OCR 语言（本机 Windows OCR 语言标记，如 zh-Hans / en-US）</span><input v-model="appSettings.ocr.lang" placeholder="zh-Hans" /></label>
            <div class="field-label">翻译引擎</div>
            <div class="seg" role="group" aria-label="翻译引擎">
              <button class="seg-btn" :class="{ on: appSettings.translate.engine === 'tencent' }" @click="appSettings.translate.engine = 'tencent'">腾讯云 TMT（推荐）</button>
              <button class="seg-btn" :class="{ on: appSettings.translate.engine === 'mymemory' }" @click="appSettings.translate.engine = 'mymemory'">MyMemory 备用</button>
            </div>
            <p class="field-note">腾讯云机器翻译优先，失败自动回退 MyMemory 备用接口；无网络或离线环境可切换为 MyMemory。</p>
            <div class="whisper-help">
              <b>用腾讯云翻译三步：</b>① 点下面「打开机器翻译控制台」登录并开通；② 密钥与 OCR/ASR 共用，到「转写」页填一次即可；③ 回这里选「腾讯云 TMT」，点「保存并生效」。
              <div class="row-btns">
                <button class="btn sm" @click="openExternal(EXT_LINKS.tmt)">打开机器翻译控制台开通 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
                <button class="btn sm" @click="setTab = 'voice'; asrEngine = 'cloud'">去「转写」页填密钥</button>
              </div>
            </div>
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
                1) 点下面「打开 ASR 控制台」登录并开通语音识别（一句话识别）；<br />
                2) 点「打开 API 密钥管理」复制 SecretId 与 SecretKey——整段复制回来粘到下面粘贴框点「解析并填入」，或分别粘到两个框；<br />
                3) 点右下角「保存并生效」。这对密钥 OCR、翻译也共用，只填一次。改回「本地 whisper.cpp」即全程离线。<br />
                <span class="dim">安全提醒：别填主账号密钥。点「打开子账号管理」建一个只勾「编程访问」的子账号，用它的密钥；泄露了也只影响这个子账号。</span>
                <div class="row-btns">
                  <button class="btn sm" @click="openExternal(EXT_LINKS.asr)">打开 ASR 控制台开通 ↗</button>
                  <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
                  <button class="btn sm" @click="openExternal(EXT_LINKS.camUser)">打开子账号管理 ↗</button>
                </div>
                <span class="dim">密钥只写入本机 <code>config.json</code>，不回显完整 SecretKey，也不会随导出文件带出；云端识别会把音频片段发到腾讯云。</span>
              </div>
              <label class="field"><span>一键粘贴填入：把控制台复制的整段（含 SecretId / SecretKey）粘进来</span><textarea class="input" v-model="asrPasteText" rows="3" autocomplete="off" spellcheck="false" placeholder="SecretId: AKIDxxxx&#10;SecretKey: xxxx"></textarea></label>
              <div class="row-btns"><button class="btn sm" @click="parseAsrPaste">解析并填入</button></div>
              <div v-if="asrPasteMsg" class="env-line">{{ asrPasteMsg }}</div>
              <label class="field"><span>腾讯云 SecretId</span><input v-model="asrSecretId" type="password" autocomplete="off" placeholder="AKID..." /></label>
              <label class="field"><span>腾讯云 SecretKey（留空 = 保持已保存的密钥{{ asrHasKey ? '（已保存）' : '（未保存）' }}）</span><input v-model="asrSecretKey" type="password" placeholder="留空则不修改" /></label>
              <label class="field"><span>地域 Region（默认 ap-guangzhou，可留空）</span><input v-model="asrRegion" placeholder="ap-guangzhou" /></label>
            </template>

            <template v-else>
              <div class="whisper-help">
                <b>whisper 是什么？需要装吗？（仅「本地 whisper.cpp」引擎需要）</b><br />
                · 只有「录音转写 / 分段转写」（语音自动变文字）需要它；<b>录屏、打标记、导出《录屏说明》都不需要 whisper</b>，不填也能用。<br />
                · 它是开源的本地语音识别程序（whisper.cpp），在本机离线跑，不联网、不上传录音。<br />
                <b>3 步配置：</b><br />
                1) 点下面「打开 whisper.cpp 下载页」，下载 <code>whisper-blas-bin-x64.zip</code> 解压，找到 <code>whisper-cli.exe</code>，把它的完整路径填到下面第一行；<br />
                2) 点「下载中文模型 ggml-base.bin」（约 142MB），把文件完整路径填到下面第二行（放哪个文件夹都行）；<br />
                <div class="row-btns">
                  <button class="btn sm" @click="openExternal(EXT_LINKS.whisperReleases)">打开 whisper.cpp 下载页 ↗</button>
                  <button class="btn sm" @click="openExternal(EXT_LINKS.whisperModel)">下载中文模型 ggml-base.bin ↗</button>
                </div>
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
            <p class="field-note">固定区域用于一键截取/区域录屏屏幕上固定位置（如行情角标 / 聊天窗口）：不用填数字，点「用鼠标画区域」直接在屏幕上拖框即可，数字框可微调。主界面「固定区域 ▾」、小窗、托盘菜单与 GIF 区域录制都会用到；画完点「保存并生效」。</p>
            <div v-if="!appSettings.regionPresets.length" class="ls-empty">还没有固定区域预设。点下方「＋ 添加预设（鼠标画）」，直接在屏幕上拖框画出区域。</div>
            <div v-for="(p, i) in appSettings.regionPresets" :key="p.id || i" class="rp-card">
              <div class="rp-line">
                <input v-model="p.name" placeholder="预设名称（如：左上角行情）" aria-label="预设名称" />
                <select v-model.number="p.monitor" aria-label="显示器">
                  <option v-for="(m, mi) in monitors" :key="mi" :value="mi">显示器 {{ mi + 1 }}{{ m.isPrimary ? '（主屏）' : '' }} · {{ m.width }}×{{ m.height }}</option>
                  <option v-if="!monitors.length" :value="0">显示器 1</option>
                </select>
                <button class="btn sm p" title="隐藏主窗，在屏幕上拖框画出这个区域" @click="drawPreset(p)">用鼠标画区域</button>
                <button class="btn sm" @click="testPreset(p)">截取测试</button>
                <button class="btn sm" :disabled="recVideoState !== 'idle'" title="只录这个区域框内画面（先保存并生效更稳妥）" @click="modal = null; startRegionRecording(p)">● 区域录屏</button>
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
                <span class="field-note" style="margin:0">截取热键</span>
                <span class="kbd" :class="{ bad: actionHotkeyBad('region:' + p.id) }">{{ actionHotkeyText('region:' + p.id) }}{{ actionHotkeyBad('region:' + p.id) ? ' 被占用' : '' }}</span>
                <button v-if="!p.hotkey || actionHotkeyBad('region:' + p.id)" class="btn sm p" :disabled="oneClickBusy === 'region:' + p.id" title="自动分配 Ctrl+Alt+数字并真实注册；被占用自动换下一个" @click="oneClickHotkey('region:' + p.id)">{{ oneClickBusy === 'region:' + p.id ? '设置中…' : actionHotkeyBad('region:' + p.id) ? '一键换一个' : '一键设置' }}</button>
                <button class="btn sm" :class="{ on: hotkeyRecording && hotkeyTarget === 'region:' + p.id }" @click="startHotkeyRecord('region:' + p.id)">{{ hotkeyRecording && hotkeyTarget === 'region:' + p.id ? '请按下组合键…（Esc 取消）' : p.hotkey ? '修改' : '自己按' }}</button>
                <button v-if="p.hotkey" class="btn sm" @click="clearRegionHotkey(p)">清除热键</button>
                <span v-if="actionHotkeyInfo('region:' + p.id)?.registered" class="chip">已注册</span>
              </div>
            </div>
            <div class="row-btns">
              <button class="btn sm p" @click="drawPreset()">＋ 添加预设（鼠标画）</button>
              <button class="btn sm" @click="newPreset">＋ 添加预设（填数字）</button>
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

          <!-- AI 链接包 / 对象存储 -->
          <template v-else-if="setTab === 'ailink'">
            <p class="field-note">把截图/录屏/任意大文件上传到你自己的对象存储，生成一组文件直链（说明+转写+关键帧拼图+原文件），复制提示文本粘贴给任意 AI 就能读。密钥只存在本机 config.json，不进链接包。未配置时「打包发 AI」仍是本地打包。</p>
            <div class="whisper-help">
              <b>腾讯云 COS 四步（照着点）：</b><br />
              ① 点「打开 COS 存储桶列表」→ 创建存储桶：名字随便起（如 ai-link-pack）、地域选广州、访问权限选「公有读私有写」；建好后复制列表里的<b>完整桶名</b>（带 10 位数字后缀）；<br />
              ② 点「打开子账号管理」→ 新建用户只勾「编程访问」→ 给它建一对密钥（SecretId/SecretKey），再回存储桶「权限管理」把这个子账号加为可读+可写；<br />
              ③ 点「复制填写模板」，把桶名和密钥换成你的，整段粘回下面粘贴框点「解析并填入」，再点「保存并生效」→「测试连接」；<br />
              ④ 点「打开 COS 存储桶列表」进桶里设生命周期（见本页最下面说明），链接到期自动删。<br />
              <span class="dim">安全提醒：AccessKey/SecretKey 只填子账号的，不要填主账号密钥；公开访问域名一般留空，不要填控制台登录地址。</span>
              <div class="row-btns">
                <button class="btn sm" @click="openExternal(EXT_LINKS.cos)">打开 COS 存储桶列表 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camUser)">打开子账号管理 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
              </div>
            </div>
            <label class="field"><span>一键粘贴填入：点「复制填写模板」改成你的值，或把别人给的整段配置粘进来，点解析自动填好下面七项</span><textarea class="input" v-model="aiLinkPasteText" rows="7" autocomplete="off" spellcheck="false" placeholder="Endpoint: https://cos.ap-guangzhou.myqcloud.com&#10;Region: ap-guangzhou&#10;Bucket: ai-link-pack-1250000000&#10;AccessKey: AKIDxxxx&#10;SecretKey: xxxx&#10;公开访问域名:&#10;过期天数: 7"></textarea></label>
            <div class="row-btns">
              <button class="btn sm" title="解析粘贴的整段文本，自动填入下面七项（不自动保存）" @click="parseAiLinkPaste">解析并填入</button>
              <button class="btn sm" title="复制一份填写模板，改成你的值再整段粘回来" @click="copyAiLinkTemplate">复制填写模板</button>
            </div>
            <div v-if="aiLinkPasteMsg" class="env-line">{{ aiLinkPasteMsg }}</div>
            <template v-if="appSettings.storage">
              <label class="field"><span>Endpoint（腾讯云 COS 例：https://cos.ap-guangzhou.myqcloud.com）</span><input v-model="appSettings.storage.endpoint" placeholder="https://cos.ap-guangzhou.myqcloud.com" autocomplete="off" /></label>
              <label class="field"><span>Region（COS 例：ap-guangzhou；Cloudflare R2 填 auto）</span><input v-model="appSettings.storage.region" placeholder="ap-guangzhou" autocomplete="off" /></label>
              <label class="field"><span>Bucket 存储桶（COS 填控制台里的完整桶名，后缀是 10 位 APPID，例：ai-pack-1250000000）</span><input v-model="appSettings.storage.bucket" placeholder="ai-pack-1250000000" autocomplete="off" /></label>
              <label class="field"><span>AccessKey</span><input v-model="appSettings.storage.accessKey" type="password" autocomplete="off" placeholder="AKID..." /></label>
              <label class="field"><span>SecretKey</span><input v-model="appSettings.storage.secretKey" type="password" autocomplete="off" placeholder="只存本机，不外传" /></label>
              <label class="field"><span>公开访问域名（一般留空，用存储桶默认域名；不要填控制台登录地址，绑了自定义域名/CDN 再填）</span><input v-model="appSettings.storage.publicBaseUrl" placeholder="留空即可" autocomplete="off" /></label>
              <label class="field"><span>链接过期天数（1–90，默认 7）</span><input type="number" min="1" max="90" v-model.number="appSettings.storage.expireDays" /></label>
            </template>
            <div class="row-btns">
              <button class="btn sm" title="先点右下角保存并生效，再测试" @click="testAiLink">测试连接</button>
              <button class="btn sm" :disabled="packBusy" title="选任意大文件（视频等）上传生成 AI 链接包" @click="packAnyFileForAi">{{ packBusy ? (packProgress ? `上传中 ${packProgress.percent}% ${packProgress.file}` : '打包中…') : '选大文件生成链接包' }}</button>
              <button v-if="packBusy && packProgress" class="btn sm danger" @click="cancelAiLink">取消上传</button>
            </div>
            <div v-if="aiLinkTestMsg" class="env-line">{{ aiLinkTestMsg }}</div>
            <p class="field-note">过期删除靠存储桶生命周期规则（只需在控制台设一次）：点下面按钮进 COS → 点你的存储桶 → 基础配置 → 生命周期 → 添加规则：前缀填 ai-pack/，过期天数填与上面一致（如 7 天）后删除。程序不会自动删云端文件；链接文本里会写明过期时间。存储桶需设为「公有读私有写」，AI 才能凭直链下载；链接带随机 ID 防猜，敏感文件不要发。</p>
            <div class="row-btns"><button class="btn sm" @click="openExternal(EXT_LINKS.cos)">打开 COS 设生命周期 ↗</button></div>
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
          <label class="field"><span>文字内容（将画在点击位置，并加入右侧清单）</span><input ref="textInputRef" v-model="textValue" @keydown.enter="onTextEnter" @click="rememberTextCursor" @keyup="rememberTextCursor" @compositionstart="textComposing = true" @compositionend="textComposing = false" placeholder="例如：点这里下单" /></label>
          <div class="row-btns" style="align-items:center">
            <button class="btn sm" :class="{ danger: textVoiceState === 'recording' }" :disabled="textVoiceState === 'transcribing'" :title="textVoiceState === 'recording' ? '停止录音并转写填入' : '只录麦克风，说完再点一次，转写文字填入输入框'" @click="toggleTextVoice">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/></svg>
              {{ textVoiceState === 'recording' ? '停止并转写（' + textVoiceElapsed + 's）' : textVoiceState === 'transcribing' ? '转写中…' : '语音输入' }}
            </button>
            <span class="field-note" style="margin:0">{{ textVoiceMsg || '点麦克风说话，再点一次停止，转写文字填入上方输入框' }}</span>
          </div>
        </div>
        <div class="modal-f">
          <button class="btn" @click="cancelText">取消</button>
          <button class="liquid sm" @click="saveText">画到画布</button>
        </div>
      </div>
    </div>

    <div class="undo-stack">
      <div v-for="u in undoList" :key="u.trashId" class="undo-bar">
        <span>已删除 {{ u.count }} 项 · {{ u.left }} 秒后真删</span>
        <button class="undo-btn" @click="doUndo(u)">撤销</button>
        <button class="undo-x" title="关闭提示（文件仍保留到倒计时结束）" @click="dismissUndo(u)">×</button>
      </div>
    </div>
    <div class="toast" :class="{ on: toastMsg }" role="status" aria-live="polite">{{ toastMsg }}</div>
    <!-- 自由拼接画布：多选图片自由拖动/缩放/层级，导出一张拼图入库同步小窗 -->
    <div v-if="collageOpen" class="overlay-mask on" @click.self="closeCollage">
      <div class="modal collage-modal" role="dialog" aria-modal="true" aria-label="自由拼接">
        <div class="modal-h">
          <h3>自由拼接（{{ collageItems.length }} 张）</h3>
          <span class="modal-sub">拖动摆放 · 拖右下角或滚轮缩放 · 选中后调层级</span>
          <button class="icon-btn modal-x" title="关闭（Esc）" @click="closeCollage">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="collage-bar">
          <button class="btn sm" @click="collageArrange('grid')">网格排版</button>
          <button class="btn sm" @click="collageArrange('vertical')">纵向排版</button>
          <button class="btn sm" @click="collageArrange('horizontal')">横向排版</button>
          <span class="collage-sep"></span>
          <button class="btn sm" :disabled="!collageSel" @click="collageLayer(1)">上移一层</button>
          <button class="btn sm" :disabled="!collageSel" @click="collageLayer(-1)">下移一层</button>
          <button class="btn sm danger" :disabled="!collageSel" @click="collageRemove">移出选中</button>
          <span class="collage-sep"></span>
          <label class="collage-bg">背景
            <select v-model="collageBg">
              <option value="white">白色</option>
              <option value="black">黑色</option>
              <option value="transparent">透明</option>
            </select>
          </label>
          <button class="btn sm" @click="collageFit">适应窗口</button>
          <span class="spacer"></span>
          <span class="modal-sub">导出 {{ Math.round(collageBBox().w) }}×{{ Math.round(collageBBox().h) }}</span>
          <button class="liquid sm" :disabled="collageBusy || !collageItems.length" @click="exportCollage">{{ collageBusy ? '导出中…' : '导出拼图并入库' }}</button>
        </div>
        <div ref="collageStageRef" class="collage-stage" :class="collageBg" @pointerdown.self="collageSel = ''">
          <div
            class="collage-plane"
            :style="{ width: collageBBox().w + 'px', height: collageBBox().h + 'px', transform: `translate(-50%, -50%) scale(${collageView})` }"
          >
            <div
              v-for="(it, idx) in collageItems"
              :key="it.id"
              class="collage-item"
              :class="{ sel: it.id === collageSel }"
              :style="{ left: (it.x - collageBBox().x) + 'px', top: (it.y - collageBBox().y) + 'px', width: it.w + 'px', height: collageH(it) + 'px', zIndex: idx + 1 }"
              @pointerdown="onCollagePointerDown($event, it, 'move')"
              @wheel="onCollageWheel($event, it)"
            >
              <img :src="it.src" draggable="false" alt="拼接图" />
              <span class="collage-idx">{{ idx + 1 }}</span>
              <span v-if="it.id === collageSel" class="collage-handle" title="拖动缩放" @pointerdown="onCollagePointerDown($event, it, 'resize')"></span>
            </div>
          </div>
        </div>
      </div>
    </div>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>
