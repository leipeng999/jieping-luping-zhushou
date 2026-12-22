<script setup lang="ts">
// 浮动批次托盘（预览小窗）：快捷操作（框选/固定区域/录屏/区域长截图）、
// 图片/视频筛选、按时间倒序（最新第一）、展开/收起、整卡按住拖出文件、
// 单击预览、主窗打开编辑/定位、复制、右键删除、清空
import { ref, computed, watch, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, emitTo, emit } from "@tauri-apps/api/event";
import AppConfirm from "./AppConfirm.vue";
import { getCurrentWindow, LogicalSize, PhysicalPosition } from "@tauri-apps/api/window";

interface BatchItem {
  id: string;
  path: string;
  thumb: string;
  kind: string; // image / video
  createdAt: string;
  width: number;
  height: number;
  durationSec?: number;
}

const items = ref<BatchItem[]>([]);
const thumbs = ref<Record<string, string>>({});
const filter = ref<"image" | "video">("image");
const expanded = ref(true);
const previewId = ref<string | null>(null);
const previewSrc = ref("");
const msg = ref("");
const playing = ref(false);
const checked = ref<string[]>([]);
// 删除撤销条：60 秒倒计时，点撤销恢复；点 × 只关提示，文件仍保留到到期真删（防误点）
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
    say(r.message);
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) { say("撤销失败：" + e); }
}
function dismissUndo(u: UndoEntry) {
  // 只关提示不真删：暂存保留到 60 秒到期由后台真删，防误点 × 丢撤销机会
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
}
function toggleCheck(id: string) {
  checked.value = checked.value.includes(id)
    ? checked.value.filter((x) => x !== id)
    : [...checked.value, id];
}
// 勾选框按住下拉扫选（同主窗右侧历史预览）：起点在勾选框，扫过缩略图
// 即按起点状态连续勾/取消，松开结束。图片本体按下仍是拖出/单击预览，
// 两手势靠按下位置区分（勾选框 pointerdown stop，不触发卡片拖出）。
let checkDragSel: { value: boolean; visited: Set<string> } | null = null;
function applyCheckDragSel(id: string) {
  if (!checkDragSel || checkDragSel.visited.has(id)) return;
  checkDragSel.visited.add(id);
  const has = checked.value.includes(id);
  if (checkDragSel.value && !has) checked.value = [...checked.value, id];
  if (!checkDragSel.value && has) checked.value = checked.value.filter((x) => x !== id);
}
function onCheckPointerDown(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  pressStart = null; // 防扫选途中误触发整卡拖出
  checkDragSel = { value: !checked.value.includes(id), visited: new Set() };
  applyCheckDragSel(id);
  const up = () => {
    checkDragSel = null;
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", up);
  };
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", up);
}
function onCardPointerEnter(id: string) {
  applyCheckDragSel(id);
}
let playTimer: ReturnType<typeof setInterval> | null = null;
let msgTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenBatch: (() => void) | null = null;

const isVideo = (it: BatchItem) => it.kind === "video" || /\.(mp4|mov|mkv|webm)$/i.test(it.path);
function fmtDur(sec?: number) {
  if (!sec || sec <= 0) return "";
  const t = Math.round(sec);
  const m = Math.floor(t / 60), ss = t % 60;
  return m >= 60 ? `${Math.floor(m / 60)}:${String(m % 60).padStart(2, "0")}:${String(ss).padStart(2, "0")}` : `${m}:${String(ss).padStart(2, "0")}`;
}
function fmtTime(iso: string) {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}
const sorted = computed(() =>
  [...items.value].sort((a, b) => (b.createdAt || "").localeCompare(a.createdAt || "")),
);
const filtered = computed(() => sorted.value.filter((i) => (filter.value === "video") === isVideo(i)));
const imageCount = computed(() => sorted.value.filter((i) => !isVideo(i)).length);
const videoCount = computed(() => sorted.value.filter((i) => isVideo(i)).length);
const preview = computed<BatchItem | null>(() => filtered.value.find((i) => i.id === previewId.value) || filtered.value[0] || null);
const previewIndex = computed(() => filtered.value.findIndex((i) => i.id === preview.value?.id));

// 应用内确认（替代系统 confirm 大弹窗，尺寸贴合小窗）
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
function say(text: string, ms = 2400) {
  msg.value = text;
  if (msgTimer) { clearTimeout(msgTimer); msgTimer = null; }
  if (ms > 0) msgTimer = setTimeout(() => (msg.value = ""), ms);
}

async function loadThumbs() {
  for (const it of items.value) {
    if (thumbs.value[it.id]) continue;
    const src = it.thumb || (isVideo(it) ? "" : it.path);
    if (!src) continue;
    try {
      thumbs.value[it.id] = await invoke<string>("read_image_base64", { path: src });
    } catch { /* 忽略 */ }
  }
}

