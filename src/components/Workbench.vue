<script setup lang="ts">
// 完整工作台：真实接入截屏/批注（文字/贴画/裁剪/马赛克/撤销重做）/长截图拼接/录音转写/历史库/导出
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from "vue";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { getCurrentWindow, cursorPosition } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen, emit as tauriEmit } from "@tauri-apps/api/event";
import AppConfirm from "./AppConfirm.vue";
import HistoryPane from "./HistoryPane.vue";
import StickerPanel from "./StickerPanel.vue";
import ImageTextOverlay, { type TextBlock } from "./ImageTextOverlay.vue";
import { groupBlocksForTranslate } from "../translateGroups";
import { EditorObj, ObjKind, TextStyle, StickerChoice, DEFAULT_TEXT_STYLE, newObjId, bboxOf } from "../editor/types";
import { drawObject, drawSelectionUi, hitHandle, Handle, topObjectAt, moveObject, resizeObject, measureText, ensureImage, fontOf } from "../editor/render";
import { feedbackKind, feedbackIcon, feedbackDuration, type FeedbackKind } from "../feedback";
import { getThemeMode, setThemeMode, type ThemeMode } from "../theme";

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
// 原图判定：新数据 meta.original 明确记录（截屏入历史=true，画布保存=false）；
// 旧数据无标记时只推断整屏/延时/固定区域这类必然未编辑的来源，其余（shot/overlay/long/merge/gif/import）不乱标
function isOriginalAsset(a: AssetRecord): boolean {
  try {
    const m = JSON.parse(a.meta || "{}");
    if (m && typeof m.original === "boolean") return m.original;
  } catch { /* meta 非 JSON 按旧数据推断 */ }
  return a.source === "full" || a.source === "delay" || a.source === "region";
}
interface CaptureResult { path: string; width: number; height: number; monitorIndex: number }
interface SeamInfo { index: number; pos: number; overlap: number; autoOverlap: number; suspect: boolean; axis?: string; seamX?: number; seamY?: number; seamW?: number; seamH?: number }
interface GapRegion { x: number; y: number; w: number; h: number; kind: string }
interface StitchResult {
  dataUrl: string; savedPath: string; width: number; height: number; screens: number;
  overlaps: number[]; direction: "vertical" | "horizontal" | "mixed"; seams: SeamInfo[]; gaps: GapRegion[];
}
interface Segment { start: number; end: number; text: string }
interface TranscribeResult { transcript: string; segments: Segment[]; model: string }
interface WhisperStatus { ready: boolean; whisperBinOk: boolean; modelOk: boolean; message: string; suggestedBin?: string; suggestedModel?: string }
interface AsrConfig { engine: string; secretId: string; hasSecretKey: boolean; region: string; engineType: string; openaiBaseUrl?: string; openaiModel?: string; hasOpenaiApiKey?: boolean }
interface OpenAiCompatSettings { baseUrl: string; apiKey: string; model: string }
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
interface MarkItem { index: number; id: string; timeSec: number; fullPath: string; thumbPath: string; width: number; height: number; region: number[] | null; text: string; segment?: boolean; endSec?: number | null }
interface CutSeg { index: number; startSec: number; endSec: number; mediaPath: string; textPath: string; hasText: boolean; text: string; name: string; desc: string; transcript: string; deleted?: boolean }
interface CutResult { outputDir: string; segments: CutSeg[]; highlightPath: string; message: string }
interface CutGroup { dir: string; sourceName: string; kind: string; outputDir: string; highlightPath: string; segments: CutSeg[] }
interface MarkNote { index: number; id: string; timeSec: number; endSec: number; thumbPath: string; fullPath: string; region: number[] | null; text: string }
interface SessionTranscript { marks: MarkNote[]; intro: string; transcript: string; withheld: number; message: string }
interface NotesExport { markdown: string; outputDir: string; path: string; imageCount: number; videoCopied: boolean; message: string }
interface CaptureSettings { delaySec: number; saveHistory: boolean; flash: boolean; maskEnabled: boolean; maskOpacity: number; monitorMode: string; autoCopy: boolean; contentProtection: boolean }
interface StickerSettings { quality: string; defaultScale: number }
interface OcrSettings { engine: string; lang: string }
interface TranslateSettings { engine: string; target: string }
interface ShortcutsSettings { overlay: string; delayShot: string; directOcr: string; recordMark: string; fullShot: string; recordToggle: string; longShot: string; pinClipboard: string }
interface RegionPreset { id: string; name: string; monitor: number; x1: number; y1: number; x2: number; y2: number; hotkey: string }
interface AppSettings {
  capture: CaptureSettings; sticker: StickerSettings; ocr: OcrSettings;
  translate: TranslateSettings; shortcuts: ShortcutsSettings; textStyle: TextStyle; regionPresets: RegionPreset[];
  storage: StorageSettings; ocrOpenai: OpenAiCompatSettings; translateOpenai: OpenAiCompatSettings;
  asrOpenai: OpenAiCompatSettings; asrEngine: string;
}
interface ActionHotkeyInfo { action: string; hotkey: string; registered: boolean; message: string }
interface GlobalHotkeyAction { action: string; hotkey: string }
interface RegionCaptured { id: string; name: string; dataUrl: string; width: number; height: number }

const mode = ref<"shot" | "voice" | "history">("shot");
const appSettings = ref<AppSettings | null>(null);
const historyPaneRef = ref<InstanceType<typeof HistoryPane> | null>(null);
const historyCount = ref(0);
function currentMonitorArg(): number | undefined {
  return appSettings.value && appSettings.value.capture.monitorMode === "cursor" ? -1 : undefined;
}
const tool = ref("cursor");
const toolName = ref("选择");
const colorIdx = ref(0);
const customColor = ref("");
const colorPopOpen = ref(false);
const lineWidth = ref(3);
const monitors = ref<MonitorInfo[]>([]);
const monitorText = ref("检测中…");
const toastMsg = ref("");
const toastKind = ref<FeedbackKind>("info");
const modal = ref<"set" | "export" | "edit" | "text" | "region" | "barcodeResult" | "packScope" | null>(null);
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

const COLORS = ["#ff3b3b", "#ff8a3d", "#ffd93d", "#7ed321", "#00d4aa", "#4a9eff", "#a97bff", "#ff6bb5", "#ffffff", "#9aa7b8", "#5b4a3f", "#1c2230"];
const COLOR_NAMES = ["红", "橙", "黄", "绿", "青", "蓝", "紫", "粉", "白", "灰", "棕", "黑"];
const LONG_FRAMES = 24;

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

// 统一反馈条（第 8 项）：所有轻量提示走这一条，底部居中与删除撤销条同堆叠；
function toast(msg: string, kind?: FeedbackKind) {
  toastMsg.value = msg;
  toastKind.value = kind ?? feedbackKind(msg);
  if (toastKind.value === "err") {
    void invoke("write_app_log", { level: "错误", module: "主窗", message: msg }).catch(() => {});
  }
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (toastMsg.value = ""), feedbackDuration(msg, toastKind.value));
}
function dismissToast() {
  toastMsg.value = "";
  if (toastTimer) { clearTimeout(toastTimer); toastTimer = null; }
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
// 删除撤销条：60 秒倒计时；点「确认」立刻真删，点撤销恢复，点 × 只关提示、暂存保留到到期真删（防误点）
interface TrashResult { ok: boolean; message: string; trashId: string | null; count: number; expiresInSec: number }
interface UndoEntry { trashId: string; count: number; left: number; total: number }
const undoList = ref<UndoEntry[]>([]);
let undoTimer: ReturnType<typeof setInterval> | null = null;
function pushUndo(trashId: string | null, count: number, expiresInSec = 60) {
  if (!trashId) return;
  const total = Math.max(1, Math.round(expiresInSec) || 60);
  undoList.value = [...undoList.value, { trashId, count, left: total, total }];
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
/** 删除提示点「确认」：不等倒计时，立刻真删暂存文件并关提示条 */
async function confirmDelete(u: UndoEntry) {
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
  try {
    const r = await invoke<{ ok: boolean; message: string }>("confirm_trash", { trashId: u.trashId });
    toast(r.message);
    await loadHistory();
    await loadRecordings();
    broadcastAssetsChanged();
  } catch (e) { toast("确认删除失败：" + e); }
}
function onHistoryUndo(r: TrashResult) {
  pushUndo(r.trashId, r.count, r.expiresInSec);
}
function setMode(m: "shot" | "voice" | "history") {
  mode.value = m;
  if (m === "history") loadHistory();
  if (m === "voice") { checkWhisper(true); void loadRecordings(); }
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
  closeCanvasText(); // 切换标注工具即清翻译/识别贴图层，不让它赖在图上挡标注
  tool.value = id; toolName.value = name;
  const msg = toolTipFor(id);
  toast(`已选择工具：${name}（${msg}）`);
}
function applyPickedColor(hex: string, name: string) {
  const sel = objects.value.find((o) => o.id === selectedId.value);
  if (sel && tool.value === "cursor") {
    const before = clone(objects.value);
    if (sel.kind === "text" && sel.style) {
      sel.style.color = hex;
      sel.color = hex;
      textStyle.value = { ...textStyle.value, color: hex };
      persistTextStyle();
    } else if (sel.kind !== "sticker") {
      sel.color = hex;
    }
    commitObjects(before);
    redraw();
    toast(`已选择颜色：${name}（已应用到选中对象）`);
    return;
  }
  toast(`已选择颜色：${name}`);
}
function pickColor(i: number) {
  colorIdx.value = i;
  customColor.value = "";
  colorPopOpen.value = false;
  applyPickedColor(COLORS[i], COLOR_NAMES[i]);
}
function pickCustomColor(e: Event) {
  const hex = (e.target as HTMLInputElement).value;
  if (!hex) return;
  customColor.value = hex;
  colorIdx.value = -1;
  applyPickedColor(hex, hex.toUpperCase());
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
// 画布放大：收起侧栏/顶栏/标记卡 + 窗口最大化，画布占满；还原恢复原布局与窗口大小
const canvasFull = ref(false);
// 右侧截图历史预览收起状态：记在本机，下次打开保持
const sideHistCollapsed = ref(localStorage.getItem("annot.sideHistCollapsed") === "1");
function toggleSideHist() {
  sideHistCollapsed.value = !sideHistCollapsed.value;
  localStorage.setItem("annot.sideHistCollapsed", sideHistCollapsed.value ? "1" : "0");
}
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
// 画布底图本身是否原图（新截未编辑/打开的原图=true）；保存时没改过才保留「原」
const canvasBaseOriginal = ref(false);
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
// 底图版本号：底图被原地改动（换图/马赛克/裁剪/撤销恢复）就 +1，
// 草稿存盘据此判断已编码的 base64 还能不能复用，免得每次关窗全图重编码卡顿。
let baseVersion = 0;
function bumpBaseVersion() { baseVersion++; }
let drawing = false;
let drawMode: "" | "shape" | "pen" | "mosaic" | "crop" | "move" | "resize" = "";
let activeTool = "";
let startX = 0, startY = 0, curX = 0, curY = 0;
let draftObj: EditorObj | null = null;
let dragOrig: EditorObj | null = null;
let dragObjId = "";
let dragHandle: Handle = "se";
let dragStart = { x: 0, y: 0 };
let dragStartClient = { x: 0, y: 0 }; // 按下时视口坐标：拖出图外画布外扩时按位移换算，坐标不漂移
let dragScale = 1;
let viewMinX = 0, viewMinY = 0; // 当前显示画布左上角在原图坐标系的位置（标注超界时为负）
let dragBefore: EditorObj[] | null = null;
let mosaicBefore: ImageData | null = null;
let cropBefore: FullSnap | null = null;
let pendingTextPos: { x: number; y: number } | null = null;
let editingTextId: string | null = null;
// 文字标注小窗：贴近点击位置出现（视口坐标），标题栏可拖动；null = 居中兜底
const TEXT_POP_W = 260;
const textPopSize = ref<{ w: number; h: number | null }>({ w: TEXT_POP_W, h: null });
const textPopPos = ref<{ x: number; y: number } | null>(null);
const textPopRef = ref<HTMLElement | null>(null);
let textPopDrag: { dx: number; dy: number } | null = null;
function clampTextPop(x: number, y: number, w = TEXT_POP_W, h = 220) {
  return {
    x: Math.max(8, Math.min(x, Math.max(8, window.innerWidth - w - 8))),
    y: Math.max(8, Math.min(y, Math.max(8, window.innerHeight - h - 8))),
  };
}
function placeTextPop(anchor: { x: number; y: number }) {
  textPopSize.value = { w: TEXT_POP_W, h: null };
  const w = Math.min(TEXT_POP_W, window.innerWidth - 16);
  const h = 220; // 预估高度（内容自适应，拖动时会按真实尺寸再钳制）
  let x = anchor.x + 14, y = anchor.y + 14;
  if (x + w > window.innerWidth - 8) x = anchor.x - w - 14; // 右边放不下翻到点击点左侧
  if (y + h > window.innerHeight - 8) y = anchor.y - h - 14; // 下边放不下翻到点击点上方
  textPopPos.value = clampTextPop(x, y, w, h);
}
function onTextPopDragStart(e: PointerEvent) {
  if (e.button !== 0) return;
  if ((e.target as HTMLElement).closest("button,input,textarea,select")) return;
  const el = textPopRef.value;
  if (!el) return;
  const r = el.getBoundingClientRect();
  textPopDrag = { dx: e.clientX - r.left, dy: e.clientY - r.top };
  const move = (ev: PointerEvent) => {
    if (!textPopDrag) return;
    const cur = textPopRef.value;
    const w = cur?.offsetWidth || TEXT_POP_W, h = cur?.offsetHeight || 220;
    textPopPos.value = clampTextPop(ev.clientX - textPopDrag.dx, ev.clientY - textPopDrag.dy, w, h);
  };
  const up = () => {
    textPopDrag = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  e.preventDefault();
}

function onTextPopResizeStart(e: PointerEvent, dir: string) {
  if (e.button !== 0) return;
  const el = textPopRef.value; if (!el) return;
  const r = el.getBoundingClientRect();
  const sx = e.clientX, sy = e.clientY, sw = r.width, sh = r.height, sl = r.left, st = r.top;
  const move = (ev: PointerEvent) => {
    const dx = ev.clientX - sx, dy = ev.clientY - sy;
    let w = sw, h = sh, x = sl, y = st;
    if (dir.includes("e")) w = sw + dx;
    if (dir.includes("w")) { w = sw - dx; x = sl + dx; }
    if (dir.includes("s")) h = sh + dy;
    if (dir.includes("n")) { h = sh - dy; y = st + dy; }
    w = Math.max(220, Math.min(w, window.innerWidth - 16));
    h = Math.max(150, Math.min(h, window.innerHeight - 16));
    if (dir.includes("w")) x = sl + (sw - w);
    if (dir.includes("n")) y = st + (sh - h);
    textPopSize.value = { w, h };
    textPopPos.value = clampTextPop(x, y, w, h);
  };
  const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); };
  window.addEventListener("pointermove", move); window.addEventListener("pointerup", up);
  e.preventDefault(); e.stopPropagation();
}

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
function curColor() { return customColor.value || COLORS[colorIdx.value] || COLORS[0]; }
function toCanvas(e: MouseEvent) {
  const c = canvasRef.value!;
  const rect = c.getBoundingClientRect();
  return {
    x: (e.clientX - rect.left) * (c.width / rect.width) + viewMinX,
    y: (e.clientY - rect.top) * (c.height / rect.height) + viewMinY,
  };
}
// 适应窗口的缩放倍数：小图不放大（最多 100%），大图按可用宽高等比缩小
const shotFitScale = computed(() => {
  const nw = shotNW.value, nh = shotNH.value;
  if (!nw || !nh) return 1;
  const availW = Math.max(120, shotViewW.value - 32);
  const availH = Math.max(180, winH.value - (canvasFull.value ? 215 : 360));
  // 放大模式允许图片放大填满可用区（拉到底部操作条上方）；普通模式小图不放大
  return Math.min(canvasFull.value ? 3 : 1, availW / nw, availH / nh);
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
  const nx = (ax - cr.left) / oldScale + viewMinX; // 锚点在原图坐标系的位置
  const ny = (ay - cr.top) / oldScale + viewMinY;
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
    v.scrollLeft += cr2.left + (nx - viewMinX) * newScale - wantX;
    v.scrollTop += cr2.top + (ny - viewMinY) * newScale - wantY;
  });
}
function shotZoomStep(dir: number) {
  applyShotZoom(shotScale.value * (dir > 0 ? 1.25 : 1 / 1.25));
}
function shotZoomSet(z: number) { applyShotZoom(z); }
function shotZoomFit() { applyShotZoom("fit"); }
function onShotWheel(e: WheelEvent) {
  if (stitchPanelOpen.value && longResult.value && e.deltaY) { e.preventDefault(); nudgeSeam(e.deltaY > 0 ? -30 : 30); return; } // 微调滚轮 30px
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
  bumpBaseVersion();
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
    bumpBaseVersion();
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

/** 画布右键 = 切回第一个箭头（选择）工具，不再撤销；弹窗打开时不触发，不干扰编辑 */
function onCanvasContextMenu(e: MouseEvent) {
  e.preventDefault();
  if (canvasTextMode.value) { closeCanvasText(); return; }
  if (modal.value) return;
  if (tool.value !== "cursor") {
    tool.value = "cursor";
    toolName.value = "选择";
    toast("已切回选择工具");
  }
  redraw();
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
  closeCanvasText(); // 翻译/识别贴图层只属于上一张图，换图/新截屏载入必须清掉，防旧译文贴到新图
  trResultBlocks.value = []; trDisplayBlocks.value = [];
  ocrResultBlocks.value = [];
  hasShot.value = true;
  await nextTick();
  const w = img.naturalWidth, h = img.naturalHeight;
  baseCanvas = document.createElement("canvas");
  baseCanvas.width = w; baseCanvas.height = h;
  baseCtx().drawImage(img, 0, 0);
  bumpBaseVersion();
  const c = canvasRef.value!;
  c.width = w; c.height = h;
  objects.value = [];
  selectedId.value = null;
  undoStack.length = 0; redoStack.length = 0; syncUndoCounts();
  lastSavedPath.value = savedPath;
  dirty.value = false;
  canvasBaseOriginal.value = false; // 换图默认非原，截屏/打开原图处再明确置 true
  draftObj = null; drawing = false; drawMode = "";
  pendingTextPos = null; editingTextId = null;
  tool.value = "cursor"; toolName.value = "选择";
  shotZoom.value = 0;
  viewMinX = 0; viewMinY = 0;
  redraw();
  void nextTick(() => {
    const v = shotScrollRef.value;
    if (v) { v.scrollLeft = 0; v.scrollTop = 0; }
    onWinResize();
  });
}

// ===== 低内存：未保存标注草稿存盘/恢复（主窗销毁前存，下次建主窗接着编） =====
// 草稿瘦身：没标注且不脏时不存底图（原图在批次/历史里，要编从小窗再打开）；
// 底图没变时复用已编码 base64，不全图重编码（关窗卡顿主因之一）；
// 整份草稿与上次存的完全一样时连文件都不重写。
let draftBaseCache: { version: number; dataUrl: string } | null = null;
let lastSavedDraftJson: string | null = null;
async function writeEditorDraft(json: string): Promise<void> {
  if (json === lastSavedDraftJson) return;
  await invoke("save_editor_draft", { draft: json });
  lastSavedDraftJson = json;
}
async function saveEditorDraft(): Promise<void> {
  try {
    if (!hasShot.value || !baseCanvas || (!dirty.value && !objects.value.length)) {
      await writeEditorDraft("");
      return;
    }
    if (!draftBaseCache || draftBaseCache.version !== baseVersion) {
      draftBaseCache = { version: baseVersion, dataUrl: baseCanvas.toDataURL("image/png") };
    }
    const draft = {
      v: 1,
      baseDataUrl: draftBaseCache.dataUrl,
      objects: objects.value,
      lastSavedPath: lastSavedPath.value,
      dirty: dirty.value,
      canvasBaseOriginal: canvasBaseOriginal.value,
      tool: tool.value,
      toolName: toolName.value,
      textStyle: textStyle.value,
      mode: mode.value,
    };
    await writeEditorDraft(JSON.stringify(draft));
  } catch { /* 草稿存失败不挡关窗，原图文件还在批次/历史里 */ }
}
async function restoreEditorDraft(): Promise<boolean> {
  try {
    const text = await invoke<string>("load_editor_draft");
    if (!text.trim()) return false;
    const d = JSON.parse(text) as { baseDataUrl?: string; objects?: EditorObj[]; lastSavedPath?: string; dirty?: boolean; canvasBaseOriginal?: boolean; tool?: string; toolName?: string; textStyle?: TextStyle; mode?: string };
    if (!d.baseDataUrl) return false;
    const img = await loadImage(d.baseDataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, d.lastSavedPath || "");
    draftBaseCache = { version: baseVersion, dataUrl: d.baseDataUrl };
    lastSavedDraftJson = text;
    objects.value = Array.isArray(d.objects) ? d.objects : [];
    dirty.value = !!d.dirty || objects.value.length > 0;
    canvasBaseOriginal.value = !!d.canvasBaseOriginal && !objects.value.length;
    if (d.tool) tool.value = d.tool;
    if (d.toolName) toolName.value = d.toolName;
    if (d.textStyle) textStyle.value = { ...DEFAULT_TEXT_STYLE, ...d.textStyle };
    redraw();
    if (objects.value.length) toast(`已恢复上次未保存的标注（${objects.value.length} 个），可接着编`);
    return true;
  } catch { return false; }
}
let draftSaveTimer: ReturnType<typeof setTimeout> | null = null;
watch([objects, dirty], () => {
  if (draftSaveTimer) clearTimeout(draftSaveTimer);
  draftSaveTimer = setTimeout(() => { void saveEditorDraft(); }, 2000);
}, { deep: true });
/** 回小窗：存草稿后真销毁主窗省内存，小窗展开 */
async function backToTray() {
  if (recVideoState.value === "recording" || longBusy.value) {
    toast("正在录屏/长截图，先停止再回小窗，免得编排状态丢掉");
    return;
  }
  await saveEditorDraft();
  await invoke("close_main_window", { mode: "tray" }).catch(() => {});
}
/** 点关闭（右上角 X 触发）：存草稿后主窗小窗都收，只留托盘 */
async function closeToTrayIcon() {
  await saveEditorDraft();
  await invoke("close_main_window", { mode: "icon" }).catch(() => {});
}

/** 把位图底 + 所有对象烘焙到一个离屏 canvas（保存/复制/导出用，不含选中框等界面元素） */
/** 内容范围：原图与全部标注的并集。标注可拖到原图外（坐标可为负/超界），
 *  显示与导出都按并集外扩；没有标注超界时与原图同尺寸、不加边。 */
function contentBounds(includeDraft = false) {
  const bc = baseCanvas!;
  let minX = 0, minY = 0, maxX = bc.width, maxY = bc.height;
  const list = includeDraft && draftObj ? [...objects.value, draftObj] : objects.value;
  for (const o of list) {
    const b = bboxOf(o);
    const pad = Math.max(2, o.width || 2);
    minX = Math.min(minX, b.x - pad); minY = Math.min(minY, b.y - pad);
    maxX = Math.max(maxX, b.x + b.w + pad); maxY = Math.max(maxY, b.y + b.h + pad);
  }
  if (minX < 0) minX -= 4;
  if (minY < 0) minY -= 4;
  if (maxX > bc.width) maxX += 4;
  if (maxY > bc.height) maxY += 4;
  minX = Math.floor(Math.min(0, minX)); minY = Math.floor(Math.min(0, minY));
  maxX = Math.ceil(Math.max(bc.width, maxX)); maxY = Math.ceil(Math.max(bc.height, maxY));
  return { minX, minY, w: maxX - minX, h: maxY - minY, expanded: minX < 0 || minY < 0 || maxX > bc.width || maxY > bc.height };
}
/** 外扩区铺底：每边取边缘平均色平滑渐变铺开，不逐像素拉伸（拉伸会出一条条花色）；
 *  坐标系为原图坐标（调用方已 translate 到并集左上角）。预览与导出共用，同口径。 */
function drawExpandedBg(ctx: CanvasRenderingContext2D, b: ReturnType<typeof contentBounds>) {
  const bc = baseCanvas!;
  const W = bc.width, H = bc.height;
  const maxX = b.minX + b.w, maxY = b.minY + b.h;
  type RGB = [number, number, number];
  const avg = (d: Uint8ClampedArray): RGB => {
    let r = 0, g = 0, bl = 0, n = 0;
    for (let i = 0; i < d.length; i += 16) { r += d[i]; g += d[i + 1]; bl += d[i + 2]; n++; }
    return n ? [r / n, g / n, bl / n] : [255, 255, 255];
  };
  const css = (c: RGB) => `rgb(${Math.round(c[0])},${Math.round(c[1])},${Math.round(c[2])})`;
  let top: RGB = [255, 255, 255], bottom: RGB = top, left: RGB = top, right: RGB = top;
  try {
    const bcx = bc.getContext("2d")!;
    // 取边缘内侧几行/列平均，单行噪点不带进铺底
    const band = Math.max(1, Math.min(8, Math.floor(Math.min(W, H) / 16)));
    top = avg(bcx.getImageData(0, 0, W, band).data);
    bottom = avg(bcx.getImageData(0, H - band, W, band).data);
    left = avg(bcx.getImageData(0, 0, band, H).data);
    right = avg(bcx.getImageData(W - band, 0, band, H).data);
  } catch { /* 取色失败用白底 */ }
  const overall: RGB = [(top[0] + bottom[0] + left[0] + right[0]) / 4,
    (top[1] + bottom[1] + left[1] + right[1]) / 4,
    (top[2] + bottom[2] + left[2] + right[2]) / 4];
  ctx.fillStyle = css(overall);
  ctx.fillRect(b.minX, b.minY, b.w, b.h);
  // 每边：靠原图处用该边平均色，向外渐变到整体平均色，平滑过渡无花纹
  const side = (x: number, y: number, w: number, h: number, gx0: number, gy0: number, gx1: number, gy1: number, c: RGB) => {
    if (w <= 0 || h <= 0) return;
    const gr = ctx.createLinearGradient(gx0, gy0, gx1, gy1);
    gr.addColorStop(0, css(c));
    gr.addColorStop(1, css(overall));
    ctx.fillStyle = gr;
    ctx.fillRect(x, y, w, h);
  };
  side(b.minX, 0, -b.minX, H, 0, 0, b.minX, 0, left);
  side(W, 0, maxX - W, H, W, 0, maxX, 0, right);
  side(0, b.minY, W, -b.minY, 0, 0, 0, b.minY, top);
  side(0, H, W, maxY - H, 0, H, 0, maxY, bottom);
}
function flattenCanvas(): HTMLCanvasElement {
  const bc = baseCanvas!;
  const b = contentBounds();
  const out = document.createElement("canvas");
  out.width = b.w; out.height = b.h;
  const ctx = out.getContext("2d")!;
  ctx.translate(-b.minX, -b.minY);
  if (b.expanded) drawExpandedBg(ctx, b);
  ctx.drawImage(bc, 0, 0);
  for (const o of objects.value) drawObject(ctx, o);
  return out;
}
function canvasDataUrl(): string { return flattenCanvas().toDataURL("image/png"); }

function redraw() {
  const cv = canvasRef.value;
  if (!cv || !baseCanvas) return;
  const b = contentBounds(true);
  viewMinX = b.minX; viewMinY = b.minY;
  if (cv.width !== b.w) cv.width = b.w;
  if (cv.height !== b.h) cv.height = b.h;
  if (shotNW.value !== cv.width) shotNW.value = cv.width;
  if (shotNH.value !== cv.height) shotNH.value = cv.height;
  const ctx = cv.getContext("2d")!;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, cv.width, cv.height);
  ctx.translate(-b.minX, -b.minY);
  if (b.expanded) drawExpandedBg(ctx, b);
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
  if (hoverObjId && hoverObjId !== selectedId.value && tool.value === "cursor") {
    const hov = objects.value.find((o) => o.id === hoverObjId);
    if (hov) {
      const hb = bboxOf(hov);
      const sc = shotScale.value || 1;
      ctx.save();
      ctx.strokeStyle = "#f59e0b";
      ctx.lineWidth = Math.max(1, 2 / sc);
      ctx.setLineDash([6 / sc, 4 / sc]);
      ctx.strokeRect(hb.x - 4 / sc, hb.y - 4 / sc, hb.w + 8 / sc, hb.h + 8 / sc);
      ctx.restore();
    }
  }
  if (selectedId.value && tool.value === "cursor") {
    const sel = objects.value.find((o) => o.id === selectedId.value);
    if (sel) drawSelectionUi(ctx, sel, shotScale.value || 1);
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
    const flowOk = await completeShotFlow(img, "full");
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    if (flowOk) toast(`已截取当前画面 ${img.naturalWidth}×${img.naturalHeight} 并加入小窗${lastShotCopyNote}`);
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
  bumpBaseVersion();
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
  bumpBaseVersion();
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
  selectedId.value = null;
  commitObjects(before);
  addNote(`序号 ${num}`);
  // 保持序号工具选中：连点画布连续生成 1、2、3…（切其它工具才停），撤销后按现存最大号+1 续排
  redraw();
  toast(`已添加序号 ${num}，继续点画布生成 ${num + 1}（切选择工具可拖动/删除）`);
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
  selectedId.value = null;
  commitObjects(before);
  addNote(`贴纸：${st.name}`);
  redraw();
  toast(`已贴贴纸「${st.name}」（${w}×${h}），切选择工具点中它可拖动/缩放/删除`);
}

// ---- 文字 ----
/** 文字标注测宽测高：框宽独立、可超原图宽，位置可到图外（画布外扩承接） */
function clampTextObj(o: EditorObj) {
  if (!baseCanvas || !o.style) return;
  // 文字框宽度独立于位置：新建时按内容自然宽（长文默认 560 宽换行），之后拖动只改位置、
  // 拖角只改框宽，绝不按「到右边缘的剩余宽度」重算——那会让右边缘永远贴着画面右边缘。
  // 小图长文字：框宽可大于原图、位置可拖到图外，画布按并集外扩、背景按边缘颜色铺开，
  // 不再把文字钳回原图内盖满整张图。
  if (!(o.w > 0)) {
    const natural = measureText(o.text || "", o.style).w;
    o.w = Math.max(160, Math.min(560, natural));
  }
  o.w = Math.max(80, o.w);
  o.h = measureText(o.text || "", o.style, o.w).h;
}
function openTextModalAt(p: { x: number; y: number }, editId: string | null = null, anchor?: { x: number; y: number }, cursorOffset: number | null = null) {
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
  // 小窗贴近点击位置；没给锚点时按画布坐标换算视口位置
  if (anchor) placeTextPop(anchor);
  else if (canvasRef.value) {
    const r = canvasRef.value.getBoundingClientRect();
    const sx = canvasRef.value.width ? r.width / canvasRef.value.width : 1;
    const sy = canvasRef.value.height ? r.height / canvasRef.value.height : 1;
    placeTextPop({ x: r.left + (p.x - viewMinX) * sx, y: r.top + (p.y - viewMinY) * sy });
  } else textPopPos.value = null;
  modal.value = "text";
  nextTick(() => {
    const el = textInputRef.value;
    if (!el) return;
    el.focus();
    if (cursorOffset !== null) {
      const off = Math.max(0, Math.min(cursorOffset, el.value.length));
      try { el.setSelectionRange(off, off); } catch { /* ignore */ }
      textCursorPos = off;
    }
  });
}
/** 按点击位置估算文字标注里的字符偏移：复刻绘制折行（逐字测宽），
 *  光标落到点中的那个字后面；点在行尾之后落行尾，点在行首之前落行首。 */
function textCursorOffsetAt(o: EditorObj, p: { x: number; y: number }): number {
  const text = o.text || "";
  const st = o.style;
  if (!st || !text) return text.length;
  const pad = Math.max(2, st.strokeWidth);
  const lh = st.fontSize * 1.28;
  const cv = document.createElement("canvas");
  const ctx = cv.getContext("2d")!;
  ctx.font = fontOf(st);
  const limit = o.w > 0 ? Math.max(st.fontSize, o.w - pad * 2 - 2) : Number.POSITIVE_INFINITY;
  // 折行并记录每行在原文中的起始下标（与 render.wrapTextLines 同算法）
  const lines: { text: string; start: number }[] = [];
  let line = "";
  let lineStart = 0;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "\n") { lines.push({ text: line, start: lineStart }); line = ""; lineStart = i + 1; continue; }
    if (line && ctx.measureText(line + ch).width > limit) {
      lines.push({ text: line, start: lineStart });
      if (ch === " ") { line = ""; lineStart = i + 1; }
      else { line = ch; lineStart = i; }
    } else {
      if (!line) lineStart = i;
      line += ch;
    }
  }
  lines.push({ text: line, start: lineStart });
  const li = Math.max(0, Math.min(lines.length - 1, Math.floor((p.y - o.y - pad) / lh)));
  const ln = lines[li];
  const xRel = p.x - o.x - pad;
  let off = ln.start + ln.text.length;
  for (let i = 0; i < ln.text.length; i++) {
    const wEnd = ctx.measureText(ln.text.slice(0, i + 1)).width;
    if (xRel < wEnd) { off = ln.start + i + 1; break; }
  }
  // 输入框是单行 input，换行符会被浏览器去掉，偏移同步扣掉光标前的换行
  return off - (text.slice(0, off).split("\n").length - 1);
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
    selectedId.value = null;
    commitObjects(before);
    addNote(`文字：「${text.split("\n")[0].slice(0, 24)}」`);
    toast("已添加文字标注（切选择工具点中它，可拖动/拉大字号/删除）");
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
/** 标注命中容差：屏幕约 10px 换算成原图坐标，画布缩小时边线也好点中（真机 6px 点不中放宽） */
function hitTol(): number {
  return 10 / Math.max(0.05, shotScale.value || 1);
}
let hoverObjId: string | null = null; // 悬停压在边线/本体上的标注，画高亮提示可点
function logCanvasHit(msg: string) {
  void invoke("write_app_log", { level: "信息", module: "画布选中", message: msg }).catch(() => {});
}
function hitSelectedHandle(p: { x: number; y: number }): Handle | null {
  const sel = objects.value.find((o) => o.id === selectedId.value);
  if (!sel) return null;
  return hitHandle(sel, p.x, p.y);
}

function onDown(e: MouseEvent) {
  if (modal.value === "text") { textInputRef.value?.focus(); return; } // 文字小窗开着时点画布不重置已输入内容
  if (!hasShot.value) { toast("请先点「截屏」"); return; }
  if (e.button !== 0) return;
  const p = toCanvas(e);
  dragStart = p; dragStartClient = { x: e.clientX, y: e.clientY }; dragScale = shotScale.value || 1;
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
    const hit = topObjectAt(objects.value, p.x, p.y, hitTol());
    logCanvasHit(hit ? `点击命中 kind=${hit.kind} id=${hit.id} scale=${(shotScale.value || 1).toFixed(2)}` : `点击未命中 x=${Math.round(p.x)} y=${Math.round(p.y)} scale=${(shotScale.value || 1).toFixed(2)} 对象数=${objects.value.length}`);
    if (hit) {
      selectedId.value = hit.id;
      dragObjId = hit.id; dragOrig = clone(hit);
      dragBefore = clone(objects.value); dragStart = p; drawMode = "move"; shotObjDrag = true;
      // 选中文字对象时把它的样式载入样式条；双击可改内容
      if (hit.kind === "text" && hit.style) { textStyle.value = { ...hit.style }; toast("已选中文字标注：拖动移位置，拖左右边调框宽，拖上下边拉大拉小字号，双击点哪改哪"); }
      else toast("已选中这个标注：点旁边「× 删除」或按 Delete 单独删它，其余保留");
      redraw();
      return;
    }
    // 点在框内空白：按规矩不选中，提示点边线，免得以为没生效
    const insideBox = [...objects.value].reverse().find((o) => {
      if (o.kind !== "rect" && o.kind !== "ellipse") return false;
      const b = bboxOf(o);
      return p.x > b.x && p.x < b.x + b.w && p.y > b.y && p.y < b.y + b.h;
    });
    if (insideBox) toast("点框的边线才能选中这个标注，框里面点不算");
    if (selectedId.value) { selectedId.value = null; redraw(); }
    return;
  }
  if (t === "text") { openTextModalAt(p, null, { x: e.clientX, y: e.clientY }); return; }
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
/** 拖动中指针的原图坐标：按下点 + 视口位移/缩放。画布外扩导致布局移动时坐标不漂移、不失控。 */
function dragPoint(e: MouseEvent) {
  return {
    x: dragStart.x + (e.clientX - dragStartClient.x) / Math.max(0.01, dragScale),
    y: dragStart.y + (e.clientY - dragStartClient.y) / Math.max(0.01, dragScale),
  };
}

function onMove(e: MouseEvent) {
  if (!drawMode) {
    // 悬停光标：只有压在标注边线/本体或选中手柄上才变手型，框内空白保持普通光标
    const cv = canvasRef.value;
    if (cv) {
      if (tool.value === "cursor" && hasShot.value) {
        const p = toCanvas(e);
        const hd = hitSelectedHandle(p);
        const hov = hd ? null : topObjectAt(objects.value, p.x, p.y, hitTol());
        if (hd) cv.style.cursor = hd === "n" || hd === "s" ? "ns-resize" : hd === "e" || hd === "w" ? "ew-resize" : hd === "nw" || hd === "se" ? "nwse-resize" : "nesw-resize";
        else cv.style.cursor = hov ? "move" : "";
        const hovId = hov ? hov.id : null;
        if (hovId !== hoverObjId) { hoverObjId = hovId; redraw(); }
      } else if (cv.style.cursor) cv.style.cursor = "";
    }
    return;
  }
  const p = dragPoint(e);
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
      selectedId.value = null; // 刚画完不自动选中、不出删除标志；要删切选择工具点中它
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
    const p = dragPoint(e);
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
function onLeave() { if (canvasRef.value) canvasRef.value.style.cursor = ""; if (hoverObjId) { hoverObjId = null; redraw(); } /* 拖出画布不结束：window mousemove 继续跟随，松手才结束（标注可拖到图外） */ }
function onWinMove(e: MouseEvent) {
  if (drawMode && e.target !== canvasRef.value) onMove(e);
}
// 鼠标移出画布后在窗口外松开：window 上兜底复位，避免卡在 move/resize/draw 状态
function onWinUp() { shotPanning = false; shotObjDrag = false; if (drawMode) finishDraw(); }
function onDblClick(e: MouseEvent) {
  if (!hasShot.value || tool.value !== "cursor") return;
  const p = toCanvas(e);
  const hit = topObjectAt(objects.value, p.x, p.y, hitTol());
  if (hit && hit.kind === "text") {
    selectedId.value = hit.id;
    openTextModalAt({ x: hit.x, y: hit.y }, hit.id, { x: e.clientX, y: e.clientY }, textCursorOffsetAt(hit, p));
  }
}

// 保存 / 复制
async function saveShot(showToast = true, register = true, toBatch = true, source = "shot", meta = "{}"): Promise<string | null> {
  if (!hasShot.value) { if (showToast) toast("请先截屏"); return null; }
  try {
    const flat = flattenCanvas();
    // 没改过就保存（底图是原图、无标注对象、未脏）仍算原图；改过一律不标
    const keepOriginal = canvasBaseOriginal.value && !dirty.value && objects.value.length === 0;
    const dataUrl = flat.toDataURL("image/png");
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    lastSavedPath.value = path;
    dirty.value = false;
    canvasBaseOriginal.value = keepOriginal;
    let batchCount = 0;
    const failures: string[] = [];
    const saveHistoryOn = appSettings.value ? appSettings.value.capture.saveHistory : true;
    if (register && saveHistoryOn) {
      try {
        let metaObj: Record<string, unknown> = {};
        try { metaObj = JSON.parse(meta || "{}"); } catch { metaObj = {}; }
        metaObj.original = keepOriginal; // 改过保存不标「原」，没改过保存保留原图标记
        await invoke("save_asset", { path, thumb: path, width: flat.width, height: flat.height, source, meta: JSON.stringify(metaObj) });
        await loadHistory();
      } catch (e) { failures.push("写入历史库失败：" + e); }
    }
    // 入批次与「保存历史」开关解耦：保存即进小窗
    if (register && toBatch) {
      try {
        await invoke("add_batch_item", { path, width: flat.width, height: flat.height, kind: "image", original: keepOriginal });
        const list = await invoke<unknown[]>("list_batch");
        batchCount = list.length;
        await invoke("show_tray", { expand: false }).catch(() => { /* 托盘显示失败不阻断保存 */ });
      } catch (e) { failures.push("加入小窗失败：" + e); }
      await refreshSideAssets();
      broadcastAssetsChanged();
    }
    // 任一子步骤失败只报失败，不再紧跟一句成功把失败盖掉
    if (showToast) {
      if (failures.length) toast(`PNG 已保存到 ${path}，但${failures.join("；")}`);
      else if (!register) toast("已保存 PNG：" + path);
      else if (!saveHistoryOn) toast(batchCount ? `已保存 PNG 并加入批次托盘（本批 ${batchCount} 项）；设置中「保存历史」已关闭，未写入历史库` : `已保存 PNG：${path}（设置中「保存历史」已关闭，未写入历史库）`);
      else toast(batchCount ? `已保存并入库，已加入批次托盘（本批 ${batchCount} 项）` : "已保存并入库：" + path);
    }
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
// 截完自动复制到系统剪贴板（设置「截屏后自动复制到剪贴板」默认开）：
// 复用后端 copy_image_to_clipboard（隐藏窗口、不闪进程窗，PNG 图片格式可直接粘贴到微信/QQ/输入框）；
// 剪贴板被占用时自动重试 3 次；返回拼到完成提示后面的话，失败明说、不假报成功。
let lastShotCopyNote = "";
async function autoCopyAfterShot(dataUrl: string): Promise<string> {
  if (appSettings.value && appSettings.value.capture.autoCopy === false) return "";
  let lastErr: unknown = null;
  for (let i = 0; i < 3; i++) {
    try {
      await invoke<string>("copy_image_to_clipboard", { dataUrl });
      return "，已复制到剪贴板，可直接粘贴";
    } catch (e) {
      lastErr = e;
      if (i < 2) await sleep(250 * (i + 1));
    }
  }
  return `，自动复制失败（${lastErr}），截图已保存，可在小窗或画布手动复制`;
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
    if (await completeShotFlow(out, "overlay")) toast(`已框选 ${sw}×${sh} 并送入画布、加入小窗${lastShotCopyNote}`);
  } catch (e) { toast("框选失败：" + e); }
}
async function confirmFullShot() {
  if (!regionSrc.value) return;
  try {
    const img = await loadImage(regionSrc.value);
    modal.value = null; regionSrc.value = ""; regionRect.value = null;
    await putImageToCanvas(img, "");
    if (await completeShotFlow(img, "full")) toast(`已截取整屏 ${img.naturalWidth}×${img.naturalHeight} 并加入小窗${lastShotCopyNote}`);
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
      invoke("save_asset", { path: imgPath, thumb: imgPath, width: flat.width, height: flat.height, source: "shot", meta: JSON.stringify({ original: false }) })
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
  cam: "https://console.cloud.tencent.com/cam",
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
/** 打包进度文案：总百分比 + 当前文件 + 已传/总大小 */
function packProgressText(): string {
  const p = packProgress.value;
  if (!p) return "打包中…";
  if (p.stage === "keyframes") return "抽关键帧…";
  if (p.stage === "verify") return "验证链接…";
  if (p.stage === "done") return "上传完成";
  const mb = (n: number) => (n / 1048576).toFixed(1);
  const size = p.totalBytes > 0 ? ` ${mb(p.uploadedBytes)}/${mb(p.totalBytes)}MB` : "";
  return `上传中 ${p.percent}%${p.file ? " " + p.file : ""}${size}`;
}
/** 按钮进度条填充百分比：抽帧给一点、验证近满、完成满格，平时按上传百分比 */
function packPct(): number {
  const p = packProgress.value;
  if (!p) return 5;
  if (p.stage === "keyframes") return 8;
  if (p.stage === "verify") return 96;
  if (p.stage === "done") return 100;
  return Math.max(0, Math.min(100, p.percent || 0));
}
function packBtnStyle(): Record<string, string> {
  return { "--pack-pct": packPct() + "%" };
}
/** 按钮内短文案：打包中 + 百分比（长文案放 title 悬停看） */
function packBtnText(): string {
  const p = packProgress.value;
  if (!p) return "打包中…";
  if (p.stage === "keyframes") return "抽关键帧…";
  if (p.stage === "verify") return "验证链接…";
  if (p.stage === "done") return "打包完成";
  return `打包中 ${p.percent}%`;
}
/** 公开访问域名是否明显填错（像是控制台登录地址）：带 login 路径 / username 参数 / 查询串 */
function publicBaseLooksWrong(v: string): boolean {
  const s = (v || "").trim().toLowerCase();
  return !!s && (s.includes("cloud.tencent.com") || s.includes("login") || s.includes("subaccount") || s.includes("username=") || s.includes("?"));
}
/** Endpoint 是否误填成腾讯云控制台登录地址（子账号登录页等） */
function endpointLooksLikeLogin(v: string): boolean {
  const s = (v || "").trim().toLowerCase();
  return s.includes("cloud.tencent.com/login") || (s.includes("cloud.tencent.com") && s.includes("subaccount"));
}
const aiLinkEndpointFixMsg = ref("");
/** Endpoint 误填登录地址时当场自动修正为 COS 存储地址，返回是否修正过 */
function correctEndpointIfLogin(): boolean {
  const st = appSettings.value?.storage;
  if (!st || !endpointLooksLikeLogin(st.endpoint)) return false;
  const r = st.region.trim().toLowerCase();
  const region = /^[a-z]{2}-[a-z]+$/.test(r) ? r : "ap-guangzhou";
  st.endpoint = `https://cos.${region}.myqcloud.com`;
  if (!/^[a-z]{2}-[a-z]+$/.test(r)) st.region = region;
  aiLinkEndpointFixMsg.value = "这是登录地址，不是存储地址，已帮你改成正确地址";
  return true;
}
/** 一键填入广州 COS 的 Endpoint（和 Region） */
function fillCosEndpoint() {
  const st = appSettings.value?.storage;
  if (!st) return;
  const r = st.region.trim().toLowerCase();
  const region = /^[a-z]{2}-[a-z]+$/.test(r) ? r : "ap-guangzhou";
  st.endpoint = `https://cos.${region}.myqcloud.com`;
  if (!/^[a-z]{2}-[a-z]+$/.test(r)) st.region = region;
  aiLinkEndpointFixMsg.value = "";
  toast("Endpoint 已填好，记得点右下角「保存并生效」");
}
/** AI 链接包配置强校验：填错直接拦截（保存/测试/生成前），返回人话原因，空串=没问题 */
function storageProblem(): string {
  const st = appSettings.value?.storage;
  if (!st) return "";
  if (endpointLooksLikeLogin(st.endpoint)) return "Endpoint 填的是登录地址，不是存储地址，请改成 https://cos.ap-guangzhou.myqcloud.com";
  if (publicBaseLooksWrong(st.publicBaseUrl)) return "公开访问域名填错了（像是腾讯云控制台/子用户登录地址），请清空「公开访问域名」，一般留空即可";
  const bp = bucketSuffixProblem();
  if (bp) return bp;
  const m = st.endpoint.toLowerCase().match(/\.cos\.([a-z]{2}-[a-z]+)\.myqcloud\.com/) || st.endpoint.toLowerCase().match(/\/\/cos\.([a-z]{2}-[a-z]+)\.myqcloud\.com/);
  if (m && st.region.trim() && st.region.trim().toLowerCase() !== "auto" && st.region.trim().toLowerCase() !== m[1])
    return `Region 与 Endpoint 地域不一致：Endpoint 是 ${m[1]}，Region 填的是 ${st.region.trim()}，请改成一致（都填 ${m[1]}）`;
  return "";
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
type PackScope = "none" | "marks" | "full";
interface PackTranscriptInfo { hasMarks: boolean; markCount: number; hasTranscript: boolean; marksText: string; fullText: string }
const pendingPack = ref<{ base: Record<string, unknown>; info: PackTranscriptInfo; scope: PackScope } | null>(null);
const isMediaPath = (path: string) => /\.(mp4|mov|mkv|webm|avi|mp3|wav|m4a|aac|flac|ogg)$/i.test(path || "");
async function fetchPackInfo(paths: string[]): Promise<PackTranscriptInfo> {
  try { return await invoke<PackTranscriptInfo>("pack_transcript_info", { paths }); }
  catch { return { hasMarks: false, markCount: 0, hasTranscript: false, marksText: "", fullText: "" }; }
}
function defaultPackScope(info: PackTranscriptInfo): PackScope {
  return info.hasMarks && info.marksText.trim() ? "marks" : "none";
}
function packParamsWithScope(base: Record<string, unknown>, info: PackTranscriptInfo, scope: PackScope): Record<string, unknown> {
  const transcript = scope === "marks" ? info.marksText : scope === "full" ? info.fullText : "";
  return { ...base, transcript, transcriptScope: transcript.trim() ? scope : "none" };
}
/** 打包视频/录音先选转写范围；图片不走这里。选完点确认才真正上传。 */
function askPackScope(base: Record<string, unknown>, info: PackTranscriptInfo) {
  pendingPack.value = { base, info, scope: defaultPackScope(info) };
  modal.value = "packScope";
}
async function confirmPackScope() {
  const p = pendingPack.value;
  if (!p || packBusy.value) return;
  modal.value = null;
  pendingPack.value = null;
  packBusy.value = true;
  try {
    const done = await uploadAiLink(packParamsWithScope(p.base, p.info, p.scope));
    if (!done) {
      toast("未配置对象存储：照设置 → AI 链接包的六步填好，就能打包生成链接发给 AI");
      openSettings("ailink");
      await showMainWindow();
    }
  } catch (e) {
    toast("打包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}
async function uploadAiLink(params: Record<string, unknown>): Promise<boolean> {
  const st = await invoke<AiLinkStatus>("ai_link_status");
  if (!st.configured) return false;
  await ensureAiLinkListener();
  packProgress.value = null;
  const res = await invoke<AiLinkResult>("upload_ai_link_pack", { params });
  lastPackDir.value = res.dir;
  setProbe(probeAi, "ok");
  await copyText(res.promptText, `AI 链接包已生成并通过匿名验证（AI 可直接打开），提示文本已复制（设定过期 ${res.expireAt}，到期删除需存储桶生命周期规则）`);
  toast("链接包完成：" + res.noteUrl);
  void loadPackHistory();
  if (res.warning) toast(res.warning);
  return true;
}
// ===== 打包给 AI 历史：后端本机持久化，设置 → AI 链接包页列出 =====
interface PackHistoryEntry { id: string; createdAt: string; title: string; summary: string; noteUrl: string; promptText: string; expireAt: string; uploadedBytes: number }
const packHistory = ref<PackHistoryEntry[]>([]);
async function loadPackHistory() {
  try { packHistory.value = await invoke<PackHistoryEntry[]>("list_pack_history"); } catch { /* 历史读不到不挡设置页 */ }
}
function packExpired(e: PackHistoryEntry): boolean {
  const t = Date.parse(e.expireAt.replace(" ", "T"));
  return !Number.isNaN(t) && t < Date.now();
}
async function deletePackHistory(id: string) {
  try { packHistory.value = await invoke<PackHistoryEntry[]>("delete_pack_history", { id }); } catch (e) { toast("删除失败：" + e); }
}
async function clearPackHistory() {
  try { packHistory.value = await invoke<PackHistoryEntry[]>("clear_pack_history"); toast("打包历史已清空（云端文件不动）"); } catch (e) { toast("清空失败：" + e); }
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
      transcriptScope: "none",
    });
    if (!done) {
      toast("未配置对象存储：照设置 → AI 链接包的六步填好，就能打包生成链接发给 AI");
      openSettings("ailink");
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
  const path = r.savedPath || r.videoPath;
  const info = await fetchPackInfo([path]);
  // 内存里刚转写的稿优先补上（还没落盘时也能选）
  if (!info.fullText.trim() && sessionAsr.value) {
    const parts: string[] = [];
    if (sessionAsr.value.intro) parts.push("【开场】\n" + sessionAsr.value.intro);
    if (sessionAsr.value.transcript) parts.push("【口述全文】\n" + sessionAsr.value.transcript);
    info.fullText = parts.join("\n\n");
    info.hasTranscript = !!info.fullText.trim();
  }
  if (!info.marksText.trim() && sessionAsr.value?.marks?.length) {
    info.marksText = sessionAsr.value.marks.filter((m) => m.text.trim()).map((m) => `标记 ${m.index}\n${m.text.trim()}`).join("\n\n");
    info.hasMarks = true;
    info.hasTranscript = info.hasTranscript || !!info.marksText.trim();
  }
  askPackScope({
    title: "录屏",
    filePath: path,
    annotations: [],
    notes: [],
    ocrText: "",
  }, info);
}
// 任意大文件生成链接包（设置页入口）
async function packAnyFileForAi() {
  if (packBusy.value) return;
  const problem = bucketSuffixProblem();
  if (problem) { toast(problem); return; }
  if (!(await saveAppSettings(true))) return;
  const file = await invoke<string | null>("pick_any_file");
  if (!file) return;
  if (isMediaPath(file)) {
    askPackScope({ title: "", filePath: file, annotations: [], notes: [], ocrText: "" }, await fetchPackInfo([file]));
    return;
  }
  packBusy.value = true;
  try {
    const done = await uploadAiLink({
      title: "",
      filePath: file,
      annotations: [],
      notes: [],
      ocrText: "",
      transcript: "",
      transcriptScope: "none",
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
  "# 照这个格式填，# 开头的行不用管；桶名换成你自己的完整桶名，地域按你的桶改（示例是广州 ap-guangzhou）；密钥只填子账号的",
  "Endpoint: https://cos.ap-guangzhou.myqcloud.com",
  "Region: ap-guangzhou",
  "Bucket: your-bucket-1234567890",
  "AccessKey: ",
  "SecretKey: ",
  "公开访问域名: ",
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
  if (correctEndpointIfLogin()) warnings.push("Endpoint 是登录地址，不是存储地址，已帮你改成正确地址");
  if (/\d{12}$/.test(st.bucket)) warnings.push("Bucket 以 12 位数字结尾，像主账号 ID 不是桶的 APPID（正常是 10 位），去 COS 控制台存储桶列表核对完整桶名");
  if (publicBaseLooksWrong(st.publicBaseUrl)) { st.publicBaseUrl = ""; warnings.push("公开访问域名是登录地址，已拦截清空（一般留空即可）"); }
  else if (st.publicBaseUrl.trim()) warnings.push("公开访问域名非空，请确认它已绑定到这个 COS 桶且桶是公有读，测试连接会匿名实测");
  const sp = storageProblem();
  if (sp) warnings.push(sp);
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
  correctEndpointIfLogin();
  const problem = storageProblem();
  if (problem) { aiLinkTestMsg.value = "测试失败：" + problem; return; }
  aiLinkTestMsg.value = "正在保存并测试连接（含匿名验证链接 AI 能否打开）…";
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
    canvasBaseOriginal.value = isOriginalAsset(a);
    currentAssetId.value = a.id;
    toast("已打开历史截图，可继续标注（Ctrl+Z 回退，双击文字改内容）");
  } catch (e) { toast("打开失败：" + e); }
}

// ===== 顶部「导入」：选本地图片（可多选）复制入库，和截的图一样待遇 =====
const importBusy = ref(false);
async function importImagesTop() {
  if (importBusy.value) return;
  let files: string[] = [];
  try {
    files = await invoke<string[]>("pick_image_files", { multi: true });
  } catch (e) { toast("打开文件选择失败：" + e); return; }
  if (!files || !files.length) return; // 用户取消
  importBusy.value = true;
  const imported: AssetRecord[] = [];
  try {
    for (const src of files) {
      try {
        // 后端复制进截图目录并登记资产（source=import、标「原」），不引用外部原路径
        const rec = await invoke<AssetRecord>("import_asset", { src });
        imported.push(rec);
        await invoke("add_batch_item", { path: rec.path, width: rec.width, height: rec.height, kind: "image", original: true })
          .catch((e) => toast("加入小窗失败：" + e));
      } catch (e) {
        toast(`导入失败（${src.split(/[\\/]/).pop() || src}）：${e}`);
      }
    }
    if (!imported.length) return;
    await refreshSideAssets();
    await loadHistory();
    broadcastAssetsChanged();
    // 多选时第一张进画布可直接标注，其余在右边历史预览里勾选/拼接/打包
    const first = imported[0];
    try {
      const dataUrl = await invoke<string>("read_image_base64", { path: first.path });
      const img = await loadImage(dataUrl);
      mode.value = "shot";
      await putImageToCanvas(img, first.path);
      canvasBaseOriginal.value = true;
      currentAssetId.value = first.id;
    } catch (e) { toast("图片已入库，但载入画布失败：" + e); }
    toast(imported.length > 1
      ? `已导入 ${imported.length} 张图片并入库，第一张已进画布，其余在右边历史预览里`
      : "已导入 1 张图片并入库，已进画布可标注");
  } finally {
    importBusy.value = false;
  }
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
    const fp = list.map((a) => a.id + "|" + a.path + "|" + (a.source || "") + "|" + (a.meta || "")).join("\n");
    if (fp !== sideFingerprint) { sideFingerprint = fp; sideAssets.value = list; }
    historyCount.value = list.length;
    void refreshRecordingCount();
    const alive = new Set(list.map((a) => a.id));
    sideChecked.value = sideChecked.value.filter((id) => alive.has(id));
    // 缩略图缓存只留还活着的，删掉的图不占内存
    for (const id of Object.keys(sideThumbs.value)) if (!alive.has(id)) delete sideThumbs.value[id];
    // 缩略图逐张懒加载（只补缺的，避免每次刷新全量重读）
    for (const a of list.slice(0, 60)) {
      if (sideThumbs.value[a.id]) continue;
      try {
        const url = await invoke<string>("read_thumb_base64", { path: a.thumb || a.path, maxDim: 360 });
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
// 勾选框按住下拉扫选：只选指针真正扫过的项（pointermove 命中检测，
// 列表滚动从指针下溜过的不算）；拖到列表上下边缘自动滚动，
// 新露出的项在指针下继续按起点状态勾/取消，松开/失焦即停。
// 旧版用 pointerenter 且不查按键：窗外松手会残留扫选状态，之后悬停就误选，计数对不上。
let sideDragSel: { value: boolean; visited: Set<string>; x: number; y: number; raf: number } | null = null;
const sideHistEl = ref<HTMLElement | null>(null);
function applySideDragSel(id: string) {
  if (!sideDragSel || sideDragSel.visited.has(id)) return;
  sideDragSel.visited.add(id);
  const has = sideChecked.value.includes(id);
  if (sideDragSel.value && !has) sideChecked.value = [...sideChecked.value, id];
  if (!sideDragSel.value && has) sideChecked.value = sideChecked.value.filter((x) => x !== id);
}
function sideSweepHit() {
  if (!sideDragSel) return;
  const el = document.elementFromPoint(sideDragSel.x, sideDragSel.y)?.closest<HTMLElement>("[data-side-id]");
  if (el?.dataset.sideId) applySideDragSel(el.dataset.sideId);
}
function sideSweepAutoScroll() {
  if (!sideDragSel) return;
  const box = sideHistEl.value;
  if (box) {
    const r = box.getBoundingClientRect(), edge = 40;
    let dy = 0;
    if (sideDragSel.y > r.bottom - edge) dy = Math.min(16, (sideDragSel.y - (r.bottom - edge)) / 2 + 3);
    else if (sideDragSel.y < r.top + edge) dy = -Math.min(16, (r.top + edge - sideDragSel.y) / 2 + 3);
    if (dy) { box.scrollTop += dy; sideSweepHit(); }
  }
  sideDragSel.raf = requestAnimationFrame(sideSweepAutoScroll);
}
function onSideCheckPointerDown(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  sideDragSel = { value: !sideChecked.value.includes(id), visited: new Set(), x: e.clientX, y: e.clientY, raf: 0 };
  applySideDragSel(id);
  sideDragSel.raf = requestAnimationFrame(sideSweepAutoScroll);
  const move = (ev: PointerEvent) => {
    if (!sideDragSel) return;
    if (!(ev.buttons & 1)) { up(); return; }
    sideDragSel.x = ev.clientX; sideDragSel.y = ev.clientY;
    sideSweepHit();
  };
  const up = () => {
    if (sideDragSel) cancelAnimationFrame(sideDragSel.raf);
    sideDragSel = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", up);
    window.removeEventListener("blur", up);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", up);
  window.addEventListener("blur", up);
}
// 计数只数列表里真实存在的勾选项，与眼前绿框一致
const sideCheckedCount = computed(() => sideAssets.value.filter((a) => sideChecked.value.includes(a.id)).length);
// 右侧预览拖出：勾选多张后按住任一已勾选图拖动，一次拖出全部勾选原文件；
// 没勾选（或拖未勾选图）只拖该张。移动超 6px 才启动系统拖放，单击仍载入画布。
const sideDragBusy = ref(false);
let sidePress: { x: number; y: number; asset: AssetRecord; moved: boolean } | null = null;
let sideSuppressClickUntil = 0;
async function dragOutSidePaths(paths: string[]) {
  if (sideDragBusy.value || !paths.length) return;
  sideDragBusy.value = true;
  toast(`拖出 ${paths.length} 个文件：拖到桌面或聊天窗口后松手（Esc 取消）`);
  try {
    toast(await invoke<string>("drag_out_paths", { paths }));
  } catch (e) { toast("拖出失败：" + e); }
  finally { sideDragBusy.value = false; }
}
function onSideThumbPointerDown(e: PointerEvent, a: AssetRecord) {
  if (e.button !== 0) return;
  sidePress = { x: e.clientX, y: e.clientY, asset: a, moved: false };
  const move = (ev: PointerEvent) => {
    if (!sidePress || sidePress.moved) return;
    if (Math.hypot(ev.clientX - sidePress.x, ev.clientY - sidePress.y) > 6) {
      sidePress.moved = true;
      sideSuppressClickUntil = Date.now() + 800;
      const a0 = sidePress.asset;
      const paths = sideChecked.value.includes(a0.id) && sideChecked.value.length > 1
        ? sideCheckedAssets().map((x) => x.path)
        : [a0.path];
      cleanup();
      void dragOutSidePaths(paths);
    }
  };
  const up = () => cleanup();
  const cleanup = () => {
    sidePress = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
}
function onSideThumbClick(a: AssetRecord) {
  if (Date.now() < sideSuppressClickUntil) return;
  void openAsset(a);
}
function clearSideChecked() { sideChecked.value = []; }
function checkAllSide() { sideChecked.value = sideAssets.value.map((a) => a.id); }
/** 批量删除：勾选图原文件进暂存区，60 秒内可撤销 */
async function batchDeleteSide() {
  const sel = sideCheckedAssets();
  if (!sel.length) { toast("先在右侧历史预览里勾选要删除的截图"); return; }
  if (sideBusy.value) return;
  if (!(await askConfirm(`删除选中的 ${sel.length} 张截图原文件？\n60 秒内可撤销，超时真删。`))) return;
  sideBusy.value = true;
  try {
    const r = await invoke<TrashResult>("delete_assets", { ids: sel.map((a) => a.id) });
    if (!r.trashId) toast(r.message);
    pushUndo(r.trashId, r.count, r.expiresInSec);
    sideChecked.value = [];
    if (sel.some((a) => a.id === currentAssetId.value)) currentAssetId.value = "";
    await loadHistory();
    broadcastAssetsChanged();
  } catch (e) { toast("删除失败：" + e); }
  finally { sideBusy.value = false; }
}
function sideCheckedAssets(): AssetRecord[] {
  return sideAssets.value.filter((a) => sideChecked.value.includes(a.id));
}
function assetFileName(path: string) {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i >= 0 ? path.slice(i + 1) : path;
}
/** 预览图时间：优先历史记录时间，解析不到再从文件名里的时间戳解析，都不行返回 null（不显示假时间） */
function assetDate(createdAt: string, path: string): Date | null {
  const d = new Date(createdAt || "");
  if (!isNaN(d.getTime())) return d;
  const name = assetFileName(path || "");
  const m = name.match(/(20\d{2})[-_]?(\d{2})[-_]?(\d{2})[-_ T]?(\d{2})[:_-]?(\d{2})(?:[:_-]?(\d{2}))?/);
  if (m) {
    const dd = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0));
    if (!isNaN(dd.getTime())) return dd;
  }
  return null;
}
const pad2 = (n: number) => String(n).padStart(2, "0");
/** 预览图左下角时间徽标：今天只显示时分，往天显示月-日 时:分 */
function assetTimeBadge(createdAt: string, path: string): string {
  const d = assetDate(createdAt, path);
  if (!d) return "";
  const now = new Date();
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  return d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate()
    ? hm
    : `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${hm}`;
}
/** 预览图悬停提示：只显示几月几号几时几分 + 图片名称 */
function assetHoverTitle(createdAt: string, path: string): string {
  const name = assetFileName(path || "");
  const d = assetDate(createdAt, path);
  if (!d) return name;
  return `${d.getMonth() + 1}月${d.getDate()}日 ${pad2(d.getHours())}:${pad2(d.getMinutes())} · ${name}`;
}
// 画布左右箭头：按右侧截图历史顺序切换（与点历史图载入同一逻辑，未保存标注同样被切走）
const canvasNavBusy = ref(false);
const canvasNavIndex = computed(() => {
  const norm = (s: string) => (s || "").replace(/\\/g, "/").toLowerCase();
  return sideAssets.value.findIndex(
    (a) => (currentAssetId.value && a.id === currentAssetId.value) ||
      (lastSavedPath.value && norm(a.path) === norm(lastSavedPath.value)),
  );
});
const canCanvasPrev = computed(() => canvasNavIndex.value > 0);
const canCanvasNext = computed(() => canvasNavIndex.value >= 0 && canvasNavIndex.value < sideAssets.value.length - 1);
async function canvasNavStep(delta: number) {
  if (canvasNavBusy.value) return;
  const idx = canvasNavIndex.value;
  if (idx < 0) return;
  const target = sideAssets.value[idx + delta];
  if (!target) return;
  canvasNavBusy.value = true;
  try { await openAsset(target); }
  finally { canvasNavBusy.value = false; }
}
// 画布左上角文件名改名：点文件名改主名（保留扩展名），真改文件并同步历史/小窗
const renaming = ref(false);
const renameValue = ref("");
const renameBusy = ref(false);
const renameInputRef = ref<HTMLInputElement | null>(null);
let renameCancelled = false;
const canvasFileName = computed(() => (lastSavedPath.value ? assetFileName(lastSavedPath.value) : ""));
function canvasFileStem() {
  const name = canvasFileName.value;
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(0, i) : name;
}
function startRename() {
  if (!hasShot.value) return;
  if (!lastSavedPath.value) { toast("这张图还没保存，先点「保存并入库」再改名"); return; }
  renameCancelled = false;
  renameValue.value = canvasFileStem();
  renaming.value = true;
  nextTick(() => { renameInputRef.value?.focus(); renameInputRef.value?.select(); });
}
function cancelRename() {
  renameCancelled = true;
  renaming.value = false;
}
async function commitRename() {
  if (renameCancelled || renameBusy.value) { renaming.value = false; return; }
  const stem = renameValue.value.trim();
  renaming.value = false;
  if (!stem || stem === canvasFileStem()) return;
  if (/[\\/:*?"<>|]/.test(stem) || stem.endsWith(".") || stem.endsWith(" ")) {
    toast("文件名不能包含 \\ / : * ? \" < > |，也不能以点或空格结尾");
    return;
  }
  const oldPath = lastSavedPath.value;
  renameBusy.value = true;
  try {
    const newPath = await invoke<string>("rename_history_file", { path: oldPath, newName: stem });
    lastSavedPath.value = newPath;
    sideAssets.value = sideAssets.value.map((a) => (a.path === oldPath ? { ...a, path: newPath } : a));
    toast(`已改名为 ${assetFileName(newPath)}`);
    await loadHistory();
    broadcastAssetsChanged();
  } catch (e) { toast("改名失败：" + e); }
  finally { renameBusy.value = false; }
}
/** 复制选中：勾选截图文件复制到剪贴板，去微信/QQ/文件夹 Ctrl+V 粘贴 */
async function copySelectedSide() {
  const sel = sideCheckedAssets();
  if (!sel.length) { toast("先勾选要复制的截图"); return; }
  if (sideBusy.value) return;
  sideBusy.value = true;
  try {
    const n = await invoke<number>("copy_files_to_clipboard", { paths: sel.map((a) => a.path) });
    toast(`已复制 ${n} 张，去微信/QQ/文件夹按 Ctrl+V 粘贴`);
  } catch (e) { toast(String(e)); }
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
      title: `截图（${sel.length} 张）`,
      filePaths: sel.map((a) => a.path),
      annotations,
      notes: notes.value.map((n) => n.text),
      ocrText: "",
      transcript: "",
      transcriptScope: "none",
    });
    if (!done) {
      toast("未配置对象存储：到设置 → AI 链接包填写后，就能打包生成链接发给 AI");
      openSettings("ailink");
    }
  } catch (e) {
    toast("打包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}

/** 小窗底部「打包给 AI」：勾选/当前预览文件打成链接包；未配置直达设置六步卡 */
async function packTrayPaths(paths: string[], scope?: PackScope) {
  if (!paths.length) { toast("先在小窗选一张图再打包"); return; }
  if (packBusy.value) { toast("正在打包，等这次完成"); return; }
  const base: Record<string, unknown> = {
    title: paths.length > 1 ? `文件（${paths.length} 个）` : isMediaPath(paths[0]) ? "录屏" : "截图",
    annotations: [],
    notes: [],
    ocrText: "",
  };
  // 单个视频走 filePath 才能抽关键帧拼图，多文件走 filePaths
  if (paths.length === 1) base.filePath = paths[0];
  else base.filePaths = paths;
  if (paths.some(isMediaPath)) {
    const info = await fetchPackInfo(paths);
    if (scope) {
      packBusy.value = true;
      try {
        const done = await uploadAiLink(packParamsWithScope(base, info, scope));
        if (!done) {
          toast("未配置对象存储：照设置 → AI 链接包的六步填好，就能打包生成链接发给 AI");
          openSettings("ailink");
          await showMainWindow();
        }
      } catch (e) { toast("打包失败：" + (e instanceof Error ? e.message : String(e))); }
      finally { packBusy.value = false; packProgress.value = null; }
      return;
    }
    askPackScope(base, info);
    await showMainWindow();
    return;
  }
  packBusy.value = true;
  try {
    const done = await uploadAiLink({ ...base, transcript: "", transcriptScope: "none" });
    if (!done) {
      toast("未配置对象存储：照设置 → AI 链接包的六步填好，就能打包生成链接发给 AI");
      openSettings("ailink");
      await showMainWindow();
    }
  } catch (e) {
    toast("打包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    packBusy.value = false;
    packProgress.value = null;
  }
}
/** 小窗「更多 → 按标记切段」：按路径对上历史录屏，逐条切；对不上说人话不乱切 */
async function cutTrayPaths(paths: string[]) {
  if (!paths.length) { toast("先在小窗选一条录屏再切段"); return; }
  await loadRecordings();
  const norm = (x: string) => x.replace(/\\/g, "/").toLowerCase();
  for (const path of paths) {
    const it = recordingItems.value.find((r) => norm(r.path) === norm(path));
    if (!it) { toast("这条不是录屏记录，没法按标记切段，去录音/录像页选一条录屏"); continue; }
    await cutMarkSegments(it);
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
const collagePan = ref({ x: 0, y: 0 }); // 固定坐标系原点偏移（屏幕px）：拖动/缩放时不变，图跟鼠标1:1走、可自由重叠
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
  // 只在打开/排版/点「适应窗口」时居中一次；拖动中绝不重算，否则边缘图拖动时包围盒变、平面重新居中，
  // 图只跟鼠标走一半、另一张反向躲开（水油分离、合不到一起）
  collagePan.value = { x: -(bb.x + bb.w / 2) * collageView.value, y: -(bb.y + bb.h / 2) * collageView.value };
}
function onCollageStagePointerDown(e: PointerEvent) {
  // 拖空白处平移画布（找回拖出界的图）；点图本身走图自己的拖动
  if (e.target !== e.currentTarget) return;
  collageSel.value = "";
  const sx = e.clientX, sy = e.clientY, px = collagePan.value.x, py = collagePan.value.y;
  const move = (ev: PointerEvent) => { collagePan.value = { x: px + ev.clientX - sx, y: py + ev.clientY - sy }; };
  const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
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
    toast(`自由拼接：${items.length} 张已上画布，拖动摆放可自由重叠覆盖、拖右下角缩放、滚轮缩放选中图`);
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
const longEnabled = ref<boolean[]>([]); // 每屏是否计入拼接（点屏标签切换，如评论区那屏点掉不展示）
const longEnabledIdx = computed(() => longShots.value.map((_, i) => i).filter((i) => longEnabled.value[i] !== false));
const longDataUrl = ref("");
const longResult = ref<StitchResult | null>(null);
const longBusy = ref(false);
let longBatchPath = ""; // 已入批次的长图路径，防重复入批次
const longRemain = ref(0);
const longStopRequested = ref(false);
const longPaused = ref(false);
const longCancelRequested = ref(false);
type LongScrollDir = "up" | "down" | "left" | "right";
const longScrollDir = ref<LongScrollDir>("down");
// 逐段滚动方向：longDirs[i] 是第 i 帧到第 i+1 帧实际滚的方向（中途换向靠它二维拼接）
const longDirs = ref<LongScrollDir[]>([]);
const longBarMessage = ref("");
const longHeight = ref(0); // 控制条显示的当前拼接高度（实测）
function longMode(): "auto" | "manual" { try { return localStorage.getItem("annot.longMode") === "manual" ? "manual" : "auto"; } catch { return "auto"; } }
function setLongMode(m: "auto" | "manual") { try { localStorage.setItem("annot.longMode", m); } catch { /* ignore */ } longMenuOpen.value = false; toast(m === "manual" ? "长截图已切手动：框选后自己滚，Enter 结束" : "长截图已切自动：框选后自己滚自己拼"); }
const longTotal = ref(LONG_FRAMES); // 换轴开新列时放宽（向下 7 屏+向右+右侧向下超过 12）
let longPendingReturn: { axis: "vertical" | "horizontal"; sign: number; label: string } | null = null;
function claimLongMain() {
  try { localStorage.setItem("annot.longOwner", JSON.stringify({ owner: "main", ts: Date.now() })); } catch { /* ignore */ }
}
function longOwnerIsTray(): boolean {
  try {
    const v = JSON.parse(localStorage.getItem("annot.longOwner") || "{}");
    return v.owner === "tray" && Date.now() - (v.ts || 0) < 10 * 60 * 1000;
  } catch { return false; }
}
const longDir = ref<"vertical" | "horizontal">("vertical");
const longAdjusts = ref<number[]>([]);
const longSeam = ref(0);
const longRestitchBusy = ref(false);
const longDockClosed = ref(false);
const showLongDock = computed(() => !!longResult.value && !longCropMode.value && !longRestitchBusy.value && !longDockClosed.value);
// 拼缝微调/屏标签平时藏起来，画布点「调整拼接」才出来（2026-12-24 改版）
const stitchPanelOpen = ref(false);
const canAdjustStitch = computed(() => longShots.value.length >= 2);
function loadLongSessionFor(path: string, source?: string) {
  try {
    const v = JSON.parse(localStorage.getItem("annot.longSession") || "{}");
    if (!v.savedPath || (v.savedPath !== path && v.savedPath !== source)) return;
    if (!Array.isArray(v.shots) || v.shots.length < 2) return;
    longShots.value = v.shots;
    longEnabled.value = v.shots.map(() => true);
    longDirs.value = Array.isArray(v.dirs) ? v.dirs : [];
    longAdjusts.value = [];
    longSeam.value = 0;
    longResult.value = null;
    longDataUrl.value = "";
  } catch { /* ignore */ }
}
async function toggleStitchPanel() {
  stitchPanelOpen.value = !stitchPanelOpen.value;
  if (stitchPanelOpen.value && !longResult.value && longShots.value.length >= 2) {
    // 首次打开先按原样重拼一遍拿到拼缝位置（不落盘），微调才有对象
    longAdjusts.value = Array.from({ length: Math.max(0, longEnabledIdx.value.length - 1) }, () => 0);
    await doRestitch({ save: false }).catch((e) => toast("读取拼缝失败：" + e));
  }
}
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
  longEnabled.value.push(true);
  return r;
}
async function captureOneManual() {
  if (longBusy.value) return;
  longBusy.value = true;
  try {
    await sleep(250);
    const hadFrames = longShots.value.length;
    const r = await captureOne();
    // 手动帧按当前方向记段（与自动采集混用时二维拼接仍对齐）
    if (hadFrames >= 1 && longDirs.value.length === hadFrames - 1) longDirs.value.push(longScrollDir.value);
    toast(`已抓一屏：${r.width}×${r.height}（共 ${longShots.value.length} 屏）`);
  } catch (e) { toast("抓屏失败：" + e); }
  finally { longBusy.value = false; }
}
async function doRestitch(opts: { save?: boolean } = {}): Promise<StitchResult | undefined> {
  const idx = longEnabledIdx.value;
  if (idx.length < 1) return undefined;
  const seq = ++longStitchSeq;
  longRestitchBusy.value = true;
  try {
    let r: StitchResult;
    if (idx.length === 1) {
      // 只剩 1 屏：直接展示该屏原图
      const path = longShots.value[idx[0]];
      const dataUrl = await invoke<string>("read_image_base64", { path });
      const img = await loadImage(dataUrl);
      r = { dataUrl, savedPath: path, width: img.naturalWidth, height: img.naturalHeight, screens: 1, overlaps: [], direction: longDir.value, seams: [], gaps: [] };
    } else {
      // 逐段方向按选中帧映射：相邻选中帧之间取进入后一帧那段的方向
      const dirs = longDirs.value.length === longShots.value.length - 1
        ? idx.slice(1).map((j) => longDirs.value[j - 1])
        : null;
      r = await invoke<StitchResult>("stitch_files", {
        paths: idx.map((i) => longShots.value[i]),
        direction: longDir.value,
        adjusts: longAdjusts.value,
        save: opts.save !== false,
        directions: dirs,
      });
    }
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
  if (longEnabledIdx.value.length < 1) { toast("还不能拼接：没有选中的屏，点屏标签至少选 1 屏"); return; }
  longBusy.value = true;
  try {
    longAdjusts.value = Array.from({ length: Math.max(0, longEnabledIdx.value.length - 1) }, () => 0);
    longSeam.value = 0;
    longZoom.value = 0;
    cancelLongCrop();
    const r = await doRestitch({ save: true });
    if (!r) return;
    if (r.savedPath && r.savedPath !== longBatchPath) {
      longBatchPath = r.savedPath;
      await invoke("add_batch_item", { path: r.savedPath, width: r.width, height: r.height, kind: "image", original: true }).catch(() => { /* ignore */ }); // 长图第一次拼好未编辑，标「原」
      await invoke("show_tray", { expand: false }).catch(() => { /* ignore */ });
    }
    stitchPanelOpen.value = true; // Enter 结束滚动后直接进微调（上下键 5px/Shift 50px/滚轮 30px，再 Enter 出图）
    const sus = r.seams.findIndex((x) => x.suspect);
    if (sus >= 0) longSeam.value = sus;
    // 长截图拼接完成同样自动复制到剪贴板
    const copyNote = await autoCopyAfterShot(r.dataUrl);
    toast(`拼接完成（${r.direction === "mixed" ? "多方向" : r.direction === "horizontal" ? "横向" : "竖向"}）：${r.screens} 屏 → ${r.width}×${r.height}${r.gaps.length ? ` · 检出 ${r.gaps.length} 处缺口已高亮` : ""}${sus >= 0 ? " · 有疑似拼缝，按方向键可 1px 微调" : ""}${copyNote}`);
  } catch (e) { toast("拼接失败：" + e); }
  finally { longBusy.value = false; }
}
async function toggleLongShot(i: number) {
  if (longBusy.value || longRestitchBusy.value) return;
  const on = longEnabled.value[i] !== false;
  if (on && longEnabledIdx.value.length <= 1) { toast("至少保留 1 屏在长图里"); return; }
  longEnabled.value[i] = !on;
  longAdjusts.value = Array.from({ length: Math.max(0, longEnabledIdx.value.length - 1) }, () => 0);
  longSeam.value = 0;
  cancelLongCrop();
  if (longResult.value) {
    try {
      const r = await doRestitch({ save: false });
      if (r) toast(`屏 ${i + 1} ${on ? "已移出长图" : "已加入长图"}，现 ${r.screens} 屏 → ${r.width}×${r.height}（点「保存长图」落盘）`);
    } catch (e) { toast("重新拼接失败：" + e); }
  } else {
    toast(`屏 ${i + 1} ${on ? "不计入拼接" : "计入拼接"}（已选 ${longEnabledIdx.value.length}/${longShots.value.length} 屏）`);
  }
}
function scheduleRestitch(delay = 70) {
  if (longNudgeTimer) clearTimeout(longNudgeTimer);
  longNudgeTimer = setTimeout(() => {
    longNudgeTimer = null;
    doRestitch({ save: false }).catch((e) => toast("微调拼接失败：" + e));
  }, delay);
}
function ensureAdjusts() {
  const n = Math.max(0, longEnabledIdx.value.length - 1);
  if (longAdjusts.value.length !== n) {
    longAdjusts.value = Array.from({ length: n }, (_, i) => longAdjusts.value[i] || 0);
  }
}
function selectSeam(delta: number) {
  const n = longSeams.value.length;
  if (!n) return;
  longSeam.value = Math.max(0, Math.min(n - 1, longSeam.value + delta));
}
// 图例可点击处理（2026-12-24）：拼缝/缺口定位、裁剪直达，不光显示
const longGapIdx = ref(-1);
function scrollCanvasTo(x: number, y: number) {
  const v = shotScrollRef.value, c = canvasRef.value;
  if (!v || !c) return;
  const vr = v.getBoundingClientRect(), cr = c.getBoundingClientRect();
  const s = shotScale.value || 1;
  v.scrollLeft += cr.left - vr.left + x * s - v.clientWidth / 2;
  v.scrollTop += cr.top - vr.top + y * s - v.clientHeight / 2;
}
function legendSeam() {
  const seams = longSeams.value;
  if (!seams.length) { toast("当前长图没有拼缝（单屏或已裁剪）"); return; }
  longSeam.value = (longSeam.value + 1) % seams.length;
  const s = seams[longSeam.value];
  const horiz = s.axis === "horizontal" || longResult.value?.direction === "horizontal";
  scrollCanvasTo(s.seamX ?? (horiz ? s.pos : (longResult.value?.width || 0) / 2), s.seamY ?? (horiz ? (longResult.value?.height || 0) / 2 : s.pos));
  toast(`已定位第 ${longSeam.value + 1}/${seams.length} 处拼缝，可用 ±1px/±10px 微调`);
}
function legendGap() {
  const gaps = longGaps.value;
  if (!gaps.length) { toast("当前长图无缺口"); return; }
  longGapIdx.value = (longGapIdx.value + 1) % gaps.length;
  const g = gaps[longGapIdx.value];
  scrollCanvasTo(g.x + g.w / 2, g.y + g.h / 2);
  toast(`已定位第 ${longGapIdx.value + 1}/${gaps.length} 处${g.kind === "seam" ? "疑似漏滚拼缝带" : "缺口"}，可微调拼缝或裁掉`);
}
function legendCrop() {
  pickTool("crop", "裁剪");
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
  if (longEnabledIdx.value.length >= 2 && longResult.value) {
    longAdjusts.value = Array.from({ length: longEnabledIdx.value.length - 1 }, () => 0);
    try {
      const r = await doRestitch({ save: false });
      if (r) toast(`已切换为${dir === "horizontal" ? "横向 →" : "竖向 ↓"}拼接：${r.width}×${r.height}${r.gaps.length ? ` · ${r.gaps.length} 处缺口已高亮` : ""}（微调后点「保存长图」落盘）`);
    } catch (e) { toast("切换方向拼接失败：" + e); }
  } else {
    toast(`拼接方向：${dir === "horizontal" ? "横向 →（适合左右滚动页面）" : "竖向 ↓（适合上下滚动页面）"}`);
  }
}
function longDirArrow(d: LongScrollDir) {
  return d === "up" ? "↑" : d === "left" ? "←" : d === "right" ? "→" : "↓";
}
function syncLongBar() {
  if (!longBusy.value) return;
  invoke("update_long_bar", {
    count: longShots.value.length,
    total: longTotal.value,
    paused: longPaused.value,
    direction: longScrollDir.value,
    message: longBarMessage.value,
    height: longHeight.value,
  }).catch(() => { /* 悬浮条未建时忽略 */ });
}
function pauseLongCapture() {
  if (!longBusy.value || longPaused.value) return;
  longPaused.value = true;
  longBarMessage.value = "已暂停，可手动滚动或换方向";
  syncLongBar();
}
function resumeLongCapture() {
  if (!longBusy.value || !longPaused.value) return;
  longPaused.value = false;
  longBarMessage.value = longPendingReturn ? `继续后先${longPendingReturn.label}` : "";
  syncLongBar();
}
function setLongScrollDir(d: LongScrollDir) {
  // 只在暂停时换向：保证每段过渡是纯单轴滚动，拼接偏移才算得准
  if (!longBusy.value || !longPaused.value) return;
  const prev = longScrollDir.value;
  const prevVert = prev === "up" || prev === "down";
  const nextVert = d === "up" || d === "down";
  longScrollDir.value = d;
  longDir.value = nextVert ? "vertical" : "horizontal";
  if (prevVert !== nextVert && longShots.value.length >= 2) {
    // 换轴开新列/新行：继续后先自动回起点再横滚，右侧列与左侧行对齐，
    // 不在底部空白处向右截（2026-12-24 费用表真机）；帧数上限放宽一列
    longPendingReturn = prevVert
      ? { axis: "vertical", sign: prev === "down" ? -1 : 1, label: prev === "down" ? "回到顶部" : "回到底部" }
      : { axis: "horizontal", sign: prev === "right" ? -1 : 1, label: prev === "right" ? "回到最左" : "回到最右" };
    longTotal.value = Math.min(72, longTotal.value + LONG_FRAMES);
    longBarMessage.value = `已换${longDirArrow(d)}，继续后先${longPendingReturn.label}再截新列`;
  } else {
    longPendingReturn = null;
    longBarMessage.value = `已换${longDirArrow(d)}，点继续采集`;
  }
  syncLongBar();
}
function stopLongCapture() {
  if (!longBusy.value) return;
  longStopRequested.value = true;
  longPaused.value = false; // 暂停中停止也要能退出等待
  toast("正在停止采集，抓完当前屏就回来拼接…");
}
function cancelLongCapture() {
  if (!longBusy.value) return;
  longCancelRequested.value = true;
  longPaused.value = false;
}
// 悬浮条按钮动作（暂停/继续/换向/停止拼接/取消）
function handleLongBarControl(action: string, direction?: string) {
  if (action === "pause") pauseLongCapture();
  else if (action === "resume") resumeLongCapture();
  else if (action === "stop") stopLongCapture();
  else if (action === "cancel") cancelLongCapture();
  else if (action === "dir" && (direction === "up" || direction === "down" || direction === "left" || direction === "right")) {
    setLongScrollDir(direction);
  }
}
async function startLongCapture(region?: LongRegion, scroll?: LongScrollDir) {
  if (longBusy.value) return;
  // 框边箭头定的初始方向；采集途中暂停后可在悬浮条换向（向下接完再向左等）
  longScrollDir.value = scroll || "down";
  longDir.value = longScrollDir.value === "left" || longScrollDir.value === "right" ? "horizontal" : "vertical";
  const scrollArrow = longDirArrow(longScrollDir.value);
  claimLongMain();
  longBusy.value = true;
  longTotal.value = LONG_FRAMES;
  longPendingReturn = null;
  longStopRequested.value = false;
  longCancelRequested.value = false;
  longPaused.value = false;
  longBarMessage.value = longMode() === "manual" ? "手动模式：自己滚动页面，Enter 结束" : "";
  longHeight.value = 0;
  longShots.value = []; longEnabled.value = []; longDataUrl.value = ""; longResult.value = null;
  longDirs.value = [];
  longAdjusts.value = []; longSeam.value = 0; longZoom.value = 0;
  cancelLongCrop();
  const win = getCurrentWindow();
  let minimized = false;
  let cancelled = false;
  try {
    toast(region
      ? `开始长截图（${scrollArrow}自动滚动）：滚不动自动停，悬浮条可暂停/完成`
      : "开始采集：窗口马上最小化，悬浮条可暂停、换方向、停止拼接");
    try { await win.minimize(); minimized = true; } catch { /* 最小化失败也继续 */ }
    await sleep(350); // 只等最小化动画落定，不读秒
    const first = await captureOne(region);
    let prev = first.path;
    let sameRun = 0;
    longRemain.value = longTotal.value - 1;
    // 第一帧抓完再出悬浮条（内容保护本就不进画面，双保险）
    await invoke("show_long_bar", {
      count: longShots.value.length,
      total: longTotal.value,
      paused: false,
      direction: longScrollDir.value,
      message: longBarMessage.value,
      height: longHeight.value,
    }).catch(() => { /* 悬浮条建不出来也不阻断采集，主窗仍可停止 */ });
    while (longShots.value.length < longTotal.value) {
      if (longCancelRequested.value) { cancelled = true; break; }
      if (longStopRequested.value) break;
      if (longMode() !== "manual" && region) {
        // PixWit 式：鼠标移出选区暂停，移回继续
        const cur = await cursorPosition().catch(() => null);
        if (cur) {
          const rx = region.monitorX + region.x * region.scaleFactor, ry = region.monitorY + region.y * region.scaleFactor;
          const rw = region.width * region.scaleFactor, rh = region.height * region.scaleFactor;
          if (cur.x < rx || cur.x > rx + rw || cur.y < ry || cur.y > ry + rh) {
            if (longBarMessage.value !== "鼠标移出选区已暂停，移回继续") { longBarMessage.value = "鼠标移出选区已暂停，移回继续"; syncLongBar(); }
            await sleep(200); continue;
          }
          if (longBarMessage.value === "鼠标移出选区已暂停，移回继续") { longBarMessage.value = ""; syncLongBar(); }
        }
      }
      if (longPaused.value) {
        // 暂停：不滚动不抓帧，用户可手动滚动页面调整；继续后按当前方向接着抓，
        // 手动位移只要与上一帧仍有重叠，拼接时会被重叠检测吸收
        await sleep(150);
        continue;
      }
      if (longPendingReturn) {
        // 换轴后自动回起点：反向滚动直到画面连续不变（到顶/到最左），不抓帧；
        // 回不去也继续（拼接按新列对齐，悬浮条已提示先回顶部）
        const ret: { axis: "vertical" | "horizontal"; sign: number; label: string } = longPendingReturn;
        longPendingReturn = null;
        longBarMessage.value = `正在${ret.label}…`;
        syncLongBar();
        let retPrev = prev;
        let retSame = 0;
        for (let k = 0; k < 160 && !longStopRequested.value && !longCancelRequested.value && !longPaused.value; k++) {
          const st = longMode() === "manual" ? { sent: true, message: "" } : await invoke<{ sent: boolean; message: string }>("auto_scroll_step", {
            direction: ret.axis,
            notches: 1 * ret.sign,
            x: region ? Math.round(region.monitorX + (region.x + region.width / 2) * region.scaleFactor) : null,
            y: region ? Math.round(region.monitorY + (region.y + region.height / 2) * region.scaleFactor) : null,
          });
          if (!st.sent) break;
          await sleep(650);
          const t = region
            ? await invoke<CaptureResult>("capture_region", { x: region.x, y: region.y, width: region.width, height: region.height })
            : await invoke<CaptureResult>("capture_full");
          const same = await invoke<boolean>("files_same", { a: retPrev, b: t.path }).catch(() => false);
          retPrev = t.path;
          if (same) { retSame += 1; if (retSame >= 2) break; } else retSame = 0;
        }
        if (longPaused.value) { longPendingReturn = ret; continue; }
        prev = retPrev;
        longBarMessage.value = `${ret.label}完成，截新列中`;
        syncLongBar();
        if (longStopRequested.value || longCancelRequested.value) break;
      }
      const dir = longScrollDir.value;
      const horizontal = dir === "left" || dir === "right";
      const sign = dir === "up" || dir === "left" ? -1 : 1;
      const st = await invoke<{ sent: boolean; message: string }>("auto_scroll_step", {
        direction: horizontal ? "horizontal" : "vertical",
        notches: 1 * sign,
        // 区域长截图把滚轮发到选区中心（物理坐标）；整屏不传，后端用前台窗口中心
        // （悬浮条拿到焦点时后端自动回退主屏中心，不会滚到悬浮条上）
        x: region ? Math.round(region.monitorX + (region.x + region.width / 2) * region.scaleFactor) : null,
        y: region ? Math.round(region.monitorY + (region.y + region.height / 2) * region.scaleFactor) : null,
      });
      if (!st.sent) break; // 滚不动自动停，直接拼接（QQ 式）
      await sleep(500); // PixWit 式每 0.5 秒滚一次/采一帧
      const r = region
        ? await invoke<CaptureResult>("capture_region", { x: region.x, y: region.y, width: region.width, height: region.height })
        : await invoke<CaptureResult>("capture_full");
      const same = await invoke<boolean>("files_same", { a: prev, b: r.path });
      if (same) {
        sameRun += 1;
        if (longMode() !== "manual" && sameRun >= 3) break; // 自动滚到底停；手动等 Enter
      } else {
        sameRun = 0;
        longShots.value.push(r.path);
        longDirs.value.push(dir);
        prev = r.path;
        try {
          const pv = await invoke<{ height: number; width: number }>("stitch_files", { paths: longShots.value, direction: longDir.value, adjusts: [], save: false, directions: longDirs.value });
          longHeight.value = horizontal ? pv.width : pv.height;
        } catch { /* 高度测不到不阻断 */ }
        syncLongBar();
      }
      longRemain.value = Math.max(0, longTotal.value - longShots.value.length);
    }
    if (longCancelRequested.value) cancelled = true;
  } catch (e) {
    toast("自动滚动截屏失败：" + e);
    await invoke("hide_long_bar").catch(() => { /* ignore */ });
    longBusy.value = false;
    longPaused.value = false;
    if (minimized) { try { await win.unminimize(); await win.setFocus(); } catch { /* ignore */ } }
    return;
  }
  await invoke("hide_long_bar").catch(() => { /* ignore */ });
  longRemain.value = 0;
  longPaused.value = false;
  if (minimized) {
    try { await win.unminimize(); await win.setFocus(); }
    catch (e) { toast("窗口恢复失败，请手动切回：" + e); }
  }
  longBusy.value = false;
  if (cancelled) {
    longShots.value = []; longEnabled.value = []; longDirs.value = []; longDataUrl.value = ""; longResult.value = null;
    toast("已取消长截图，未拼接");
    return;
  }
  // 逐段方向已记录，向上/向左也由二维拼接摆放，不再倒转帧序
  if (longShots.value.length >= 2) {
    await stitchNow();
  } else {
    toast("采集到 " + longShots.value.length + " 屏（目标页面可能未响应滚动），可切换手动抓屏或重试");
  }
}
// 长截图入口（小窗 / 截屏批注页）：先框选区域→确认区域→点框边箭头定方向，选区回传后走 startLongCapture(region, 方向)
const longMenuOpen = ref(false);
async function startLongRegionShot(presetDir?: LongScrollDir) {
  if (longBusy.value || regionBusy.value) return;
  longMenuOpen.value = false;
  // 自动截预选方向：框选确认后直接按此方向小步自动滚动到边
  try {
    if (presetDir) localStorage.setItem("annot.longPresetDir", presetDir);
    else localStorage.removeItem("annot.longPresetDir");
  } catch { /* ignore */ }
  claimLongMain();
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
  longShots.value = []; longEnabled.value = []; longDataUrl.value = ""; longResult.value = null;
  longDirs.value = []; longPaused.value = false; longBarMessage.value = "";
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
async function finishLongFineTune() {
  // 再按 Enter 出图：保存+存历史（sendLongToCanvas 内）+ 复制 + 自动贴图
  await sendLongToCanvas();
  stitchPanelOpen.value = false;
  if (longDataUrl.value && longResult.value) {
    await invoke("copy_image_to_clipboard", { dataUrl: longDataUrl.value }).catch(() => {});
    await invoke("pin_image", { dataUrl: longDataUrl.value, width: longResult.value.width, height: longResult.value.height }).catch(() => {});
    toast("长图已出图：已贴图、复制并存历史");
  }
}
async function sendLongToCanvas(toolId?: string, toolLabel?: string) {
  if (!longDataUrl.value || !longResult.value) return;
  try {
    const saved = await saveLongNow(true);
    if (!saved) { toast("长图保存失败，未送入画布"); return; }
    const img = await loadImage(longDataUrl.value);
    mode.value = "shot";
    await putImageToCanvas(img, saved);
    canvasBaseOriginal.value = !longAdjusts.value.some((x) => x !== 0); // 长图未微调算原图，画布改过保存自动去标
    try {
      await invoke("save_asset", { path: saved, thumb: saved, width: img.naturalWidth, height: img.naturalHeight, source: "long", meta: JSON.stringify({ screens: longResult.value?.screens, direction: longResult.value?.direction, original: !longAdjusts.value.some((x) => x !== 0) }) });
      await loadHistory();
      if (saved !== longBatchPath) {
        longBatchPath = saved;
        await invoke("add_batch_item", { path: saved, width: img.naturalWidth, height: img.naturalHeight, kind: "image", original: !longAdjusts.value.some((x) => x !== 0) }).catch(() => { /* ignore */ });
        await invoke("show_tray", { expand: false }).catch(() => { /* ignore */ });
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
  // 有拼缝矩形就精确盖住重叠带（中途换向的 L 形拼接不横贯全图）
  if (s.seamW != null && s.seamH != null && (s.seamW > 0 || s.seamH > 0)) {
    const horiz = s.axis === "horizontal";
    return {
      left: ((s.seamX || 0) / r.width) * 100 + "%",
      top: ((s.seamY || 0) / r.height) * 100 + "%",
      width: Math.max(0.4, ((horiz ? Math.max(s.seamW, 8) : s.seamW) / r.width) * 100) + "%",
      height: Math.max(0.4, ((horiz ? s.seamH : Math.max(s.seamH, 8)) / r.height) * 100) + "%",
    };
  }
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
const asrEngine = ref<"local" | "cloud" | "openai">("local");
const asrOpenaiBaseUrl = ref("");
const asrOpenaiModel = ref("");
const asrOpenaiApiKey = ref("");
const asrHasOpenaiKey = ref(false);
const openaiTestBusy = ref("");
const openaiTestMsg = ref<Record<string, string>>({});
const openaiTestRaw = ref<Record<string, string>>({});
/** 模型名填错类报错（model not found / invalid model 等）翻译成人话 */
function isModelNameError(raw: unknown): boolean {
  return /model[_\s-]?(not[_\s-]?found|does\s*not\s*exist|invalid|unknown|not\s*(exist|supported|available))|invalid\s+model|unknown\s+model|no\s+such\s+model|image[_\s-]?(url)?[^，。]{0,30}(not\s*supported|unsupported)|does\s*not\s*support\s*(image|vision|audio)|audio[^，。]{0,30}(not\s*supported|unsupported)|模型[^，。]{0,8}(不存在|无效|不对|错误|不支持|未找到)|不支持(图片|看图|音频|语音)/i.test(String(raw || ""));
}
/** 测试前类型预检：明显填错类型直接人话拦住不发请求；名字看不出的不拦，照常真发小样本测 */
function modelTypeProblem(kind: "ocr" | "translate" | "asr", model: string): string {
  const m = (model || "").trim().toLowerCase();
  if (!m) return "先填模型名：识别要能看图的 vision 模型，翻译文字模型即可，转写要语音模型（如 gpt-transcribe、glm-asr-2512）";
  // 2026-12-24 官方核查：以下型号已下线，填了直接说清换现行型号（DeepSeek 官方更新日志 / Kimi 官方模型列表）
  if (/^deepseek-(chat|reasoner)$/.test(m) || m.startsWith("moonshot-v1") || /^kimi-k2($|-)/.test(m))
    return `「${model}」已下线不能调用了。DeepSeek 现行填 deepseek-flash，Kimi 现行填 kimi-k3，选上面厂家会自动填对`;
  const speech = /whisper|paraformer|sensevoice|fun-?asr|qwen[0-9.]*-asr|glm-asr|gpt-(live-)?transcribe|transcribe|speech/.test(m);
  // 官方确认能看图：deepseek-flash、qwen3-vl/qwen4-max/qwen3.5~3.8 多模态、kimi-k3、glm-4.6v/4.5v/4v、gpt-4o/4.1/5.x
  const vision = /vision|-vl|vl-|deepseek-flash|qwen4-max|qwen3\.[5-8]-(plus|flash|max)|qwen.*omni|kimi-k3|glm-[0-9.]+v|gpt-4o|gpt-4\.1|gpt-5|gemini|claude|llava|pixtral/.test(m);
  // 官方确认纯文字（确切型号）：deepseek-v4-pro、qwen-turbo/plus/max（带代际号的 qwen3.7-plus 等能看图不在此列）、glm 文本款、gpt-3.5
  const textOnly = /deepseek-v4-pro|(^|[^0-9.])qwen-(turbo|plus|max)(-|$)|glm-(4-flash|4-air|4\.5-flash|4\.5-air|4\.7-flash)|gpt-3\.5/.test(m);
  if (kind === "asr" && !speech && (vision || textOnly || /^(deepseek|kimi|qwen|glm|gpt|claude|gemini)-/.test(m)))
    return `「${model}」不是语音转写模型，听不了录音。转写要填语音模型（如 gpt-transcribe、glm-asr-2512）；DeepSeek/通义/Kimi 的转写不走这个通用接口，选智谱GLM或OpenAI`;
  if (kind === "ocr" && speech)
    return `「${model}」是语音模型，看不了图。识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash）`;
  if (kind === "ocr" && textOnly && !vision)
    return `「${model}」是纯文字模型，看不了图。识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash）`;
  if (kind === "ocr" && /(^|-)mt(-|$)|translation/.test(m))
    return `「${model}」是专用翻译模型，看不了图。识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash）`;
  if (kind === "translate" && speech)
    return `「${model}」是语音模型，翻不了文字。翻译填文字模型即可（如 deepseek-flash、qwen-mt-flash、glm-4.7-flash）`;
  return "";
}
/** 通用接口填一次：把当前这处的地址、Key 和模型同步到另外两处。
 * 模型按厂家对应带：认得出厂家时填该家在另外两项的对应模型（如智谱识别 glm-4.6v-flash 同步到翻译填 glm-4.7-flash、转写填 glm-asr-2512；
 * DeepSeek/Kimi 识别翻译同模型 deepseek-flash/kimi-k3 直接带过去）；该家没有这类模型（如 DeepSeek 转写）或错型（语音模型塞识别、纯文字/专用翻译塞识别）不硬塞，消息里说清。 */
function syncOpenaiCreds(kind: "ocr" | "translate" | "asr") {
  if (!appSettings.value) return;
  const src = kind === "asr"
    ? { baseUrl: asrOpenaiBaseUrl.value, apiKey: asrOpenaiApiKey.value, model: asrOpenaiModel.value }
    : kind === "ocr" ? appSettings.value.ocrOpenai : appSettings.value.translateOpenai;
  if (!src.baseUrl.trim() && !src.apiKey.trim() && !src.model.trim()) {
    openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: "这处还没填地址、Key 和模型，先填好再同步" };
    return;
  }
  const srcModel = src.model.trim();
  // 认厂家：先按模型名对上该家这一项的模型，再按接口地址对
  const prov = OPENAI_PROVIDERS.find(x => x.name !== "自定义" && srcModel && x.models[kind].toLowerCase() === srcModel.toLowerCase())
    || OPENAI_PROVIDERS.find(x => x.baseUrl && src.baseUrl.trim().startsWith(x.baseUrl.replace(/\/v1$/, "").replace(/\/compatible-mode$/, "").replace(/\/api\/paas\/v4$/, "")))
    || null;
  const done: string[] = [];
  const modelDone: string[] = [];
  const modelSkip: string[] = [];
  const targets: { k: "ocr" | "translate" | "asr"; name: string; set: (baseUrl: string, apiKey: string, model: string) => void }[] = [
    { k: "ocr", name: "识别", set: (b, key, model) => { if (b) appSettings.value!.ocrOpenai.baseUrl = b; if (key) appSettings.value!.ocrOpenai.apiKey = key; if (model) appSettings.value!.ocrOpenai.model = model; } },
    { k: "translate", name: "翻译", set: (b, key, model) => { if (b) appSettings.value!.translateOpenai.baseUrl = b; if (key) appSettings.value!.translateOpenai.apiKey = key; if (model) appSettings.value!.translateOpenai.model = model; } },
    { k: "asr", name: "转写", set: (b, key, model) => { if (b) asrOpenaiBaseUrl.value = b; if (key) asrOpenaiApiKey.value = key; if (model) asrOpenaiModel.value = model; } },
  ];
  for (const t of targets) {
    if (t.k === kind) continue;
    // 目标模型：厂家对应模型优先；认不出厂家就带原模型名，但错型不硬塞
    let targetModel = "";
    if (prov) {
      targetModel = prov.models[t.k];
      if (!targetModel) modelSkip.push(`${t.name}（${prov.name}没有这类模型，模型名没动）`);
    } else if (srcModel && !modelTypeProblem(t.k, srcModel)) {
      targetModel = srcModel;
    } else if (srcModel) {
      modelSkip.push(`${t.name}（「${srcModel}」不适合${t.name}，模型名没动）`);
    }
    t.set(src.baseUrl.trim() ? src.baseUrl : "", src.apiKey.trim() ? src.apiKey : "", targetModel);
    if (prov) providerPick.value = { ...providerPick.value, [t.k]: prov.name };
    done.push(t.name);
    if (targetModel) modelDone.push(`${t.name}填 ${targetModel}`);
  }
  const keyNote = src.apiKey.trim() ? "地址和 Key" : "地址（Key 这处是留空不改、没法同步，要同步请把 Key 填进框里再点）";
  const modelNote = modelDone.length ? `，模型已同步：${modelDone.join("、")}` : srcModel ? "" : "，这处模型名是空的、模型没同步";
  const skipNote = modelSkip.length ? `；没同步模型的：${modelSkip.join("、")}` : "";
  openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: `已把${keyNote}同步到${done.join("、")}${modelNote}${skipNote}，核对后点右下角「保存并生效」` };
  void invoke("write_app_log", { level: "信息", module: "通用接口同步", message: `from=${kind} provider=${prov?.name || "自定义"} srcModel=${srcModel || "-"} modelDone=${modelDone.join(",") || "-"} modelSkip=${modelSkip.join(",") || "-"}` }).catch(() => {});
}
function modelNameProblem(kind: "ocr" | "translate" | "asr"): string {
  const extra = kind === "ocr" ? "识别的模型还必须支持看图（vision），纯文字模型识别不了。" : kind === "asr" ? "转写要用语音模型（如 whisper 类），聊天模型转不了写。" : "";
  return "模型名不对，去服务商控制台复制准确名字粘贴过来，注意大小写和连字符。" + extra;
}
/** 实际使用失败时：模型名错说人话并附原始报错，其余原样 */
function friendlyModelError(prefix: string, e: unknown, kind: "ocr" | "translate" | "asr"): string {
  return isModelNameError(e) ? prefix + modelNameProblem(kind) + "（原始报错：" + e + "）" : prefix + e;
}
/** 通用接口测试连接：用当前表单值测（不要求先保存），结果显示在对应区块下方 */
async function testOpenaiCompat(kind: "ocr" | "translate" | "asr") {
  if (openaiTestBusy.value) return;
  const seg = kind === "asr"
    ? { baseUrl: asrOpenaiBaseUrl.value, apiKey: asrOpenaiApiKey.value, model: asrOpenaiModel.value }
    : kind === "ocr" ? appSettings.value?.ocrOpenai : appSettings.value?.translateOpenai;
  if (!seg || !seg.baseUrl.trim()) { openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: "先填接口地址（base_url），如 https://api.example.com/v1" }; return; }
  const typeProblem = modelTypeProblem(kind, seg.model);
  if (typeProblem) { openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: "测试失败：" + typeProblem }; openaiTestRaw.value = { ...openaiTestRaw.value, [kind]: "" }; return; }
  openaiTestBusy.value = kind;
  openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: "正在测试连接…" };
  openaiTestRaw.value = { ...openaiTestRaw.value, [kind]: "" };
  try {
    const r = await invoke<string>("test_openai_compat", { kind, baseUrl: seg.baseUrl, apiKey: seg.apiKey, model: seg.model });
    openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: r };
  } catch (e) {
    if (isModelNameError(e)) {
      openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: "测试失败：" + modelNameProblem(kind) };
      openaiTestRaw.value = { ...openaiTestRaw.value, [kind]: String(e) };
    } else {
      openaiTestMsg.value = { ...openaiTestMsg.value, [kind]: "测试失败：" + e };
      openaiTestRaw.value = { ...openaiTestRaw.value, [kind]: "" };
    }
  } finally { openaiTestBusy.value = ""; }
}
// ===== 腾讯云未开通/无权限报错翻译成人话 + 高亮对应三步卡 =====
type TencentSvc = "tmt" | "ocr" | "asr";
const permAlert = ref<Record<TencentSvc, boolean>>({ tmt: false, ocr: false, asr: false });
const apiTestRaw = ref<Record<string, string>>({});
function isTencentPermError(raw: unknown): boolean {
  return /UnauthorizedOperation|ActionNotFound|AccessDenied|未开通|无权限|没权限|没有权限|权限不足|not authorized/i.test(String(raw || ""));
}
function tencentPermProblem(svc: TencentSvc): string {
  return svc === "tmt" ? "机器翻译没开通或子账号没翻译权限，照下面三步开"
    : svc === "ocr" ? "文字识别没开通或子账号没识别权限，照下面三步开"
    : "语音识别没开通或子账号没转写权限，照下面三步开";
}
/** 滚动到对应三步卡并高亮（复用状态点 .set-hl 高亮样式） */
function highlightStepsCard(svc: TencentSvc) {
  const locate = (tries: number) => {
    const el = document.getElementById("set-steps-" + svc);
    if (!el) { if (tries > 0) window.setTimeout(() => locate(tries - 1), 200); return; }
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    el.classList.add("set-hl");
    window.setTimeout(() => el.classList.remove("set-hl"), 3000);
  };
  window.setTimeout(() => locate(3), 80);
}
const apiTestBusy = ref("");
const apiTestMsg = ref<Record<string, string>>({});
const apiTestOk = ref<Record<string, boolean>>({});
/** 全接口小样本测试：用当前表单值真发小样本（不必先保存），成功绿勾、失败红字原因 */
async function testApiSample(kind: string) {
  if (apiTestBusy.value) return;
  apiTestBusy.value = kind;
  apiTestMsg.value = { ...apiTestMsg.value, [kind]: "正在发小样本测试…" };
  try {
    const r = await invoke<string>("test_api_sample", {
      kind,
      secretId: asrSecretId.value, secretKey: asrSecretKey.value, region: asrRegion.value,
      whisperBin: whisperBin.value, whisperModel: whisperModel.value,
    });
    apiTestOk.value = { ...apiTestOk.value, [kind]: true };
    apiTestMsg.value = { ...apiTestMsg.value, [kind]: r };
    apiTestRaw.value = { ...apiTestRaw.value, [kind]: "" };
    const okSvc = kind === "tencent-translate" ? "tmt" : kind === "tencent-ocr" ? "ocr" : kind === "tencent-asr" ? "asr" : null;
    if (okSvc) permAlert.value = { ...permAlert.value, [okSvc]: false };
  } catch (e) {
    apiTestOk.value = { ...apiTestOk.value, [kind]: false };
    const svc: TencentSvc | null = kind === "tencent-translate" ? "tmt" : kind === "tencent-ocr" ? "ocr" : kind === "tencent-asr" ? "asr" : null;
    if (svc && isTencentPermError(e)) {
      // 未开通/无权限：只显示人话 + 高亮三步卡，英文原文折叠小字
      apiTestMsg.value = { ...apiTestMsg.value, [kind]: "✗ " + tencentPermProblem(svc) };
      apiTestRaw.value = { ...apiTestRaw.value, [kind]: String(e) };
      permAlert.value = { ...permAlert.value, [svc]: true };
      highlightStepsCard(svc);
    } else {
      apiTestMsg.value = { ...apiTestMsg.value, [kind]: "✗ 测试失败：" + e };
      apiTestRaw.value = { ...apiTestRaw.value, [kind]: "" };
    }
  } finally { apiTestBusy.value = ""; }
}
const asrSecretId = ref("");
const asrPasteText = ref("");
const asrPasteMsg = ref("");
const asrSecretKey = ref("");
const asrRegion = ref("ap-guangzhou");
const asrHasKey = ref(false);
/** 识别/翻译/文字转写共用同一对腾讯云密钥：已保存或已填入即算已填 */
const hasTencentKey = computed(() => !!asrSecretId.value.trim() && (asrHasKey.value || !!asrSecretKey.value.trim()));
const asrEngineType = ref("16k_zh");
const mediaPath = ref("");
const mediaBusy = ref(false);
const mediaResult = ref<MediaTranscript | null>(null);
const mediaMsg = ref("");

const openaiPasteText = ref<Record<string, string>>({ ocr: "", translate: "", asr: "" });
const openaiPasteMsg = ref<Record<string, string>>({ ocr: "", translate: "", asr: "" });
// ===== 通用接口选厂家：用户自己选哪家，就填哪家的地址/模型名 + 拿密钥/控制台/模型列表直达链接（不推荐、不预选） =====
type OpenaiKind = "ocr" | "translate" | "asr";
const OPENAI_PROVIDERS = [
  { name: "DeepSeek", baseUrl: "https://api.deepseek.com", models: { ocr: "deepseek-flash", translate: "deepseek-flash", asr: "" }, note: { asr: "DeepSeek 转写是独立接口，不走这个通用转写接口，这一项请选智谱GLM或OpenAI" }, links: [["拿密钥", "https://platform.deepseek.com/api_keys"], ["控制台", "https://platform.deepseek.com"], ["模型列表", "https://api-docs.deepseek.com/zh-cn/quick_start/pricing"]] },
  { name: "通义千问", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: { ocr: "qwen3-vl-flash", translate: "qwen-mt-flash", asr: "" }, note: { asr: "通义转写（qwen3-asr-flash）不走这个通用转写接口，这一项请选智谱GLM或OpenAI" }, links: [["拿密钥", "https://bailian.console.aliyun.com/?apiKey=1#/api-key"], ["控制台", "https://bailian.console.aliyun.com"], ["模型列表", "https://help.aliyun.com/zh/model-studio/models"]] },
  { name: "Kimi", baseUrl: "https://api.moonshot.cn/v1", models: { ocr: "kimi-k3", translate: "kimi-k3", asr: "" }, note: { asr: "Kimi 官方没有语音转写接口，这一项请选智谱GLM或OpenAI" }, links: [["拿密钥", "https://platform.kimi.com/console/api-keys"], ["控制台", "https://platform.kimi.com/console/api-keys"], ["模型列表", "https://platform.kimi.com/docs/models"]] },
  { name: "智谱GLM", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: { ocr: "glm-4.6v-flash", translate: "glm-4.7-flash", asr: "glm-asr-2512" }, note: {} as Record<string, string>, links: [["拿密钥", "https://bigmodel.cn/usercenter/proj-mgmt/apikeys"], ["控制台", "https://bigmodel.cn/usercenter/proj-mgmt/apikeys"], ["模型列表", "https://docs.bigmodel.cn/cn/guide/start/model-overview"]] },
  { name: "OpenAI", baseUrl: "https://api.openai.com/v1", models: { ocr: "gpt-5.4-mini", translate: "gpt-5.4-mini", asr: "gpt-transcribe" }, note: {} as Record<string, string>, links: [["拿密钥", "https://platform.openai.com/api-keys"], ["控制台", "https://platform.openai.com"], ["模型列表", "https://developers.openai.com/api/docs/models"]] },
  { name: "自定义", baseUrl: "", models: { ocr: "", translate: "", asr: "" }, note: {} as Record<string, string>, links: [] as string[][] },
];
const providerPick = ref<Record<string, string>>({ ocr: "", translate: "", asr: "" });
function openaiSeg(kind: OpenaiKind) {
  return kind === "asr" ? { baseUrl: asrOpenaiBaseUrl.value } : kind === "ocr" ? appSettings.value?.ocrOpenai : appSettings.value?.translateOpenai;
}
function currentProvider(kind: OpenaiKind) {
  const pick = providerPick.value[kind];
  if (pick) return OPENAI_PROVIDERS.find(x => x.name === pick) || null;
  const url = (openaiSeg(kind)?.baseUrl || "").trim();
  if (!url) return null;
  return OPENAI_PROVIDERS.find(x => x.baseUrl && url.startsWith(x.baseUrl.replace(/\/v1$/, "").replace(/\/compatible-mode$/, "").replace(/\/api\/paas\/v4$/, ""))) || OPENAI_PROVIDERS[OPENAI_PROVIDERS.length - 1];
}
function pickProvider(kind: OpenaiKind, name: string) {
  providerPick.value = { ...providerPick.value, [kind]: name };
  const prov = OPENAI_PROVIDERS.find(x => x.name === name);
  if (!prov || name === "自定义") { openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: "自定义：自己填接口地址和模型名，或整段粘贴识别填入" }; return; }
  // 只填地址和该厂家的模型名，不动已填/已保存的密钥；该家没有这类模型时模型名留空并说清
  if (kind === "ocr" && appSettings.value) { appSettings.value.ocrOpenai.baseUrl = prov.baseUrl; appSettings.value.ocrOpenai.model = prov.models.ocr; }
  else if (kind === "translate" && appSettings.value) { appSettings.value.translateOpenai.baseUrl = prov.baseUrl; appSettings.value.translateOpenai.model = prov.models.translate; }
  else if (kind === "asr") { asrOpenaiBaseUrl.value = prov.baseUrl; asrOpenaiModel.value = prov.models.asr; }
  const model = prov.models[kind];
  const kindName = kind === "ocr" ? "能看图的 vision 模型" : kind === "asr" ? "语音模型" : "文字模型";
  openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: model
    ? `已选 ${name}：地址和模型名已填好（可改），点下面「拿密钥」去创建密钥回来粘贴，核对后点右下角「保存并生效」`
    : `已选 ${name}：${(prov.note as Record<string, string>)?.[kind] || `这家没有${kindName}，模型名先留空——这一项请换一家有${kindName}的，或选「自定义」自己填`}` };
}

/** 通用接口整段粘贴解析：地址/Key/模型宽容识别，不自动保存、不显示密钥 */
function parseOpenaiPaste(kind: "ocr" | "translate" | "asr") {
  const text = openaiPasteText.value[kind] || "";
  if (!text.trim()) { openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: "先把接口信息整段粘进来" }; return; }
  const labeled = (re: RegExp) => { const m = text.match(re); return m ? m[1].trim().replace(/^[\"']|[\"',;]$/g, "") : ""; };
  let url = labeled(/(?:base[_\s-]?url|endpoint|接口地址|地址|url)\s*[:：=]\s*(https?:\/\/[^\s\"',;]+)/i) || (text.match(/https?:\/\/[^\s\"',;]+/i)?.[0] || "");
  let key = labeled(/(?:api[_\s-]?key|apikey|密钥|key|token)\s*[:：=]\s*([^\s\"',;]+)/i) || (text.match(/\b(sk-[A-Za-z0-9_\-]{8,})\b/)?.[1] || "");
  let model = labeled(/(?:model(?:[_\s-]?name)?|模型名?|模型)\s*[:：=]\s*([^\s\"',;]+)/i);
  if (!model) { const m = text.match(/\b((?:gpt|whisper|qwen|deepseek|glm|kimi|llama|claude|gemini|moonshot|doubao|ernie|hunyuan|yi|mistral|phi)[A-Za-z0-9._\-]*)/i); if (m && m[1] !== key) model = m[1]; }
  const got: string[] = [];
  const apply = (setUrl: (v: string) => void, setKey: (v: string) => void, setModel: (v: string) => void) => {
    if (url) { setUrl(url); got.push("接口地址"); }
    if (key) { setKey(key); got.push("API Key"); }
    if (model) { setModel(model); got.push("模型名"); }
  };
  if (kind === "ocr" && appSettings.value) apply(v => appSettings.value!.ocrOpenai.baseUrl = v, v => appSettings.value!.ocrOpenai.apiKey = v, v => appSettings.value!.ocrOpenai.model = v);
  else if (kind === "translate" && appSettings.value) apply(v => appSettings.value!.translateOpenai.baseUrl = v, v => appSettings.value!.translateOpenai.apiKey = v, v => appSettings.value!.translateOpenai.model = v);
  else if (kind === "asr") apply(v => asrOpenaiBaseUrl.value = v, v => asrOpenaiApiKey.value = v, v => asrOpenaiModel.value = v);
  openaiPasteMsg.value = { ...openaiPasteMsg.value, [kind]: got.length ? `已填入 ${got.join("、")}，核对后点右下角「保存并生效」` : "没认出来：请粘贴带地址/Key/模型名的整段，或分别填下面三框" };
  if (got.length) openaiPasteText.value = { ...openaiPasteText.value, [kind]: "" };
}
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
    asrEngine.value = c.engine === "cloud" || c.engine === "openai" ? c.engine : "local";
    asrOpenaiBaseUrl.value = c.openaiBaseUrl || "";
    asrOpenaiModel.value = c.openaiModel || "";
    asrHasOpenaiKey.value = !!c.hasOpenaiApiKey;
    asrSecretId.value = c.secretId || "";
    asrHasKey.value = !!c.hasSecretKey;
    asrRegion.value = c.region || "ap-guangzhou";
    asrEngineType.value = c.engineType || "16k_zh";
  } catch { /* 读取失败按默认本地引擎 */ }
}
async function saveAsrConfig(): Promise<boolean> {
  try {
    const c = await invoke<AsrConfig>("set_asr_config", {
      engine: asrEngine.value,
      secretId: asrSecretId.value,
      secretKey: asrSecretKey.value,
      region: asrRegion.value,
      engineType: asrEngineType.value,
      openaiBaseUrl: asrOpenaiBaseUrl.value,
      openaiApiKey: asrOpenaiApiKey.value,
      openaiModel: asrOpenaiModel.value,
    });
    asrHasKey.value = !!c.hasSecretKey;
    asrHasOpenaiKey.value = !!c.hasOpenaiApiKey;
    asrSecretKey.value = "";
    asrOpenaiApiKey.value = "";
    return true;
  } catch (e) { toast("保存文字转写设置失败：" + e); return false; }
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
  mediaMsg.value = asrEngine.value === "cloud" ? "正在上传音频片段到腾讯云识别（55 秒切段）…" : asrEngine.value === "openai" ? "正在用通用接口转写（音频上传到你填的接口）…" : "正在本地 whisper 转写…";
  try {
    const r = await invoke<MediaTranscript>("transcribe_media", {
      path: p,
      engine: asrEngine.value,
      whisperBin: whisperBin.value,
      model: whisperModel.value,
      language: "zh",
    });
    mediaResult.value = r;
    setProbe(probeAsr, "ok");
    mediaMsg.value = r.message;
    toast("转文字完成：" + r.message);
  } catch (e) {
    if (isTencentPermError(e)) { permAlert.value = { ...permAlert.value, asr: true }; setProbe(probeAsr, "bad", tencentPermProblem("asr")); }
    else setProbe(probeAsr, "bad", "文字转写最近一次失败，检查文字转写引擎、密钥/路径和网络后保存重试");
    mediaMsg.value = isTencentPermError(e) ? tencentPermProblem("asr") + "（设置→文字转写）" : friendlyModelError("转写失败：", e, "asr");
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
  markCount: number; // 有标记才在行内显示「切段」按钮（后端读 marks.json）
}
const recordingItems = ref<RecordingItem[]>([]);
const recordingBusy = ref(false);
// 历史录音/录屏勾选：工具排操作对勾选项生效；刷新/删除后清掉已不存在的勾选
const recChecked = ref<string[]>([]);
// 历史分类筛选：全部/录音/录屏，只影响列表显示与条数；勾选状态跨分类保持
const recFilter = ref<"all" | "audio" | "video">("all");
const filteredRecordingItems = computed(() =>
  recFilter.value === "all" ? recordingItems.value : recordingItems.value.filter((it) => it.kind === recFilter.value));
const recCheckedItems = computed(() => recordingItems.value.filter((it) => recChecked.value.includes(it.id)));
const recAllChecked = computed(() => filteredRecordingItems.value.length > 0 && filteredRecordingItems.value.every((it) => recChecked.value.includes(it.id)));
function toggleRecCheck(id: string, on: boolean) {
  recChecked.value = on ? [...new Set([...recChecked.value, id])] : recChecked.value.filter((x) => x !== id);
}
function toggleRecAll(on: boolean) {
  // 全选只作用于当前分类可见条目；取消全选也只取消可见的，别的分类勾选保持
  const visible = new Set(filteredRecordingItems.value.map((it) => it.id));
  recChecked.value = on
    ? [...new Set([...recChecked.value, ...visible])]
    : recChecked.value.filter((id) => !visible.has(id));
}
function pruneRecChecked() {
  const ids = new Set(recordingItems.value.map((it) => it.id));
  recChecked.value = recChecked.value.filter((id) => ids.has(id));
  if (recPlayingId.value && !ids.has(recPlayingId.value)) stopRecPlayback();
}
async function loadRecordings() {
  recordingBusy.value = true;
  try { recordingItems.value = await invoke<RecordingItem[]>("list_recordings");
    recordingVideoCount.value = recordingItems.value.filter((it) => it.kind === "video").length;
    pruneRecChecked();
    void loadCutGroups(); }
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
// 内置播放器连播：勾多个按列表顺序依次播，播完自动下一条；按钮变「停止连播」
const recPlayerRef = ref<HTMLVideoElement | null>(null);
const recPlayingId = ref("");
const recPlayQueue = ref<RecordingItem[]>([]);
const recPlayIndex = ref(0);
const recPlaying = computed(() => !!recPlayingId.value);
const recPlayingItem = computed(() => recordingItems.value.find((it) => it.id === recPlayingId.value) || null);
function stopRecPlayback() {
  const el = recPlayerRef.value;
  if (el) { el.pause(); el.removeAttribute("src"); el.load(); }
  recPlayingId.value = "";
  recPlayQueue.value = [];
  recPlayIndex.value = 0;
}
async function playRecAt(index: number) {
  const it = recPlayQueue.value[index];
  if (!it) { stopRecPlayback(); toast("连播播完了"); return; }
  recPlayIndex.value = index;
  recPlayingId.value = it.id;
  await nextTick();
  const el = recPlayerRef.value;
  if (!el) { stopRecPlayback(); return; }
  el.src = convertFileSrc(it.path);
  try { await el.play(); }
  catch {
    if (recPlayingId.value !== it.id || recPlayIndex.value !== index) return; // 已被 error 事件推进，防连跳两条
    // 内置播放器打不开：只勾一条就改用系统默认播放器，多条跳过这一条继续连播
    if (recPlayQueue.value.length <= 1) {
      stopRecPlayback();
      try { toast(await invoke<string>("open_file", { path: it.path })); }
      catch (e) { toast("播放失败：" + e); }
    } else {
      toast(`「${it.name}」内置播放打不开，已跳过播下一条`);
      await playRecAt(index + 1);
    }
  }
}
async function playCheckedRecordings() {
  if (recPlaying.value) { stopRecPlayback(); toast("已停止连播"); return; }
  const items = recCheckedItems.value;
  if (!items.length) { toast("先勾选要播放的录音/录屏"); return; }
  recPlayQueue.value = [...items];
  toast(items.length > 1 ? `开始连播 ${items.length} 条，播完自动下一条` : `正在播放「${items[0].name}」`);
  await playRecAt(0);
}
function onRecPlayerEnded() {
  if (!recPlaying.value) return;
  void playRecAt(recPlayIndex.value + 1);
}
function onRecPlayerError() {
  if (!recPlaying.value) return;
  const it = recPlayingItem.value;
  if (recPlayQueue.value.length <= 1) {
    const path = it?.path || "";
    stopRecPlayback();
    if (path) {
      void invoke<string>("open_file", { path })
        .then((m) => toast(m))
        .catch((e) => toast("播放失败：" + e));
    }
  } else {
    toast(`「${it?.name || "这一条"}」内置播放打不开，已跳过播下一条`);
    void playRecAt(recPlayIndex.value + 1);
  }
}
// 切走录音/录像页就停连播，不在后台偷偷响
watch(mode, (m) => { if (m !== "voice" && recPlaying.value) stopRecPlayback(); });
async function copyCheckedRecordings() {
  const items = recCheckedItems.value;
  if (!items.length) { toast("先勾选要复制的录音/录屏"); return; }
  try {
    await invoke<number>("copy_files_to_clipboard", { paths: items.map((it) => it.path) });
    toast(items.length > 1 ? `已复制 ${items.length} 个文件，去微信/QQ/文件夹按 Ctrl+V 粘贴` : "已复制，去微信/QQ/文件夹按 Ctrl+V 粘贴");
  } catch (e) { toast("复制失败：" + e); }
}
async function locateCheckedRecordings() {
  const items = recCheckedItems.value;
  if (!items.length) { toast("先勾选要定位的录音/录屏"); return; }
  // 多选只定位第一条，避免弹一排资源管理器窗口刷屏；其余都在录音文件夹各自的会话目录里
  await openFolder(items[0].path);
  if (items.length > 1) toast(`已定位第一条「${items[0].name}」（勾了 ${items.length} 条，只打开一个窗口免得刷屏）`);
}
async function retranscribeRecording(it: RecordingItem) {
  mediaPath.value = it.path;
  toast(`已选「${it.name}」，正在重新转写…`);
  await transcribeMediaNow();
}
async function retranscribeCheckedRecordings() {
  const items = recCheckedItems.value;
  if (!items.length) { toast("先勾选要重新转写的录音/录屏"); return; }
  if (mediaBusy.value) { toast("正在转写，等这一条转完再点"); return; }
  for (let i = 0; i < items.length; i++) {
    if (items.length > 1) toast(`重新转写第 ${i + 1}/${items.length} 条：「${items[i].name}」`);
    await retranscribeRecording(items[i]);
  }
  if (items.length > 1) toast(`勾选的 ${items.length} 条已逐个转写完，结果显示最后一条`);
}
async function deleteRecordingItem(it: RecordingItem) {
  if (!(await askConfirm(`删除「${it.name}」整条${it.kind === "audio" ? "录音" : "录屏"}（含分轨文件）？\n60 秒内可撤销，超时真删。`))) return;
  try {
    const r = await invoke<TrashResult>("delete_recording", { id: it.id });
    if (!r.trashId) toast(r.message);
    pushUndo(r.trashId, r.count, r.expiresInSec);
    recChecked.value = recChecked.value.filter((id) => id !== it.id);
    if (recPlayingId.value === it.id) stopRecPlayback();
    await loadRecordings();
    broadcastAssetsChanged();
  } catch (e) { toast("删除失败：" + e); }
}

// 按标记切重点：点标记到下一个点为一段（最后到录制结束），每段媒体+文字+重点合集，进小窗可拖出
const cutBusyId = ref("");
async function cutMarkSegments(it: { id: string; dir: string; path: string; kind: string; name?: string }) {
  if (cutBusyId.value) return;
  cutBusyId.value = it.id;
  try {
    let r: CutResult;
    try {
      r = await invoke<CutResult>("cut_mark_segments", { dir: it.dir, mediaPath: it.path, confirmOpenEnd: false });
    } catch (e) {
      const msg = String(e);
      if (!msg.startsWith("OPEN_SEGMENT:")) throw e;
      if (!(await askConfirm(msg.slice("OPEN_SEGMENT:".length)))) { toast("已取消切段"); return; }
      r = await invoke<CutResult>("cut_mark_segments", { dir: it.dir, mediaPath: it.path, confirmOpenEnd: true });
    }
    for (const seg of r.segments) {
      await invoke("add_batch_item", { path: seg.mediaPath, width: 0, height: 0, kind: it.kind === "video" ? "video" : "audio" }).catch(() => { /* 入小窗失败不挡切段结果 */ });
    }
    await invoke("add_batch_item", { path: r.highlightPath, width: 0, height: 0, kind: it.kind === "video" ? "video" : "audio" }).catch(() => { /* ignore */ });
    broadcastAssetsChanged();
    sessionMsg.value = r.message;
    // 每段必须在页面列出（此前只弹提示+塞小窗，点了啥都不显示）
    upsertCutGroup(it, r);
    toast(r.message + "，每段在下方「切出的段」里");
  } catch (e) { toast("切段失败：" + e); }
  finally { cutBusyId.value = ""; }
}

// ===== 切出的段：页面列出每段，单段播放/转写/备注/保存/打包/删除 =====
const cutGroups = ref<CutGroup[]>([]);
// 下方大框只显示当前点的那条录屏切出的段；没点行内「切段」不显示
const activeCutDir = ref("");
const visibleCutGroups = computed(() => cutGroups.value.filter((g) => g.dir === activeCutDir.value));
async function cutRecordingRow(it: RecordingItem) {
  activeCutDir.value = it.dir;
  // 已切过：直接在下方大框显示这条的段，不重复切；要重切先删段或重新录
  const existing = cutGroups.value.find((g) => g.dir === it.dir);
  if (existing && existing.segments.length) {
    window.setTimeout(() => document.querySelector(".cut-segments")?.scrollIntoView({ block: "start", behavior: "smooth" }), 80);
    return;
  }
  await cutMarkSegments(it);
}
const segPlayerRef = ref<HTMLVideoElement | null>(null);
const segPlayingPath = ref("");
const segBusyPath = ref("");
const segChecked = ref<string[]>([]);
function toggleSegCheck(path:string,on:boolean){segChecked.value=on?[...new Set([...segChecked.value,path])]:segChecked.value.filter(p=>p!==path);}
const checkedSegs=computed(()=>visibleCutGroups.value.flatMap(g=>g.segments.filter(seg=>segChecked.value.includes(seg.mediaPath)).map(seg=>({g,seg}))));
function upsertCutGroup(it: { dir: string; kind: string; name?: string; path?: string }, r: CutResult) {
  const g: CutGroup = {
    dir: it.dir, kind: it.kind,
    sourceName: it.name || (it.path || "").split(/[\\/]/).pop() || "录制",
    outputDir: r.outputDir, highlightPath: r.highlightPath,
    segments: r.segments.map((s) => ({ ...s, name: s.name || "", desc: s.desc || "", transcript: s.transcript || "", text: s.text || "" })),
  };
  cutGroups.value = [g, ...cutGroups.value.filter((x) => x.dir !== it.dir)];
  activeCutDir.value = it.dir;
  window.setTimeout(() => document.querySelector(".cut-segments")?.scrollIntoView({ block: "start", behavior: "smooth" }), 120);
}
/** 页面打开/刷新时恢复已切段（备注跟着段存，下次打开还在） */
async function loadCutGroups() {
  const groups: CutGroup[] = [];
  for (const it of recordingItems.value) {
    try {
      const r = await invoke<CutResult | null>("list_cut_segments", { dir: it.dir });
      if (r && r.segments.length) {
        const old = cutGroups.value.find((x) => x.dir === it.dir);
        groups.push({
          dir: it.dir, kind: it.kind, sourceName: it.name,
          outputDir: r.outputDir, highlightPath: r.highlightPath,
          segments: r.segments.map((s) => {
            // 本地正在编辑的备注不被刷新冲掉
            const cur = old?.segments.find((x) => x.mediaPath === s.mediaPath);
            return { ...s, name: cur?.name ?? s.name ?? "", desc: cur?.desc ?? s.desc ?? "", transcript: cur?.transcript || s.transcript || "", text: s.text || "" };
          }),
        });
      }
    } catch { /* 单条读不到不挡其他 */ }
  }
  // 刚切完还没进历史列表的组保留
  for (const g of cutGroups.value) if (!groups.some((x) => x.dir === g.dir)) groups.push(g);
  cutGroups.value = groups;
}
function stopSegPlayback() {
  const el = segPlayerRef.value;
  if (el) { el.pause(); el.removeAttribute("src"); el.load(); }
  segPlayingPath.value = "";
}
async function playCutSegment(seg: CutSeg) {
  if (segPlayingPath.value === seg.mediaPath) { stopSegPlayback(); return; }
  stopRecPlayback();
  segPlayingPath.value = seg.mediaPath;
  await nextTick();
  const el = segPlayerRef.value;
  if (!el) { segPlayingPath.value = ""; return; }
  el.src = convertFileSrc(seg.mediaPath);
  try { await el.play(); }
  catch {
    segPlayingPath.value = "";
    try { toast(await invoke<string>("open_file", { path: seg.mediaPath })); }
    catch (e) { toast("播放失败：" + e); }
  }
}
async function saveCutSegmentNote(g: CutGroup, seg: CutSeg, quiet = false) {
  try {
    await invoke("update_cut_segment", { dir: g.dir, mediaPath: seg.mediaPath, name: seg.name, desc: seg.desc, transcript: seg.transcript });
    if (!quiet) toast(`第 ${seg.index} 段备注已保存，下次打开还在`);
  } catch (e) { toast("保存备注失败：" + e); }
}
async function transcribeCutSegment(g: CutGroup, seg: CutSeg) {
  if (segBusyPath.value) { toast("正在转写，等这一段转完"); return; }
  segBusyPath.value = seg.mediaPath;
  try {
    const r = await invoke<MediaTranscript>("transcribe_media", {
      path: seg.mediaPath, engine: asrEngine.value,
      whisperBin: whisperBin.value, model: whisperModel.value, language: "zh",
    });
    seg.transcript = r.text;
    seg.hasText = true;
    await saveCutSegmentNote(g, seg, true);
    toast(`第 ${seg.index} 段转文字完成`);
  } catch (e) { toast(friendlyModelError("这一段转写失败：", e, "asr")); }
  finally { segBusyPath.value = ""; }
}
async function copyCheckedSegFiles() {
  const sel=checkedSegs.value; if(!sel.length){toast("先勾选要复制的段");return;}
  try{await invoke<number>("copy_files_to_clipboard",{paths:sel.map(x=>x.seg.mediaPath)});toast(`已复制 ${sel.length} 段文件，去微信/QQ/文件夹按 Ctrl+V 粘贴`);}catch(e){toast("复制失败："+e);}
}
function packCheckedSegs() {
  if(packBusy.value)return; const sel=checkedSegs.value; if(!sel.length){toast("先勾选要打包的段");return;}
  const notes=sel.map(({seg})=>[`第${seg.index}段`,seg.name.trim()&&`名字：${seg.name.trim()}`,seg.desc.trim()&&`简介：${seg.desc.trim()}`].filter(Boolean).join(" ")).filter(Boolean);
  const txt=sel.map(({seg})=>(seg.transcript||seg.text||"").trim()&&`【第${seg.index}段${seg.name.trim()?` ${seg.name.trim()}`:""}】\n${(seg.transcript||seg.text).trim()}`).filter(Boolean).join("\n\n");
  const base:Record<string,unknown>=sel.length===1
    ?{title:sel[0].seg.name.trim()||`第${sel[0].seg.index}段`,filePath:sel[0].seg.mediaPath,annotations:[],notes,ocrText:""}
    :{title:`切出的 ${sel.length} 段`,filePaths:sel.map(x=>x.seg.mediaPath),annotations:[],notes,ocrText:""};
  askPackScope(base,{hasMarks:!!txt,markCount:sel.length,hasTranscript:!!txt,marksText:txt,fullText:txt});
}
async function deleteCheckedSegs() {
  const sel=checkedSegs.value; if(!sel.length){toast("先勾选要删除的段");return;}
  if(!(await askConfirm(`删除勾选的 ${sel.length} 段？\n60 秒内可撤销，超时真删。`)))return;
  let ok=0;
  for(const {g,seg} of sel){
    try{
      if(segPlayingPath.value===seg.mediaPath)stopSegPlayback();
      const r=await invoke<TrashResult>("delete_cut_segment",{dir:g.dir,mediaPath:seg.mediaPath});
      pushUndo(r.trashId,r.count,r.expiresInSec); ok++;
      g.segments=g.segments.filter(x=>x.mediaPath!==seg.mediaPath);
    }catch(e){toast(`第 ${seg.index} 段删除失败：`+e);}
  }
  cutGroups.value=cutGroups.value.filter(g=>g.segments.length);
  segChecked.value=segChecked.value.filter(p=>cutGroups.value.some(g=>g.segments.some(seg=>seg.mediaPath===p)));
  if(ok){broadcastAssetsChanged();toast(`已删除 ${ok} 段，60 秒内可撤销`);}
}
watch(mode, (m) => { if (m !== "voice" && segPlayingPath.value) stopSegPlayback(); });

// 录音转写：声音由后端 WASAPI 采集（系统声音 + 麦克风按开关），前端只负责计时/波形/转写
let recTimer: number | null = null;
let recStartAt = 0;
// 声音来源开关（「录音转写」与「录屏讲解」共用；默认都打开，记在本机）
const micOn = ref(localStorage.getItem("annot.recMic") !== "0");
const sysOn = ref(localStorage.getItem("annot.recSys") !== "0");
// 录制中切换走后端热静音（立即生效）；本次没在采集的那路后端会回
// applied=false，如实提示下次生效，不假装本次已录上。
async function applyAudioToggle(kind: "mic" | "system") {
  if (recVideoState.value !== "recording") {
    toast(kind === "mic"
      ? (micOn.value ? "已打开麦克风" : "已关闭麦克风")
      : (sysOn.value ? "已打开系统声音" : "已关闭系统声音"));
    return;
  }
  try {
    const r = await invoke<{ systemApplied: boolean; micApplied: boolean; message: string }>(
      "set_recording_audio",
      kind === "mic" ? { mic: micOn.value } : { system: sysOn.value },
    );
    const applied = kind === "mic" ? r.micApplied : r.systemApplied;
    toast(applied
      ? (kind === "mic"
        ? (micOn.value ? "麦克风已恢复录制" : "麦克风已静音（本次录屏）")
        : (sysOn.value ? "系统声音已恢复录制" : "系统声音已静音（本次录屏）"))
      : r.message);
  } catch (e) {
    toast("声音开关切换失败：" + e);
  }
}
function toggleMic() {
  micOn.value = !micOn.value;
  localStorage.setItem("annot.recMic", micOn.value ? "1" : "0");
  void applyAudioToggle("mic");
}
function toggleSys() {
  sysOn.value = !sysOn.value;
  localStorage.setItem("annot.recSys", sysOn.value ? "1" : "0");
  void applyAudioToggle("system");
}
// ===== 顶部状态栏：五项真实状态点（启动自动真测，绿=通过 红=有问题 灰=检测中/未开通；不设黄点）=====
const recordingVideoCount = ref(0);
let lastRecCountAt = 0;
async function refreshRecordingCount() {
  const now = Date.now();
  if (now - lastRecCountAt < 10000) return;
  lastRecCountAt = now;
  try {
    const list = await invoke<RecordingItem[]>("list_recordings");
    recordingItems.value = list;
    recordingVideoCount.value = list.filter((it) => it.kind === "video").length;
    pruneRecChecked();
  } catch { /* 计数失败保持旧值 */ }
}
const micDeviceState = ref<"unknown" | "present" | "absent">("unknown");
async function detectMicDevice() {
  try {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    const ds = await navigator.mediaDevices.enumerateDevices();
    micDeviceState.value = ds.some((d) => d.kind === "audioinput") ? "present" : "absent";
  } catch { micDeviceState.value = "unknown"; }
}
const recordingEnv = ref<RecordingEnv | null>(null);
type StatusState = "ok" | "off" | "bad" | "checking";
interface StatusItem { key: string; label: string; state: StatusState; tab: SetTab; anchor: string; live: boolean }
// ===== 启动自动真测：每次第一次打开程序后台发最小样本检测，不靠用户点击 =====
// 绿=真测通过 红=有问题（含部分可用）灰=未开通/未配置 检测中=灰点闪烁。
// 状态点悬停只显示名称；问题原因不在悬停里写，点红点跳到对应设置，那里感叹号横幅写明。
interface ProbeResult { state: StatusState; problem: string }
const probeOcr = ref<ProbeResult>({ state: "checking", problem: "" });
const probeTr = ref<ProbeResult>({ state: "checking", problem: "" });
const probeAsr = ref<ProbeResult>({ state: "checking", problem: "" });
const probeAi = ref<ProbeResult>({ state: "checking", problem: "" });
function setProbe(r: { value: ProbeResult }, state: StatusState, problem = "") {
  r.value = { state, problem };
}
function ocrTestDataUrl(): string {
  const c = document.createElement("canvas");
  c.width = 520; c.height = 120;
  const g = c.getContext("2d");
  if (g) {
    g.fillStyle = "#ffffff"; g.fillRect(0, 0, 520, 120);
    g.fillStyle = "#000000"; g.font = "bold 52px \"Microsoft YaHei\", Arial";
    // 带中文：只测英文大字绿了不代表中文表格能认
    g.fillText("识别测试 123", 30, 78);
  }
  return c.toDataURL("image/png");
}
async function probeOcrNow() {
  const engine = appSettings.value?.ocr.engine || "win";
  const hasKey = !!asrSecretId.value.trim() && asrHasKey.value;
  try {
    if (engine === "cloud") {
      if (!hasKey) { setProbe(probeOcr, "bad", "选了腾讯云识别但没填密钥，去「文字转写」页填一次密钥"); return; }
      await invoke<string>("test_api_sample", { kind: "tencent-ocr", secretId: asrSecretId.value, secretKey: "", region: asrRegion.value, whisperBin: "", whisperModel: "" });
      setProbe(probeOcr, "ok");
      return;
    }
    if (engine === "openai") {
      if (!appSettings.value?.ocrOpenai.baseUrl.trim()) { setProbe(probeOcr, "bad", "选了通用接口识别但没填接口地址，补齐后保存"); return; }
      await invoke<string>("test_openai_compat", { kind: "ocr", baseUrl: null, apiKey: null, model: null });
      setProbe(probeOcr, "ok");
      return;
    }
    if (engine === "auto" && hasKey) {
      // 自动实际走云端优先（本机认得差时也切云复认），状态点就测腾讯云这条路，
      // 不再拿本机英文测试图的绿点冒充表格能认
      await invoke<string>("test_api_sample", { kind: "tencent-ocr", secretId: asrSecretId.value, secretKey: "", region: asrRegion.value, whisperBin: "", whisperModel: "" });
      setProbe(probeOcr, "ok");
      return;
    }
    // 本机 / 自动但没填密钥：真发一张带中文的测试图给本机识别，认不出中文判红
    const r = await invoke<OcrResp>("ocr_image_base64", { dataUrl: ocrTestDataUrl(), engine: "win" });
    const text = String(r.fullText || (r.blocks || []).map((b) => b.text).join(" ")).trim();
    if (/[\u4e00-\u9fff]{2,}/.test(text)) { setProbe(probeOcr, "ok"); return; }
    setProbe(probeOcr, "bad", text
      ? "本机识别认不出中文（测试图「识别测试 123」没认出中文），检查系统中文语言包，或换腾讯云/自动引擎"
      : "本机识别 没识别出测试图，检查系统中文语言包或换引擎");
  } catch (e) {
    if (isTencentPermError(e)) { permAlert.value = { ...permAlert.value, ocr: true }; setProbe(probeOcr, "bad", tencentPermProblem("ocr")); return; }
    if (isModelNameError(e)) { setProbe(probeOcr, "bad", modelNameProblem("ocr")); return; }
    setProbe(probeOcr, "bad", "识别实测失败，检查识别引擎、密钥和网络后保存重试");
  }
}
async function probeTranslateNow() {
  // 腾讯云机器翻译已停售，默认免费翻译（MyMemory）；状态点按所选引擎真测，
  // 默认免费时测免费通了就绿，不因腾讯未开通报红
  const engine = appSettings.value?.translate.engine || "mymemory";
  try {
    if (engine === "openai") {
      if (!appSettings.value?.translateOpenai.baseUrl.trim()) { setProbe(probeTr, "bad", "选了通用接口翻译但没填接口地址，补齐后保存"); return; }
      await invoke<string>("test_openai_compat", { kind: "translate", baseUrl: null, apiKey: null, model: null });
      setProbe(probeTr, "ok");
      return;
    }
    permAlert.value = { ...permAlert.value, tmt: false };
    const r = await invoke<{ text: string; engine: string }>("translate_text", { text: "Hello", to: "zh", from: "en" });
    if (!r.text.trim()) { setProbe(probeTr, "bad", "翻译实测返回为空，换个引擎或稍后再试"); return; }
    setProbe(probeTr, "ok");
  } catch (e) {
    setProbe(probeTr, "bad", isModelNameError(e) ? modelNameProblem("translate") : "翻译接口限流或网络不通，稍后再试");
    console.warn("[status-probe] translate", e);
  }
}
async function probeAsrNow() {
  try {
    if (asrEngine.value === "local") {
      if (!whisperBin.value.trim() && !whisperModel.value.trim()) {
        setProbe(probeAsr, "off", "本地 whisper 还没填路径，填好或切云端引擎");
        return;
      }
      await invoke<string>("test_api_sample", { kind: "whisper", secretId: "", secretKey: "", region: "", whisperBin: whisperBin.value, whisperModel: whisperModel.value });
      setProbe(probeAsr, "ok");
      return;
    }
    if (asrEngine.value === "cloud") {
      if (!asrSecretId.value.trim() || !asrHasKey.value) { setProbe(probeAsr, "bad", "选了腾讯云 ASR 但没填密钥，补齐后保存"); return; }
      await invoke<string>("test_api_sample", { kind: "tencent-asr", secretId: asrSecretId.value, secretKey: "", region: asrRegion.value, whisperBin: "", whisperModel: "" });
      setProbe(probeAsr, "ok");
      return;
    }
    if (!asrOpenaiBaseUrl.value.trim()) { setProbe(probeAsr, "bad", "选了通用接口转写但没填接口地址，补齐后保存"); return; }
    await invoke<string>("test_openai_compat", { kind: "asr", baseUrl: null, apiKey: null, model: null });
    setProbe(probeAsr, "ok");
  } catch (e) {
    if (isTencentPermError(e)) { permAlert.value = { ...permAlert.value, asr: true }; setProbe(probeAsr, "bad", tencentPermProblem("asr")); return; }
    if (isModelNameError(e)) { setProbe(probeAsr, "bad", modelNameProblem("asr")); return; }
    setProbe(probeAsr, "bad", "文字转写实测失败，检查文字转写引擎、密钥/路径和网络后保存重试");
  }
}
async function probeAiNow() {
  const st = appSettings.value?.storage;
  const fields: [string, string][] = st ? [["Endpoint", st.endpoint], ["Bucket", st.bucket], ["AccessKey", st.accessKey], ["SecretKey", st.secretKey]] : [];
  const missing = fields.filter(([, v]) => !v.trim()).map(([k]) => k);
  if (!st || missing.length === fields.length) {
    setProbe(probeAi, "off", "还没配置对象存储，填好下面七项后保存");
    return;
  }
  if (missing.length) {
    setProbe(probeAi, "bad", "AI 链接包还缺 " + missing.join("、") + "，补齐后保存");
    return;
  }
  const prob = storageProblem();
  if (prob) { setProbe(probeAi, "bad", prob); return; }
  try {
    // 真探针：签名上传小文件 + 匿名读回验证，通了才绿
    await invoke<string>("ai_link_test");
    setProbe(probeAi, "ok");
  } catch (e) {
    setProbe(probeAi, "bad", "AI 链接包实测失败，检查 Bucket、密钥和地域后保存重试");
  }
}
let startupProbesRan = false;
function runStartupProbes(force = false) {
  if (startupProbesRan && !force) return;
  startupProbesRan = true;
  // 后台并行真测，不阻塞打开；未配置的项在各自函数里直接灰/红，不发请求
  void Promise.allSettled([probeOcrNow(), probeTranslateNow(), probeAsrNow(), probeAiNow()]);
}
const audioProblem = computed(() =>
  micDeviceState.value === "absent" ? "没检测到麦克风设备，检查麦克风连接和 Windows 麦克风权限" : "");
const screenProblem = computed(() =>
  recordingEnv.value && !recordingEnv.value.ffmpegOk
    ? (recordingEnv.value.message || "录屏组件缺失，录屏用不了，修复软件后再试") : "");
const statusItems = computed<StatusItem[]>(() => {
  // 识别/翻译任一有问题（含部分可用）整项红；都通过才绿；还没测完灰闪烁
  const ocrTrState: StatusState =
    probeOcr.value.state === "bad" || probeTr.value.state === "bad" ? "bad"
    : probeOcr.value.state === "checking" || probeTr.value.state === "checking" ? "checking"
    : "ok";
  return [
    { key: "audio", label: "录音", tab: "voice", anchor: "set-anchor-audio", live: recState.value === "recording",
      state: micDeviceState.value === "present" ? "ok" : micDeviceState.value === "absent" ? "bad" : "checking" },
    { key: "screen", label: "录屏", tab: "capture", anchor: "set-anchor-screen", live: recVideoState.value === "recording" && !recVideoPaused.value,
      state: !recordingEnv.value ? "checking" : recordingEnv.value.ffmpegOk ? "ok" : "bad" },
    { key: "ocrtr", label: "识别翻译", tab: "ocr", live: false, state: ocrTrState,
      anchor: probeOcr.value.state === "bad" ? (permAlert.value.ocr ? "set-steps-ocr" : "set-anchor-ocr") : probeTr.value.state === "bad" ? (permAlert.value.tmt ? "set-steps-tmt" : "set-anchor-translate") : "set-anchor-ocr" },
    { key: "asr", label: "文字转写", tab: "voice", anchor: permAlert.value.asr ? "set-steps-asr" : "set-anchor-asr", live: recState.value === "transcribing",
      state: probeAsr.value.state },
    { key: "ailink", label: "AI链接包", tab: "ailink", anchor: "set-anchor-ailink", live: false,
      state: probeAi.value.state },
  ];
});
/** 点状态点：跳到对应设置页签并滚动高亮到出问题那一项（那里有感叹号横幅写明问题） */
async function openStatusSettings(it: StatusItem) {
  openSettings(it.tab);
  await nextTick();
  const locate = (tries: number) => {
    const el = document.getElementById(it.anchor);
    if (!el) { if (tries > 0) window.setTimeout(() => locate(tries - 1), 200); return; }
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    el.classList.add("set-hl");
    window.setTimeout(() => el.classList.remove("set-hl"), 3000);
  };
  window.setTimeout(() => locate(3), 80);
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
    if (asrEngine.value === "cloud" || asrEngine.value === "openai") {
      const engineName = asrEngine.value === "cloud" ? "腾讯云 ASR" : "通用接口";
      recMessage.value += asrEngine.value === "cloud"
        ? "；正在用腾讯云 ASR 转写（音频片段出网）…"
        : "；正在用通用接口转写（音频上传到你填的接口）…";
      const r = await invoke<MediaTranscript>("transcribe_media", {
        path: res.wavPath,
        engine: asrEngine.value,
        whisperBin: whisperBin.value,
        model: whisperModel.value,
        language: "zh",
      });
      segments.value = [];
      transcript.value = r.text;
      recMessage.value = `转写完成（${engineName}）：${r.message}`;
      toast(engineName + "转写完成");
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
    recMessage.value = friendlyModelError("停止录音或转写失败：", e, "asr");
    toast("停止录音失败");
  } finally {
    recState.value = "idle";
    void loadRecordings();
  }
}

// ===== 文字标注语音输入：复用后端录音 + 转写链路（只录麦克风），转写文字插入输入框光标处 =====
const textVoiceState = ref<"idle" | "recording" | "transcribing">("idle");
const textVoiceMsg = ref("");
const markVoiceMsg = ref("");
const voiceTarget = ref<"text" | "mark">("text");
const markTextareaRef = ref<HTMLTextAreaElement | null>(null);
let markCursorPos: number | null = null;
const textVoiceElapsed = ref(0);
let textVoiceTimer: number | null = null;
let textVoiceStartAt = 0;
function stopTextVoiceTimer() {
  if (textVoiceTimer !== null) { clearInterval(textVoiceTimer); textVoiceTimer = null; }
}
function insertVoiceText(t: string) {
  const clean = t.trim();
  if (!clean) return;
  if (voiceTarget.value === "mark") {
    const cur = editingMarkText.value;
    const pos = markCursorPos !== null && markCursorPos <= cur.length ? markCursorPos : cur.length;
    const before = cur.slice(0, pos);
    const after = cur.slice(pos);
    const sep = before && !/[\s，。！？、；：,.!?;:]/.test(before.slice(-1)) ? "，" : "";
    editingMarkText.value = before + sep + clean + after;
    markCursorPos = (before + sep + clean).length;
    nextTick(() => {
      const el = markTextareaRef.value;
      if (el) { el.focus(); try { el.setSelectionRange(markCursorPos, markCursorPos); } catch { /* ignore */ } }
    });
    return;
  }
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
function setVoiceMsg(m: string) { if (voiceTarget.value === "mark") markVoiceMsg.value = m; else textVoiceMsg.value = m; }
function voiceEngineLabel() { return asrEngine.value === "cloud" ? "腾讯云 ASR" : asrEngine.value === "openai" ? "通用接口" : "本地 whisper"; }
async function toggleTextVoice(target: "text" | "mark" = "text") {
  if (textVoiceState.value === "idle") voiceTarget.value = target;
  if (textVoiceState.value === "transcribing") return;
  if (textVoiceState.value === "recording") {
    textVoiceState.value = "transcribing";
    stopTextVoiceTimer();
    setVoiceMsg("正在用" + voiceEngineLabel() + "转写…");
    try {
      const res = await invoke<AudioStop>("stop_audio_recording");
      if (res.durationSec < 0.2) {
        setVoiceMsg("录音太短（不足 0.2 秒），未转写，请再说一次");
        return;
      }
      let text = "";
      if (asrEngine.value === "cloud" || asrEngine.value === "openai") {
        const r = await invoke<MediaTranscript>("transcribe_media", {
          path: res.wavPath, engine: asrEngine.value,
          whisperBin: whisperBin.value, model: whisperModel.value, language: "zh",
        });
        text = r.text;
      } else {
        const status = await invoke<WhisperStatus>("check_whisper", { whisperBin: whisperBin.value, model: whisperModel.value });
        if (!status.ready) {
          setVoiceMsg("未转写：" + status.message + "（可在设置「文字转写」页切腾讯云 ASR 或填 whisper 路径）");
          toast("语音输入未转写：本地 whisper 未配置");
          return;
        }
        const r2 = await invoke<TranscribeResult>("transcribe_audio", {
          whisperBin: whisperBin.value, model: whisperModel.value, audio: res.wavPath, language: "zh",
        });
        text = r2.transcript;
      }
      if (!text.trim()) {
        setVoiceMsg("没听清（转写为空），请靠近麦克风再说一次");
        return;
      }
      insertVoiceText(text);
      setVoiceMsg("已填入转写文字，可继续说话追加，或继续编辑");
    } catch (e) {
      setVoiceMsg(friendlyModelError("语音输入失败：", e, "asr"));
      toast(friendlyModelError("语音输入失败：", e, "asr"));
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
    setVoiceMsg(`正在录音（只录麦克风，${voiceEngineLabel()} 转写）：${st.message}，说完再点一次停止`);
    stopTextVoiceTimer();
    textVoiceTimer = window.setInterval(() => {
      textVoiceElapsed.value = Math.floor((Date.now() - textVoiceStartAt) / 1000);
    }, 500);
  } catch (e) {
    stopTextVoiceTimer();
    textVoiceState.value = "idle";
    setVoiceMsg("无法开始录音：" + e + "（检查麦克风是否被占用/权限）");
    toast("无法开始录音：" + e);
  }
}

// ===== 录屏讲解：屏幕视频 + 系统声音 + 麦克风（都由后端采集，按开关混入 mp4）=====
const recVideoState = ref<"idle" | "recording" | "stopping">("idle");
const recVideoPaused = ref(false);
const recVideoElapsed = ref(0);
// 左侧快捷操作默认折叠成一行「快捷键」，悬停/点击展开，移开/再点收起
const quickOpen = ref(false);
let quickPinned = false;
let quickCloseTimer: ReturnType<typeof setTimeout> | null = null;
function quickEnter() {
  if (quickCloseTimer) { clearTimeout(quickCloseTimer); quickCloseTimer = null; }
  quickOpen.value = true;
}
function quickLeave() {
  if (quickPinned) return;
  if (quickCloseTimer) clearTimeout(quickCloseTimer);
  quickCloseTimer = setTimeout(() => { quickOpen.value = false; }, 350);
}
function quickToggle() {
  if (quickOpen.value && !quickPinned) { quickOpen.value = false; return; }
  quickPinned = !quickPinned;
  quickOpen.value = quickPinned;
  if (!quickOpen.value && quickCloseTimer) { clearTimeout(quickCloseTimer); quickCloseTimer = null; }
}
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
    recVideoPaused.value = false;
    recVideoState.value = "recording";
    recVideoMsg.value = (preset ? `区域录屏「${preset.name}」${preset.x2 - preset.x1}×${preset.y2 - preset.y1}；` : "") + st.systemAudioMessage + "；" + st.micMessage +
      " —— 停止：托盘右键「停止录屏」，或重新打开主窗口点「停止录屏」";
    if (recVideoTimer) clearInterval(recVideoTimer);
    recVideoTimer = window.setInterval(() => {
      if (!recVideoPaused.value) recVideoElapsed.value = Math.floor((Date.now() - recVideoStartAt) / 1000);
      // 顶部状态条的暂停/时长与悬浮条同源：轮询后端真实状态
      void invoke<{ recording: boolean; paused: boolean; elapsedSec: number; stopping: boolean }>("recording_bar_status")
        .then((st) => {
          if (!st.recording && !st.stopping) return;
          recVideoPaused.value = st.paused;
          if (st.elapsedSec > 0) recVideoElapsed.value = Math.floor(st.elapsedSec);
        }).catch(() => { /* 状态查询失败保留本地计时 */ });
    }, 500);
  } catch (e) {
    recVideoState.value = "idle";
    recVideoMsg.value = "启动录屏失败：" + e;
    toast("启动录屏失败：" + e);
    await showMainWindow();
  }
}
const handledRecordingIds = new Set<string>();
const lastFinishedVideoPath = ref("");
async function completeScreenRecording(res: RecordingStop, opts?: { openMain?: boolean }) {
  if (res.id && handledRecordingIds.has(res.id)) return;
  if (res.id) handledRecordingIds.add(res.id);
  if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
  recVideoState.value = "idle";
  recVideoPaused.value = false;
  recVideoResult.value = res;
  recVideoMsg.value = res.message;
  recVideoSession = null;
  // 录屏成品加入批次托盘（视频类），小窗可按图片/视频筛选预览与拖出
  const vp = res.savedPath || res.videoPath;
  if (vp) {
    try {
      await invoke("add_batch_item", { path: vp, width: 0, height: 0, kind: "video" });
      if (!opts?.openMain) await invoke("show_tray", { expand: false }).catch(() => { /* ignore */ });
    } catch (e) { toast("录屏加入小窗失败：" + e); }
  }
  // 进入标记/转写/导出阶段：读取本次会话已有标记
  notesExport.value = null;
  await loadSessionMarks(res.dir);
  void loadRecordings();
  broadcastAssetsChanged();
  if (opts?.openMain) {
    // 悬浮条/托盘停止：自动弹出主窗并直达刚录的视频（转写页历史列表高亮该条）
    lastFinishedVideoPath.value = vp || "";
    mode.value = "voice";
    modal.value = null;
    await showMainWindow();
    await loadRecordings();
    window.setTimeout(() => document.querySelector(".rec-row.just-finished")?.scrollIntoView({ block: "center", behavior: "smooth" }), 120);
  }
  toast(res.message);
}
async function stopScreenRecording() {
  if (recVideoState.value !== "recording") return;
  recVideoState.value = "stopping";
  if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
  recVideoMsg.value = "正在保存录屏…";
  try {
    const res = await invoke<RecordingStop>("stop_recording");
    await completeScreenRecording(res);
  } catch (e) {
    recVideoState.value = "idle";
    recVideoMsg.value = "停止录屏失败：" + e;
    toast("录屏保存失败：" + e);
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
      next[m.id] = await invoke<string>("read_thumb_base64", { path: m.thumbPath || m.fullPath, maxDim: 360 });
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
    toast("请先在「设置」里填写 whisper-cli.exe 与 ggml 模型路径，或把文字转写引擎切到腾讯云 ASR / 通用接口");
    return;
  }
  sessionBusy.value = "asr";
  editingMarkId.value = "";
  sessionMsg.value = asrEngine.value === "cloud"
    ? "正在用腾讯云 ASR 按标记分段识别（音频片段出网）…"
    : asrEngine.value === "openai"
      ? "正在用通用接口按标记分段转写（音频上传到你填的接口）…"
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
    sessionMsg.value = friendlyModelError("分段转写失败：", e, "asr");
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
  markVoiceMsg.value = "";
  markCursorPos = null;
}
function cancelEditMark() {
  if (textVoiceState.value !== "idle" && voiceTarget.value === "mark") { toast("语音输入进行中：先点「停止并转写」再取消"); return; }
  editingMarkId.value = "";
}
async function saveEditMark(id: string) {
  if (textVoiceState.value !== "idle" && voiceTarget.value === "mark") { toast("语音输入进行中：先点「停止并转写」再保存"); return; }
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

// ===== 画布拖入图片：把图片文件拖到画布区直接载入编辑 =====
const canvasDragOver = ref(false);
async function onCanvasDrop(e: DragEvent) {
  canvasDragOver.value = false;
  const file = Array.from(e.dataTransfer?.files || []).find((f) => f.type.startsWith("image/"));
  if (!file) { toast("拖进来的不是图片：请拖 PNG / JPG 等图片文件"); return; }
  try {
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result || ""));
      r.onerror = () => reject("读取图片失败");
      r.readAsDataURL(file);
    });
    const img = await loadImage(dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, "");
    dirty.value = true;
    toast(`已载入拖入的图片（${img.naturalWidth}×${img.naturalHeight}），标注后点「保存并入库」`);
  } catch (err) { toast("载入拖入图片失败：" + err); }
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
// 返回 true 才允许调用方报成功；任一子步骤失败在本函数内只报失败并返回 false
async function completeShotFlow(img: HTMLImageElement, source: string, meta: Record<string, unknown> = {}, original = true): Promise<boolean> {
  try {
    const dataUrl = canvasDataUrl();
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    lastSavedPath.value = path;
    dirty.value = false;
    canvasBaseOriginal.value = original;
    // 先入批次（小窗实时同步）：不依赖「保存历史」开关，历史入库失败也不能挡住入批次；
    // 入批次失败必须报出来，不再静默吞掉（曾因此小窗一直空着还查不到原因）
    const failures: string[] = [];
    try {
      await invoke("add_batch_item", { path, width: img.naturalWidth, height: img.naturalHeight, kind: "image", original });
    } catch (e) { failures.push("加入小窗失败：" + e); }
    // 截屏后不弹预览：只静默唤起右侧悬浮标并更新徽标，点击悬浮标才展开
    await invoke("show_tray", { expand: false }).catch(() => { /* ignore */ });
    const saveHistoryOn = appSettings.value ? appSettings.value.capture.saveHistory : true;
    if (saveHistoryOn) {
      try {
        await invoke("save_asset", {
          path, thumb: path, width: img.naturalWidth, height: img.naturalHeight,
          source, meta: JSON.stringify({ ...meta, original }),
        });
        await loadHistory();
      } catch (e) { failures.push("写入历史库失败：" + e); }
    } else {
      // 「保存历史」关着也要刷右侧预览/历史库计数，三处保持一致
      await refreshSideAssets();
    }
    broadcastAssetsChanged();
    // 截完自动复制：入库/入小窗照常，最后把图放进系统剪贴板，用户直接去别处粘贴
    lastShotCopyNote = await autoCopyAfterShot(dataUrl);
    if (failures.length) {
      toast(`截图文件已保存，但${failures.join("；")}${lastShotCopyNote}`);
      return false;
    }
    return true;
  } catch (e) {
    lastShotCopyNote = "";
    toast("保存并入库失败：" + e);
    return false;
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
    const flowOk = await completeShotFlow(img, "delay", { delaySec: secs });
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    if (flowOk) toast(`延时 ${secs}s 截图已进画布并入库（${img.naturalWidth}×${img.naturalHeight}）${lastShotCopyNote}`);
  } catch (e) {
    toast("延时截图失败：" + e);
    await showMainWindow();
  } finally { delayBusy.value = false; }
}

// ===== 固定区域预设快截 =====
const regionPresets = computed<RegionPreset[]>(() => appSettings.value?.regionPresets || []);
const regionListOpen = ref(false);
// 固定区域悬停预览：悬停条目 120ms 后桌面显示框线，移开/关菜单/点击执行立即隐藏
let regionPreviewTimer: ReturnType<typeof setTimeout> | null = null;
let regionHeartbeat: ReturnType<typeof setInterval> | null = null;
function stopRegionHeartbeat() {
  if (regionHeartbeat) { clearInterval(regionHeartbeat); regionHeartbeat = null; }
}
let regionHoverPreset: RegionPreset | null = null;
let regionHoverMoveAt = 0;
// mouseleave 兜底（同小窗）：卡片被删/弹窗打开/窗口切换时 mouseleave
// 可能不发，心跳一直续期把框钉住。pointermove 不在悬停元素上就收框，
// 2.5 秒无动静也收。
function onRegionHoverMove(e: PointerEvent) {
  if (!regionHoverPreset) return;
  const el = (e.target as HTMLElement | null)?.closest?.("[data-region-hover]");
  if (el && (el as HTMLElement).dataset.regionHover === regionHoverPreset.id) {
    regionHoverMoveAt = Date.now();
  } else {
    hideRegionPreview();
  }
}
function invokeShowRegionPreview(p: RegionPreset) {
  void invoke("show_region_preview", {
    name: p.name || "固定区域", monitor: p.monitor || 0,
    x1: Math.round(p.x1 || 0), y1: Math.round(p.y1 || 0), x2: Math.round(p.x2 || 0), y2: Math.round(p.y2 || 0),
  }).catch((e) => { toast("区域预览框显示失败：" + e); });
}
function showRegionPreview(p: RegionPreset) {
  if (regionHoverPreset?.id === p.id && regionHeartbeat) { regionHoverMoveAt = Date.now(); return; }
  regionHoverPreset = p;
  regionHoverMoveAt = Date.now();
  window.addEventListener("pointermove", onRegionHoverMove, true);
  void invoke("write_app_log", { level: "信息", module: "固定区域预览", message: `主窗悬停触发 name=${p.name || ""} monitor=${p.monitor || 0} x1=${p.x1} y1=${p.y1} x2=${p.x2} y2=${p.y2}` }).catch(() => {});
  if (regionPreviewTimer) clearTimeout(regionPreviewTimer);
  regionPreviewTimer = setTimeout(() => {
    if (regionHoverPreset !== p) return;
    invokeShowRegionPreview(p);
    // 悬停心跳+800ms 自愈重显（同小窗：防 async hide 乱序误杀新框）
    stopRegionHeartbeat();
    let beats = 0;
    regionHeartbeat = setInterval(() => {
      void invoke("region_preview_heartbeat").catch(() => {});
      beats += 1;
      if (Date.now() - regionHoverMoveAt > 2500) { hideRegionPreview(); return; }
      if (beats % 2 === 0 && regionHoverPreset === p) invokeShowRegionPreview(p);
    }, 400);
  }, 60);
}
function hideRegionPreview() {
  regionHoverPreset = null;
  window.removeEventListener("pointermove", onRegionHoverMove, true);
  if (regionPreviewTimer) { clearTimeout(regionPreviewTimer); regionPreviewTimer = null; }
  stopRegionHeartbeat();
  void invoke("hide_region_preview").catch(() => { /* ignore */ });
}
// 不监听 blur 收框：预览窗 show() 抢焦点会触发本窗 blur，出框即被收掉（2026-12-24 回归）；
// 漏隐藏由后端心跳看门狗兜底，菜单/弹窗关闭走下方 watch。
// 菜单/设置弹窗关闭时预览立即消失，不残留
watch([regionListOpen, modal], () => { hideRegionPreview(); });
async function grabRegionPreset(p: RegionPreset) {
  hideRegionPreview();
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
    await invoke("show_tray", { expand: true }).catch(() => {});
  } finally { regionBusy.value = false; }
}
/** 固定区域区域录屏：只录框内，音频/标记/停止保存/入批次与整屏录屏一致 */
async function startRegionRecording(p: RegionPreset) {
  hideRegionPreview();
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
    const flowOk = await completeShotFlow(img, "region", { preset: r.name });
    if (appSettings.value?.capture.flash) invoke("trigger_flash").catch(() => { /* ignore */ });
    delayBusy.value = false;
    if (flowOk) toast(`固定区域「${r.name}」已截取 ${r.width}×${r.height} 并入库${lastShotCopyNote}`);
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
interface OcrResp { fullText?: string; blocks?: TextBlock[]; width?: number; height?: number; engine?: string; note?: string }
// OCR 行组装：优先用后端按行列组装好的 fullText（行内列间制表符/空格分隔），
// 只 trim 行首尾、保留行内分隔，表格粘贴才不粘连；fullText 为空才回退逐块拼行。
function ocrLinesFromResp(fullText?: string | null, blocks?: { text?: string }[] | null): string[] {
  const ft = String(fullText || "");
  if (ft.trim()) return ft.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
  return (blocks || []).map((b) => String(b?.text || "").trim()).filter(Boolean);
}
interface OcrCropPayload {
  dataUrl: string; width: number; height: number;
  ocrDataUrl?: string; ocrWidth?: number; ocrHeight?: number; ocrOffX?: number; ocrOffY?: number;
}
// width/height 为实际送识别图尺寸；offX/offY/selW/selH 仅框选取字外扩时有值，
// 块坐标据此换回画布上原选区图坐标。画布识别本图是整图、无外扩，偏移为 0。
const ocrResultSource = ref<{
  dataUrl: string; width: number; height: number;
  offX?: number; offY?: number; selW?: number; selH?: number;
} | null>(null);
const ocrResultLines = ref<string[]>([]);
const ocrResultEngine = ref("");
const ocrResultNote = ref("");
const ocrResultBusy = ref(false);
const ocrResultBlocks = ref<TextBlock[]>([]);
const ocrSelectedText = ref("");
// 画布图上文字层：识别/翻译直接贴在画布图上，不弹窗、不逐行框；右键/Esc 取消
const canvasTextMode = ref<"select" | "translate" | null>(null);
const canvasTextLayerRef = ref<InstanceType<typeof ImageTextOverlay> | null>(null);
function closeCanvasText() { canvasTextMode.value = null; ocrSelectedText.value = ""; }
const trResultBlocks = ref<string[]>([]);
// 翻译显示块：词级块合并成整句后的包围盒，译文整条贴其下方；滑选仍用原 ocrResultBlocks
const trDisplayBlocks = ref<TextBlock[]>([]);
const barcodeHits = ref<{ text: string; format: string; isUrl: boolean }[]>([]);
const barcodeError = ref("");
function ocrResultText(): string {
  return ocrResultLines.value.map((s) => s.trim()).filter(Boolean).join("\n");
}
// 实在拿不到文字坐标时的保底贴法：按识别行数把图纵向均分合成块，
// 译文逐行贴在对应行下方——绝不只进剪贴板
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
// 小字列放大预处理：补坐标时放大送识别，返回坐标在调用处折回
async function upscalePng(dataUrl: string, factor: number): Promise<string> {
  if (factor <= 1) return dataUrl;
  const img = await loadImage(dataUrl);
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
async function runOcrOnCrop(forTranslate = false) {
  const src = ocrResultSource.value;
  if (!src || ocrResultBusy.value) return;
  ocrResultBusy.value = true;
  ocrResultLines.value = [];
  ocrResultEngine.value = "";
  ocrResultNote.value = "";
  try {
    const r = await invoke<OcrResp>("ocr_image_base64", { dataUrl: src.dataUrl, engine: appSettings.value?.ocr.engine || null });
    const lines = ocrLinesFromResp(r.fullText, r.blocks);
    ocrResultLines.value = lines.length ? lines : [""];
    // 块供图上滑选/原位翻译；外扩图坐标减偏移并钳到原选区（整图时偏移 0、钳制无副作用）
    const offX = src.offX || 0, offY = src.offY || 0;
    const selW = src.selW || src.width, selH = src.selH || src.height;
    const mapBlocks = (resp: OcrResp) => {
      const mx = src.width > 0 && resp.width ? src.width / resp.width : 1;
      const my = src.height > 0 && resp.height ? src.height / resp.height : 1;
      return (resp.blocks || [])
        .filter((b) => (b.text || "").trim() && b.w > 0 && b.h > 0)
        .map((b) => {
          const x = Math.max(0, Math.min(selW, b.x * mx - offX));
          const y = Math.max(0, Math.min(selH, b.y * my - offY));
          const x2 = Math.max(x, Math.min(selW, (b.x + b.w) * mx - offX));
          const y2 = Math.max(y, Math.min(selH, (b.y + b.h) * my - offY));
          return { ...b, x, y, w: x2 - x, h: y2 - y };
        })
        .filter((b) => b.w > 0 && b.h > 0);
    };
    ocrResultBlocks.value = mapBlocks(r);
    if (forTranslate && lines.length && !ocrResultBlocks.value.length) {
      // 通用接口 OCR 不返回文字坐标，译文没法贴图上：翻译时必补带坐标识别，
      // 先本机 Windows、再腾讯云；只在真拿到坐标块时才采用，失败原因记日志并
      // 写进结果说明（此前 catch 吞掉错误、只剩剪贴板兜底，看不出卡在哪）
      let pasteFail = "";
      for (const [eng, up] of [["win", 1], ["win", 3], ["cloud", 1]] as [string, number][]) {
        try {
          const sendUrl = up > 1 ? await upscalePng(src.dataUrl, up) : src.dataUrl;
          const rw0 = await invoke<OcrResp>("ocr_image_base64", { dataUrl: sendUrl, engine: eng });
          const rw: OcrResp = up > 1 ? { ...rw0, width: (rw0.width || 0) / up, height: (rw0.height || 0) / up,
            blocks: (rw0.blocks || []).map((b) => ({ ...b, x: b.x / up, y: b.y / up, w: b.w / up, h: b.h / up })) } : rw0;
          const wb = mapBlocks(rw);
          void invoke("write_app_log", { level: wb.length ? "信息" : "错误", module: "翻译贴图", message: `画布补坐标 eng=${eng} upscale=${up} rawBlocks=${(rw.blocks || []).length} blocks=${wb.length} respEngine=${rw.engine || "-"}` }).catch(() => {});
          if (wb.length) {
            ocrResultBlocks.value = wb;
            const wl = ocrLinesFromResp(rw.fullText, rw.blocks);
            if (wl.length) ocrResultLines.value = wl;
            pasteFail = "";
            break;
          }
          pasteFail = eng === "win" ? "本机识别没拿到文字位置" : "腾讯云识别没拿到文字位置";
        } catch (e) {
          pasteFail = (eng === "win" ? "本机补识别失败：" : "腾讯云补识别失败：") + (typeof e === "string" ? e : String(e));
          void invoke("write_app_log", { level: "错误", module: "翻译贴图", message: `画布补坐标 eng=${eng} 失败 ${pasteFail}` }).catch(() => {});
        }
      }
      if (!ocrResultBlocks.value.length) {
        // 三路补坐标都没拿到：按行合成块保底贴图，不再只进剪贴板
        ocrResultBlocks.value = synthLineBlocks(lines, selW, selH);
        if (ocrResultBlocks.value.length) {
          ocrResultNote.value = (pasteFail ? pasteFail + "，" : "") + "译文按行贴在图下方";
          void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `画布补坐标全失败保底按行贴 synth=${ocrResultBlocks.value.length} pasteFail=${pasteFail}` }).catch(() => {});
        } else if (pasteFail) ocrResultNote.value = pasteFail;
      }
      void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `画布翻译补坐标 engine=${r.engine || "-"} blocks=${ocrResultBlocks.value.length}` }).catch(() => {});
    }
    ocrSelectedText.value = "";
    ocrResultEngine.value = r.engine || "windows-ocr";
    if (!ocrResultNote.value) ocrResultNote.value = r.note || "";
    if (lines.length) setProbe(probeOcr, "ok");
    if (!lines.length) toast("未识别到文字：可重试或到设置里切换识别引擎");
    else if (ocrResultNote.value && /效果差|没有中文|不可用/.test(ocrResultNote.value)) toast(ocrResultNote.value);
    else if (!ocrResultBlocks.value.length && !forTranslate) {
      // 该引擎不返回文字坐标，没法贴到图上：直接复制全文并说明，不弹窗
      copyText(ocrResultText(), "该识别引擎不返回文字位置，识别文字已复制到剪贴板（换本机/腾讯云引擎可在图上滑选）");
      closeCanvasText();
    }
  } catch (e) {
    if (isTencentPermError(e)) { permAlert.value = { ...permAlert.value, ocr: true }; setProbe(probeOcr, "bad", tencentPermProblem("ocr")); }
    else setProbe(probeOcr, "bad", "识别最近一次失败，检查识别引擎、密钥和网络后保存重试");
    ocrResultLines.value = [""];
    ocrResultNote.value = isTencentPermError(e) ? tencentPermProblem("ocr") + "（设置→识别与翻译）" : friendlyModelError("识别失败：", e, "ocr");
    toast(ocrResultNote.value);
  } finally { ocrResultBusy.value = false; }
}
async function onOverlayOcrCrop(p: OcrCropPayload) {
  try {
    await showMainWindow();
    const img = await loadImage(p.dataUrl);
    mode.value = "shot";
    await putImageToCanvas(img, "");
    // 画布显示原选区图；识别用外扩图（旧载荷无外扩图时回退原图）
    ocrResultSource.value = p.ocrDataUrl
      ? { dataUrl: p.ocrDataUrl, width: p.ocrWidth || p.width, height: p.ocrHeight || p.height,
          offX: p.ocrOffX || 0, offY: p.ocrOffY || 0, selW: p.width, selH: p.height }
      : { dataUrl: p.dataUrl, width: p.width, height: p.height };
    ocrResultLines.value = [];
    ocrResultEngine.value = "";
    ocrResultNote.value = "";
    ocrResultBlocks.value = [];
    canvasTextMode.value = "select";
    await runOcrOnCrop();
    void nextTick(() => canvasTextLayerRef.value?.focusLayer());
  } catch (e) { toast("接收取字选区失败：" + e); }
}
async function pinCanvas() {
  if (!hasShot.value || !baseCanvas) { toast("画布还没有图，先截屏或载入一张图再贴图"); return; }
  toast("正在贴图置顶…");
  try {
    await invoke("pin_image", { dataUrl: canvasDataUrl(), width: baseCanvas.width, height: baseCanvas.height });
    toast("已贴图置顶（拖动移动，滚轮缩放，双击关闭）");
  } catch (e) { toast("贴图失败：" + e); }
}
async function pinClipboard() {
  toast("正在贴图置顶…");
  try {
    await invoke("pin_clipboard_image");
    toast("剪贴板图片已贴图置顶");
  } catch (e) { toast(String(e)); }
}
async function barcodeCanvas() {
  if (!hasShot.value || !baseCanvas) { toast("画布还没有图，先截屏或载入一张图再识别码"); return; }
  if (canvasToolBusy.value) return;
  canvasToolBusy.value = true;
  barcodeHits.value = []; barcodeError.value = "";
  modal.value = "barcodeResult";
  try {
    barcodeHits.value = await invoke<{ text: string; format: string; isUrl: boolean }[]>(
      "decode_barcode_image_base64", { dataUrl: canvasDataUrl() });
    if (!barcodeHits.value.length) barcodeError.value = "没识别到二维码/条形码：换一张码更清楚、更完整的图试试";
  } catch (e) {
    barcodeError.value = "识别失败：" + e;
  } finally { canvasToolBusy.value = false; }
}
function openBarcodeUrl(url: string) {
  void invoke("open_url", { url }).catch((e) => toast("打开链接失败：" + e));
}
// ===== 画布工具栏：文字提取（OCR）/ 文字翻译（作用于当前画布图，复用上面的识别逻辑与结果窗） =====
const canvasToolBusy = ref(false);
const trResultText = ref("");
const trResultEngine = ref("");
const trResultNote = ref("");
const trTarget = ref("en");
async function ocrCanvas() {
  if (!hasShot.value || !baseCanvas) { toast("画布还没有图：先截屏或从历史库载入一张图，再点「文字提取」"); return; }
  if (canvasToolBusy.value || ocrResultBusy.value) return;
  canvasToolBusy.value = true;
  try {
    const flatCv = flattenCanvas(); ocrResultSource.value = { dataUrl: flatCv.toDataURL("image/png"), width: flatCv.width, height: flatCv.height };
    ocrResultLines.value = [];
    ocrResultEngine.value = "";
    ocrResultNote.value = "";
    ocrResultBlocks.value = [];
    canvasTextMode.value = "select";
    await runOcrOnCrop();
    void nextTick(() => canvasTextLayerRef.value?.focusLayer());
  } finally { canvasToolBusy.value = false; }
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
async function runTranslateText() {
  const text = ocrResultText();
  if (!text) { trResultNote.value = "没有可翻译的文字：先确认画布图里有文字，或点「识别文字」看看识别结果"; return; }
  trResultText.value = "";
  trResultEngine.value = "";
  trResultNote.value = "";
  try {
    if (ocrResultBlocks.value.length) {
      // 整句翻译：同行词块先合并成整句一次翻译，译文整条贴整句下方，不逐词拆框
      const blocks = groupBlocksForTranslate(ocrResultBlocks.value);
      trDisplayBlocks.value = blocks;
      void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `画布整句合并 blocks=${ocrResultBlocks.value.length} groups=${blocks.length} merged=${ocrResultBlocks.value.length - blocks.length}` }).catch(() => {});
      // 去重后一次合并调用：后端把多块并成一次请求并串行重试，防免费接口限流
      const uniq = [...new Set(blocks.map((b) => b.text.trim()).filter(Boolean))];
      const map = new Map<string, TrBatchItem>();
      try {
        const out = await invoke<TrBatchItem[]>("translate_texts",
          { texts: uniq, to: trTarget.value || "zh", from: null });
        uniq.forEach((t, i) => map.set(t, out[i] || { text: "", error: "翻译暂时不可用，稍后再试" }));
      } catch (e) {
        uniq.forEach((t) => map.set(t, { text: "", error: String(e) }));
      }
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
      trResultBlocks.value = out;
      trResultText.value = out.filter(Boolean).join("\n");
      const failed = blocks.length - ok - same;
      if (ok && !failed) setProbe(probeTr, "ok");
      else if (ok && failed) setProbe(probeTr, "bad", `翻译有 ${failed} 块没译出来，接口限流或网络问题，稍后再试`);
      else if (!ok && failed) setProbe(probeTr, "bad", "翻译接口限流或网络不通，稍后再试");
      if (!ok) {
        trResultNote.value = firstError
          ? friendlyModelError("翻译失败：", firstError, "translate")
          : sameTranslationNote(blocks.map((b) => b.text).join(" "), trTarget.value || "zh");
      } else if (failed > 0) {
        trResultNote.value = `有 ${failed} 块没译出来（${firstError || "接口无返回"}），其余已贴图上`;
        toast(trResultNote.value);
      }
    } else {
      // 无坐标保底：按行合成块逐行翻译贴回图下方，绝不只进剪贴板
      const src = ocrResultSource.value;
      const synth = synthLineBlocks(ocrResultLines.value, src?.selW || src?.width || 0, src?.selH || src?.height || 0);
      if (synth.length) {
        ocrResultBlocks.value = synth;
        void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `画布无坐标保底按行贴 lines=${synth.length}` }).catch(() => {});
        await runTranslateText();
        return;
      }
      trResultNote.value = "没有可翻译的文字";
    }
    if (!trResultText.value && !trResultNote.value) trResultNote.value = "翻译结果为空，可换个目标语言重试";
  } catch (e) {
    setProbe(probeTr, "bad", "翻译接口限流或网络不通，稍后再试");
    trResultNote.value = friendlyModelError("翻译失败：", e, "translate");
    toast(trResultNote.value);
  }
}
async function translateCanvas() {
  void invoke("write_app_log", { level: "信息", module: "翻译贴图", message: `画布点翻译 hasShot=${hasShot.value} engine=${appSettings.value?.ocr.engine || "-"}` }).catch(() => {});
  if (!hasShot.value || !baseCanvas) { toast("画布还没有图：先截屏或从历史库载入一张图，再点「文字翻译」"); return; }
  if (canvasToolBusy.value || ocrResultBusy.value) return;
  canvasToolBusy.value = true;
  trResultText.value = "";
  trResultEngine.value = "";
  trResultNote.value = "";
  trResultBlocks.value = []; trDisplayBlocks.value = [];
  try {
    // 先对当前画布图做 OCR，再整句翻译，译文整条贴在原文正下方对照（不盖原文），不弹窗
    const flatCv = flattenCanvas(); ocrResultSource.value = { dataUrl: flatCv.toDataURL("image/png"), width: flatCv.width, height: flatCv.height };
    ocrResultLines.value = [];
    ocrResultEngine.value = "";
    ocrResultNote.value = "";
    ocrResultBlocks.value = [];
    canvasTextMode.value = "translate";
    await runOcrOnCrop(true);
    if (!ocrResultText()) { toast("未识别到文字，无法翻译：可换一张图，或到设置里切换识别引擎"); closeCanvasText(); return; }
    // 无坐标走按行合成块保底贴图（runOcrOnCrop/runTranslateText 内处理），不直接放弃
    const src = ocrResultText();
    const cjk = (src.match(/[\u4e00-\u9fff]/g) || []).length;
    // 外文默认译成中文贴图上；原文以中文为主时按设置里的目标语言
    trTarget.value = cjk / Math.max(1, src.length) > 0.5
      ? (appSettings.value?.translate.target || "en")
      : "zh";
    await runTranslateText();
    if (!ocrResultBlocks.value.length) { closeCanvasText(); return; }
    if (!trResultBlocks.value.some(Boolean)) { toast(trResultNote.value || "没能翻译出文字，图上不贴译文"); closeCanvasText(); return; }
    void nextTick(() => canvasTextLayerRef.value?.focusLayer());
  } finally { canvasToolBusy.value = false; }
}
// ===== 界面辅助（贴纸选择 / 颜色输入 / 长图快捷） =====
const SET_TABS: { id: SetTab; name: string }[] = [
  { id: "general", name: "常规" },
  { id: "capture", name: "截屏" },
  { id: "ocr", name: "识别与翻译" },
  { id: "voice", name: "文字转写" },
  { id: "region", name: "固定区域" },
  { id: "ailink", name: "AI 链接包" },
  { id: "log", name: "日志" },
];
function onPickSticker(s: StickerChoice) { currentSticker.value = s; }
const selectedIsText = computed(() => !!selectedId.value && objects.value.some((o) => o.id === selectedId.value && o.kind === "text"));
const selectedObj = computed(() => objects.value.find((o) => o.id === selectedId.value) || null);
/** 选中标注旁的「× 删除」按钮位置：贴在选中框右上角外侧，随画布缩放走，钳在画布内不被裁掉 */
const selDeleteStyle = computed(() => {
  const o = selectedObj.value;
  if (!o) return {};
  const b = bboxOf(o);
  const sc = shotScale.value || 1;
  const dispW = (shotNW.value || 0) * sc, dispH = (shotNH.value || 0) * sc;
  const left = Math.max(4, Math.min((b.x - viewMinX + b.w) * sc + 8, Math.max(4, dispW - 72)));
  const top = Math.max(4, Math.min((b.y - viewMinY) * sc - 14, Math.max(4, dispH - 34)));
  return { left: left + "px", top: top + "px" };
});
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
type SetTab = "general" | "capture" | "ocr" | "voice" | "region" | "ailink" | "log";
// 版本与构建时间：构建时间由 vite.config.ts 在构建时注入，分清新旧版
const APP_VERSION = "0.6.1";
const BUILD_TIME = (import.meta.env.VITE_BUILD_TIME as string | undefined) || "未知";
const setTab = ref<SetTab>("general");
// 运行日志：后端落盘（图片目录 logs），这里查看/复制/打开文件夹/清空；不记密钥
const appLogText = ref("");
const appLogBusy = ref(false);
async function loadAppLog() {
  appLogBusy.value = true;
  try { appLogText.value = await invoke<string>("read_app_log"); }
  catch (e) { appLogText.value = "读取日志失败：" + e; }
  finally { appLogBusy.value = false; }
}
async function copyAppLog() {
  if (!appLogText.value) { toast("还没有日志"); return; }
  try { await navigator.clipboard.writeText(appLogText.value); toast("日志已复制，可粘贴发给排查的人"); }
  catch (e) { toast("复制失败：" + e); }
}
async function openAppLogDir() {
  try { toast(await invoke<string>("open_app_log_dir")); }
  catch (e) { toast("打开日志文件夹失败：" + e); }
}
async function clearAppLog() {
  if (!(await askConfirm("清空运行日志？"))) return;
  try { toast(await invoke<string>("clear_app_log")); await loadAppLog(); }
  catch (e) { toast("清空日志失败：" + e); }
}
// 外观主题：浅色/深色/跟随系统（存 localStorage，切换即时生效并同步其它窗口，见 theme.ts）
const themeMode = ref<ThemeMode>(getThemeMode());
function pickThemeMode(m: ThemeMode) { themeMode.value = m; setThemeMode(m); }
// ===== 设置搜索：关键词 → 页签 + 高亮行（简单映射 + 行文本匹配）=====
const setSearch = ref("");
interface SetSearchEntry { tab: SetTab; title: string; keys: string; match: string; prep?: () => void }
const SET_SEARCH_INDEX: SetSearchEntry[] = [
  { tab: "general", title: "外观主题（浅色 / 深色 / 跟随系统）", keys: "主题 外观 深色 浅色 夜间 黑暗 dark light 跟随系统 护眼", match: "外观主题" },
  { tab: "general", title: "快捷键 / 全局热键", keys: "快捷键 热键 hotkey 框选键 录屏键 长截图键 贴图键", match: "全局热键" },
  { tab: "general", title: "保存目录 / 导出目录", keys: "保存目录 目录 文件夹 路径 导出 历史库目录 录音目录 贴纸目录", match: "保存目录" },
  { tab: "general", title: "开机自动启动", keys: "开机 自启 启动", match: "开机自动启动" },
  { tab: "capture", title: "延时秒数", keys: "延时 秒数 倒计时", match: "延时秒数" },
  { tab: "capture", title: "抓屏显示器", keys: "显示器 屏幕 主屏 抓屏", match: "抓屏显示器" },
  { tab: "capture", title: "截图写入历史库", keys: "历史库 保存历史 入库 小窗", match: "截图写入历史库" },
  { tab: "capture", title: "白闪 / 暗化", keys: "白闪 闪光 暗化 遮罩", match: "暗化" },
  { tab: "voice", title: "腾讯云密钥 SecretId/SecretKey", keys: "密钥 secret secretid secretkey 腾讯云 asr 转写密钥 文字转写", match: "SecretId", prep: () => { asrEngine.value = "cloud"; } },
  { tab: "ocr", title: "识别引擎（识别本图/框选取字）", keys: "ocr 识别文字 取字 腾讯云 本机识别 识别本图 框选取字", match: "识别引擎" },
  { tab: "ocr", title: "翻译引擎 / 目标语言", keys: "翻译 语言 英文 中文 日语 韩语", match: "翻译引擎" },
  { tab: "ocr", title: "识别/翻译接口与 Key", keys: "ocr 密钥 key apikey 接口 模型 base_url openai 通用接口", match: "识别引擎" },
  { tab: "voice", title: "文字转写引擎 / whisper 路径", keys: "转写 文字转写 录音 whisper 模型路径 引擎 语音", match: "文字转写引擎" },
  { tab: "region", title: "固定区域预设", keys: "固定区域 预设 区域录屏 画区域", match: "固定区域" },
  { tab: "ailink", title: "对象存储 COS / 存储桶", keys: "存储 cos 桶 bucket 对象存储 ai链接 链接包 域名 过期 生命周期 endpoint region", match: "存储桶" },
  { tab: "ailink", title: "存储密钥 AccessKey/SecretKey", keys: "密钥 accesskey secretkey 存储密钥", match: "AccessKey" },
  { tab: "log", title: "日志 / 出问题查看", keys: "日志 log bug 报错 错误 记录 问题 排查", match: "运行日志" },
];
const setSearchMatches = computed<SetSearchEntry[]>(() => {
  const q = setSearch.value.trim().toLowerCase();
  if (!q) return [];
  return SET_SEARCH_INDEX.filter((e) =>
    e.title.toLowerCase().includes(q) || e.keys.toLowerCase().includes(q) ||
    SET_TABS.find((t) => t.id === e.tab)?.name.toLowerCase().includes(q));
});
function setTabName(id: SetTab) { return SET_TABS.find((t) => t.id === id)?.name || id; }
function clearSetSearchHl() {
  document.querySelectorAll(".set-modal .set-hl").forEach((el) => el.classList.remove("set-hl"));
}
async function highlightSetRows(entry: SetSearchEntry) {
  await nextTick();
  window.setTimeout(() => {
    clearSetSearchHl();
    const body = document.querySelector(".set-modal .modal-b");
    if (!body) return;
    const rows = Array.from(body.querySelectorAll(".field,.switch-row,.hk-row,.field-label,.seg,.rp-card,.path-row,.row-btns,.field-note"));
    const q = setSearch.value.trim().toLowerCase();
    let hits = rows.filter((el) => (el.textContent || "").toLowerCase().includes(q));
    if (!hits.length) hits = rows.filter((el) => (el.textContent || "").includes(entry.match));
    // 只高亮最具体的行：去掉包含其它命中行的外层容器，避免整页发光
    hits = hits.filter((el) => !hits.some((o) => o !== el && el.contains(o)));
    hits.slice(0, 8).forEach((el) => el.classList.add("set-hl"));
    hits[0]?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, 60);
}
function jumpSetSearch(entry: SetSearchEntry) {
  setTab.value = entry.tab;
  entry.prep?.();
  void highlightSetRows(entry);
}
function onSetSearchInput() {
  if (!setSearch.value.trim()) { clearSetSearchHl(); return; }
  const first = setSearchMatches.value[0];
  if (first) jumpSetSearch(first);
  else clearSetSearchHl();
}
function clearSetSearch() { setSearch.value = ""; clearSetSearchHl(); }
const actionHotkeys = ref<ActionHotkeyInfo[]>([]);
const hotkeyTarget = ref("overlay");
const hotkeyHighlight = ref("");
// 预览小窗开关：状态以后端真实可见性为准（tray-visibility 事件同步，含托盘菜单/小窗×关闭）
const trayVisible = ref(false);
async function refreshTrayVisible() {
  try { trayVisible.value = await invoke<boolean>("tray_visible"); } catch { /* ignore */ }
}
async function toggleTrayPanel() {
  try {
    if (trayVisible.value) {
      await invoke("close_tray");
      trayVisible.value = false;
      toast("预览小窗已关闭（素材保留，再点这里打开）");
    } else {
      const msg = await invoke<string>("show_tray", { expand: true });
      trayVisible.value = true;
      toast(msg);
    }
  } catch (e) { toast("预览小窗切换失败：" + e); void refreshTrayVisible(); }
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
      if (s.shortcuts.pinClipboard == null) s.shortcuts.pinClipboard = "F3";
    }
    // 截完自动复制：旧配置没有这个字段时默认开
    if (s.capture && s.capture.autoCopy == null) s.capture.autoCopy = true;
    // 防截屏保护：旧配置没有这个字段时默认开
    if (s.capture && s.capture.contentProtection == null) s.capture.contentProtection = true;
    if (!s.storage) s.storage = { endpoint: "", region: "", bucket: "", accessKey: "", secretKey: "", publicBaseUrl: "", expireDays: 7 };
    // 引擎值兜底：旧配置/异常值时保证必有一个按钮是选中态，不出现三个都不亮
    if (!s.ocr) s.ocr = { engine: "win", lang: "zh-Hans" };
    if (!["win", "cloud", "auto", "openai"].includes(s.ocr.engine)) s.ocr.engine = "win";
    if (!s.translate) s.translate = { engine: "mymemory", target: "en" };
    // 腾讯云 TMT 选项已删除：旧配置选的是它（或异常值）自动切免费翻译并保存纠正
    const translateWasTencent = s.translate.engine === "tencent";
    if (!["mymemory", "openai"].includes(s.translate.engine)) s.translate.engine = "mymemory";
    for (const k of ["ocrOpenai", "translateOpenai", "asrOpenai"] as const) {
      if (!s[k]) s[k] = { baseUrl: "", apiKey: "", model: "" };
    }
    appSettings.value = s;
    if (translateWasTencent) {
      void invoke("set_settings", { patch: { translate: { ...s.translate } } }).catch(() => { /* 纠正保存失败不阻断，本次运行已按免费走 */ });
    }
    if (s.textStyle) textStyle.value = { ...DEFAULT_TEXT_STYLE, ...s.textStyle };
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
  if (action === "directOcr") return "框选取字";
  if (action === "recordMark") return "打标记";
  if (action === "fullShot") return "截取整屏";
  if (action === "recordToggle") return "开始/停止录屏";
  if (action === "longShot") return "长截图";
  if (action === "pinClipboard") return "贴图置顶";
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
  if (action === "pinClipboard") return appSettings.value?.shortcuts.pinClipboard || "未设置";
  if (action.startsWith("region:")) return regionPresets.value.find((x) => x.id === action.slice("region:".length))?.hotkey || "未设置";
  return "未设置";
}
function startHotkeyRecord(action = "overlay") {
  hotkeyTarget.value = action;
  hotkeyRecording.value = true;
  toast(`请为「${actionHotkeyLabel(action)}」按下新键（F1–F12 可单按，其余需带 Ctrl/Alt/Shift/Win，Esc 取消）`);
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
  pinClipboard: ["F3", "Ctrl+Alt+P", "Alt+P"],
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
/** 点引擎按钮后，下方对应配置面板滚动到眼前并高亮一圈，让人一眼看出下方内容已跟着切换 */
function revealEnginePanel(id: string) {
  void nextTick(() => {
    const el = document.getElementById(id);
    if (!el) return;
    el.scrollIntoView({ block: "nearest", behavior: "smooth" });
    el.classList.add("set-hl");
    window.setTimeout(() => el.classList.remove("set-hl"), 1800);
  });
}
/** 选 OCR/翻译引擎：换新对象赋值保证选中态立即刷新，下方切到对应引擎面板并滚动高亮（保存后才写 config 生效） */
function pickOcrEngine(v: string) {
  if (!appSettings.value) return;
  appSettings.value = { ...appSettings.value, ocr: { ...appSettings.value.ocr, engine: v } };
  revealEnginePanel("set-engine-ocr-" + v);
  toast(`已选识别引擎：${v === "cloud" ? "腾讯云识别" : v === "auto" ? "自动（云端优先）" : v === "openai" ? "通用接口（OpenAI 兼容）" : "本机识别"}，下方已切到它的配置，点右下角「保存并生效」后生效`);
}
function pickTranslateEngine(v: string) {
  if (!appSettings.value) return;
  appSettings.value = { ...appSettings.value, translate: { ...appSettings.value.translate, engine: v } };
  revealEnginePanel("set-engine-tr-" + v);
  toast(`已选翻译引擎：${v === "openai" ? "通用接口（OpenAI 兼容）" : "免费翻译（MyMemory）"}，下方已切到它的配置，点右下角「保存并生效」后生效`);
}
async function saveAppSettings(silent = false): Promise<boolean> {
  if (!appSettings.value) return false;
  correctEndpointIfLogin();
  // AI 链接包配置强校验：填错拦截保存并精确提示，避免生成 AI 打不开的假链接
  const sp = storageProblem();
  if (sp) { toast("AI 链接包配置有误，未保存：" + sp); return false; }
  if (appSettings.value.storage?.publicBaseUrl.trim()) toast("提醒：公开访问域名非空，请确认已绑定 COS 且桶公有读，点「测试连接」会匿名实测");
  const patch = { ...appSettings.value, textStyle: { ...textStyle.value } };
  try {
    const s = await invoke<AppSettings>("set_settings", { patch });
    appSettings.value = s;
    textStyle.value = { ...DEFAULT_TEXT_STYLE, ...s.textStyle };
    await refreshActionStatus();
    runStartupProbes(true);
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
let presetFromTray = false; // 微调来自小窗：完成后恢复小窗展开
let presetDrawIsNew = false;
let presetAdjust = false;
// 固定区域右键菜单（主窗下拉/设置卡片共用）：微调 / 删除
const presetMenu = ref<{ x: number; y: number; preset: RegionPreset } | null>(null);
function openPresetMenu(e: MouseEvent, preset: RegionPreset) {
  e.preventDefault(); e.stopPropagation();
  hideRegionPreview();
  presetMenu.value = { x: Math.min(e.clientX, window.innerWidth - 170), y: Math.min(e.clientY, window.innerHeight - 110), preset };
}
async function presetMenuAdjust() {
  const m = presetMenu.value; presetMenu.value = null;
  if (m) await drawPreset(m.preset, true);
}
async function presetMenuDelete() {
  hideRegionPreview();
  const m = presetMenu.value; presetMenu.value = null;
  if (!m || !appSettings.value) return;
  if (!(await askConfirm(`删除固定区域「${m.preset.name || "未命名"}」？`))) return;
  appSettings.value.regionPresets = appSettings.value.regionPresets.filter((x) => x.id !== m.preset.id);
  const ok = await saveAppSettings(true);
  toast(ok ? `已删除固定区域「${m.preset.name}」` : "删除后保存失败，请到设置里保存");
}
async function drawPreset(p?: RegionPreset, adjust = false) {
  hideRegionPreview();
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
  presetAdjust = adjust && !!p;
  regionBusy.value = true;
  try {
    await getCurrentWindow().hide().catch(() => { /* ignore */ });
    await invoke("hide_tray").catch(() => { /* ignore */ });
    await new Promise((r) => setTimeout(r, 180));
    await invoke("open_overlay", { mode: "preset" });
    if (presetAdjust) {
      // 微调：把原区域框传给覆盖层，直接在画面上显示拖边调整
      await tauriEmit("overlay-preset-adjust", {
        x: target.x1, y: target.y1,
        w: Math.max(16, target.x2 - target.x1), h: Math.max(16, target.y2 - target.y1),
        name: target.name || "固定区域",
      }).catch(() => { /* ignore */ });
    }
  } catch (e) {
    toast("打开画区域失败：" + e);
    presetDrawId = ""; presetAdjust = false;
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
  hideRegionPreview();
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
  clearSetSearch();
  modal.value = "set";
  setTab.value = tab;
  void loadSettings();
  void refreshActionStatus();
  void loadAsrConfig();
  void loadPackHistory();
  invoke<boolean>("get_autostart").then((v) => (autostartOn.value = v)).catch(() => { /* ignore */ });
  checkWhisper(true);
}
async function saveSettings() {
  try { saveWhisperPaths(); } catch (e) { toast("保存本地转写路径失败：" + e); return; }
  // 等文字转写设置真保存完再报成功/关窗，失败只留失败提示
  const asrOk = await saveAsrConfig();
  if (!asrOk) return;
  const ok = await saveAppSettings(true);
  if (ok) { toast("设置已保存并生效"); closeModal(); }
}
// 防截屏保护开关：点一下立刻生效（不用点保存），后端先套到现有贴图/悬浮条再存；
// 失败则开关拨回原样并弹人话，显示与实际一致
async function toggleContentProtection() {
  if (!appSettings.value) return;
  const want = !appSettings.value.capture.contentProtection;
  try {
    const got = await invoke<boolean>("set_content_protection", { enabled: want });
    appSettings.value.capture.contentProtection = got;
    toast(got ? "防截屏保护已打开：贴图和悬浮条截不进画面（远程桌面会看不见）" : "防截屏保护已关闭：远程桌面能看见贴图和悬浮条了（会被截进画面）");
  } catch (err) {
    toast(String(err));
    await loadSettings();
  }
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
  if (longBusy.value && (e.key === " " || e.code === "Space")) {
    e.preventDefault();
    if (longPaused.value) resumeLongCapture(); else pauseLongCapture();
    return;
  }
  if (longBusy.value && e.key === "Escape") {
    e.preventDefault();
    cancelLongCapture();
    return;
  }
  if (canvasTextMode.value && mode.value === "shot") {
    if (e.key === "Escape") { e.preventDefault(); closeCanvasText(); return; }
    const kk = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && canvasTextMode.value === "select" && kk === "a") {
      e.preventDefault(); canvasTextLayerRef.value?.selectAll(); return;
    }
    if ((e.ctrlKey || e.metaKey) && canvasTextMode.value === "select" && kk === "c") {
      e.preventDefault(); void canvasTextLayerRef.value?.copySelected(); return;
    }
  }
  if (collageOpen.value && e.key === "Escape") { closeCollage(); return; }
  if (delayOpen.value && e.key === "Escape") { delayOpen.value = false; return; }
  if (modal.value) {
    if (e.key === "Escape") closeModal();
    return;
  }
  if (stitchPanelOpen.value && longResult.value) {
    if (longCropMode.value) {
      if (e.key === "Escape") { e.preventDefault(); cancelLongCrop(); }
      return;
    }
    const vertical = (longSeamInfo.value?.axis || longDir.value) === "vertical";
    if (e.key === "Escape") { e.preventDefault(); stitchPanelOpen.value = false; return; } // Esc 取消微调（收起面板）
    if (e.key === "Enter") { e.preventDefault(); void finishLongFineTune(); return; }
    if ((vertical && e.key === "ArrowUp") || (!vertical && e.key === "ArrowLeft")) { e.preventDefault(); nudgeSeam(e.shiftKey ? 50 : 5); return; }
    if ((vertical && e.key === "ArrowDown") || (!vertical && e.key === "ArrowRight")) { e.preventDefault(); nudgeSeam(e.shiftKey ? -50 : -5); return; }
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
  // 主画布：选择工具点中标注后 Delete 删除（删除标志也只在选择工具下出现）/ 方向键微移（Shift 10px）
  if (mode.value === "shot" && hasShot.value && selectedId.value) {
    if (e.key === "Delete" || e.key === "Backspace") { e.preventDefault(); deleteSelectedObj(); return; }
    if (tool.value !== "cursor") { /* 非选择工具只认 Delete，方向键不抢 */ }
    else {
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
  }
  const ctrl = e.ctrlKey || e.metaKey;
  const k = e.key.toLowerCase();
  if (ctrl && k === "z") { e.preventDefault(); if (e.shiftKey) redo(); else undo(); }
  else if (ctrl && k === "y") { e.preventDefault(); redo(); }
  else if (ctrl && k === "c") { if (hasShot.value && mode.value === "shot") { e.preventDefault(); copyShot(); } }
  else if (ctrl && k === "s") { e.preventDefault(); saveShot(); }
  else if (e.key === "Escape") {
    if (canvasFull.value) { void toggleCanvasFull(); }
    else if (mode.value === "shot" && selectedId.value) { selectedId.value = null; redraw(); }
    else if (mode.value === "shot") pickTool("cursor", "选择");
  }
}

/** 低内存：主窗临时建好后处理排队意图（小窗/热键在主窗不存在时排的队） */
async function processMainIntents() {
  let intents: Record<string, unknown>[] = [];
  try { intents = await invoke<Record<string, unknown>[]>("take_main_intents"); } catch { return; }
  for (const it of intents) {
    try {
      if (it.type === "tray-open-item" && typeof it.path === "string") {
        const dataUrl = await invoke<string>("read_image_base64", { path: it.path });
        const img = await loadImage(dataUrl);
        mode.value = "shot";
        await putImageToCanvas(img, it.path);
        loadLongSessionFor(it.path, typeof it.source === "string" ? it.source : "");
        toast("已从小窗打开，可继续标注");
      } else if (it.type === "tray-collage" && Array.isArray(it.paths)) {
        await openCollage(it.paths as string[]);
      } else if (it.type === "tray-pack" && Array.isArray(it.paths)) {
        await packTrayPaths(it.paths as string[], (it.scope as PackScope) || undefined);
      } else if (it.type === "tray-cut-segments" && Array.isArray(it.paths)) {
        await cutTrayPaths(it.paths as string[]);
      } else if (it.type === "hotkey" && it.action === "directOcr") {
        await openOverlayOcr();
      } else if (it.type === "hotkey" && it.action === "longShot") {
        await startLongRegionShot();
      } else if (it.type === "overlay-action") {
        if (it.action === "long") { toast("长截图在小窗点，点完直接框选"); }
        else if (it.action === "history") { mode.value = "history"; await loadHistory(); }
      } else if (it.type === "overlay-long-region" && it.payload) {
        const r = it.payload as LongRegion & { direction: string };
        const scroll: LongScrollDir = r.direction === "up" || r.direction === "left" || r.direction === "right" ? r.direction : "down";
        mode.value = "shot";
        await startLongCapture(r, scroll);
      } else if (it.type === "overlay-ocr-crop" && it.payload) {
        await onOverlayOcrCrop(it.payload as OcrCropPayload);
      } else if (it.type === "tray-quick-action") {
        if (it.action === "fixed-manage") openSettings("region");
        else if ((it.action === "fixed-adjust" || it.action === "fixed-delete") && typeof it.presetId === "string") {
          const preset = regionPresets.value.find((x) => x.id === it.presetId);
          if (!preset) toast("固定区域预设不存在");
          else if (it.action === "fixed-adjust") { presetFromTray = true; await drawPreset(preset, true); }
          else {
            if (await askConfirm(`删除固定区域「${preset.name || "未命名"}」？`)) {
              if (appSettings.value) appSettings.value.regionPresets = appSettings.value.regionPresets.filter((x) => x.id !== preset.id);
              await saveAppSettings(true);
            }
            await invoke("show_tray", { expand: true }).catch(() => {});
          }
        }
      }
    } catch (e) { toast("处理小窗动作失败：" + e); }
  }
}
onMounted(async () => {
  // 点右上角 X 的关窗通知最先注册：此前埋在改快捷键失败分支里，正常打开
  // 主窗根本没监听，每次点 X 干等后端超时强制关（2026-12-24 真机卡顿）。
  try {
    await listen("main-close-requested", async () => { await closeToTrayIcon(); });
  } catch { /* ignore */ }
  window.addEventListener("keydown", onKeydown);
  window.addEventListener("focus", () => { void processMainIntents(); });
  window.addEventListener("mouseup", onWinUp);
  window.addEventListener("mousemove", onShotPanMove);
  window.addEventListener("mousemove", onWinMove);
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
  await restoreEditorDraft();
  await processMainIntents();
  await loadHistory();
  await loadAsrConfig();
  void detectMicDevice();
  runStartupProbes(); // 每次第一次打开程序自动真测五项状态，不等用户点击
  navigator.mediaDevices?.addEventListener?.("devicechange", detectMicDevice);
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
    unlistenCrop = await listen<{ dataUrl: string; width: number; height: number; annotated?: boolean }>("overlay-cropped", async (ev) => {
      try {
        const img = await loadImage(ev.payload.dataUrl);
        // 框选截完不弹主窗：后台进画布+小窗，用户点小窗「主窗编辑」才回来
        mode.value = "shot";
        await putImageToCanvas(img, "");
        if (await completeShotFlow(img, "overlay", {}, !ev.payload.annotated)) toast(`已截取选区 ${ev.payload.width}×${ev.payload.height} 并加入小窗${lastShotCopyNote}`);
      } catch (e) { toast("接收选区失败：" + e); }
    });
  } catch { /* ignore */ }
  // 快捷工具条「长截图 / 历史库」：主窗回来并切到对应页面
  try {
    unlistenOverlayAction = await listen<{ action: string }>("overlay-action", async (ev) => {
      if (ev.payload.action === "long") return; // 长截图只在小窗常驻采集，主窗不弹不插手
      await showMainWindow();
      if (ev.payload.action === "history") {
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
      // 覆盖层工具条「保存」也是截屏完成：同样自动复制到剪贴板
      let copyNote = "";
      try {
        const dataUrl = await invoke<string>("read_image_base64", { path: ev.payload.path });
        copyNote = await autoCopyAfterShot(dataUrl);
      } catch (e) { copyNote = `，自动复制失败（${e}），截图已保存，可在小窗或画布手动复制`; }
      toast(`已保存并入库（${ev.payload.width}×${ev.payload.height}）${copyNote}`);
    });
  } catch { /* ignore */ }
  // 托盘菜单停止录屏 / 停止失败
  try {
    unlistenRecStop = await listen<RecordingStop>("recording-stopped", async (ev) => {
      if (recVideoState.value === "recording") await completeScreenRecording(ev.payload);
    });
    // 悬浮条/托盘停止：后端已弹主窗，前端直达刚录视频；与 recording-stopped 按 id 去重
    await listen<RecordingStop>("recording-finished", async (ev) => {
      await completeScreenRecording(ev.payload, { openMain: true });
    });
    unlistenRecErr = await listen<string>("recording-stop-error", (ev) => {
      if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
      recVideoState.value = "idle";
      recVideoMsg.value = "停止录屏失败：" + ev.payload;
      toast("录屏保存失败：" + ev.payload);
    });
    // 任一入口点停止：主窗同步显示正在保存，计时冻结在最后时长不归零
    await listen<{ recording: boolean; paused?: boolean; stopping: boolean; elapsedSec: number }>("recording-bar-state", (ev) => {
      if (typeof ev.payload.paused === "boolean") recVideoPaused.value = ev.payload.paused;
      if (!ev.payload.stopping) {
        if (ev.payload.recording && ev.payload.elapsedSec > 0) recVideoElapsed.value = Math.floor(ev.payload.elapsedSec);
        return;
      }
      if (recVideoTimer) { clearInterval(recVideoTimer); recVideoTimer = null; }
      if (ev.payload.elapsedSec > 0) recVideoElapsed.value = Math.floor(ev.payload.elapsedSec);
      recVideoState.value = "stopping";
      recVideoMsg.value = "正在保存录屏…";
    });
    // 悬浮条上切换声音开关：偏好同步回主窗并记住，下次录屏按新开关
    await listen<{ system: boolean | null; mic: boolean | null }>("recording-audio-pref", (ev) => {
      if (typeof ev.payload.system === "boolean") {
        sysOn.value = ev.payload.system;
        localStorage.setItem("annot.recSys", sysOn.value ? "1" : "0");
      }
      if (typeof ev.payload.mic === "boolean") {
        micOn.value = ev.payload.mic;
        localStorage.setItem("annot.recMic", micOn.value ? "1" : "0");
      }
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
      if (presetFromTray) { presetFromTray = false; await invoke("show_tray", { expand: true }).catch(() => {}); }
      if (!p) { backToRegionSettings("画区域的预设已不存在，未回填"); return; }
      const mi = monitors.value.findIndex((m) => m.x === r.monitorX && m.y === r.monitorY);
      if (mi >= 0) p.monitor = mi;
      p.x1 = Math.round(r.x); p.y1 = Math.round(r.y);
      p.x2 = Math.round(r.x + r.width); p.y2 = Math.round(r.y + r.height);
      if (presetAdjust) {
        presetAdjust = false;
        const ok = await saveAppSettings(true);
        backToRegionSettings(ok ? `已微调并保存「${p.name}」${r.width}×${r.height}` : "微调坐标已回填，保存失败请点「保存并生效」");
      } else {
        backToRegionSettings(`已画好「${p.name}」${r.width}×${r.height}，点「保存并生效」后可用`);
      }
    });
    await listen("overlay-preset-cancelled", async () => {
      if (presetDrawIsNew && appSettings.value) {
        appSettings.value.regionPresets = appSettings.value.regionPresets.filter((x) => x.id !== presetDrawId);
      }
      presetDrawId = ""; presetDrawIsNew = false; presetAdjust = false;
      await showMainWindow();
      if (presetFromTray) { presetFromTray = false; await invoke("show_tray", { expand: true }).catch(() => {}); }
      backToRegionSettings("已取消，原坐标未改");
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
      } else if (a === "delay") {
        // 小窗「更多 → 延时截图」：按设置里的默认延时秒数倒计时抓屏（0 秒即立即整屏）
        await pickDelay(appSettings.value?.capture.delaySec ?? 3);
      } else if (a === "fixed") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        if (preset) await grabRegionPreset(preset);
        else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
      } else if (a === "fixed-rec") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        if (preset) await startRegionRecording(preset);
        else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
      } else if (a === "fixed-adjust") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        presetFromTray = true;
        if (preset) await drawPreset(preset, true);
        else { await showMainWindow(); toast("固定区域预设不存在，请在设置里重新添加"); }
      } else if (a === "fixed-delete") {
        const preset = regionPresets.value.find((x) => x.id === ev.payload.presetId);
        await showMainWindow();
        try {
          if (!preset || !appSettings.value) { toast("固定区域预设不存在"); return; }
          if (!(await askConfirm(`删除固定区域「${preset.name || "未命名"}」？`))) return;
          appSettings.value.regionPresets = appSettings.value.regionPresets.filter((x) => x.id !== preset.id);
          const ok = await saveAppSettings(true);
          toast(ok ? `已删除固定区域「${preset.name}」` : "删除后保存失败，请到设置里保存");
        } finally {
          // 删区域不关小窗：确认/取消后都恢复小窗展开，左侧状态随 tray-visibility 同步
          await invoke("show_tray", { expand: true }).catch(() => {});
        }
      } else if (a === "fixed-manage") {
        // 需主窗界面：先直达设置→固定区域，再弹主窗（小窗侧另有 show_main_window 兜底）
        openSettings("region");
        await showMainWindow();
      }
    });
    // 长截图悬浮条：暂停/继续/换向/停止拼接/取消
    await listen<{ action: string; direction?: string }>("long-bar-control", (ev) => {
      if (longOwnerIsTray()) return;
      handleLongBarControl(ev.payload.action, ev.payload.direction);
    });
    // 覆盖层区域长截图选区回传 → 切长截图页并开始区域滚动采集
    await listen<LongRegion & { direction: string }>("overlay-long-region", async (ev) => {
      if (longOwnerIsTray()) return; // 小窗发起的归小窗常驻采集，主窗不插手不弹
      const r = ev.payload;
      let scroll: LongScrollDir =
        r.direction === "up" || r.direction === "left" || r.direction === "right" ? r.direction
        : r.direction === "horizontal" ? "right" : "down";
      try {
        const preset = localStorage.getItem("annot.longPresetDir");
        if (preset === "up" || preset === "down" || preset === "left" || preset === "right") scroll = preset;
        localStorage.removeItem("annot.longPresetDir");
      } catch { /* ignore */ }
      mode.value = "shot";
      await startLongCapture(r, scroll);
    });
    // 批次小窗点开图片 → 主窗载入画布编辑
    await listen<{ path: string; source?: string; kind: string }>("tray-open-item", async (ev) => {
      try {
        const dataUrl = await invoke<string>("read_image_base64", { path: ev.payload.path });
        const img = await loadImage(dataUrl);
        await showMainWindow();
        mode.value = "shot";
        await putImageToCanvas(img, ev.payload.path);
        loadLongSessionFor(ev.payload.path, ev.payload.source || "");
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
  // 小窗底部「打包给 AI」/ 更多「按标记切段」→ 主窗走现有流程
  try {
    await listen<{ paths: string[]; scope?: PackScope }>("tray-pack", async (ev) => { await packTrayPaths(ev.payload.paths || [], ev.payload.scope); });
    await listen<{ paths: string[] }>("tray-cut-segments", async (ev) => {
      await showMainWindow();
      await cutTrayPaths(ev.payload.paths || []);
    });
  } catch { /* ignore */ }
  // 托盘菜单「打标记（录制中）」→ 后端广播 mark-added / tray-toast
  try {
    unlistenMark = await listen<MarkItem>("mark-added", async (ev) => {
      const m = ev.payload;
      const d = recVideoResult.value?.dir || recVideoSession?.dir || sessionDir.value;
      recVideoMsg.value = `已标记第 ${m.index} 处（${fmtMarkTime(m.timeSec)}）`;
      if (d) await loadSessionMarks(d);
    });
    unlistenTrayToast = await listen<string>("tray-toast", (ev) => { toast(ev.payload); });
  } catch { /* ignore */ }
  try {
    const env = await invoke<RecordingEnv>("check_recording_env", { ffmpegPath: null });
    recordingEnv.value = env;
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
    unlistenOverlayOcr = await listen<OcrCropPayload>("overlay-ocr-crop", (ev) => {
      void onOverlayOcrCrop(ev.payload);
    });
  } catch { /* ignore */ }
  // 多热键：延时截图 / 直接取字（固定区域走 region-captured）
  try {
    unlistenHotkeyAction = await listen<GlobalHotkeyAction>("global-hotkey-action", (ev) => {
      const p = ev.payload;
      if (p.action === "delayShot") void runDelayShot(Math.max(1, appSettings.value?.capture.delaySec ?? 3));
      else if (p.action === "directOcr") {
        // 主窗不在时小窗常驻取字认领；等一拍，认领了主窗不建不弹
        const t0 = Date.now();
        setTimeout(() => {
          let claim = 0;
          try { claim = Number(localStorage.getItem("annot.ocrClaim") || 0); } catch { /* ignore */ }
          if (claim < t0 - 100) void openOverlayOcr();
        }, 350);
      }
      else if (p.action === "fullShot") void takeShot();
      else if (p.action === "recordToggle") {
        if (recVideoState.value === "idle") void startScreenRecording();
        else if (recVideoState.value === "recording") void stopScreenRecording();
      } else if (p.action === "longShot") {
        // 小窗在时常驻接管直接框选不弹主窗；小窗不在才走主窗流程
        const t0 = Date.now();
        setTimeout(() => {
          let claim = 0;
          try { claim = Number(localStorage.getItem("annot.longClaim") || 0); } catch { /* ignore */ }
          if (claim < t0 - 100) void startLongRegionShot();
        }, 350);
      }
      else if (p.action === "pinClipboard") void pinClipboard();
    });
  } catch { /* ignore */ }
  await refreshActionStatus();
  // 三处同步：小窗/历史库的删除、撤销、截屏入批次后，右侧预览与历史库同时刷新
  try {
    const onSync = () => { void refreshSideAssets(); if (historyPaneRef.value) void historyPaneRef.value.reload(true); };
    void refreshTrayVisible();
    unlistenSync.push(await listen<boolean>("tray-visibility", (ev) => { trayVisible.value = !!ev.payload; }));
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
  window.removeEventListener("mousemove", onWinMove);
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
  hideRegionPreview();
  cleanupAudio();
  navigator.mediaDevices?.removeEventListener?.("devicechange", detectMicDevice);
});

const engineLabel = computed(() => (asrEngine.value === "cloud" ? "腾讯云 ASR · 音频片段出网" : asrEngine.value === "openai" ? "通用接口 · 音频上传到你填的接口" : "本地 whisper.cpp · 离线"));
const transcriptItems = computed(() => {
  const out: { label: string; meta: string; text: string }[] = [];
  if (mediaResult.value?.text) {
    out.push({
      label: "视频 / 音频",
      meta: `${mediaResult.value.engine === "cloud" ? "腾讯云 ASR" : mediaResult.value.engine === "openai" ? "通用接口" : "本地 whisper"} · ${mediaResult.value.durationSec.toFixed(1)}s · ${mediaResult.value.chunks} 段`,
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
          <svg viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4 H4 V9 M15 4 H20 V9 M9 20 H4 V15 M15 20 H20 V15"/><path d="M16 10.2 L11.4 14.9 L8.5 15.5 L9.1 12.6 L13.8 8 Z" fill="#fff" stroke="none"/><path d="M11.4 14.9 L8.5 15.5 L9.1 12.6 Z" fill="#1e40af" stroke="none"/><path d="M15 11.1 L12.8 8.9" stroke="#1e40af" stroke-width="0.75"/></svg>
        </span>
        <span class="brand-name">截屏助手</span>
      </div>

      <nav class="nav" aria-label="主导航">
        <button class="nav-item" :class="{ on: mode === 'shot' }" :aria-current="mode === 'shot' ? 'page' : undefined" @click="setMode('shot')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.2"/></svg>
          <span>截屏批注</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'voice' }" :aria-current="mode === 'voice' ? 'page' : undefined" @click="setMode('voice')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3"/></svg>
          <span>录音/录像转文字</span>
        </button>
        <button class="nav-item" :class="{ on: mode === 'history' }" :aria-current="mode === 'history' ? 'page' : undefined" @click="setMode('history')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6.5A2.5 2.5 0 0 1 6.5 4H9l1.5 2H18a2 2 0 0 1 2 2v9.5a2 2 0 0 1-2 2H6.5A2.5 2.5 0 0 1 4 17z"/></svg>
          <span>历史库</span>
        </button>
      </nav>

      <div class="nav-sep"></div>
      <button class="nav-item sub" :class="{ on: trayVisible }" :aria-pressed="trayVisible" :title="trayVisible ? '预览小窗已打开，点击关闭（截屏素材都在小窗里预览、拖出）' : '预览小窗已关闭，点击打开（截屏素材都在小窗里预览、拖出）'" @click="toggleTrayPanel">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h16v11H4zM8 19h8M9 9h6M9 12h4"/></svg>
        <span>预览小窗</span><span class="nav-kbd" :class="{ 'tray-on': trayVisible }">{{ trayVisible ? '已打开' : '已关闭' }}</span>
      </button>
      <button class="nav-item sub" title="存好未保存标注，关掉主窗省内存，回到预览小窗；下次打开主窗接着编" @click="backToTray">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M15 5l-7 7 7 7"/></svg>
        <span>回小窗（关主窗省内存）</span>
      </button>

      <div class="nav-sep"></div>
      <div class="side-quick" @mouseenter="quickEnter" @mouseleave="quickLeave" @focusin="quickEnter">
        <button class="nav-item sub quick-toggle" :aria-expanded="quickOpen" title="快捷操作：悬停或点击展开全部" @click="quickToggle">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 10h.01M11 10h.01M15 10h.01M7 14h10"/></svg>
          <span>快捷键</span>
          <svg class="quick-chevron" :class="{ open: quickOpen }" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>
        </button>
      <nav v-show="quickOpen" class="nav quick-list" aria-label="快捷操作">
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
        <button class="nav-item sub" :disabled="regionBusy" title="框选取字：框选屏幕区域，直接识别那块区域的文字（Alt+Q）" @click="openOverlayOcr">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6"/></svg>
          <span>框选取字</span><span v-if="actionHotkeyBound('directOcr')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('directOcr') }" :title="actionHotkeyBad('directOcr') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('directOcr')">{{ actionHotkeyBad('directOcr') ? actionHotkeyText('directOcr') + ' 被占用' : actionHotkeyText('directOcr') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('directOcr')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="开始或停止录屏（与小窗/托盘同一流程）" @click="recVideoState === 'recording' ? stopScreenRecording() : startScreenRecording()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="6" fill="currentColor" stroke="none"/></svg>
          <span>{{ recVideoState === 'recording' ? '停止录屏' : '开始录屏' }}</span><span v-if="actionHotkeyBound('recordToggle')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('recordToggle') }" :title="actionHotkeyBad('recordToggle') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('recordToggle')">{{ actionHotkeyBad('recordToggle') ? actionHotkeyText('recordToggle') + ' 被占用' : actionHotkeyText('recordToggle') }}</span><span v-else class="nav-kbd hk-link set-hk" title="未设置，去设置一键设置；不设也能直接点击使用" @click.stop="openHotkeySettings('recordToggle')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="录制中按全局热键打一个标记点，讲几段打几个（也可用托盘右键「打标记」）" @click="toast('录制中按 ' + actionHotkeyText('recordMark') + ' 打标记点，讲几段打几个；没录制时按下会提醒先录制')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4h12v16l-6-4-6 4z"/></svg>
          <span>打标记</span><span v-if="actionHotkeyBound('recordMark')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('recordMark') }" :title="actionHotkeyBad('recordMark') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('recordMark')">{{ actionHotkeyBad('recordMark') ? actionHotkeyText('recordMark') + ' 被占用' : actionHotkeyText('recordMark') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('recordMark')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="把剪贴板图片贴到桌面置顶（截图/画布图也能贴）" @click="pinClipboard">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4h6l-1 7 3 3H7l3-3zM12 14v7"/></svg>
          <span>贴图置顶</span><span v-if="actionHotkeyBound('pinClipboard')" class="nav-kbd hk-link" :class="{ bad: actionHotkeyBad('pinClipboard') }" :title="actionHotkeyBad('pinClipboard') ? '这个快捷键被其它程序占用，点这里换一个' : '点这里修改快捷键'" @click.stop="openHotkeySettings('pinClipboard')">{{ actionHotkeyBad('pinClipboard') ? actionHotkeyText('pinClipboard') + ' 被占用' : actionHotkeyText('pinClipboard') }}</span><span v-else class="nav-kbd hk-link set-hk" title="可选：点这里给它设一个快捷键，不设也能直接点击使用" @click.stop="openHotkeySettings('pinClipboard')">设快捷键</span>
        </button>
        <button class="nav-item sub" title="打开设置，查看/修改快捷键（可选，不设也能用）" @click="openHotkeySettings()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
          <span>快捷键设置</span>
        </button>
      </nav>
      </div>

      <div class="side-foot">
        <div class="side-stat"><span class="side-dot"></span>本机保存 {{ historyCount }} 张</div>
        <button class="icon-btn side-gear" aria-label="设置" aria-haspopup="dialog" title="设置" @click="openSettings()">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
        </button>
      </div>
    </aside>

    <!-- ================= 主区 ================= -->
    <div class="main">
      <div class="scroll">
        <!-- 顶栏：液态玻璃 -->
        <header class="topbar">
          <div class="top-note" role="status" aria-label="重要状态">
            <span class="top-dot" :class="{ live: recVideoState === 'recording' && !recVideoPaused || recState === 'recording', warn: recVideoState === 'stopping' || recVideoPaused }" aria-hidden="true"></span>
            <span class="top-muted" title="历史库里的截图总数">截图 {{ historyCount }} 张</span>
            <span class="top-sep" aria-hidden="true"></span>
            <span class="top-muted" title="历史录屏总数">录屏 {{ recordingVideoCount }} 条</span>
            <span class="top-sep" aria-hidden="true"></span>
            <span class="top-state" :class="{ live: recVideoState === 'recording' && !recVideoPaused || recState === 'recording', warn: recVideoState === 'stopping' || recVideoPaused }">{{ recVideoState === 'stopping' ? '正在保存… ' + fmtElapsed(recVideoElapsed) : recVideoState === 'recording' ? (recVideoPaused ? '录屏已暂停 ' : '录屏中 ') + fmtElapsed(recVideoElapsed) : recState === 'recording' ? '录音中 ' + fmtElapsed(recElapsed) : recState === 'transcribing' ? '转写中…' : '待机' }}</span>
            <span class="top-sep" aria-hidden="true"></span>
            <button class="top-audio" :class="{ on: micOn }" :aria-pressed="micOn" :title="micOn ? '麦克风开，点击关闭' : '麦克风关，点击打开'" @click="toggleMic">
              <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/><path v-if="!micOn" d="m4 4 16 16"/></svg>
              麦克风{{ micOn ? '开' : '关' }}
            </button>
            <button class="top-audio" :class="{ on: sysOn }" :aria-pressed="sysOn" :title="sysOn ? '系统声音开，点击关闭' : '系统声音关，点击打开'" @click="toggleSys">
              <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 10v4h3l5 4V6l-5 4z"/><path v-if="sysOn" d="M15.5 9.5a4 4 0 0 1 0 5M18 7a7.5 7.5 0 0 1 0 10"/><path v-else d="m16 9 6 6M22 9l-6 6"/></svg>
              系统声音{{ sysOn ? '开' : '关' }}
            </button>
          </div>
          <div class="top-status" role="group" aria-label="功能状态">
            <button v-for="it in statusItems" :key="it.key" type="button" class="status-item" :title="it.label" :aria-label="it.label" @click="openStatusSettings(it)">
              <span class="status-dot" :class="[it.state, { live: it.live }]" aria-hidden="true"></span>{{ it.label }}
            </button>
          </div>
        </header>

        <!-- ========== 视图 1：截屏批注 ========== -->
        <section v-show="mode === 'shot'" class="view" :class="{ on: mode === 'shot' }" aria-label="截屏批注">
          <div class="page-head">
            <div>
              <h1>截屏批注</h1>
              <p class="page-sub">框选后直接标注，点「完成」进画布编辑。</p>
            </div>
            <div class="head-actions">
              <button class="btn btn-quiet" :disabled="importBusy" title="导入本地图片（可多选）：复制入库进历史预览，第一张进画布标注" @click="importImagesTop">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v10M8 10l4 4 4-4"/><path d="M4 17v1.5A1.5 1.5 0 0 0 5.5 20h13A1.5 1.5 0 0 0 20 18.5V17"/></svg>
                {{ importBusy ? '导入中…' : '导入' }}
              </button>
              <button class="btn btn-quiet" title="截取当前画面原样，直接进画布标注" @click="takeShot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="5" width="17" height="12" rx="2"/><path d="M8 20h8"/></svg>
                截取整屏
              </button>
              <div class="dropdown">
                <button class="btn btn-quiet" :disabled="delayBusy" title="延时截图：倒计时结束后自动抓屏并入库" @click="delayOpen = !delayOpen">{{ delayBusy ? '延时截屏中…' : '延时截图 ▾' }}</button>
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
                <button class="btn btn-quiet" :disabled="regionBusy || !regionPresets.length" :title="regionPresets.length ? '一键截取固定区域（全局热键也可触发）' : '先在设置 → 固定区域里添加预设'" @click="regionListOpen = !regionListOpen; if (!regionListOpen) hideRegionPreview()">固定区域 ▾</button>
                <div v-if="regionListOpen" class="dropdown-menu" @mouseleave="hideRegionPreview">
                  <template v-for="(p, i) in regionPresets" :key="p.id">
                    <button class="dropdown-item col" :data-region-hover="p.id" title="左键截取 · 右键微调/删除" @mouseenter="showRegionPreview(p)" @pointerover="showRegionPreview(p)" @mouseleave="hideRegionPreview" @click="grabRegionPreset(p)" @contextmenu="openPresetMenu($event, p)">
                      <b>截取：{{ p.name || ('区域 ' + (i + 1)) }}</b>
                      <em>{{ p.x1 }},{{ p.y1 }} → {{ p.x2 }},{{ p.y2 }} · 显示器 {{ p.monitor + 1 }}{{ p.hotkey ? ' · ' + p.hotkey : '' }}</em>
                    </button>
                    <button class="dropdown-item col" :data-region-hover="p.id" :disabled="recVideoState !== 'idle'" title="左键区域录屏 · 右键微调/删除" @mouseenter="showRegionPreview(p)" @pointerover="showRegionPreview(p)" @mouseleave="hideRegionPreview" @click="startRegionRecording(p)" @contextmenu="openPresetMenu($event, p)">
                      <b>● 区域录屏：{{ p.name || ('区域 ' + (i + 1)) }}</b>
                      <em>{{ Math.max(0, p.x2 - p.x1) }}×{{ Math.max(0, p.y2 - p.y1) }} · 显示器 {{ p.monitor + 1 }}</em>
                    </button>
                  </template>
                  <div class="dropdown-custom"><button class="btn sm" @click="regionListOpen = false; hideRegionPreview(); openSettings('region')">管理固定区域…</button></div>
                </div>
              </div>
              <button class="btn btn-quiet" :disabled="regionBusy" title="框选取字：框选屏幕区域，直接识别那块区域的文字，可复制或送入画布（Alt+Q）" @click="openOverlayOcr">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><path d="M8 9l2 6M16 9l-2 6M9.2 13.2h5.6"/></svg>
                框选取字
              </button>
              <div class="dropdown">
                <button class="btn btn-quiet" :disabled="regionBusy || longBusy" title="长截图：左键按上次模式直接截（默认自动向下），右键选自动/手动；滚不动自动停，Enter 进微调" @click="startLongRegionShot()" @contextmenu.prevent="longMenuOpen = !longMenuOpen">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="3" width="12" height="18" rx="2"/><path d="M6 9h12M6 15h12M12 6v3M10.5 7.5 12 9l1.5-1.5"/></svg>
                  {{ longBusy ? '长截图中…' : '长截图' }}
                </button>
                <button class="btn btn-quiet" :disabled="regionBusy || longBusy" title="更多：选自动/手动（右键长截图也可）" @click="longMenuOpen = !longMenuOpen">更多 ▾</button>
                <div v-if="longMenuOpen" class="dropdown-menu">
                  <button class="dropdown-item" @click="setLongMode('auto')">自动滚动（默认）{{ longMode() === 'auto' ? ' ✓' : '' }}</button>
                  <button class="dropdown-item" @click="setLongMode('manual')">手动滚动（自己滚）{{ longMode() === 'manual' ? ' ✓' : '' }}</button>
                </div>
              </div>
              <button class="liquid main-shot" :disabled="regionBusy" :title="'打开冻结画面拖动框选区域（全局热键 ' + hotkeyInfo.hotkey + '）'" @click="startRegionShot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/></svg>
                框选截屏
              </button>
            </div>
          </div>

          <div class="grid" :class="{ 'side-collapsed': sideHistCollapsed }">
            <!-- 画布卡 -->
            <section class="card">
              <div class="card-head">
                <input
                  v-if="renaming"
                  ref="renameInputRef"
                  v-model="renameValue"
                  class="canvas-file-input"
                  aria-label="图片文件名（只改主名，扩展名保留）"
                  @keydown.enter.prevent="commitRename"
                  @keydown.esc.prevent="cancelRename"
                  @blur="commitRename"
                />
                <h2
                  v-else
                  class="canvas-file-name"
                  :class="{ clickable: hasShot }"
                  :title="hasShot ? (canvasFileName ? '点击改名：' + canvasFileName : '还没保存，先保存再改名') : '画布'"
                  @click="startRename"
                >{{ hasShot ? (canvasFileName || '未保存图片') : '画布' }}</h2>
                <span class="card-meta">{{ hasShot ? (canvasRef?.width || 0) + ' × ' + (canvasRef?.height || 0) + ' · PNG' : '等待截屏' }}</span>
                <span class="spacer"></span>
                <button class="btn sm" :class="{ on: canvasFull }" :title="canvasFull ? '还原画布布局（Esc）' : '画布放大占满窗口，收起左右栏'" @click="toggleCanvasFull">{{ canvasFull ? '还原画布' : '画布放大' }}</button>
              </div>

              <!-- 工具栏：卡片内保持安静平板（无玻璃） -->
              <div class="toolbar" role="toolbar" aria-label="画布工具">
                <div class="tool-group" role="group" aria-label="标注工具">
                  <span class="tool-group-label" aria-hidden="true">标注</span>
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

                <span class="tool-sep" aria-hidden="true"></span>
                <div class="tool-group" role="group" aria-label="智能工具">
                  <span class="tool-group-label" aria-hidden="true">智能</span>
                  <button type="button" class="btn sm" :disabled="canvasToolBusy" title="识别本图：识别当前画布这张图里的文字，直接在图上拖选、松手即复制（右键退出）" @click="ocrCanvas">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><path d="M7 9h10M7 12.5h7M7 16h5"/></svg>
                    识别本图
                  </button>
                  <button type="button" class="btn sm" :disabled="canvasToolBusy" title="识别画布图文字并翻译，译文贴在原文下方对照（翻译需联网，右键关闭）" @click="translateCanvas">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h9M8.5 3v2c0 3.5-2 6.8-4.5 8.5M6 8.5c1.2 2.3 3.4 4.4 6 5.5"/><path d="M13 21l4-9 4 9M14.6 17.5h4.8"/></svg>
                    翻译
                  </button>
                  <button type="button" class="btn sm" :disabled="canvasToolBusy" title="识别当前画布图里的二维码/条形码，解出内容可复制、链接可打开" @click="barcodeCanvas">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h3v3h-3zM20 14v.01M14 20v.01M20 20v.01"/></svg>
                    识别码
                  </button>
                  <button type="button" class="btn sm" title="把当前画布图贴到桌面置顶，边看边对照" @click="pinCanvas">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4h6l-1 7 3 3H7l3-3zM12 14v7"/></svg>
                    贴图
                  </button>
                  <button type="button" class="btn sm" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy" :title="packBusy ? packProgressText() : '把当前画布图打包生成链接发给 AI；未配置对象存储直达设置六步卡'" @click="packForAi">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M10 14a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7"/><path d="M14 10a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7"/></svg>
                    <span>{{ packBusy ? packBtnText() : '打包给 AI' }}</span>
                  </button>
                  <button v-if="canAdjustStitch" type="button" class="btn sm" :class="{ on: stitchPanelOpen }" title="拼缝微调和屏标签平时藏着，点开才出来" @click="toggleStitchPanel">
                    调整拼接
                  </button>
                </div>

                <div class="tool-group undo-group" role="group" aria-label="撤销重做">
                  <button class="icon-btn" title="撤销 Ctrl+Z" aria-label="撤销" :disabled="undoCount === 0" @click="undo">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3"/></svg>
                  </button>
                  <button class="icon-btn" title="重做 Ctrl+Y" aria-label="重做" :disabled="redoCount === 0" @click="redo">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3"/></svg>
                  </button>
                </div>

                <span class="spacer"></span>
                <span class="tool-sep" aria-hidden="true"></span>

                <div class="tool-group" role="group" aria-label="颜色与线宽">
                  <span class="tool-group-label" aria-hidden="true">颜色·线宽</span>
                <div class="color-picker">
                  <button type="button" class="color-btn" title="选择颜色" aria-label="选择颜色" :aria-expanded="colorPopOpen" @click="colorPopOpen = !colorPopOpen">
                    <span class="color-dot" :style="{ background: curColor() }"></span>
                    颜色
                    <span class="color-caret" aria-hidden="true">▾</span>
                  </button>
                  <template v-if="colorPopOpen">
                    <div class="color-pop-backdrop" @click="colorPopOpen = false"></div>
                    <div class="color-pop" role="dialog" aria-label="颜色选择">
                      <div class="color-pop-title">常用颜色</div>
                      <div class="color-grid">
                        <button
                          v-for="(c, i) in COLORS"
                          :key="c"
                          type="button"
                          class="swatch lg"
                          :class="{ on: colorIdx === i && !customColor }"
                          :style="{ background: c }"
                          :title="'颜色：' + COLOR_NAMES[i]"
                          :aria-label="'颜色：' + COLOR_NAMES[i]"
                          @click="pickColor(i)"
                        ></button>
                      </div>
                      <label class="color-custom">
                        <span>自定义取色</span>
                        <input type="color" class="sb-color" :value="curColor()" aria-label="自定义颜色" @input="pickCustomColor" @change="colorPopOpen = false" />
                        <b>{{ curColor().toUpperCase() }}</b>
                      </label>
                    </div>
                  </template>
                </div>

                <div class="width-ctl">
                  线宽
                  <input class="range" type="range" min="1" max="12" v-model.number="lineWidth" aria-label="线宽" />
                  <b>{{ lineWidth }}</b> px
                </div>
                </div>
              </div>

              <!-- 文字样式条：文字工具激活或选中文字对象时可调字号 / 描边 / 阴影 -->
              <div v-if="stitchPanelOpen && canAdjustStitch" class="style-bar" role="group" aria-label="调整拼接" style="flex-wrap:wrap;gap:6px">
                <span class="tool-group-label">微调：上下键 5px · Shift+上下 50px · 滚轮 30px · Enter 出图 · Esc 取消</span>
                <span class="tool-sep" aria-hidden="true"></span>
                <span class="tool-group-label">屏标签</span>
                <button v-for="(p, i) in longShots" :key="p" type="button" class="chip long-chip" :class="{ off: longEnabled[i] === false }" :disabled="longRestitchBusy" :title="longEnabled[i] === false ? `屏 ${i + 1} 不在长图里，点一下加入` : `屏 ${i + 1} 在长图里，点一下移出`" @click="toggleLongShot(i)">屏 {{ i + 1 }} {{ longEnabled[i] === false ? "✕" : "✓" }}</button>
                <span class="tool-sep" aria-hidden="true"></span>
                <span class="tool-group-label">拼缝</span>
                <button class="btn sm" :disabled="longSeam <= 0" @click="selectSeam(-1)">‹ 上一处</button>
                <span>{{ longSeams.length ? (longSeam + 1) + ' / ' + longSeams.length : '无拼缝' }}<template v-if="longSeamInfo"> · 重叠 {{ longSeamInfo.overlap }}px · 手动 {{ longAdjustText }}px</template></span>
                <button class="btn sm" :disabled="longSeam >= longSeams.length - 1" @click="selectSeam(1)">下一处 ›</button>
                <button class="btn sm" :disabled="!longSeams.length" @click="nudgeSeam(-1)">−1px</button>
                <button class="btn sm" :disabled="!longSeams.length" @click="nudgeSeam(1)">+1px</button>
                <button class="btn sm" :disabled="!longSeams.length" @click="nudgeSeam(-10)">−10px</button>
                <button class="btn sm" :disabled="!longSeams.length" @click="nudgeSeam(10)">+10px</button>
                <button class="btn sm p" :disabled="longRestitchBusy" title="把调整后的长图送回画布并保存" @click="sendLongToCanvas()">应用到画布</button>
                <button class="btn sm" @click="stitchPanelOpen = false">收起</button>
                <span class="tool-sep" aria-hidden="true"></span>
                <button type="button" class="btn sm" :disabled="!longSeams.length" :title="longSeams.length ? '点一下定位下一处拼缝重叠带，再用 ±px 微调' : '当前长图没有拼缝'" @click="legendSeam">拼缝重叠带{{ longSeams.length ? `（${longSeam + 1}/${longSeams.length}）` : '（无）' }}</button>
                <button type="button" class="btn sm" :disabled="!longGaps.length" :title="longGaps.length ? '点一下跳到下一处缺口/疑似漏滚' : '当前长图无缺口'" @click="legendGap">缺口/疑似漏滚{{ longGaps.length ? `（${longGaps.length} 处）` : '（无）' }}</button>
                <button type="button" class="btn sm" title="直接进入裁剪：在画布上拖框保留框内" @click="legendCrop">裁剪选区</button>
              </div>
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
                <button
                  v-if="hasShot"
                  type="button"
                  class="canvas-nav-btn prev"
                  :disabled="!canCanvasPrev || canvasNavBusy"
                  :title="canCanvasPrev ? '上一张（按截图历史顺序）' : '已经是历史里第一张'"
                  aria-label="上一张"
                  @click="canvasNavStep(-1)"
                ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 5.5L8 12l6.5 6.5"/></svg></button>
                <button
                  v-if="hasShot"
                  type="button"
                  class="canvas-nav-btn next"
                  :disabled="!canCanvasNext || canvasNavBusy"
                  :title="canCanvasNext ? '下一张（按截图历史顺序）' : '已经是历史里最后一张'"
                  aria-label="下一张"
                  @click="canvasNavStep(1)"
                ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 5.5L16 12l-6.5 6.5"/></svg></button>
                <div v-if="hasShot" class="canvas-zoom" role="group" aria-label="画布缩放">
                  <button class="cz-btn" :disabled="shotAtMin" title="缩小（快捷键 -）" aria-label="缩小画布" @click="shotZoomStep(-1)">−</button>
                  <button class="cz-pct" :title="'当前缩放 ' + shotZoomText + '，点击切到 100% 原始像素（快捷键 1）'" @click="shotZoomSet(1)">{{ shotZoomText }}</button>
                  <button class="cz-btn" :disabled="shotAtMax" title="放大（快捷键 +）" aria-label="放大画布" @click="shotZoomStep(1)">+</button>
                  <button class="cz-fit" :class="{ on: shotZoom === 0 }" title="适应窗口（快捷键 0）" @click="shotZoomFit()">适应</button>
                </div>
                <div v-if="hasShot" ref="shotScrollRef" class="canvas-scroll" :title="canvasTextMode ? '右键取消图上文字层' : '右键切回选择工具'" @wheel="onShotWheel" @mousedown="onShotPanStart" @contextmenu="onCanvasContextMenu">
                  <div class="canvas-wrap" style="position:relative">
                    <canvas ref="canvasRef" :style="shotCanvasStyle" @mousedown="onDown" @mousemove="onMove" @mouseup="onUp" @mouseleave="onLeave" @dblclick="onDblClick"></canvas>
                    <button
                      v-if="selectedObj && tool === 'cursor' && !canvasTextMode"
                      type="button"
                      class="obj-delete-btn"
                      :style="selDeleteStyle"
                      title="只删选中的这个标注，其余保留（也可按 Delete；删错了 Ctrl+Z 回退）"
                      @mousedown.stop
                      @click.stop="deleteSelectedObj"
                    >× 删除</button>
                    <div
                      v-if="canvasTextMode && ocrResultSource"
                      class="canvas-text-layer"
                      :style="shotCanvasStyle"
                      @mousedown.stop
                      @contextmenu.stop.prevent="closeCanvasText"
                    >
                      <ImageTextOverlay
                        ref="canvasTextLayerRef"
                        :img-width="ocrResultSource.selW || ocrResultSource.width"
                        :img-height="ocrResultSource.selH || ocrResultSource.height"
                        :blocks="canvasTextMode === 'translate' && trDisplayBlocks.length ? trDisplayBlocks : ocrResultBlocks"
                        :mode="canvasTextMode"
                        :translations="trResultBlocks"
                        :show-image="false"
                        @selection="ocrSelectedText = $event"
                        @copied="toast('已复制')"
                        @copy-failed="toast('复制失败，请重新滑选后再试')"
                        @close="closeCanvasText"
                      />
                      <div v-if="canvasToolBusy || ocrResultBusy" class="canvas-text-busy">
                        {{ canvasTextMode === 'translate' ? '正在识别并翻译，译文会直接贴到图上…' : '正在识别图上文字…' }}
                      </div>
                    </div>
                  </div>
                </div>
                <div v-else class="canvas-empty" :class="{ dragover: canvasDragOver }" @contextmenu="onCanvasContextMenu" @dragover.prevent="canvasDragOver = true" @dragleave="canvasDragOver = false" @drop.prevent="onCanvasDrop">
                  <span class="ce-icon" aria-hidden="true">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16"/><rect x="8.5" y="8.5" width="7" height="7" rx="1.2"/></svg>
                  </span>
                  <h3>画布还是空的</h3>
                  <p>{{ actionHotkeyBound('overlay') ? '按 ' + actionHotkeyText('overlay') + ' 框选截屏' : '点「框选截屏」' }}，或把图片拖进来。</p>
                  <span class="ce-actions">
                    <button class="btn sm p" :disabled="regionBusy" @click="startRegionShot">框选截屏</button>
                    <button class="btn sm" @click="takeShot">截取整屏</button>
                  </span>
                  <span class="ce-keys"><span class="kbd">Ctrl + S</span>保存并入库<span class="kbd">Ctrl + C</span>复制</span>
                </div>
              </div>

              <div class="canvas-foot">
                <span>当前工具：{{ toolName }}<span class="dot-sep"></span>切选择工具点中标注后可删除<span class="dot-sep"></span>Ctrl + S 保存<span class="dot-sep"></span>Ctrl + C 复制<span class="dot-sep"></span>滚轮缩放 · 右键切回选择工具</span>
                <span class="canvas-foot-ops">
                  <span class="save-state">{{ dirty ? '有未保存修改' : lastSavedPath ? '已保存：' + lastSavedPath : '尚未保存' }}</span>
                  <button v-if="lastSavedPath" class="btn sm" title="在资源管理器中定位已保存的截图" @click="openFolder(lastSavedPath)">打开所在目录</button>
                  <button v-if="packBusy && packProgress" class="btn sm danger" title="取消正在进行的上传" @click="cancelAiLink">取消上传</button>
                  <button v-if="lastPackDir" class="btn sm" title="打开刚打包的文件夹" @click="openFolder(lastPackDir)">打开打包目录</button>
                  <button class="btn sm" :disabled="!hasShot" title="复制 PNG 到剪贴板（Ctrl+C）" @click="copyShot">复制 PNG</button>
                  <button class="btn sm p" :disabled="!hasShot" title="保存并写入历史库（Ctrl+S）" @click="saveShot()">保存并入库</button>
                </span>
              </div>
            </section>

            <!-- 截图历史预览卡（替代原标记·讲解清单）：缩略图排列，点图载入画布编辑，勾选后复制/打包 -->
            <aside v-show="!sideHistCollapsed" class="card notes-card">
              <div class="card-head">
                <h2>截图历史预览</h2>
                <span class="count">{{ sideAssets.length }} 张</span>
                <span v-if="sideCheckedCount" class="side-checked-badge">已勾选 {{ sideCheckedCount }} 张</span>
                <span class="spacer"></span>
                <button v-if="sideCheckedCount" class="btn sm" title="一键取消全部勾选" @click="clearSideChecked">取消勾选({{ sideCheckedCount }})</button>
                <button class="btn sm" title="刷新历史截图列表" @click="refreshSideAssets">刷新</button>
                <button class="btn sm" title="收起右侧历史，画布变宽" aria-label="收起截图历史预览" @click="toggleSideHist">收起 »</button>
              </div>
              <div ref="sideHistEl" class="side-hist">
                <div v-if="sideAssets.length === 0" class="empty-state">还没有截图。截一张就会出现在这里，点图载入画布编辑。</div>
                <div v-for="a in sideAssets" :key="a.id" class="side-thumb" :class="{ on: a.id === currentAssetId, checked: sideChecked.includes(a.id) }" :title="assetHoverTitle(a.createdAt, a.path)" :data-side-id="a.id" @pointerdown="onSideThumbPointerDown($event, a)">
                  <img v-if="sideThumbs[a.id]" :src="sideThumbs[a.id]" :alt="assetFileName(a.path)" draggable="false" @click="onSideThumbClick(a)" />
                  <div v-else class="side-thumb-empty" @click="onSideThumbClick(a)">图</div>
                  <span v-if="assetTimeBadge(a.createdAt, a.path)" class="side-thumb-time">{{ assetTimeBadge(a.createdAt, a.path) }}</span>
                  <span v-if="isOriginalAsset(a)" class="orig-badge" title="原图：第一次截屏、未编辑">原</span>
                  <label class="side-thumb-check" title="勾选后点下方拼接/复制/打包/删除直接生效；按住下拉扫过可一键多选" @pointerdown="onSideCheckPointerDown($event, a.id)" @click.stop.prevent>
                    <input type="checkbox" :checked="sideChecked.includes(a.id)" @change="toggleSideCheck(a.id)" />
                  </label>
                </div>
              </div>
              <div class="notes-foot">
                <p class="foot-note" title="点图载入编辑 · 按住拖出文件（勾选多张拖出全部）· 勾选框按住下拉扫选，拖到边缘自动滚动">已勾选 {{ sideCheckedCount }} 张 · 点图编辑 · 按住拖出</p>
                <div class="side-hist-ops">
                  <button class="btn" title="勾选右侧全部截图" @click="checkAllSide">全选</button>
                  <button v-if="sideCheckedCount" class="btn" title="一键取消全部勾选" @click="clearSideChecked">取消勾选({{ sideCheckedCount }})</button>
                </div>
                <div class="side-hist-ops side-hist-ops-grid">
                  <button class="liquid" :disabled="sideCheckedCount < 2 || collageBusy" title="勾选至少 2 张后点这里，打开画布自由拖动拼接" @click="openCollage(sideCheckedAssets().map((a) => a.path))">拼接{{ sideCheckedCount ? `(${sideCheckedCount})` : '' }}</button>
                  <button class="btn" :disabled="sideBusy" title="勾选后点这里，把勾选截图文件复制到剪贴板，去微信/QQ/文件夹 Ctrl+V 粘贴" @click="copySelectedSide">{{ sideBusy ? '复制中…' : '复制' + (sideCheckedCount ? `(${sideCheckedCount})` : '') }}</button>
                  <button class="liquid" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy" :title="packBusy ? packProgressText() : '勾选后点这里，把勾选截图打成一个 AI 链接包上传，复制提示文本'" @click="batchPackForAi"><span>{{ packBusy ? packBtnText() : '打包' + (sideCheckedCount ? `(${sideCheckedCount})` : '') }}</span></button>
                  <button class="btn danger" :disabled="sideBusy" title="勾选后点这里，删除勾选截图的原文件（60 秒内可撤销）" @click="batchDeleteSide">删除{{ sideCheckedCount ? `(${sideCheckedCount})` : '' }}</button>
                </div>
                <button v-if="packBusy && packProgress" class="btn sm danger" title="取消正在进行的上传" @click="cancelAiLink">取消上传</button>
              </div>
            </aside>
            <button v-show="sideHistCollapsed" class="side-rail" title="展开截图历史预览" aria-label="展开截图历史预览" @click="toggleSideHist">
              <span aria-hidden="true">«</span><span class="side-rail-text">截图历史</span><span class="side-rail-count">{{ sideAssets.length }}</span>
            </button>
          </div>
        </section>

        <!-- 长截图整页已删（2026-12-24）：入口在小窗与截屏批注页头，拼缝微调藏画布「调整拼接」 -->
        <!-- ========== 视图 3：录音/录像转文字 ========== -->
        <section v-show="mode === 'voice'" class="view" :class="{ on: mode === 'voice' }" aria-label="录音/录像转文字">
          <div class="page-head">
            <div>
              <h1>录音/录像转文字</h1>
              <p class="page-sub">录音、录屏、本地视频转文字。</p>
            </div>
            <div class="head-actions">
              <button class="btn" title="打开之前录音/录屏所在的文件夹（图片\\截屏标注工具\\recordings）" @click="openRecordingDir">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h9A1.5 1.5 0 0 1 21 10v7.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/></svg>
                打开录音文件夹
              </button>
              <button class="btn" @click="openSettings('voice')">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1.1l1.9-1.4-1.9-3.3-2.2.9a7 7 0 0 0-1.9-1.1L14.4 3h-3.8l-.4 2a7 7 0 0 0-1.9 1.1l-2.2-.9-1.9 3.3 1.9 1.4a7 7 0 0 0 0 2.2L4.2 13.5l1.9 3.3 2.2-.9a7 7 0 0 0 1.9 1.1l.4 2h3.8l.4-2a7 7 0 0 0 1.9-1.1l2.2.9 1.9-3.3-1.9-1.4c.1-.3.1-.7.1-1.1z"/></svg>
                文字转写设置
              </button>
              <button v-if="recVideoState === 'idle'" class="liquid" @click="startScreenRecording()">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><circle cx="12" cy="12" r="7"/></svg>
                开始录屏
              </button>
              <button v-else class="liquid danger" :disabled="recVideoState === 'stopping'" @click="stopScreenRecording">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><rect x="7" y="7" width="10" height="10" rx="2"/></svg>
                {{ recVideoState === 'stopping' ? '正在保存…（' + fmtElapsed(recVideoElapsed) + '）' : '停止录屏（' + fmtElapsed(recVideoElapsed) + '）' }}
              </button>
            </div>
          </div>

          <!-- 历史录音/录屏：之前录的都在这里（recordings 目录扫描，最新在前） -->
          <section class="card rec-history">
            <div class="card-head">
              <h2>历史</h2>
              <div class="rec-filter" role="group" aria-label="历史分类">
                <button class="rec-filter-btn" :class="{ on: recFilter === 'all' }" :aria-pressed="recFilter === 'all'" @click="recFilter = 'all'">全部</button>
                <button class="rec-filter-btn" :class="{ on: recFilter === 'audio' }" :aria-pressed="recFilter === 'audio'" @click="recFilter = 'audio'">录音</button>
                <button class="rec-filter-btn" :class="{ on: recFilter === 'video' }" :aria-pressed="recFilter === 'video'" @click="recFilter = 'video'">录屏</button>
              </div>
              <span class="count">{{ filteredRecordingItems.length }} 条</span>
              <span class="card-meta">最新在前</span>
            </div>
            <div v-if="recordingItems.length" class="rec-toolbar">
              <label class="rec-check-all" title="全选 / 取消全选">
                <input type="checkbox" :checked="recAllChecked" :disabled="!filteredRecordingItems.length" @change="toggleRecAll(($event.target as HTMLInputElement).checked)" />
                全选
              </label>
              <span class="rec-checked-count">已勾选 {{ recCheckedItems.length }} 条</span>
              <span class="spacer"></span>
              <button class="btn sm" :disabled="!recPlaying && !recCheckedItems.length" :title="recPlaying ? '停止连播' : '播放勾选的录音/录屏，勾多个按列表顺序连播'" @click="playCheckedRecordings">{{ recPlaying ? '停止连播' : '播放' }}</button>
              <button class="btn sm" :disabled="mediaBusy || !recCheckedItems.length" title="把勾选的逐个用当前文字转写引擎重新转成文字" @click="retranscribeCheckedRecordings">{{ mediaBusy ? '转写中…' : '重新转写' }}</button>
              <button class="btn sm" :disabled="!recCheckedItems.length" title="复制勾选的全部文件，去别处 Ctrl+V 粘贴" @click="copyCheckedRecordings">复制</button>
              <button class="btn sm" :disabled="!recCheckedItems.length" title="在资源管理器中定位勾选的第一条（多选只打开一个窗口）" @click="locateCheckedRecordings">定位</button>
            </div>
            <div v-if="recPlayingItem" class="rec-player-wrap">
              <div class="rec-player-head">
                <span class="rec-kind" :class="recPlayingItem.kind">{{ recPlayingItem.kind === 'audio' ? '录音' : '录屏' }}</span>
                <span class="rec-player-name" :title="recPlayingItem.name">正在播放：{{ recPlayingItem.name }}</span>
                <span v-if="recPlayQueue.length > 1" class="rec-meta">连播 {{ recPlayIndex + 1 }}/{{ recPlayQueue.length }}</span>
                <span class="spacer"></span>
                <button class="btn sm" @click="stopRecPlayback">停止</button>
              </div>
              <video ref="recPlayerRef" class="rec-player" :class="{ 'audio-only': recPlayingItem.kind === 'audio' }" controls playsinline @ended="onRecPlayerEnded" @error="onRecPlayerError"></video>
            </div>
            <div v-if="filteredRecordingItems.length" class="rec-list">
              <div v-for="it in filteredRecordingItems" :key="it.id" class="rec-row" :class="{ 'just-finished': !!lastFinishedVideoPath && (it.path === lastFinishedVideoPath || lastFinishedVideoPath.includes(it.id)), playing: recPlayingId === it.id, checked: recChecked.includes(it.id) }">
                <input type="checkbox" class="rec-check" :checked="recChecked.includes(it.id)" :aria-label="'勾选 ' + it.name" @change="toggleRecCheck(it.id, ($event.target as HTMLInputElement).checked)" />
                <span class="rec-kind" :class="it.kind">{{ it.kind === 'audio' ? '录音' : '录屏' }}</span>
                <div class="rec-main">
                  <div class="rec-name">{{ it.name }}<span v-if="recPlayingId === it.id" class="rec-playing-tag">正在播放</span></div>
                  <div class="rec-meta">{{ fmtRecTime(it.modifiedMs) }}<template v-if="it.durationSec"> · {{ fmtElapsed(Math.round(it.durationSec)) }}</template> · {{ fmtBytes(it.sizeBytes) }}<template v-if="it.markCount > 0"> · 标记 {{ it.markCount }} 处</template></div>
                </div>
                <span class="rec-btns">
                  <button v-if="it.markCount > 0" class="btn sm" :disabled="!!cutBusyId" :title="'这条有 ' + it.markCount + ' 处标记，按标记点切段（一个点到下一个点，最后一段到录制结束），切出的段显示在下方大框'" @click="cutRecordingRow(it)">{{ cutBusyId === it.id ? '切段中…' : '切段' }}</button>
                  <button class="btn sm danger" title="删除整条（60 秒内可撤销）" @click="deleteRecordingItem(it)">删除</button>
                </span>
              </div>
            </div>
            <div v-else-if="recordingItems.length" class="empty-state">{{ recFilter === 'audio' ? '还没有录音。点下方「开始录音」，录完会出现在这里；或点「全部」看所有。' : '还没有录屏。点右上「开始录屏」，录完会出现在这里；或点「全部」看所有。' }}</div>
            <div v-else class="empty-state">还没有录音 / 录屏。点右上「开始录屏」，或下方「开始录音」，录完会出现在这里。</div>
          </section>

          <!-- 切出的段：点按标记切段后每段列在这里，单段播放/转写/备注/保存/打包/删除 -->
          <section v-if="visibleCutGroups.length" class="card cut-segments">
            <div class="card-head">
              <h2>切出的段</h2>
              <span class="count">{{ visibleCutGroups.reduce((n, g) => n + g.segments.length, 0) }} 段</span>
              <span class="card-meta">勾选后批量操作，备注跟着段存</span>
            </div>
            <div class="cut-batch-bar">
              <span>已选 {{ segChecked.length }} 段</span>
              <button class="btn sm" @click="segChecked = visibleCutGroups.flatMap(g => g.segments.map(seg => seg.mediaPath))">全选</button>
              <button class="btn sm" :disabled="!segChecked.length" @click="segChecked = []">取消勾选</button>
              <span class="spacer"></span>
              <button class="btn sm" :disabled="!segChecked.length" title="复制勾选段文件，去别处 Ctrl+V" @click="copyCheckedSegFiles">复制文件</button>
              <button class="btn sm" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy || !segChecked.length" :title="packBusy ? packProgressText() : '把勾选的段一起打包给 AI（带备注和转写）'" @click="packCheckedSegs"><span>{{ packBusy ? packBtnText() : '打包给 AI' }}</span></button>
              <button class="btn sm danger" :disabled="!segChecked.length" title="删除勾选段（60 秒内可撤销）" @click="deleteCheckedSegs">删除</button>
            </div>
            <div v-if="segPlayingPath" class="rec-player-wrap">
              <video ref="segPlayerRef" class="rec-player" controls playsinline @ended="stopSegPlayback" @error="stopSegPlayback"></video>
            </div>
            <div v-for="g in visibleCutGroups" :key="g.dir" class="cut-group">
              <div class="cut-group-head">
                <span class="rec-kind" :class="g.kind">{{ g.kind === 'audio' ? '录音' : '录屏' }}</span>
                <b>{{ g.sourceName }}</b>
                <span class="rec-meta">{{ g.segments.length }} 段</span>
                <span class="spacer"></span>
                <button class="btn sm" title="打开切段文件所在文件夹（含重点合集）" @click="openFolder(g.outputDir)">打开切段文件夹</button>
              </div>
              <div class="cut-grid">
                <article v-for="seg in g.segments" :key="seg.mediaPath" class="cut-card" :class="{ playing: segPlayingPath === seg.mediaPath, checked: segChecked.includes(seg.mediaPath) }">
                  <div class="cut-card-head">
                    <b>第 {{ seg.index }} 段</b>
                    <span class="rec-meta">{{ fmtElapsed(Math.round(seg.startSec)) }} – {{ fmtElapsed(Math.round(seg.endSec)) }} · 共 {{ Math.max(1, Math.round(seg.endSec - seg.startSec)) }} 秒</span>
                    <span class="spacer"></span>
                    <input type="checkbox" class="cut-check" :checked="segChecked.includes(seg.mediaPath)" :aria-label="'勾选第 ' + seg.index + ' 段'" @change="toggleSegCheck(seg.mediaPath, ($event.target as HTMLInputElement).checked)" />
                  </div>
                  <input v-model="seg.name" class="cut-name" :placeholder="'给这一整段起个名字（可不填）'" @change="saveCutSegmentNote(g, seg, true)" />
                  <textarea v-model="seg.desc" class="cut-desc" rows="2" placeholder="这一整段的简介（可不填）" @change="saveCutSegmentNote(g, seg, true)"></textarea>
                  <div class="cut-text">{{ seg.transcript || seg.text || '（这一段还没转文字，点「转文字」）' }}</div>
                  <div class="cut-btns">
                    <button class="btn sm p" @click="playCutSegment(seg)">{{ segPlayingPath === seg.mediaPath ? '停止' : '播放这一段' }}</button>
                    <button class="btn sm" :disabled="!!segBusyPath" @click="transcribeCutSegment(g, seg)">{{ segBusyPath === seg.mediaPath ? '转写中…' : '转文字' }}</button>
                    <button class="btn sm" @click="saveCutSegmentNote(g, seg)">保存备注</button>
                    <button class="btn sm" @click="openFolder(seg.mediaPath)">定位</button>
                  </div>
                </article>
              </div>
            </div>
          </section>

          <div class="voice-grid">
            <div class="stack">
              <!-- 呼吸环：麦克风录音转写 -->
              <section class="card">
                <div class="card-head">
                  <h2>录音/录像转文字</h2>
                  <span class="card-meta">{{ asrEngine === 'cloud' ? '腾讯云 ASR' : asrEngine === 'openai' ? '通用接口' : '本地 whisper' }}</span>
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
                  <p class="voice-meta">{{ recMessage || '点「开始录音」，停止后自动转文字。' }}</p>
                </div>
                <div v-if="asrEngine === 'cloud'" class="env-line ok">
                  文字转写引擎：腾讯云 ASR{{ asrHasKey ? '（密钥已保存）' : '（未保存密钥）' }}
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
                  <span class="card-meta">视频 + 声音（按顶部麦克风/系统声音开关）</span>
                  <span class="spacer"></span>
                  <span v-if="recVideoState === 'recording'" class="chip warn">录制中 {{ fmtElapsed(recVideoElapsed) }}</span>
                </div>
                <p v-if="!recVideoResult" class="field-note" style="margin-bottom:0">{{ recVideoMsg || '点右上「开始录屏」，停止后在这里转写/导出。' }}</p>
                <p v-if="recVideoState === 'recording'" class="field-note" style="margin-top:8px;margin-bottom:0">打标记：按 {{ actionHotkeyText('recordMark') }} 记一个标记点，讲几段打几个（或托盘右键）。</p>
                <div v-if="recVideoResult" class="rv-info">
                  <div class="rv-main" :title="recVideoResult.savedPath || recVideoResult.videoPath"><b>已保存</b> · {{ recVideoResult.durationSec.toFixed(1) }}秒 · {{ fmtBytes(recVideoResult.videoBytes) }} · {{ (recVideoResult.savedPath || recVideoResult.videoPath).split(/[\\/]/).pop() }}</div>
                  <div class="rv-btns">
                    <button class="btn sm" @click="openFolder(recVideoResult.savedPath || recVideoResult.videoPath)">打开目录</button>
                    <button class="btn sm" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy" :title="packBusy ? packProgressText() : '把录屏原视频+转写稿+关键帧拼图上传生成直链，复制提示文本发给 AI'" @click="packRecordingForAi"><span>{{ packBusy ? packBtnText() : 'AI 链接包' }}</span></button>
                    <button v-if="packBusy && packProgress" class="btn sm danger" @click="cancelAiLink">取消上传</button>
                  </div>
                  <details class="rv-details">
                    <summary>详情</summary>
                    <div><b>视频</b>　{{ recVideoResult.savedPath || recVideoResult.videoPath }}</div>
                    <div><b>系统声轨</b>　{{ recVideoResult.systemAudioPath || '未产出' }}</div>
                    <div><b>麦克风轨</b>　{{ recVideoResult.micPath || '未产出' }}</div>
                    <div class="op">{{ recVideoResult.message }}</div>
                  </details>
                </div>

                <div v-if="sessionDir" class="sess">
                  <div class="sess-bar">
                    <span class="chip">标记 {{ sessionMarks.length }} 处</span>
                    <button class="btn sm" :disabled="!!sessionBusy" @click="loadSessionMarks()">刷新标记</button>
                    <button class="btn sm p" :disabled="!!sessionBusy" @click="transcribeSessionNotes">{{ sessionBusy === 'asr' ? '转写中…' : '分段转写' }}</button>
                    <label class="sess-chk"><input v-model="exportWithVideo" type="checkbox" /> 附 video.mp4</label>
                    <button class="btn sm" :disabled="!!sessionBusy" @click="exportNotesNow">{{ sessionBusy === 'export' ? '导出中…' : '导出说明' }}</button>
                    <button v-if="recVideoResult && sessionMarks.length" class="btn sm" :disabled="!!cutBusyId" title="按标记点切段（一个点到下一个点，最后一段到录制结束），切出每段视频+文字+重点合集" @click="cutMarkSegments({ id: recVideoResult.id, dir: sessionDir, path: recVideoResult.videoPath, kind: 'video' })">{{ cutBusyId ? '切段中…' : '按标记切段' }}</button>
                  </div>
                  <div v-if="sessionMsg" class="sess-msg">{{ sessionMsg }}</div>
                  <div v-if="sessionAsr && sessionAsr.intro" class="sess-intro"><b>开场：</b>{{ sessionAsr.intro }}</div>
                  <div v-if="sessionMarks.length === 0" class="ls-empty" style="margin-top:8px">还没有标记：录制中{{ actionHotkeyBound('recordMark') ? '按 ' + actionHotkeyText('recordMark') : '用托盘右键' }}打标记点，讲几段打几个；不打标记也能直接点「分段转写」。</div>
                  <div v-for="m in sessionMarks" :key="m.id" class="mk-row">
                    <img v-if="markThumbs[m.id]" :src="markThumbs[m.id]" class="mk-thumb" alt="标记缩略图" />
                    <div class="mk-main">
                      <div class="mk-head">
                        <span class="mk-no">#{{ m.index }}</span>
                        <span class="mk-time">{{ m.segment && m.endSec != null ? fmtMarkTime(m.timeSec) + ' – ' + fmtMarkTime(m.endSec) + '（旧段标记，共 ' + Math.round(m.endSec - m.timeSec) + ' 秒）' : fmtMarkTime(m.timeSec) }}</span>
                        <span v-if="m.region" class="mk-tag">框选 {{ m.region[2] }}×{{ m.region[3] }}</span>
                        <span class="mk-btns">
                          <button class="btn sm" :disabled="!!sessionBusy" @click="startEditMark(m)">改文字</button>
                          <button class="btn sm danger" :disabled="!!sessionBusy || m.index <= 1" :title="m.index <= 1 ? '第一条没有上一条可合并' : '把本标记文字并入上一条，并删除本标记截图'" @click="mergeMark(m.id)">并入上一条</button>
                          <button class="btn sm danger" :disabled="!!sessionBusy" @click="removeMark(m.id)">删除</button>
                        </span>
                      </div>
                      <div v-if="editingMarkId === m.id" class="mk-edit">
                        <textarea ref="markTextareaRef" v-model="editingMarkText" rows="2" placeholder="这一段的讲解文字（可留空，也可点麦克风语音转写）" @click="markCursorPos = ($event.target as HTMLTextAreaElement).selectionStart" @keyup="markCursorPos = ($event.target as HTMLTextAreaElement).selectionStart"></textarea>
                        <button class="btn sm" :disabled="textVoiceState === 'transcribing'" :title="'语音转写插入光标处（引擎在设置「文字转写」页选：腾讯云 ASR / 本地 whisper / 通用接口）'" @click="toggleTextVoice('mark')">{{ textVoiceState === 'recording' && voiceTarget === 'mark' ? '停止并转写（' + textVoiceElapsed + 's）' : textVoiceState === 'transcribing' && voiceTarget === 'mark' ? '转写中…' : '🎙 语音转写' }}</button>
                        <button class="btn sm p" :disabled="!!sessionBusy" @click="saveEditMark(m.id)">保存</button>
                        <button class="btn sm" @click="cancelEditMark">取消</button>
                        <div v-if="markVoiceMsg" class="mk-voice-msg">{{ markVoiceMsg }}</div>
                      </div>
                      <div v-else class="mk-text">{{ m.text || '（尚未识别到讲解文字）' }}</div>
                    </div>
                  </div>
                  <div v-if="sessionAsr && sessionMarks.length === 0 && sessionAsr.transcript" class="sess-intro">
                    <b>口述全文：</b>{{ sessionAsr.transcript }}
                  </div>
                  <div v-if="notesExport" class="sess-export">
                    <span :title="notesExport.path">已导出 · 图片 {{ notesExport.imageCount }} 张{{ notesExport.videoCopied ? ' · 含 video.mp4' : '' }}</span><br />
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
                <p class="field-note" style="margin-bottom:0">选本机视频/音频，转成文字。</p>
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
              <div v-else class="empty-state">还没有转写文字。录一段音，或选个视频转文字，结果会出现在这里。</div>
              <div class="notes-foot">
                <button class="liquid full" :disabled="!transcriptItems.length" @click="copyAllTranscripts">复制全文</button>
                <p class="foot-note">文字只保存到本机</p>
              </div>
            </aside>
          </div>
        </section>

        <!-- ========== 视图 4：历史库 ========== -->
        <section v-show="mode === 'history'" class="view" :class="{ on: mode === 'history' }" aria-label="历史库">
          <div class="page-head">
            <div>
              <h1>历史库</h1>
              <p class="page-sub">全部截图统一入库，双击可继续编辑。</p>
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
    <div v-if="modal" class="overlay-mask on" :class="{ 'text-pop-mask': modal === 'text' }" @click.self="closeModal">
      <!-- 设置：毛玻璃单层 + 分组 tab -->
      <div v-if="modal === 'set'" class="modal set-modal" role="dialog" aria-modal="true" aria-label="设置">
        <div class="modal-h">
          <h3>设置</h3>
          <span class="modal-sub">v{{ APP_VERSION }} · 改完点「保存并生效」</span>
          <button class="icon-btn modal-x" aria-label="关闭设置" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="set-search">
          <input v-model="setSearch" type="search" placeholder="搜设置：如 密钥 / 快捷键 / 存储 / 主题" aria-label="搜索设置" autocomplete="off" @input="onSetSearchInput" @keydown.enter.prevent="setSearchMatches[0] && jumpSetSearch(setSearchMatches[0])" />
          <button v-if="setSearch" class="btn sm" @click="clearSetSearch">清空</button>
        </div>
        <div v-if="setSearch.trim()" class="set-search-result" role="status">
          <template v-if="setSearchMatches.length">
            <span>找到 {{ setSearchMatches.length }} 处，点一条直达：</span>
            <button v-for="(m, i) in setSearchMatches" :key="i" class="set-search-chip" :class="{ on: setTab === m.tab }" @click="jumpSetSearch(m)">{{ m.title }}（{{ setTabName(m.tab) }}）</button>
          </template>
          <span v-else>没找到「{{ setSearch.trim() }}」，换个词试试，如：密钥、快捷键、存储、贴纸。</span>
        </div>
        <div class="set-tabs" role="tablist" aria-label="设置分组">
          <button v-for="t in SET_TABS" :key="t.id" class="seg-btn" :class="{ on: setTab === t.id }" role="tab" :aria-selected="setTab === t.id" @click="setTab = t.id; if (t.id === 'log') void loadAppLog()">{{ t.name }}</button>
        </div>
        <div class="modal-b">
          <div v-if="!appSettings" class="h-empty sm">正在读取设置…</div>

          <!-- 常规 -->
          <template v-else-if="setTab === 'general'">
            <div class="field-label">外观主题 <span class="help-q" tabindex="0" data-tip="切换立即生效并记住选择，小窗/贴图等其它窗口会一起变；不用点保存并生效。">?</span></div>
            <div class="seg" role="group" aria-label="外观主题">
              <button type="button" class="seg-btn" :class="{ on: themeMode === 'light' }" :aria-pressed="themeMode === 'light'" @click="pickThemeMode('light')">浅色</button>
              <button type="button" class="seg-btn" :class="{ on: themeMode === 'dark' }" :aria-pressed="themeMode === 'dark'" @click="pickThemeMode('dark')">深色</button>
              <button type="button" class="seg-btn" :class="{ on: themeMode === 'system' }" :aria-pressed="themeMode === 'system'" @click="pickThemeMode('system')">跟随系统</button>
            </div>
                        <div class="field-label">保存目录</div>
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
              <span title="写当前用户 Run 项，无需管理员">开机自动启动</span>
              <button class="switch" role="switch" :aria-checked="autostartOn" aria-label="开机自动启动" @click="setAutostart(!autostartOn)"><span class="switch-state">{{ autostartOn ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
            <div class="field-label">全局热键 <span class="help-q" tabindex="0" data-tip="快捷键可选，没设置点一键设置。显示的快捷键都真实注册，被占用会标红。">?</span></div>
            <div
              v-for="a in [{ action: 'overlay', label: '框选截屏', desc: '拖框选区截图' }, { action: 'delayShot', label: '延时截图', desc: '倒计时后抓屏入库' }, { action: 'directOcr', label: '框选取字', desc: '框选屏幕区域识别文字' }, { action: 'fullShot', label: '截取整屏', desc: '截当前画面进小窗' }, { action: 'recordToggle', label: '开始/停止录屏', desc: '按一次开始，再按停止' }, { action: 'longShot', label: '长截图', desc: '框选后自动滚动拼接' }, { action: 'recordMark', label: '打标记', desc: '录制中按一次记一个标记点' }, { action: 'pinClipboard', label: '贴图置顶', desc: '剪贴板图片贴到桌面' }]"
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
                <button v-if="a.action !== 'overlay' && actionHotkeyBound(a.action)" class="btn sm danger" @click="clearActionHotkey(a.action)">清除</button>
              </span>
            </div>
            <div class="env-line" :class="{ ok: hotkeyInfo.registered }">{{ hotkeyInfo.message || (hotkeyInfo.registered ? '框选截屏热键已注册' : '框选截屏热键未注册（可能被占用）') }}</div>
            <details class="help-details"><summary>详情：窗口内快捷键</summary>
            <div class="shortcut-box">
              <span class="dim-note">显示的快捷键均已真实注册；「一键设置」自动分配（整屏 Alt+S、录屏 Alt+R、长截图 Alt+L，被占用自动换），也可点「自己按」改绑。Ctrl+A 是通用「全选」，不绑截屏。</span><br />
              <b>窗口内快捷键</b>：Ctrl+Z 撤销 · Ctrl+Y / Ctrl+Shift+Z 重做 · Ctrl+C 复制 PNG 到系统剪贴板 · Ctrl+S 保存并入库 · Delete 删除选中对象 · 方向键微移选中对象（Shift 10px）· Esc 取消选中 / 回到选择工具<br />
              <span class="dim-note">平常只开小窗和托盘，主窗用完点左下「回小窗」关掉省内存；点主窗右上角关闭则主窗小窗都收、只留托盘；右键托盘选「退出」才真正退出；固定区域热键在「固定区域」页设置。</span>
            </div></details>
          </template>

          <!-- 截屏 -->
          <template v-else-if="setTab === 'capture'">
            <div class="field-label">截屏 <span class="help-q" tabindex="0" data-tip="防截屏保护开：贴图、悬浮条截屏录屏截不进去，但远程桌面看不见、会是黑框。关：远程能看见，但会被截进画面。远程用时关掉，本机用时打开，点开关立刻生效。">?</span></div>
            <div id="set-anchor-screen"><div v-if="screenProblem" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ screenProblem }}</span></div></div>
            <label class="field"><span>延时秒数（0–60，0=不延时）</span><input type="number" min="0" max="60" v-model.number="appSettings.capture.delaySec" /></label>
            <label class="field"><span>抓屏显示器</span>
              <select v-model="appSettings.capture.monitorMode">
                <option value="cursor">光标所在显示器</option>
                <option value="primary">固定主显示器</option>
              </select>
            </label>
            <div class="switch-row">
              <span title="关闭则只保存 PNG 文件">截图写入历史库与小窗</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.saveHistory" aria-label="保存历史" @click="appSettings.capture.saveHistory = !appSettings.capture.saveHistory"><span class="switch-state">{{ appSettings.capture.saveHistory ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
            <div class="switch-row">
              <span>截图白闪提示</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.flash" aria-label="截图白闪" @click="appSettings.capture.flash = !appSettings.capture.flash"><span class="switch-state">{{ appSettings.capture.flash ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
            <div class="switch-row">
              <span title="框选、整屏、延时、固定区域、长截图完成后，图片自动放进系统剪贴板，去微信/QQ/输入框直接粘贴">截屏后自动复制到剪贴板</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.autoCopy" aria-label="截屏后自动复制到剪贴板" @click="appSettings.capture.autoCopy = !appSettings.capture.autoCopy"><span class="switch-state">{{ appSettings.capture.autoCopy ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
            <div class="switch-row">
              <span>防截屏保护（点一下立刻生效）</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.contentProtection" aria-label="防截屏保护" @click="toggleContentProtection"><span class="switch-state">{{ appSettings.capture.contentProtection ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
                        <div class="switch-row">
              <span>框选时选区外暗化</span>
              <button class="switch" role="switch" :aria-checked="appSettings.capture.maskEnabled" aria-label="框选暗化" @click="appSettings.capture.maskEnabled = !appSettings.capture.maskEnabled"><span class="switch-state">{{ appSettings.capture.maskEnabled ? 'ON' : 'OFF' }}</span><i></i></button>
            </div>
            <label class="field"><span>暗化强度（0–0.9）</span>
              <span class="range-row"><input class="range" type="range" min="0" max="0.9" step="0.05" v-model.number="appSettings.capture.maskOpacity" aria-label="暗化强度" /><b>{{ (appSettings.capture.maskOpacity ?? 0).toFixed(2) }}</b></span>
            </label>
            <details class="help-details"><summary>详情</summary><p class="field-note">暗化设置已存本机；覆盖层当前沿用固定暗化样式，接入后生效。</p></details>
          </template>

          <!-- 识别与翻译 -->
          <template v-else-if="setTab === 'ocr'">
                        <div class="field-label" id="set-anchor-ocr">识别引擎 <span class="help-q" tabindex="0" data-tip="对应画布智能区识别本图/框选取字，翻译也先靠它认字。本机识别离线不联网、不用填密钥；腾讯云与自动共用文字转写页那对密钥；通用接口要填能看图的 vision 模型。">?</span></div>
            <div v-if="probeOcr.state === 'bad'" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ probeOcr.problem }}</span></div>
            <div class="seg" role="group" aria-label="识别引擎">
              <button type="button" class="seg-btn" :class="{ on: appSettings.ocr.engine === 'win' }" :aria-pressed="appSettings.ocr.engine === 'win'" @click="pickOcrEngine('win')">本机识别</button>
              <button type="button" class="seg-btn" :class="{ on: appSettings.ocr.engine === 'cloud' }" :aria-pressed="appSettings.ocr.engine === 'cloud'" @click="pickOcrEngine('cloud')">腾讯云识别</button>
              <button type="button" class="seg-btn" :class="{ on: appSettings.ocr.engine === 'auto' }" :aria-pressed="appSettings.ocr.engine === 'auto'" @click="pickOcrEngine('auto')">自动（云端优先）</button>
              <button type="button" class="seg-btn" :class="{ on: appSettings.ocr.engine === 'openai' }" :aria-pressed="appSettings.ocr.engine === 'openai'" @click="pickOcrEngine('openai')">通用接口（OpenAI 兼容）</button>
            </div>
            <div v-if="appSettings.ocr.engine === 'win'" id="set-engine-ocr-win" class="engine-panel">
              <div class="field-label">本机识别</div>
            </div>
            <div v-else-if="appSettings.ocr.engine === 'openai'" id="set-engine-ocr-openai" class="engine-panel">
              <div class="field-label">选厂家 <span class="help-q" tabindex="0" data-tip="识别要填能看图的 vision 模型（如 deepseek-flash、qwen3-vl-flash、glm-4.6v-flash），纯文字模型识别不了。选你用的厂家，自动填它的地址和模型名（可改），不动已填密钥；也可以整段粘贴地址/Key/模型自动填入。图片发到该接口识别，Key 只存本机。本机 Ollama/LM Studio 可不填 Key。地址、Key 和模型三处通用时点下面同步按钮填一次（错型模型不会硬塞）。">?</span></div>
              <div class="provider-row"><button v-for="prov in OPENAI_PROVIDERS" :key="prov.name" type="button" class="provider-chip" :class="{ on: currentProvider('ocr')?.name === prov.name }" @click="pickProvider('ocr', prov.name)">{{ prov.name }}</button></div>
              <div v-if="currentProvider('ocr')?.links.length" class="row-btns provider-links"><button v-for="l in currentProvider('ocr')!.links" :key="l[0]" type="button" class="btn sm provider-link" @click="openExternal(l[1])">{{ l[0] }} ↗</button></div>
              
              <label class="field"><span>一键粘贴填入（地址 / Key / 模型整段）</span><textarea class="input" v-model="openaiPasteText.ocr" rows="3" autocomplete="off" spellcheck="false" placeholder="base_url: https://api.example.com/v1&#10;API Key: sk-...&#10;模型: 模型名"></textarea></label>
              <div class="row-btns"><button class="btn sm" @click="parseOpenaiPaste('ocr')">解析并填入</button></div>
              <div v-if="openaiPasteMsg.ocr" class="env-line">{{ openaiPasteMsg.ocr }}</div>
              <label class="field"><span>接口地址 base_url（如 https://api.example.com/v1）</span><input v-model="appSettings.ocrOpenai.baseUrl" placeholder="https://api.example.com/v1" autocomplete="off" spellcheck="false" /></label>
              <label class="field"><span>API Key（本机模型可留空）</span><input v-model="appSettings.ocrOpenai.apiKey" type="password" autocomplete="off" placeholder="sk-..." /></label>
              <label class="field"><span>模型名（要能看图的 vision 模型）</span><input v-model="appSettings.ocrOpenai.model" placeholder="模型名" autocomplete="off" spellcheck="false" /></label>
              <p class="field-note model-hint">示例点一下填入：<button type="button" class="model-chip" @click="appSettings.ocrOpenai.model = 'deepseek-flash'">deepseek-flash</button><button type="button" class="model-chip" @click="appSettings.ocrOpenai.model = 'qwen3-vl-flash'">qwen3-vl-flash</button><button type="button" class="model-chip" @click="appSettings.ocrOpenai.model = 'glm-4.6v-flash'">glm-4.6v-flash</button></p>
              <div class="row-btns"><button class="btn sm" :disabled="openaiTestBusy === 'ocr'" @click="testOpenaiCompat('ocr')">{{ openaiTestBusy === 'ocr' ? '测试中…' : '测试连接' }}</button><button class="btn sm" title="把这处的接口地址、Key 和模型复制到另外两处，错型模型不会硬塞" @click="syncOpenaiCreds('ocr')">地址、Key 和模型同步到另外两处</button></div>
              <div v-if="openaiTestMsg.ocr" class="env-line" :class="{ ok: openaiTestMsg.ocr.startsWith('✓'), bad: openaiTestMsg.ocr.startsWith('测试失败') }">{{ openaiTestMsg.ocr }}<details v-if="openaiTestRaw.ocr" class="help-details"><summary>原始报错</summary><span class="dim">{{ openaiTestRaw.ocr }}</span></details></div>
            </div>
            <div v-else :id="'set-engine-ocr-' + appSettings.ocr.engine" class="engine-panel">
            <p class="field-note">{{ appSettings.ocr.engine === 'auto' ? '自动（云端优先）：先用腾讯云识别，失败自动回退本机识别并注明原因；本机先认但效果差（如表格拆碎、错字多）且填了腾讯云密钥时，也会自动切腾讯云复认。' : '腾讯云识别失败会自动回退本机识别。' }}{{ hasTencentKey ? '密钥已填，与文字转写共用，不用再填。' : '密钥还没填：识别、文字转写共用同一对，在「文字转写」页填一次即可。' }}</p>
            <div class="ai-steps" id="set-steps-ocr" :class="{ 'perm-alert': permAlert.ocr }">
              <div class="ai-steps-title">腾讯云识别没开通或没权限时，照这三步开</div>
              <ol class="ai-steps-list">
                <li>开通文字识别：点「打开文字识别控制台」，登录后开通文字识别（通用印刷体）。 <button class="btn sm" @click="openExternal(EXT_LINKS.ocr)">打开文字识别控制台开通 ↗</button></li>
                <li>给子账号加识别权限：点「打开访问管理」，点你的子账号 → 权限 → 关联策略 → 搜 <b>QcloudOCRFullAccess</b>（或文字识别相关策略）勾上确定；只读权限不够，要能调用识别。 <button class="btn sm" @click="openExternal(EXT_LINKS.cam)">打开访问管理 ↗</button></li>
                <li>回来点「测试腾讯云识别」，通了再点右下角「保存并生效」。</li>
              </ol>
              <div class="row-btns">
                <button v-if="!hasTencentKey" class="btn sm" @click="setTab = 'voice'; asrEngine = 'cloud'">去「文字转写」页填密钥</button>
                <button class="btn sm" :disabled="!!apiTestBusy" title="发一张小测试图真测腾讯云识别（密钥与文字转写共用）" @click="testApiSample('tencent-ocr')">{{ apiTestBusy === 'tencent-ocr' ? '测试中…' : '测试腾讯云识别' }}</button>
              </div>
              <div v-if="apiTestMsg['tencent-ocr']" class="env-line" :class="{ ok: apiTestOk['tencent-ocr'], bad: apiTestOk['tencent-ocr'] === false }">{{ apiTestMsg['tencent-ocr'] }}<details v-if="apiTestRaw['tencent-ocr']" class="help-details"><summary>原始报错</summary><span class="dim">{{ apiTestRaw['tencent-ocr'] }}</span></details></div>
            </div>
            </div>
            <label class="field"><span>识别语言（如 zh-Hans）</span><input v-model="appSettings.ocr.lang" placeholder="zh-Hans" /></label>
            <div class="field-label" id="set-anchor-translate">翻译引擎 <span class="help-q" tabindex="0" data-tip="免费翻译不用填任何东西；通用接口填文字模型即可，先由识别把图上的字认出来，再交给翻译模型译。">?</span></div>
            <div v-if="probeTr.state === 'bad'" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ probeTr.problem }}</span></div>
            <div class="seg" role="group" aria-label="翻译引擎">
              <button type="button" class="seg-btn" :class="{ on: appSettings.translate.engine === 'mymemory' }" :aria-pressed="appSettings.translate.engine === 'mymemory'" @click="pickTranslateEngine('mymemory')">免费翻译（默认）</button>
              <button type="button" class="seg-btn" :class="{ on: appSettings.translate.engine === 'openai' }" :aria-pressed="appSettings.translate.engine === 'openai'" @click="pickTranslateEngine('openai')">通用接口（OpenAI 兼容）</button>
            </div>
            <div v-if="appSettings.translate.engine === 'openai'" id="set-engine-tr-openai" class="engine-panel">
              <div class="field-label">选厂家 <span class="help-q" tabindex="0" data-tip="翻译填文字模型即可（如 deepseek-flash、qwen-mt-flash、glm-4.7-flash）。选你用的厂家，自动填它的地址和模型名（可改），不动已填密钥；也可以整段粘贴地址/Key/模型自动填入。文本发到该接口翻译，Key 只存本机。本机模型可不填 Key。地址、Key 和模型三处通用时点下面同步按钮填一次（错型模型不会硬塞）。">?</span></div>
              <div class="provider-row"><button v-for="prov in OPENAI_PROVIDERS" :key="prov.name" type="button" class="provider-chip" :class="{ on: currentProvider('translate')?.name === prov.name }" @click="pickProvider('translate', prov.name)">{{ prov.name }}</button></div>
              <div v-if="currentProvider('translate')?.links.length" class="row-btns provider-links"><button v-for="l in currentProvider('translate')!.links" :key="l[0]" type="button" class="btn sm provider-link" @click="openExternal(l[1])">{{ l[0] }} ↗</button></div>
              
              <label class="field"><span>一键粘贴填入（地址 / Key / 模型整段）</span><textarea class="input" v-model="openaiPasteText.translate" rows="3" autocomplete="off" spellcheck="false" placeholder="base_url: https://api.example.com/v1&#10;API Key: sk-...&#10;模型: 模型名"></textarea></label>
              <div class="row-btns"><button class="btn sm" @click="parseOpenaiPaste('translate')">解析并填入</button></div>
              <div v-if="openaiPasteMsg.translate" class="env-line">{{ openaiPasteMsg.translate }}</div>
              <label class="field"><span>接口地址 base_url（如 https://api.example.com/v1）</span><input v-model="appSettings.translateOpenai.baseUrl" placeholder="https://api.example.com/v1" autocomplete="off" spellcheck="false" /></label>
              <label class="field"><span>API Key（本机模型可留空）</span><input v-model="appSettings.translateOpenai.apiKey" type="password" autocomplete="off" placeholder="sk-..." /></label>
              <label class="field"><span>模型名（文字模型即可）</span><input v-model="appSettings.translateOpenai.model" placeholder="模型名" autocomplete="off" spellcheck="false" /></label>
              <p class="field-note model-hint">示例点一下填入：<button type="button" class="model-chip" @click="appSettings.translateOpenai.model = 'deepseek-flash'">deepseek-flash</button><button type="button" class="model-chip" @click="appSettings.translateOpenai.model = 'qwen-mt-flash'">qwen-mt-flash</button><button type="button" class="model-chip" @click="appSettings.translateOpenai.model = 'glm-4.7-flash'">glm-4.7-flash</button></p>
              <div class="row-btns"><button class="btn sm" :disabled="openaiTestBusy === 'translate'" @click="testOpenaiCompat('translate')">{{ openaiTestBusy === 'translate' ? '测试中…' : '测试连接' }}</button><button class="btn sm" title="把这处的接口地址、Key 和模型复制到另外两处，错型模型不会硬塞" @click="syncOpenaiCreds('translate')">地址、Key 和模型同步到另外两处</button></div>
              <div v-if="openaiTestMsg.translate" class="env-line" :class="{ ok: openaiTestMsg.translate.startsWith('✓'), bad: openaiTestMsg.translate.startsWith('测试失败') }">{{ openaiTestMsg.translate }}<details v-if="openaiTestRaw.translate" class="help-details"><summary>原始报错</summary><span class="dim">{{ openaiTestRaw.translate }}</span></details></div>
            </div>
            <div v-else id="set-engine-tr-mymemory" class="engine-panel">
              <div class="field-label">免费翻译（MyMemory，默认） <span class="help-q" tabindex="0" data-tip="不用开通、不用填密钥，文本会发到 MyMemory 翻译。免费额度有限，连着翻容易被限流（等一会儿再试）。">?</span></div>
              <div class="row-btns">
                <button class="btn sm" :disabled="!!apiTestBusy" title="发 Hello 真测免费翻译接口" @click="testApiSample('mymemory')">{{ apiTestBusy === 'mymemory' ? '测试中…' : '测试免费翻译' }}</button>
              </div>
              <div v-if="apiTestMsg['mymemory']" class="env-line" :class="{ ok: apiTestOk['mymemory'], bad: apiTestOk['mymemory'] === false }">{{ apiTestMsg['mymemory'] }}</div>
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

          <!-- 文字转写 -->
          <template v-else-if="setTab === 'voice'">
            <div id="set-anchor-audio"><div v-if="audioProblem" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ audioProblem }}</span></div></div>
            <div class="field-label" id="set-anchor-asr">文字转写引擎 <span class="help-q" tabindex="0" data-tip="对应左侧录音/录像转文字，录屏不需要。本地 whisper 离线；腾讯云 ASR 与识别共用同一对子账号密钥、只填一次，不要填主账号密钥；通用接口要填语音模型。">?</span></div>
            <div v-if="probeAsr.state === 'bad'" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ probeAsr.problem }}</span></div>
            <div class="seg" role="group" aria-label="文字转写引擎">
              <button class="seg-btn" :class="{ on: asrEngine === 'local' }" :aria-pressed="asrEngine === 'local'" @click="asrEngine = 'local'">本地 whisper.cpp</button>
              <button class="seg-btn" :class="{ on: asrEngine === 'cloud' }" :aria-pressed="asrEngine === 'cloud'" @click="asrEngine = 'cloud'">腾讯云 ASR</button>
              <button type="button" class="seg-btn" :class="{ on: asrEngine === 'openai' }" :aria-pressed="asrEngine === 'openai'" @click="asrEngine = 'openai'">通用接口（OpenAI 兼容）</button>
            </div>
            
            <template v-if="asrEngine === 'cloud'">
                            <div class="ai-steps" id="set-steps-asr" :class="{ 'perm-alert': permAlert.asr }">
                <div class="ai-steps-title">语音识别没开通或没权限时，照这三步开</div>
                <ol class="ai-steps-list">
                  <li>开通语音识别：点「打开 ASR 控制台」，登录后开通语音识别（一句话识别）。 <button class="btn sm" @click="openExternal(EXT_LINKS.asr)">打开 ASR 控制台开通 ↗</button></li>
                  <li>给子账号加转写权限：点「打开访问管理」，点你的子账号 → 权限 → 关联策略 → 搜 <b>QcloudASRFullAccess</b>（或语音识别相关策略）勾上确定；只读权限不够，要能调用识别。 <button class="btn sm" @click="openExternal(EXT_LINKS.cam)">打开访问管理 ↗</button></li>
                  <li>回来在下面填子账号密钥（识别、文字转写共用同一对，只填一次），点「测试腾讯云 ASR」，通了再点右下角「保存并生效」。</li>
                </ol>
                <div class="row-btns">
                  <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
                  <button class="btn sm" @click="openExternal(EXT_LINKS.camUser)">打开子账号管理 ↗</button>
                </div>
                              </div>
              <label class="field"><span>一键粘贴填入（含 SecretId / SecretKey 的整段）</span><textarea class="input" v-model="asrPasteText" rows="3" autocomplete="off" spellcheck="false" placeholder="SecretId: AKIDxxxx&#10;SecretKey: xxxx"></textarea></label>
              <div class="row-btns"><button class="btn sm" @click="parseAsrPaste">解析并填入</button></div>
              <div v-if="asrPasteMsg" class="env-line">{{ asrPasteMsg }}</div>
              <label class="field"><span>腾讯云 SecretId</span><input v-model="asrSecretId" type="password" autocomplete="off" placeholder="AKID..." /></label>
              <label class="field"><span>腾讯云 SecretKey（留空不改{{ asrHasKey ? '，已保存' : '，未保存' }}）</span><input v-model="asrSecretKey" type="password" placeholder="留空则不修改" /></label>
              <label class="field"><span>地域 Region（可留空）</span><input v-model="asrRegion" placeholder="ap-guangzhou" /></label>
              <div class="row-btns"><button class="btn sm" :disabled="!!apiTestBusy" title="发 1 秒测试音频真测腾讯云 ASR（用上面填的密钥，不必先保存）" @click="testApiSample('tencent-asr')">{{ apiTestBusy === 'tencent-asr' ? '测试中…' : '测试腾讯云 ASR' }}</button></div>
              <div v-if="apiTestMsg['tencent-asr']" class="env-line" :class="{ ok: apiTestOk['tencent-asr'], bad: apiTestOk['tencent-asr'] === false }">{{ apiTestMsg['tencent-asr'] }}<details v-if="apiTestRaw['tencent-asr']" class="help-details"><summary>原始报错</summary><span class="dim">{{ apiTestRaw['tencent-asr'] }}</span></details></div>
            </template>

            <template v-else-if="asrEngine === 'openai'">
              <div class="field-label">选厂家 <span class="help-q" tabindex="0" data-tip="转写要填语音模型（如 gpt-transcribe、glm-asr-2512），聊天模型听不了录音。选你用的厂家，自动填它的地址和模型名（可改），不动已填密钥；也可以整段粘贴地址/Key/模型自动填入。音频上传到该接口，Key 只存本机、不回显。地址、Key 和模型三处通用时点下面同步按钮填一次（错型模型不会硬塞）。">?</span></div>
              <div class="provider-row"><button v-for="prov in OPENAI_PROVIDERS" :key="prov.name" type="button" class="provider-chip" :class="{ on: currentProvider('asr')?.name === prov.name }" @click="pickProvider('asr', prov.name)">{{ prov.name }}</button></div>
              <div v-if="currentProvider('asr')?.links.length" class="row-btns provider-links"><button v-for="l in currentProvider('asr')!.links" :key="l[0]" type="button" class="btn sm provider-link" @click="openExternal(l[1])">{{ l[0] }} ↗</button></div>
              
              <label class="field"><span>一键粘贴填入（地址 / Key / 模型整段）</span><textarea class="input" v-model="openaiPasteText.asr" rows="3" autocomplete="off" spellcheck="false" placeholder="base_url: https://api.example.com/v1&#10;API Key: sk-...&#10;模型: 模型名"></textarea></label>
              <div class="row-btns"><button class="btn sm" @click="parseOpenaiPaste('asr')">解析并填入</button></div>
              <div v-if="openaiPasteMsg.asr" class="env-line">{{ openaiPasteMsg.asr }}</div>
              <label class="field"><span>接口地址 base_url（如 https://api.example.com/v1）</span><input v-model="asrOpenaiBaseUrl" placeholder="https://api.example.com/v1" autocomplete="off" spellcheck="false" /></label>
              <label class="field"><span>API Key（留空不改{{ asrHasOpenaiKey ? '，已保存' : '，未保存' }}）</span><input v-model="asrOpenaiApiKey" type="password" autocomplete="off" placeholder="sk-...（留空不修改）" /></label>
              <label class="field"><span>模型名（要语音模型，如 gpt-transcribe）</span><input v-model="asrOpenaiModel" placeholder="gpt-transcribe" autocomplete="off" spellcheck="false" /></label>
              <p class="field-note model-hint">示例点一下填入：<button type="button" class="model-chip" @click="asrOpenaiModel = 'gpt-transcribe'">gpt-transcribe</button><button type="button" class="model-chip" @click="asrOpenaiModel = 'glm-asr-2512'">glm-asr-2512</button></p>
              <div class="row-btns"><button class="btn sm" :disabled="openaiTestBusy === 'asr'" @click="testOpenaiCompat('asr')">{{ openaiTestBusy === 'asr' ? '测试中…' : '测试连接' }}</button><button class="btn sm" title="把这处的接口地址、Key 和模型复制到另外两处，错型模型不会硬塞" @click="syncOpenaiCreds('asr')">地址、Key 和模型同步到另外两处</button></div>
              <div v-if="openaiTestMsg.asr" class="env-line" :class="{ ok: openaiTestMsg.asr.startsWith('✓'), bad: openaiTestMsg.asr.startsWith('测试失败') }">{{ openaiTestMsg.asr }}<details v-if="openaiTestRaw.asr" class="help-details"><summary>原始报错</summary><span class="dim">{{ openaiTestRaw.asr }}</span></details></div>
            </template>

            <template v-else>
              <div class="field-label">本地 whisper.cpp <span class="help-q" tabindex="0" data-tip="本地离线转写，不联网、不上传录音；不填也能录屏。配置步骤看下面详情。">?</span></div>
              <details class="help-details"><summary>详情：whisper 配置步骤</summary><div class="whisper-help">
                <b>whisper 是什么？需要装吗？（仅「本地 whisper.cpp」引擎需要）</b><br />
                · 只有「录音/录像转文字 / 分段转写」（语音自动变文字）需要它；<b>录屏、打标记、导出《录屏说明》都不需要 whisper</b>，不填也能用。<br />
                · 它是开源的本地语音识别程序（whisper.cpp），在本机离线跑，不联网、不上传录音。<br />
                <b>3 步配置：</b><br />
                1) 点下面「打开 whisper.cpp 下载页」，下载 <code>whisper-blas-bin-x64.zip</code> 解压，找到 <code>whisper-cli.exe</code>，把它的完整路径填到下面第一行；<br />
                2) 点「下载中文模型 ggml-base.bin」（约 142MB），把文件完整路径填到下面第二行（放哪个文件夹都行）；<br />
                3) 点「自动查找常见位置」或「检测 whisper 环境」确认变成“已就位”。<br />
                <span class="dim">不想手动找路径？把 <code>whisper-cli.exe</code> 和 <code>ggml-base.bin</code> 放到本软件 exe 同目录（或同目录的 <code>models</code> 子文件夹）里，点「自动查找常见位置」会自动填入。</span>
              </div></details>
              <div class="row-btns">
                <button class="btn sm" @click="openExternal(EXT_LINKS.whisperReleases)">打开 whisper.cpp 下载页 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.whisperModel)">下载中文模型 ggml-base.bin ↗</button>
              </div>
              <label class="field"><span>① whisper-cli.exe 路径（可留空）</span><input v-model="whisperBin" placeholder="例如 D:\whisper.cpp\build\bin\Release\whisper-cli.exe" /></label>
              <label class="field"><span>② ggml 模型路径（如 ggml-base.bin，可留空）</span><input v-model="whisperModel" placeholder="例如 D:\whisper.cpp\models\ggml-base.bin" /></label>
              <div class="env-line" :class="{ ok: whisperReady }">{{ whisperMsg || '尚未检测 whisper 环境' }}</div>
              <div class="row-btns">
                <button class="btn sm" @click="autoFindWhisper">自动查找常见位置</button>
                <button class="btn sm" @click="checkWhisper(false)">检测 whisper 环境</button>
                <button class="btn sm" :disabled="!!apiTestBusy" title="用 1 秒测试音频真跑一次本地转写" @click="testApiSample('whisper')">{{ apiTestBusy === 'whisper' ? '测试中…' : '测试 whisper 转写' }}</button>
              </div>
              <div v-if="apiTestMsg['whisper']" class="env-line" :class="{ ok: apiTestOk['whisper'], bad: apiTestOk['whisper'] === false }">{{ apiTestMsg['whisper'] }}</div>
            </template>
          </template>

          <!-- 固定区域 -->
          <template v-else-if="setTab === 'region'">
            <div class="field-label">固定区域 <span class="help-q" tabindex="0" data-tip="点用鼠标画区域拖框即可，画完点保存并生效。用于一键截取/区域录屏固定位置（如行情角标、聊天窗口），数字框可微调；主界面、小窗与托盘都会用到。">?</span></div>
            <div v-if="!appSettings.regionPresets.length" class="ls-empty">还没有固定区域。点下方「添加预设（鼠标画）」拖框画一个，保存后就能一键截取。</div>
            <div v-for="(p, i) in appSettings.regionPresets" :key="p.id || i" class="rp-card" :data-region-hover="p.id" title="右键：微调 / 删除" @mouseenter="showRegionPreview(p)" @pointerover="showRegionPreview(p)" @mouseleave="hideRegionPreview" @contextmenu="openPresetMenu($event, p)">
              <div class="rp-line">
                <input v-model="p.name" placeholder="预设名称（如：左上角行情）" aria-label="预设名称" />
                <select v-model.number="p.monitor" aria-label="显示器">
                  <option v-for="(m, mi) in monitors" :key="mi" :value="mi">显示器 {{ mi + 1 }}{{ m.isPrimary ? '（主屏）' : '' }} · {{ m.width }}×{{ m.height }}</option>
                  <option v-if="!monitors.length" :value="0">显示器 1</option>
                </select>
                <button class="btn sm p" title="在屏幕上显示原区域框，拖四边/四角微调，确认自动保存" @click="drawPreset(p, true)">微调区域</button>
                <button class="btn sm" title="隐藏主窗，在屏幕上重新拖框画出这个区域" @click="drawPreset(p)">重新画</button>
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
                <button v-if="p.hotkey" class="btn sm danger" @click="clearRegionHotkey(p)">清除热键</button>
                <span v-if="actionHotkeyInfo('region:' + p.id)?.registered" class="chip">已注册</span>
              </div>
            </div>
            <div class="row-btns">
              <button class="btn sm p" @click="drawPreset()">＋ 添加预设（鼠标画）</button>
              <button class="btn sm" @click="newPreset">＋ 添加预设（填数字）</button>
            </div>
          </template>

          <!-- AI 链接包 / 对象存储 -->
          <template v-else-if="setTab === 'ailink'">
            <div id="set-anchor-ailink"><div v-if="probeAi.state === 'bad'" class="set-problem" role="alert"><span class="set-problem-mark" aria-hidden="true">!</span><span>{{ probeAi.problem }}</span></div></div>
            <div class="field-label">AI 链接包 <span class="help-q" tabindex="0" data-tip="上传到你的对象存储生成直链发给 AI。嫌一格一格填麻烦可用下面一键粘贴填入。Endpoint 是存储地址（如 https://cos.ap-guangzhou.myqcloud.com，按桶地域改），不要填登录地址；公开访问域名一般留空。只用子账号密钥、只存本机。链接包含说明、转写、关键帧拼图与原文件直链，密钥不进链接包。">?</span></div>
            <div class="ai-steps">
              <div class="ai-steps-title">照着做，六步填好（腾讯云 COS）</div>
              <ol class="ai-steps-list">
                <li>点「打开 COS 存储桶列表」，复制完整桶名，就是类似 <b>your-bucket-1234567890</b> 这样、后面跟 10 位数字那串；没有桶就先新建：地域选离你近的（如广州）、权限选「公有读私有写」。</li>
                <li>Endpoint 填 <b>https://cos.你的地域.myqcloud.com</b>（示例广州：https://cos.ap-guangzhou.myqcloud.com，按自己桶的地域改），这不是登录地址，别填子账号登录页。 <button class="btn sm" @click="fillCosEndpoint">一键填入 Endpoint</button></li>
                <li>Region 填你桶的地域代码（示例广州是 <b>ap-guangzhou</b>，在桶列表里能看到）。</li>
                <li>Bucket 粘刚才复制的完整桶名。</li>
                <li>公开访问域名留空，什么都别填。</li>
                <li>密钥只填子账号的（点「打开子账号管理」建用户、只勾编程访问，再给桶加这个子账号可读+可写），填完点右下角「保存并生效」，再点下面「测试连接」。</li>
              </ol>
              <div class="row-btns">
                <button class="btn sm" @click="openExternal(EXT_LINKS.cos)">打开 COS 存储桶列表 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camUser)">打开子账号管理 ↗</button>
                <button class="btn sm" @click="openExternal(EXT_LINKS.camKey)">打开 API 密钥管理 ↗</button>
              </div>
                          </div>
            <label class="field"><span>一键粘贴填入（整段配置，解析后填好七项）</span><textarea class="input" v-model="aiLinkPasteText" rows="7" autocomplete="off" spellcheck="false" placeholder="Endpoint: https://cos.ap-guangzhou.myqcloud.com&#10;Region: ap-guangzhou&#10;Bucket: your-bucket-1234567890&#10;AccessKey: &#10;SecretKey: &#10;公开访问域名:&#10;过期天数: 7"></textarea></label>
            <div class="row-btns">
              <button class="btn sm" title="解析粘贴的整段文本，自动填入下面七项（不自动保存）" @click="parseAiLinkPaste">解析并填入</button>
              <button class="btn sm" title="复制一份填写模板，改成你的值再整段粘回来" @click="copyAiLinkTemplate">复制填写模板</button>
            </div>
            <div v-if="aiLinkPasteMsg" class="env-line">{{ aiLinkPasteMsg }}</div>
            <template v-if="appSettings.storage">
              <label class="field"><span>Endpoint（存储地址，不是登录地址）</span><input v-model="appSettings.storage.endpoint" placeholder="https://cos.ap-guangzhou.myqcloud.com" autocomplete="off" @input="correctEndpointIfLogin" @change="correctEndpointIfLogin" /></label>
              <div class="row-btns"><button class="btn sm" @click="fillCosEndpoint">一键填入 Endpoint</button></div>
                            <div v-if="aiLinkEndpointFixMsg" class="env-line bad" role="alert">{{ aiLinkEndpointFixMsg }}</div>
              <label class="field"><span>Region（R2 填 auto）</span><input v-model="appSettings.storage.region" placeholder="ap-guangzhou" autocomplete="off" /></label>
              <label class="field"><span>Bucket 存储桶（完整桶名，后缀 10 位）</span><input v-model="appSettings.storage.bucket" placeholder="your-bucket-1234567890" autocomplete="off" /></label>
              <label class="field"><span>AccessKey</span><input v-model="appSettings.storage.accessKey" type="password" autocomplete="off" placeholder="AKID..." /></label>
              <label class="field"><span>SecretKey</span><input v-model="appSettings.storage.secretKey" type="password" autocomplete="off" placeholder="只存本机，不外传" /></label>
              <label class="field"><span title="绑了自定义域名/CDN 再填，不要填控制台登录地址">公开访问域名（一般留空）</span><input v-model="appSettings.storage.publicBaseUrl" placeholder="留空即可" autocomplete="off" /></label>
              <label class="field"><span>链接过期天数（1–90，默认 7）</span><input type="number" min="1" max="90" v-model.number="appSettings.storage.expireDays" /></label>
            </template>
            <div class="row-btns">
              <button class="btn sm" title="先点右下角保存并生效，再测试" @click="testAiLink">测试连接</button>
              <button class="btn sm" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy" :title="packBusy ? packProgressText() : '选任意大文件（视频等）上传生成 AI 链接包'" @click="packAnyFileForAi"><span>{{ packBusy ? packBtnText() : '选大文件生成链接包' }}</span></button>
              <button v-if="packBusy && packProgress" class="btn sm danger" @click="cancelAiLink">取消上传</button>
            </div>
            <div v-if="aiLinkTestMsg" class="env-line">{{ aiLinkTestMsg }}</div>
            <div class="field-label">过期清理 <span class="help-q" tabindex="0" data-tip="过期自动删需在 COS 设一次生命周期；敏感文件不要发。程序不会自动删云端文件。">?</span></div><details class="help-details"><summary>详情：生命周期设置</summary><p class="field-note">进 COS → 你的存储桶 → 基础配置 → 生命周期 → 添加规则：前缀填 ai-pack/，过期天数与上面一致（如 7 天）后删除。程序不会自动删云端文件；链接文本会写明过期时间。存储桶需「公有读私有写」，AI 才能凭直链下载；链接带随机 ID 防猜。</p></details>
            <div class="row-btns"><button class="btn sm" @click="openExternal(EXT_LINKS.cos)">打开 COS 设生命周期 ↗</button></div>
            <div class="field-label">打包给 AI 历史 <span class="help-q" tabindex="0" data-tip="每次打包自动记一条，只存本机。链接可复制、可点开；过期后云端文件会被生命周期删掉，链接打不开。">?</span></div>
            <div v-if="!packHistory.length" class="field-note">还没有打包记录。打包一次后，这里会记下时间、内容和链接。</div>
            <div v-for="e in packHistory" :key="e.id" class="pack-hist-row">
              <div class="pack-hist-main">
                <div class="pack-hist-title">{{ e.summary }}<span v-if="e.title" class="dim"> · {{ e.title }}</span></div>
                <div class="pack-hist-meta">{{ e.createdAt }} 打包 · {{ packExpired(e) ? '已过期（' + e.expireAt + '）' : e.expireAt + ' 过期' }}</div>
              </div>
              <button class="btn sm" title="复制可粘贴给 AI 的提示文本（含链接）" @click="copyText(e.promptText, '提示文本已复制')">复制</button>
              <button class="btn sm" title="在浏览器打开说明链接" @click="openExternal(e.noteUrl)">打开</button>
              <button class="btn sm danger" title="只删这条历史记录，云端文件不动" @click="deletePackHistory(e.id)">删除</button>
            </div>
            <div v-if="packHistory.length" class="row-btns">
              <button class="btn sm" @click="loadPackHistory">刷新历史</button>
              <button class="btn sm danger" @click="clearPackHistory">清空历史</button>
            </div>
          </template>

          <!-- 日志 -->
          <template v-else-if="setTab === 'log'">
            <div class="field-label">运行日志 <span class="help-q" tabindex="0" data-tip="软件出问题时这里有记录（时间、哪一块、什么错误），不记密钥和隐私。把日志复制发出来，排查更快。">?</span></div>
            <div class="row-btns">
              <button class="btn sm" :disabled="appLogBusy" @click="loadAppLog">{{ appLogBusy ? '读取中…' : '刷新日志' }}</button>
              <button class="btn sm" @click="copyAppLog">复制全部</button>
              <button class="btn sm" @click="openAppLogDir">打开日志文件夹</button>
              <button class="btn sm danger" @click="clearAppLog">清空</button>
            </div>
            <textarea class="input" readonly rows="16" :value="appLogText || '还没有日志。'" style="font-family:Consolas,monospace;font-size:12px;white-space:pre"></textarea>
          </template>

        </div>
        <div class="modal-f">
          <span class="dim" style="margin-right:auto;font-size:12px">截屏助手 v{{ APP_VERSION }} · 构建 {{ BUILD_TIME }}</span>
          <button class="btn" @click="closeModal">关闭</button>
          <button class="liquid sm" :disabled="!appSettings" @click="saveSettings">保存并生效</button>
        </div>
      </div>

      <!-- 二维码/条形码结果 -->
      <div v-else-if="modal === 'barcodeResult'" class="modal" style="width:min(560px,100%)" role="dialog" aria-modal="true" aria-label="二维码条形码识别结果">
        <div class="modal-h">
          <h3>二维码 / 条形码</h3>
          <span class="modal-sub">{{ barcodeHits.length ? barcodeHits.length + " 个" : "本地识别" }}</span>
          <button class="icon-btn modal-x" aria-label="关闭" @click="closeModal">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <div v-if="canvasToolBusy" class="ov-loading">正在识别画布图中的码…</div>
          <template v-else>
            <div v-for="(hit, i) in barcodeHits" :key="i" class="barcode-row">
              <span class="kbd">{{ hit.format }}</span>
              <span class="barcode-text" :title="hit.text">{{ hit.text }}</span>
              <button class="btn sm" @click="copyText(hit.text, '码内容已复制')">复制</button>
              <button v-if="hit.isUrl" class="btn sm" @click="openBarcodeUrl(hit.text)">打开链接</button>
            </div>
            <p v-if="barcodeError" class="field-note">{{ barcodeError }}</p>
          </template>
        </div>
        <div class="modal-f">
          <button class="btn" @click="closeModal">关闭</button>
          <span class="spacer"></span>
          <button class="btn sm" :disabled="canvasToolBusy" @click="barcodeCanvas">重新识别</button>
        </div>
      </div>

      <!-- 打包给 AI：转写范围 -->
      <div v-else-if="modal === 'packScope' && pendingPack" class="modal" style="width:min(460px,100%)" role="dialog" aria-modal="true" aria-label="打包给 AI 转写范围">
        <div class="modal-h">
          <h3>打包给 AI</h3>
          <span class="modal-sub">转写稿带多少</span>
          <button class="icon-btn modal-x" aria-label="关闭" @click="closeModal; pendingPack = null">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <p class="field-note">{{ pendingPack.info.hasTranscript ? (pendingPack.info.hasMarks ? `有 ${pendingPack.info.markCount} 个标记，默认只带标记段，省 token；要全文选「带全部」。` : "没有标记，默认不带转写；要带选「带全部」。") : "这条还没有转写稿，只能不带转写打包。先转写再打包就能带上。" }}</p>
          <div class="seg" role="group" aria-label="转写范围" style="flex-wrap:wrap">
            <button type="button" class="seg-btn" :class="{ on: pendingPack.scope === 'none' }" @click="pendingPack.scope = 'none'">不带转写</button>
            <button type="button" class="seg-btn" :class="{ on: pendingPack.scope === 'marks' }" :disabled="!pendingPack.info.marksText.trim()" :title="pendingPack.info.marksText.trim() ? '只带每个标记段的转写' : '没有标记段转写'" @click="pendingPack.scope = 'marks'">只带标记段</button>
            <button type="button" class="seg-btn" :class="{ on: pendingPack.scope === 'full' }" :disabled="!pendingPack.info.fullText.trim()" :title="pendingPack.info.fullText.trim() ? '开场加口述全文整份带上' : '还没有转写稿'" @click="pendingPack.scope = 'full'">带全部</button>
          </div>
        </div>
        <div class="modal-f">
          <button class="btn" @click="closeModal; pendingPack = null">取消</button>
          <span class="spacer"></span>
          <button class="btn sm p" :class="{ 'pack-progress-btn': packBusy }" :style="packBusy ? packBtnStyle() : undefined" :disabled="packBusy" @click="confirmPackScope"><span>{{ packBusy ? packBtnText() : '开始打包' }}</span></button>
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
          <div v-if="exportBusy" class="md-hint">正在导出… {{ exportStage }}</div>
          <div v-else-if="exportError" class="md-err">导出失败：{{ exportError }}</div>
          <template v-else-if="exportResult">
            <div class="md-info">已写入：{{ exportResult.path }}<br />截图 {{ exportResult.imageCount }} 张在同级 shots/ 目录</div>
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
          <span class="field-note" style="margin:0 auto 0 0">拖动框选，或直接截取整屏</span>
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
      <div v-else-if="modal === 'text'" ref="textPopRef" class="modal text-pop" :style="{ ...(textPopPos ? { left: textPopPos.x + 'px', top: textPopPos.y + 'px' } : {}), width: textPopSize.w + 'px', ...(textPopSize.h ? { height: textPopSize.h + 'px' } : {}) }" role="dialog" aria-modal="true" aria-label="添加文字标注">
        <div v-for="d in ['n','s','w','e','nw','ne','sw','se']" :key="d" :class="'tp-rs tp-' + d" @pointerdown="onTextPopResizeStart($event, d)"></div>
        <div class="modal-h text-pop-h" title="按住标题栏可拖动这个小窗" @pointerdown="onTextPopDragStart">
          <span class="text-pop-grip" aria-hidden="true">⠿</span>
          <h3>{{ textModalTitle }}</h3>
          <span class="modal-sub">拖标题栏移动</span>
          <button class="icon-btn modal-x" aria-label="关闭" @click="cancelText">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>
          </button>
        </div>
        <div class="modal-b">
          <label class="field"><span>文字内容（画在刚才点击的位置）</span><input ref="textInputRef" v-model="textValue" @keydown.enter="onTextEnter" @click="rememberTextCursor" @keyup="rememberTextCursor" @compositionstart="textComposing = true" @compositionend="textComposing = false" placeholder="例如：点这里下单" /></label>
          <div class="row-btns" style="align-items:center">
            <button class="btn sm" :class="{ danger: textVoiceState === 'recording' }" :disabled="textVoiceState === 'transcribing'" :title="textVoiceState === 'recording' ? '停止录音并转写填入' : '只录麦克风，说完再点一次，转写文字填入输入框'" @click="toggleTextVoice()">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/></svg>
              {{ textVoiceState === 'recording' ? '停止并转写（' + textVoiceElapsed + 's）' : textVoiceState === 'transcribing' ? '转写中…' : '语音输入' }}
            </button>
            <span class="field-note" style="margin:0">{{ textVoiceMsg || '点麦克风说话，再点一次停止填入' }}</span>
          </div>
        </div>
        <div class="modal-f">
          <button class="btn" @click="cancelText">取消</button>
          <button class="liquid sm" @click="saveText">画到画布</button>
        </div>
      </div>
    </div>

    <div class="feedback-stack">
      <div v-for="u in undoList" :key="u.trashId" class="feedback-toast undo" :class="{ urgent: u.left <= 3 }" role="alert">
        <span class="feedback-icon" aria-hidden="true">↩</span>
        <span class="feedback-text">已删除 {{ u.count }} 项 · <b class="undo-count">{{ u.left }}</b> 秒后删除</span>
        <button class="undo-btn" @click="doUndo(u)">撤销</button>
        <button class="undo-btn undo-confirm" title="不等倒计时，立刻真删" @click="confirmDelete(u)">确认</button>
        <button class="feedback-close" title="关闭提示（文件仍保留到倒计时结束）" @click="dismissUndo(u)">×</button>
        <span class="undo-progress" :style="{ width: (u.left / u.total * 100) + '%' }"></span>
      </div>
      <div v-if="toastMsg" class="feedback-toast" :class="toastKind" :role="toastKind === 'err' ? 'alert' : 'status'" aria-live="polite">
        <span class="feedback-icon" aria-hidden="true">{{ feedbackIcon(toastKind) }}</span>
        <span class="feedback-text">{{ toastMsg }}</span>
        <button class="feedback-close" title="关闭提示" @click="dismissToast">×</button>
      </div>
    </div>
    <!-- 自由拼接画布：多选图片自由拖动/缩放/层级，导出一张拼图入库同步小窗 -->
    <div v-if="collageOpen" class="overlay-mask on" @click.self="closeCollage">
      <div class="modal collage-modal" role="dialog" aria-modal="true" aria-label="自由拼接">
        <div class="modal-h">
          <h3>自由拼接（{{ collageItems.length }} 张）</h3>
          <span class="modal-sub">拖动摆放可自由重叠覆盖 · 拖右下角或滚轮缩放 · 选中后调层级 · 拖空白平移画布</span>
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
        <div ref="collageStageRef" class="collage-stage" :class="collageBg" @pointerdown="onCollageStagePointerDown">
          <div
            class="collage-plane"
            :style="{ transform: `translate(${collagePan.x}px, ${collagePan.y}px) scale(${collageView})` }"
          >
            <div
              v-for="(it, idx) in collageItems"
              :key="it.id"
              class="collage-item"
              :class="{ sel: it.id === collageSel }"
              :style="{ left: it.x + 'px', top: it.y + 'px', width: it.w + 'px', height: collageH(it) + 'px', zIndex: idx + 1 }"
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
    <div v-if="presetMenu" class="preset-ctx-backdrop" @mousedown="presetMenu = null" @contextmenu.prevent="presetMenu = null">
      <div class="preset-ctx-menu" :style="{ left: presetMenu.x + 'px', top: presetMenu.y + 'px' }" @mousedown.stop>
        <div class="preset-ctx-title">{{ presetMenu.preset.name || '未命名区域' }}</div>
        <button @click="presetMenuAdjust">微调区域…</button>
        <button class="danger" @click="presetMenuDelete">删除</button>
      </div>
    </div>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>

<style scoped>
.canvas-text-layer { position: absolute; left: 0; top: 0; z-index: 5; }
.long-chip { cursor: pointer; border: 1px solid transparent; font: inherit; }
.long-chip:hover:not(:disabled) { border-color: #2f7d5b; }
.long-chip.off { opacity: .45; text-decoration: line-through; background: #eef1f6; color: #7a8699; }
.long-chip:disabled { cursor: default; }
.canvas-text-busy {
  position: absolute; left: 50%; top: 12px; transform: translateX(-50%);
  padding: 5px 14px; border-radius: 999px; white-space: nowrap;
  background: #0d1522; color: #e8eef8; font-size: 12px; line-height: 1.4;
  pointer-events: none; z-index: 6;
}

.cut-segments { margin-top: 14px; }
.cut-group { margin-top: 10px; }
.cut-group-head { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
.cut-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 10px; }
.cut-card { border: 1px solid var(--border, #d4dbe4); border-radius: 9px; padding: 10px; display: flex; flex-direction: column; gap: 7px; background: var(--surface, #fff); }
.cut-card.playing { border-color: #2563eb; }
.cut-card.checked { border-color: #2563eb; box-shadow: inset 0 0 0 1px #2563eb; }
.cut-check { width: 18px; height: 18px; accent-color: #2563eb; cursor: pointer; flex: none; }
.cut-batch-bar { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; padding: 8px 0; }
.cut-card-head { display: flex; align-items: baseline; gap: 8px; }
.cut-name, .cut-desc { width: 100%; box-sizing: border-box; border: 1px solid var(--border, #d4dbe4); border-radius: 7px; padding: 6px 8px; font: inherit; background: transparent; color: inherit; }
.cut-desc { resize: vertical; }
.cut-text { white-space: pre-wrap; word-break: break-word; max-height: 140px; overflow: auto; font-size: 13px; line-height: 1.55; }
.cut-btns { display: flex; flex-wrap: wrap; gap: 6px; margin-top: auto; }
</style>