let knownIds: Set<string> | null = null;
let batchFingerprint = "";
async function refresh() {
  let list: BatchItem[];
  try {
    list = await invoke<BatchItem[]>("list_batch");
  } catch (e) {
    if (items.value.length) { items.value = []; batchFingerprint = ""; }
    say("读取批次失败：" + e);
    return;
  }
  // 防闪：3 秒轮询/事件刷新先比指纹（id+路径+时间），没变化就不换数组、
  // 不重渲染、不重读图，现有缩略图/预览原样保留
  const fp = list.map((i) => i.id + "|" + i.path + "|" + i.createdAt + "|" + (i.thumb || "") + "|" + (i.durationSec || 0)).join("\n");
  if (fp === batchFingerprint && knownIds) { void loadThumbs(); return; }
  batchFingerprint = fp;
  items.value = list;
  checked.value = checked.value.filter((id) => items.value.some((i) => i.id === id));
  // 实时同步：新截/新录的素材一进批次就切到它预览（连截时最新一张在最前）
  const fresh = knownIds ? sorted.value.filter((i) => !knownIds!.has(i.id)) : [];
  knownIds = new Set(items.value.map((i) => i.id));
  if (fresh.length) {
    const newest = fresh[0];
    filter.value = isVideo(newest) ? "video" : "image";
    previewId.value = newest.id;
  } else if (!previewId.value || !items.value.some((i) => i.id === previewId.value)) {
    previewId.value = sorted.value[0]?.id ?? null;
  }
  void loadThumbs();
}

const previewCache = new Map<string, string>();
watch(() => preview.value?.id, async (id) => {
  const it = preview.value;
  if (!it || it.id !== id) { if (!it) previewSrc.value = ""; return; }
  const srcPath = isVideo(it) ? it.thumb : it.path;
  if (!srcPath) { previewSrc.value = ""; return; }
  const cached = previewCache.get(it.id);
  if (cached) { previewSrc.value = cached; return; }
  // 不先清空旧图（防闪），新图读好再换；同一 id 不重复请求
  try {
    const url = await invoke<string>("read_image_base64", { path: srcPath });
    previewCache.set(it.id, url);
    if (preview.value?.id === it.id) previewSrc.value = url;
  } catch {
    // 文件已被移走/删除：后端 list_batch 会自愈（源文件还在就恢复副本、都不在就清理该项），
    // 这里只给人话提示并刷新，不再把 os error 原文甩给用户
    say("这项文件已不在原处，已自动清理失效项");
    void refresh();
  }
}, { immediate: true });

watch(filter, () => {
  stopPlay();
  previewId.value = filtered.value[0]?.id ?? null;
});

async function setExpanded(v: boolean) {
  expanded.value = v;
  try {
    // 展开 340×528 不变；收起只剩一张预览+标题按钮，缩到 280×216
    await getCurrentWindow().setSize(v ? new LogicalSize(340, 528) : new LogicalSize(280, 216));
  } catch { /* 窗口尺寸调整失败不阻断 */ }
}

function stopPlay() {
  playing.value = false;
  if (playTimer) { clearInterval(playTimer); playTimer = null; }
}
function togglePlay() {
  if (playing.value) { stopPlay(); return; }
  if (filtered.value.length < 2) { say("至少 2 项才能连播"); return; }
  playing.value = true;
  playTimer = setInterval(() => stepPreview(1), 2000);
}
function stepPreview(delta: number) {
  const n = filtered.value.length;
  if (!n) return;
  const cur = previewIndex.value < 0 ? 0 : previewIndex.value;
  previewId.value = filtered.value[(cur + delta + n) % n].id;
}

async function copyItem(it: BatchItem | null) {
  if (!it) return;
  if (isVideo(it)) { say("视频请用拖出或定位文件"); return; }
  try {
    const dataUrl = await invoke<string>("read_image_base64", { path: it.path });
    say(await invoke<string>("copy_image_to_clipboard", { dataUrl }));
  } catch (e) {
    say("复制失败：" + e);
  }
}

async function locateItem(it: BatchItem | null) {
  if (!it) return;
  try {
    await invoke("open_folder", { path: it.path });
  } catch (e) {
    say("打开位置失败：" + e);
  }
}

/// 主窗打开：图片载入画布编辑；视频定位文件（双击播放）
async function openInMain(it: BatchItem | null) {
  if (!it) return;
  if (isVideo(it)) {
    await locateItem(it);
    say("已定位视频文件，双击即可播放");
    return;
  }
  try {
    await emitTo("main", "tray-open-item", { path: it.path, kind: it.kind });
    await invoke("show_main_window").catch(() => {});
  } catch (e) {
    say("打开失败：" + e);
  }
}

interface TrashResult { ok: boolean; message: string; trashId: string | null; count: number; expiresInSec: number }
async function removeItem(id: string) {
  if (!(await askConfirm("删除这 1 项原文件？\n60 秒内可撤销，超时真删。"))) return;
  try {
    const r = await invoke<TrashResult>("remove_batch_item", { id });
    say(r.message);
    pushUndo(r.trashId, r.count);
    if (previewId.value === id) previewId.value = null;
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) {
    say("删除失败：" + e);
  }
}

async function removeChecked() {
  const ids = [...checked.value];
  if (!ids.length) { say("先勾选要删除的项"); return; }
  if (!(await askConfirm(`删除选中的 ${ids.length} 项原文件？\n60 秒内可撤销，超时真删。`))) return;
  try {
    const r = await invoke<TrashResult>("remove_batch_items", { ids });
    say(r.message);
    pushUndo(r.trashId, r.count);
    checked.value = [];
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) {
    say("批量删除失败：" + e);
  }
}

async function clearAll() {
  if (!items.value.length) return;
  try {
    const r = await invoke<{ ok: boolean; message: string }>("clear_batch");
    say(r.message);
    stopPlay();
    previewId.value = null;
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) {
    say("清空失败：" + e);
  }
}

// 整卡/整图拖出：按下后移动超过阈值才启动系统拖放（DoDragDrop + CF_HDROP），
// 没移动松手算单击预览——解决以前只有小「拖」角标能拖、点图片拖不动的问题
const dragBusy = ref(false);
const draggingIds = ref<string[]>([]);
let pressStart: { x: number; y: number; id: string; moved: boolean } | null = null;

async function dragOut(ids?: string[]) {
  if (dragBusy.value) return;
  if (!items.value.length) { say("批次为空，先截几张图"); return; }
  dragBusy.value = true;
  draggingIds.value = ids && ids.length ? [...ids] : items.value.map((i) => i.id);
  say("拖到资源管理器或聊天窗口后松手（Esc 取消）…", 0);
  try {
    say(await invoke<string>("drag_out_batch", { ids: ids && ids.length ? ids : null }), 6000);
  } catch (e) {
    say("拖出失败：" + e, 6000);
  } finally {
    dragBusy.value = false;
    draggingIds.value = [];
  }
}

function onCardPointerDown(e: PointerEvent, it: BatchItem) {
  if (e.button !== 0) return;
  pressStart = { x: e.clientX, y: e.clientY, id: it.id, moved: false };
}
function onCardPointerMove(e: PointerEvent) {
  if (!pressStart || pressStart.moved) return;
  if (Math.hypot(e.clientX - pressStart.x, e.clientY - pressStart.y) > 6) {
    pressStart.moved = true;
    const id = pressStart.id;
    pressStart = null;
    // 拖的是已勾选项且勾了多项：一次拖出全部勾选
    void dragOut(checked.value.includes(id) && checked.value.length > 1 ? [...checked.value] : [id]);
  }
}
function onCardPointerUp(it: BatchItem) {
  if (pressStart && !pressStart.moved && pressStart.id === it.id) {
    previewId.value = it.id;
    if (!expanded.value) void setExpanded(true);
  }
  pressStart = null;
}

async function openMain() {
  await invoke("show_main_window").catch(() => {});
}

// 标题区按住拖动小窗到任意位置。旧版用 startDragging() 后立刻 save_tray_position：
// startDragging 的 Promise 在拖动刚启动时就返回，此时存下的是拖动前旧位置，
// 下一次 show_tray（截屏后必调）又把小窗重置回旧位置，看起来就是「拖不动/弹回去」。
// 改手动拖：pointerdown 记起点与窗口物理坐标，pointermove 按位移 setPosition，
// 松手才保存；另挂 onMoved 防抖保存，任何方式移动都记住。
let headDrag: { sx: number; sy: number; wx: number; wy: number; scale: number; moved: boolean } | null = null;
let savePosTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleSaveTrayPos() {
  if (savePosTimer) clearTimeout(savePosTimer);
  savePosTimer = setTimeout(() => { void invoke("save_tray_position").catch(() => {}); }, 350);
}
async function onHeadPointerDown(e: PointerEvent) {
  if (e.button !== 0) return;
  if ((e.target as HTMLElement).closest("button")) return;
  e.preventDefault();
  const win = getCurrentWindow();
  try {
    const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor().catch(() => 1)]);
    headDrag = { sx: e.screenX, sy: e.screenY, wx: pos.x, wy: pos.y, scale: scale || 1, moved: false };
  } catch {
    headDrag = null;
    // 拿不到坐标时回退原生拖动（保存靠 onMoved 防抖，不再立刻存旧位置）
    void win.startDragging().catch(() => {});
  }
}
function onHeadPointerMove(e: PointerEvent) {
  if (!headDrag) return;
  const dx = (e.screenX - headDrag.sx) * headDrag.scale;
  const dy = (e.screenY - headDrag.sy) * headDrag.scale;
  if (!headDrag.moved && Math.hypot(dx, dy) < 3) return;
  headDrag.moved = true;
  void getCurrentWindow()
    .setPosition(new PhysicalPosition(Math.round(headDrag.wx + dx), Math.round(headDrag.wy + dy)))
    .catch(() => {});
}
function onHeadPointerUp() {
  if (headDrag?.moved) scheduleSaveTrayPos();
  headDrag = null;
}
async function hide() {
  await invoke("hide_tray").catch(() => {});
  await getCurrentWindow().hide().catch(() => {});
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") void hide();
  else if (e.key === "ArrowLeft") stepPreview(-1);
  else if (e.key === "ArrowRight") stepPreview(1);
}

// ===== 快捷操作区：框选截屏 / 截取整屏 / 固定区域 / 录屏 / 区域长截图（横·纵），两行三列 ===== 
// 全部经 tray-quick-action 事件通知主窗走现有流程；除「截取整屏」外点完隐藏小窗不挡画面，
// 「截取整屏」截当前画面原样，小窗保持显示、会出现在截图里
const recording = ref(false);
const quickMenu = ref<"" | "fixed" | "long">("");
const presets = ref<{ id: string; name: string; hotkey?: string }[]>([]);
const shortcuts = ref<Record<string, string>>({});
// 悬停只显示快捷键，不解释功能；读当前绑定，不写死
function keyTitle(action: string) {
  const k = (shortcuts.value[action] || "").trim();
  return k ? k : "未设置，去设置";
}
function fixedTitle() {
  const bound = presets.value.filter((pr) => (pr.hotkey || "").trim());
  return bound.length ? bound.map((pr) => `${pr.name || "未命名区域"} ${pr.hotkey}`).join(" · ") : "未设置，去设置";
}
let recTimer: ReturnType<typeof setInterval> | null = null;
let batchTimer: ReturnType<typeof setInterval> | null = null;
let unlistenRecStop: (() => void) | null = null;
let unlistenAssets: (() => void) | null = null;

async function refreshRecording() {
  try { recording.value = await invoke<boolean>("recording_status"); } catch { /* ignore */ }
}
async function loadPresets() {
  try {
    const st = await invoke<{ regionPresets?: { id: string; name: string; hotkey?: string }[]; shortcuts?: Record<string, string> }>("get_settings");
    presets.value = st.regionPresets || [];
    shortcuts.value = st.shortcuts || {};
  } catch { presets.value = []; }
}
// 小窗按钮归类：
// - 需主窗界面完成（fixed-manage 添加/管理固定区域）：弹主窗并直达设置→固定区域；
//   直接 invoke show_main_window（Rust unminimize+show+focus）兜底，不只靠事件，
//   主窗最小化/隐藏时也能弹出来。主窗编辑/双击/「主窗」按钮同理已走该命令。
// - 截屏/录屏类（overlay/full/fixed/fixed-rec/record/long）：隐藏小窗不打扰，截完不弹主窗。
// - 小窗内完成（收起展开/图片视频切换/连播/复制/定位/删除/批量删/清空/拖出/撤销）：不弹主窗。
// 多选拼接：勾选的图片送主窗自由拼接画布（需主窗界面，弹主窗）
const checkedImages = computed(() => items.value.filter((i) => checked.value.includes(i.id) && !isVideo(i)));
async function openCollage() {
  const paths = checkedImages.value.map((i) => i.path);
  if (paths.length < 2) { say("先勾选至少 2 张图片再拼接"); return; }
  try {
    await emitTo("main", "tray-collage", { paths });
    await invoke("show_main_window").catch(() => {});
    await hide();
  } catch (e) { say("打开拼接失败：" + e); }
}
async function quick(action: string, extra: Record<string, string> = {}) {
  quickMenu.value = "";
  try {
    await emitTo("main", "tray-quick-action", { action, ...extra });
  } catch (e) {
    say("操作失败：" + e);
    return;
  }
  if (action === "fixed-manage") {
    await invoke("show_main_window").catch(() => {});
    await hide();
    return;
  }
  if (action !== "full") await hide();
}

let unlistenMoved: (() => void) | null = null;
onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  window.addEventListener("pointermove", onCardPointerMove);
  window.addEventListener("pointermove", onHeadPointerMove);
  window.addEventListener("pointerup", onHeadPointerUp);
  window.addEventListener("pointercancel", onHeadPointerUp);
  // 任何方式移动小窗都防抖记住位置（手动拖/原生拖/系统移动）
  try { unlistenMoved = await getCurrentWindow().onMoved(() => scheduleSaveTrayPos()); } catch { /* ignore */ }
  void setExpanded(true);
  await refresh();
  void refreshRecording();
  void loadPresets();
  // 录制状态随真实状态变：轮询 + 停止事件（录制中打开小窗能看到「停止录屏」）
  recTimer = setInterval(() => { void refreshRecording(); }, 1000);
  // 兜底轮询：batch-changed 事件万一漏收（小窗后开/事件竞态），3 秒内也会同步到新截/新录
  batchTimer = setInterval(() => { void refresh(); void loadPresets(); }, 3000);
  try {
    unlistenBatch = await listen("batch-changed", () => { void refresh(); });
    unlistenRecStop = await listen("recording-stopped", () => { recording.value = false; void refresh(); });
    unlistenAssets = await listen("assets-changed", () => { void refresh(); });
  } catch { /* ignore */ }
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  window.removeEventListener("pointermove", onCardPointerMove);
  window.removeEventListener("pointermove", onHeadPointerMove);
  window.removeEventListener("pointerup", onHeadPointerUp);
  window.removeEventListener("pointercancel", onHeadPointerUp);
  if (unlistenMoved) { try { unlistenMoved(); } catch { /* ignore */ } }
  if (savePosTimer) clearTimeout(savePosTimer);
  if (unlistenBatch) { try { unlistenBatch(); } catch { /* ignore */ } }
  if (unlistenRecStop) { try { unlistenRecStop(); } catch { /* ignore */ } }
  if (unlistenAssets) { try { unlistenAssets(); } catch { /* ignore */ } }
  if (recTimer) clearInterval(recTimer);
  if (batchTimer) clearInterval(batchTimer);
  if (msgTimer) clearTimeout(msgTimer);
  if (undoTimer) clearInterval(undoTimer);
  stopPlay();
});
</script>

<template>
  <div class="tray">
    <div class="head" data-tauri-drag-region title="按住标题区可拖动小窗到任意位置" @pointerdown="onHeadPointerDown">
      <div class="title" data-tauri-drag-region>预览小窗 <b>{{ items.length }}</b> 项</div>
      <div class="hbtns">
        <button :title="expanded ? '收起为单个预览' : '展开列表'" @click="setExpanded(!expanded)">{{ expanded ? '收起' : '展开' }}</button>
        <button title="显示主窗口" @click="openMain">主窗</button>
        <button title="隐藏小窗（素材保留）" @click="hide">×</button>
      </div>
    </div>

    <div v-if="expanded" class="quick">
      <button :title="keyTitle('overlay')" @click="quick('overlay')">框选截屏</button>
      <button :title="keyTitle('fullShot')" @click="quick('full')">截取整屏</button>
      <span class="qwrap">
        <button :title="fixedTitle()" @click="quickMenu = quickMenu === 'fixed' ? '' : 'fixed'; loadPresets()">固定区域 ▾</button>
        <span v-if="quickMenu === 'fixed'" class="qmenu">
          <template v-for="pr in presets" :key="pr.id">
            <button :title="pr.hotkey ? pr.hotkey : '未设置，去设置'" @click="quick('fixed', { presetId: pr.id })">截取：{{ pr.name || '未命名区域' }}</button>
            <button :disabled="recording" title="区域录屏未设快捷键" @click="quick('fixed-rec', { presetId: pr.id })">● 区域录屏：{{ pr.name || '未命名区域' }}</button>
          </template>
          <button v-if="!presets.length" @click="quick('fixed-manage')">还没有预设，去添加…</button>
          <button v-else class="qdim" @click="quick('fixed-manage')">管理固定区域…</button>
        </span>
      </span>
      <button :class="{ rec: recording }" :title="keyTitle('recordToggle')" @click="quick('record')">
        {{ recording ? '■ 停止录屏' : '● 开始录屏' }}
      </button>
      <button :title="keyTitle('longShot')" @click="quick('long')">长截图</button>
    </div>

    <div v-if="expanded" class="tabs">
      <button :class="{ on: filter === 'image' }" @click="filter = 'image'">图片 {{ imageCount }}</button>
      <button :class="{ on: filter === 'video' }" @click="filter = 'video'">视频 {{ videoCount }}</button>
      <span class="tabs-hint">最新在前 · 按住图片拖出</span>
    </div>

    <!-- 收起态：只剩当前/最新一张预览 -->
    <template v-if="!expanded">
      <div
        v-if="preview"
        class="pv compact" :class="{ dragging: preview && draggingIds.includes(preview.id) }"
        title="单击展开列表 · 按住拖出文件 · 双击主窗打开"
        @pointerdown="onCardPointerDown($event, preview)"
        @pointerup="onCardPointerUp(preview)"
        @dblclick="openInMain(preview)"
      >
        <img v-if="previewSrc" :src="previewSrc" class="pv-img" draggable="false" alt="预览" />
        <div v-else-if="isVideo(preview)" class="video-ph">▶ 视频<br /><span>双击定位播放</span></div>
        <span v-if="isVideo(preview)" class="vbadge">▶<template v-if="fmtDur(preview.durationSec)"> {{ fmtDur(preview.durationSec) }}</template></span>
        <div v-else class="pv-loading">加载中…</div>
        <span class="dim">{{ previewIndex + 1 }} / {{ filtered.length }}</span>
      </div>
      <div v-else class="empty">还没有{{ filter === 'video' ? '视频' : '图片' }}素材</div>
    </template>

    <!-- 展开态：大预览 + 倒序列表 -->
    <template v-else>
      <div
        v-if="preview"
        class="pv" :class="{ dragging: preview && draggingIds.includes(preview.id) }"
        title="按住拖出文件 · 双击主窗打开编辑"
        @pointerdown="onCardPointerDown($event, preview)"
        @dblclick="openInMain(preview)"
      >
        <img v-if="previewSrc" :src="previewSrc" class="pv-img" draggable="false" alt="预览" />
        <div v-else-if="isVideo(preview)" class="video-ph">▶ 视频<br /><span>双击定位播放 · 按住拖出</span></div>
        <span v-if="isVideo(preview)" class="vbadge">▶<template v-if="fmtDur(preview.durationSec)"> {{ fmtDur(preview.durationSec) }}</template><template v-if="fmtTime(preview.createdAt)"> · {{ fmtTime(preview.createdAt) }}</template></span>
        <div v-else class="pv-loading">加载中…</div>
      </div>
      <div v-else class="empty">
        还没有{{ filter === 'video' ? '视频' : '图片' }}素材。<br />
        {{ filter === 'video' ? '录屏保存后会自动出现在这里。' : '截屏后会自动加入，最新在前。' }}
      </div>

      <div v-if="preview" class="pvnav">
        <button @click="stepPreview(-1)">‹</button>
        <span>{{ previewIndex + 1 }} / {{ filtered.length }}<template v-if="isVideo(preview) && fmtDur(preview.durationSec)"> · {{ fmtDur(preview.durationSec) }}</template><template v-if="isVideo(preview) && fmtTime(preview.createdAt)"> · {{ fmtTime(preview.createdAt) }}</template><template v-else-if="preview.width"> · {{ preview.width }}×{{ preview.height }}</template></span>
        <button @click="stepPreview(1)">›</button>
        <button v-if="filter === 'image'" :title="playing ? '暂停连播' : '每 2 秒自动下一张'" @click="togglePlay">{{ playing ? '暂停' : '连播' }}</button>
        <button class="pri" @click="openInMain(preview)">{{ isVideo(preview) ? '定位播放' : '主窗编辑' }}</button>
        <button v-if="!isVideo(preview)" @click="copyItem(preview)">复制</button>
        <button v-if="!isVideo(preview)" @click="locateItem(preview)">定位</button>
        <button class="danger" @click="removeItem(preview.id)">删除</button>
      </div>

      <div v-if="filtered.length" class="grid">
        <div
          v-for="it in filtered"
          :key="it.id"
          class="card"
          :class="{ sel: preview && it.id === preview.id, checked: checked.includes(it.id), dragging: draggingIds.includes(it.id) }"
          title="单击预览 · 按住拖出文件 · 双击主窗打开 · 右键删除"
          @pointerdown="onCardPointerDown($event, it)"
          @pointerup="onCardPointerUp(it)"
          @pointerenter="onCardPointerEnter(it.id)"
          @dblclick="openInMain(it)"
          @contextmenu.prevent="removeItem(it.id)"
        >
          <img v-if="thumbs[it.id]" :src="thumbs[it.id]" draggable="false" alt="缩略图" />
          <div v-else-if="isVideo(it)" class="video-mini">▶</div>
          <div v-else class="mini-loading">…</div>
          <span v-if="isVideo(it)" class="vbadge small">▶<template v-if="fmtDur(it.durationSec)"> {{ fmtDur(it.durationSec) }}</template></span>
          <span v-else-if="it.width" class="dim">{{ it.width }}×{{ it.height }}</span>
          <label class="card-check" title="勾选后可批量删除原文件；按住下拉扫过可一键多选" @pointerdown="onCheckPointerDown($event, it.id)" @click.stop.prevent @dblclick.stop>
            <input type="checkbox" :checked="checked.includes(it.id)" @change="toggleCheck(it.id)" />
          </label>
        </div>
      </div>

      <div class="foot">
        <span class="hint">已勾选 {{ checked.length }} 项 · 勾选框按住扫选 · 按住图片拖出</span>
        <span class="foot-btns">
          <button v-if="checkedImages.length >= 2" class="pri" title="把勾选图片放上画布自由拖动拼接" @click="openCollage">拼接({{ checkedImages.length }})</button>
          <button class="danger" title="删除勾选项的原文件（60 秒内可撤销）" @click="removeChecked">批量删除{{ checked.length ? `(${checked.length})` : '' }}</button>
          <button :disabled="!items.length" title="按住拖到资源管理器 / 聊天窗口，一次拖出全部文件" @mousedown.left.prevent="dragOut()">拖出整批</button>
          <button :disabled="!items.length" @click="clearAll">清空</button>
        </span>
      </div>
    </template>

    <div v-for="u in undoList" :key="u.trashId" class="undo-bar">
      <span>已删除 {{ u.count }} 项 · {{ u.left }} 秒后真删</span>
      <button class="undo-btn" @click="doUndo(u)">撤销</button>
      <button class="undo-x" title="关闭提示（文件仍保留到倒计时结束）" @click="dismissUndo(u)">×</button>
    </div>
    <div class="msg" :class="{ on: msg }">{{ msg }}</div>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>

<style scoped>
.tray {
  width: 100vw; height: 100vh; box-sizing: border-box;
  background: rgba(255, 255, 255, .88);
  -webkit-backdrop-filter: blur(30px) saturate(150%);
  backdrop-filter: blur(30px) saturate(150%);
  color: var(--ink, #18273a);
  border-radius: 20px; padding: 12px; display: flex; flex-direction: column; gap: 8px;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif); font-size: 12px;
  overflow: hidden; user-select: none;
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .85), inset 0 0 0 1px rgba(28, 52, 86, .08), 0 18px 44px -16px rgba(18, 44, 84, .35);
}
.head { display: flex; align-items: center; justify-content: space-between; padding: 0 4px; cursor: grab; touch-action: none; }
.head:active { cursor: grabbing; }
.title { font-size: 13px; font-weight: 600; color: var(--ink, #18273a); letter-spacing: .2px; }
.title b { color: var(--blue-deep, #1f5fd0); font-size: 15px; margin: 0 2px; font-variant-numeric: tabular-nums; }
.hbtns { display: flex; gap: 4px; }
.hbtns button, .foot button, .pvnav button, .tabs button {
  background: rgba(255, 255, 255, .45); color: var(--ink-2, #4d5d70);
  box-shadow: inset 0 0 0 1px rgba(28, 52, 86, .14), inset 0 1px 0 rgba(255, 255, 255, .6);
  border: 0; border-radius: 8px;
  padding: 4px 9px; font-size: 11px; cursor: pointer; font-family: inherit;
  transition: color .15s ease, background .15s ease, box-shadow .15s ease;
}
.hbtns button:hover, .foot button:hover, .pvnav button:hover, .tabs button:hover {
  color: var(--blue-deep, #1f5fd0); background: rgba(255, 255, 255, .85);
  box-shadow: inset 0 0 0 1px rgba(46, 124, 246, .32);
}
button:disabled { opacity: .42; cursor: default; }
.quick { display: flex; flex-wrap: wrap; gap: 5px; padding: 0 2px; }
.quick > button, .qwrap > button {
  flex: 1 1 30%; white-space: nowrap;
  background: rgba(255, 255, 255, .45); color: var(--ink-2, #4d5d70);
  box-shadow: inset 0 0 0 1px rgba(28, 52, 86, .14), inset 0 1px 0 rgba(255, 255, 255, .6);
  border: 0; border-radius: 8px; padding: 6px 2px; font-size: 11.5px; cursor: pointer; font-family: inherit;
}
.quick > button:hover, .qwrap > button:hover {
  color: var(--blue-deep, #1f5fd0); background: rgba(255, 255, 255, .85);
  box-shadow: inset 0 0 0 1px rgba(46, 124, 246, .32);
}
.quick button.rec { color: #fff; font-weight: 600; background: linear-gradient(180deg, rgba(240, 110, 110, .95), rgba(214, 64, 64, .95)); }
.qwrap { position: relative; flex: 1 1 30%; display: flex; }
.qwrap > button { width: 100%; }
.qmenu {
  position: absolute; top: calc(100% + 4px); left: 0; z-index: 20; min-width: 132px;
  display: flex; flex-direction: column; gap: 2px; padding: 4px;
  background: rgba(255, 255, 255, .97); border-radius: 10px;
  box-shadow: 0 12px 28px -10px rgba(18, 44, 84, .4), inset 0 0 0 1px rgba(28, 52, 86, .1);
}
.qmenu.right { left: auto; right: 0; }
.qmenu button {
  text-align: left; background: transparent; border: 0; border-radius: 7px;
  padding: 6px 8px; font-size: 11.5px; color: var(--ink-2, #4d5d70); cursor: pointer; font-family: inherit; white-space: nowrap;
}
.qmenu button:hover { background: #e9f1fc; color: var(--blue-deep, #1f5fd0); }
.qmenu button.qdim { color: var(--ink-3, #7f8da0); font-size: 10.5px; }
.tabs { display: flex; align-items: center; gap: 5px; padding: 0 2px; }
.tabs button.on {
  color: #fff; font-weight: 600;
  background: linear-gradient(180deg, rgba(86, 156, 255, .95), rgba(40, 114, 241, .95));
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .4), 0 0 0 1px rgba(28, 86, 200, .28);
}
.tabs-hint { margin-left: auto; font-size: 10px; color: var(--ink-3, #7f8da0); white-space: nowrap; }
.pv { position: relative; flex: 0 0 168px; min-height: 0; background: #eaf0f8; border-radius: 12px; display: flex; align-items: center; justify-content: center; overflow: hidden; cursor: grab; }
.pv:active { cursor: grabbing; }
.pv.compact { flex: 1; }
.pv-img { max-width: 100%; max-height: 100%; object-fit: contain; pointer-events: none; }
.pv .dim {
  position: absolute; right: 6px; bottom: 6px; font-size: 10px;
  background: rgba(255, 255, 255, .82); padding: 1px 5px; border-radius: 6px; color: var(--ink-3, #7f8da0);
  font-variant-numeric: tabular-nums;
}
.video-ph { text-align: center; color: var(--blue-deep, #1f5fd0); font-size: 15px; font-weight: 600; line-height: 1.7; pointer-events: none; }
.video-ph span { font-size: 10.5px; font-weight: 400; color: var(--ink-3, #7f8da0); }
.vbadge { position: absolute; left: 6px; bottom: 6px; font-size: 10.5px; font-weight: 600; background: rgba(24,39,58,.78); color: #fff; padding: 2px 7px; border-radius: 6px; font-variant-numeric: tabular-nums; pointer-events: none; }
.vbadge.small { left: 4px; bottom: 4px; font-size: 9.5px; padding: 1px 5px; }
.video-mini { font-size: 20px; color: var(--blue-deep, #1f5fd0); pointer-events: none; }
.pvnav { display: flex; align-items: center; justify-content: center; flex-wrap: wrap; gap: 5px; font-size: 11px; color: var(--ink-2, #4d5d70); font-variant-numeric: tabular-nums; }
.pvnav .pri, .foot .pri {
  color: #fff; font-weight: 600;
  background: linear-gradient(180deg, rgba(86, 156, 255, .95), rgba(40, 114, 241, .95));
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .4), 0 0 0 1px rgba(28, 86, 200, .28);
}
.pvnav .danger { color: var(--danger, #d45c5c); }
.grid {
  display: grid; grid-template-columns: repeat(3, 1fr); gap: 7px;
  flex: 1; min-height: 0; overflow-y: auto; align-content: start; padding-right: 2px;
}
.card {
  position: relative; background: var(--soft, #f2f6fb); border-radius: 10px;
  overflow: hidden; cursor: grab; display: flex; align-items: center; justify-content: center;
  height: 72px; transition: background .16s ease, box-shadow .16s ease;
}
.card:active { cursor: grabbing; }
.card:hover { background: #e9f1fc; }
.card.sel { box-shadow: inset 0 0 0 2px rgba(46, 124, 246, .75); background: #e3eefc; }
.card img { width: 100%; height: 100%; object-fit: contain; pointer-events: none; }
.card .dim {
  position: absolute; right: 4px; bottom: 4px; font-size: 9px;
  background: rgba(255, 255, 255, .82); padding: 0 4px; border-radius: 5px; color: var(--ink-3, #7f8da0);
  font-variant-numeric: tabular-nums; pointer-events: none;
}
.mini-loading, .pv-loading { color: var(--ink-3, #7f8da0); font-size: 11px; }
.empty { flex: 1; display: flex; align-items: center; justify-content: center; text-align: center; color: var(--ink-3, #7f8da0); line-height: 1.8; font-size: 11.5px; padding: 0 12px; }
.foot { display: flex; align-items: center; justify-content: space-between; gap: 6px; padding: 0 2px; }
.hint {
  flex: 1 1 auto; min-width: 0; color: var(--ink-3, #7f8da0); font-size: 10.5px; line-height: 1.3;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.foot button { white-space: nowrap; flex: none; }
.foot-btns { display: flex; gap: 4px; flex: 0 0 auto; }
.card.checked { box-shadow: inset 0 0 0 2px #00b894; background: #e6f7f2; }
.card.dragging, .pv.dragging { outline: 2px dashed rgba(46, 124, 246, .8); outline-offset: -4px; opacity: .75; }
.card-check {
  position: absolute; top: 4px; left: 4px; width: 20px; height: 20px; z-index: 2;
  display: grid; place-items: center; border-radius: 6px;
  background: rgba(255, 255, 255, .92); cursor: pointer; box-shadow: 0 1px 4px rgba(20, 28, 45, .25);
}
.card-check input { width: 14px; height: 14px; cursor: pointer; }
.card, .pv { touch-action: none; }
.card img, .pv-img { -webkit-user-drag: none; }
.foot .danger { color: var(--danger, #d45c5c); }
.undo-bar {
  display: flex; align-items: center; gap: 8px; padding: 6px 10px;
  background: rgba(24, 39, 58, .92); color: #fff; border-radius: 10px; font-size: 11.5px;
}
.undo-bar span { flex: 1; }
.undo-btn { background: transparent; border: 0; color: #7db4ff; font-weight: 700; cursor: pointer; font-family: inherit; font-size: 12px; }
.undo-x { background: transparent; border: 0; color: rgba(255,255,255,.7); cursor: pointer; font-size: 14px; }
.msg {
  min-height: 14px; padding: 0 2px; font-size: 10.5px; color: #1f8076; text-align: center;
  opacity: 0; transition: opacity .15s; line-height: 14px; overflow-wrap: anywhere;
}
.msg.on { opacity: 1; }
</style>
