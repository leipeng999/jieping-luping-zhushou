<script setup lang="ts">
// 浮动批次托盘（预览小窗）：快捷操作（框选/固定区域/录屏/区域长截图）、
// 图片/视频筛选、按时间倒序（最新第一）、收起贴边成悬浮标（悬停展开）、整卡按住拖出文件、
// 单击预览、主窗打开编辑/定位、复制、右键删除、清空
import { ref, computed, watch, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, emitTo, emit } from "@tauri-apps/api/event";
import AppConfirm from "./AppConfirm.vue";
import { feedbackKind, feedbackIcon, feedbackDuration, type FeedbackKind } from "../feedback";
import { getCurrentWindow, LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, currentMonitor, cursorPosition } from "@tauri-apps/api/window";

interface BatchItem {
  id: string;
  path: string;
  thumb: string;
  kind: string; // image / video
  createdAt: string;
  width: number;
  height: number;
  durationSec?: number;
  original?: boolean; // 原图：第一次截屏未编辑（旧数据无此字段=false，不乱标）
  source?: string; // 原文件路径（path 是批次副本，打包找转写/切段靠它对回会话）
}

const items = ref<BatchItem[]>([]);
const thumbs = ref<Record<string, string>>({});
const filter = ref<"image" | "video">("image");
const previewId = ref<string | null>(null);
const previewSrc = ref("");
const msg = ref("");
const msgKind = ref<FeedbackKind>("info");
const checked = ref<string[]>([]);
// 删除撤销条：60 秒倒计时，点撤销恢复，点「确认」立刻真删；点 × 只关提示，文件仍保留到到期真删（防误点）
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
    say(r.message);
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) { say("撤销失败：" + e); }
}
function dismissUndo(u: UndoEntry) {
  // 只关提示不真删：暂存保留到 60 秒到期由后台真删，防误点 × 丢撤销机会
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
}
/** 删除提示点「确认」：不等倒计时，立刻真删暂存文件并关提示条 */
async function confirmDelete(u: UndoEntry) {
  undoList.value = undoList.value.filter((x) => x.trashId !== u.trashId);
  try {
    const r = await invoke<{ ok: boolean; message: string }>("confirm_trash", { trashId: u.trashId });
    say(r.message);
    await refresh();
    void emit("assets-changed").catch(() => {});
  } catch (e) { say("确认删除失败：" + e); }
}
function toggleCheck(id: string) {
  checked.value = checked.value.includes(id)
    ? checked.value.filter((x) => x !== id)
    : [...checked.value, id];
}
// 勾选框按住下拉扫选：只选指针真正扫过的项（pointermove 命中检测）；
// 拖到列表上下边缘自动滚动，新露出的项继续勾/取消，松开/失焦即停。
// 旧版 pointerenter 不查按键，窗外松手残留状态会悬停误选。
let checkDragSel: { value: boolean; visited: Set<string>; x: number; y: number; raf: number } | null = null;
const gridEl = ref<HTMLElement | null>(null);
function applyCheckDragSel(id: string) {
  if (!checkDragSel || checkDragSel.visited.has(id)) return;
  checkDragSel.visited.add(id);
  const has = checked.value.includes(id);
  if (checkDragSel.value && !has) checked.value = [...checked.value, id];
  if (!checkDragSel.value && has) checked.value = checked.value.filter((x) => x !== id);
}
function sweepHit() {
  if (!checkDragSel) return;
  const el = document.elementFromPoint(checkDragSel.x, checkDragSel.y)?.closest<HTMLElement>("[data-tray-id]");
  if (el?.dataset.trayId) applyCheckDragSel(el.dataset.trayId);
}
function sweepAutoScroll() {
  if (!checkDragSel) return;
  const box = gridEl.value;
  if (box) {
    const r = box.getBoundingClientRect(), edge = 36;
    let dy = 0;
    if (checkDragSel.y > r.bottom - edge) dy = Math.min(14, (checkDragSel.y - (r.bottom - edge)) / 2 + 3);
    else if (checkDragSel.y < r.top + edge) dy = -Math.min(14, (r.top + edge - checkDragSel.y) / 2 + 3);
    if (dy) { box.scrollTop += dy; sweepHit(); }
  }
  checkDragSel.raf = requestAnimationFrame(sweepAutoScroll);
}
function onCheckPointerDown(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  pressStart = null; // 防扫选途中误触发整卡拖出
  checkDragSel = { value: !checked.value.includes(id), visited: new Set(), x: e.clientX, y: e.clientY, raf: 0 };
  applyCheckDragSel(id);
  checkDragSel.raf = requestAnimationFrame(sweepAutoScroll);
  const move = (ev: PointerEvent) => {
    if (!checkDragSel) return;
    if (!(ev.buttons & 1)) { up(); return; }
    checkDragSel.x = ev.clientX; checkDragSel.y = ev.clientY;
    sweepHit();
  };
  const up = () => {
    if (checkDragSel) cancelAnimationFrame(checkDragSel.raf);
    checkDragSel = null;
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
function itemFileName(path: string) {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i >= 0 ? path.slice(i + 1) : path;
}
/** 预览时间：优先记录时间，解析不到再从文件名时间戳解析，都不行返回 null（不显示假时间） */
function itemDate(it: BatchItem): Date | null {
  const d = new Date(it.createdAt || "");
  if (!isNaN(d.getTime())) return d;
  const m = itemFileName(it.path || "").match(/(20\d{2})[-_]?(\d{2})[-_]?(\d{2})[-_ T]?(\d{2})[:_-]?(\d{2})(?:[:_-]?(\d{2}))?/);
  if (m) {
    const dd = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0));
    if (!isNaN(dd.getTime())) return dd;
  }
  return null;
}
const pad2 = (n: number) => String(n).padStart(2, "0");
/** 左下角时间徽标：今天只显示时分，往天显示月-日 时:分 */
function itemTimeBadge(it: BatchItem): string {
  const d = itemDate(it);
  if (!d) return "";
  const now = new Date();
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  return d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate()
    ? hm
    : `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${hm}`;
}
/** 悬停提示：只显示几月几号几时几分 + 图片名称 */
function itemHoverTitle(it: BatchItem): string {
  const name = itemFileName(it.path || "");
  const d = itemDate(it);
  if (!d) return name;
  return `${d.getMonth() + 1}月${d.getDate()}日 ${pad2(d.getHours())}:${pad2(d.getMinutes())} · ${name}`;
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
// 统一反馈条（第 8 项）：与主窗同一样式，停在小窗底部同一位置，
// 与删除撤销条同堆叠；ms 传 0 表示常驻（如拖出提示），传正数按该时长，
// 不传则按成功/失败/信息自动定时（失败更久）。
function say(text: string, ms?: number, kind?: FeedbackKind) {
  msg.value = text;
  msgKind.value = kind ?? feedbackKind(text);
  if (msgTimer) { clearTimeout(msgTimer); msgTimer = null; }
  const dur = ms === undefined ? feedbackDuration(text, msgKind.value) : ms;
  if (dur > 0) msgTimer = setTimeout(() => (msg.value = ""), dur);
}
function dismissMsg() {
  msg.value = "";
  if (msgTimer) { clearTimeout(msgTimer); msgTimer = null; }
}
// 前端失败落 app.log（含英文原文）：旧版只 console.warn，真机失败
// 日志里查不到。限频防轮询刷屏；write_app_log 已改 async 命令。
const logErrAt = new Map<string, number>();
function logErr(key: string, message: string) {
  const now = Date.now();
  if (now - (logErrAt.get(key) || 0) < 60000) return;
  logErrAt.set(key, now);
  void invoke("write_app_log", { level: "错误", module: "预览小窗", message }).catch(() => {});
}
function withTimeout<T>(p: Promise<T>, ms: number): Promise<T> {
  return Promise.race([
    p,
    new Promise<T>((_, reject) => setTimeout(() => reject(new Error(`timeout ${ms}ms`)), ms)),
  ]);
}

async function loadThumbs() {
  for (const it of items.value) {
    if (thumbs.value[it.id]) continue;
    const src = it.thumb || (isVideo(it) ? "" : it.path);
    if (!src) continue;
    try {
      thumbs.value[it.id] = await invoke<string>("read_thumb_base64", { path: src, maxDim: 480 });
    } catch { /* 忽略 */ }
  }
}

let knownIds: Set<string> | null = null;
let batchFingerprint = "";
// 刷新单飞：3 秒轮询+batch-changed/assets-changed 事件+操作后刷新会并发触发，
// 并发时后返回的旧结果可能覆盖新结果。进行中只排队一次，跑完再补一轮。
let refreshInFlight = false;
let refreshQueued = false;
let refreshQueuedAllowEmpty = false;
let emptyStreak = 0; // 连续拿到空结果的次数（之前有数据时）
let emptyRetryTimer: ReturnType<typeof setTimeout> | null = null;
let lastRefreshErrorAt = 0;
let refreshFailStreak = 0; // 连续读取失败轮数：持续失败才提示，不每轮弹红条
let refreshFailSince = 0;
async function refresh(allowEmpty = false) {
  if (refreshInFlight) {
    refreshQueued = true;
    refreshQueuedAllowEmpty = refreshQueuedAllowEmpty || allowEmpty;
    return;
  }
  refreshInFlight = true;
  try {
    await refreshOnce(allowEmpty);
  } finally {
    refreshInFlight = false;
    if (refreshQueued) {
      const a = refreshQueuedAllowEmpty;
      refreshQueued = false;
      refreshQueuedAllowEmpty = false;
      void refresh(a);
    }
  }
}
async function refreshOnce(allowEmpty: boolean) {
  let list: BatchItem[] | null = null;
  let lastErr: unknown = null;
  // 自动重试：截屏藏窗/小窗重建瞬间 invoke 可能报 webview reference 之类
  // 瞬时错误，隔 300/700ms 重试两次多半就通，不惊动用户、不清空列表。
  for (let attempt = 0; attempt < 3 && !list; attempt++) {
    if (attempt) await new Promise((r) => setTimeout(r, attempt === 1 ? 300 : 700));
    try {
      list = await invoke<BatchItem[]>("list_batch");
    } catch (e) {
      lastErr = e;
    }
  }
  if (!list) {
    // 读取失败绝不清空现有列表；保留旧图。红条只在持续失败
    // （连续 4 轮或超过 20 秒）时出现一次，成功自动消失，
    // 不再每轮重试都弹。真实错误（含英文原文）记 app.log。
    console.warn("list_batch failed", lastErr);
    logErr("list_batch", `list_batch 失败: ${String(lastErr)}`);
    const now = Date.now();
    if (!refreshFailSince) refreshFailSince = now;
    refreshFailStreak += 1;
    const sustained = refreshFailStreak >= 4 || now - refreshFailSince > 20000;
    if (sustained && now - lastRefreshErrorAt > 60000) {
      lastRefreshErrorAt = now;
      say(items.value.length ? "图片列表暂时读不到，已保留现有图片，稍后自动重试" : "图片列表暂时读不到，稍后自动重试");
    }
    // 退避重试：3 秒轮询本身会再试，这里 5 秒补一轮，不高频锤后端
    setTimeout(() => { void refresh(allowEmpty); }, 5000);
    return;
  }
  if (refreshFailStreak) {
    refreshFailStreak = 0;
    refreshFailSince = 0;
    if (msg.value.includes("图片列表暂时读不到")) dismissMsg();
  }
  // 之前有图、这次突然空：多半是索引正被写入/瞬时读不到的假空，先保留旧列表
  // 并短间隔复查；连续 3 次都空才认。用户自己删空/清空走 allowEmpty 立即生效。
  if (!list.length && items.value.length && !allowEmpty) {
    emptyStreak += 1;
    if (emptyStreak < 3) {
      if (emptyRetryTimer) clearTimeout(emptyRetryTimer);
      emptyRetryTimer = setTimeout(() => { emptyRetryTimer = null; void refresh(); }, 700);
      return;
    }
  } else {
    emptyStreak = 0;
  }
  // 防闪：3 秒轮询/事件刷新先比指纹（id+路径+时间），没变化就不换数组、
  // 不重渲染、不重读图，现有缩略图/预览原样保留
  const fp = list.map((i) => i.id + "|" + i.path + "|" + i.createdAt + "|" + (i.thumb || "") + "|" + (i.durationSec || 0) + "|" + (i.original ? 1 : 0)).join("\n");
  if (fp === batchFingerprint && knownIds) { void loadThumbs(); return; }
  batchFingerprint = fp;
  items.value = list;
  // 缩略图只留还活着的批次项，删掉的不占内存
  const aliveIds = new Set(list.map((i) => i.id));
  for (const id of Object.keys(thumbs.value)) if (!aliveIds.has(id)) delete thumbs.value[id];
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
    // 预览原图缓存最多 4 张，超出删最旧的（原先无上限，越翻越占）
    while (previewCache.size > 4) {
      const first = previewCache.keys().next().value;
      if (first === undefined || first === it.id) break;
      previewCache.delete(first);
    }
    if (preview.value?.id === it.id) previewSrc.value = url;
  } catch {
    // 文件已被移走/删除：后端 list_batch 会自愈（源文件还在就恢复副本、都不在就清理该项），
    // 这里只给人话提示并刷新，不再把 os error 原文甩给用户
    say("这项文件已不在原处，已自动清理失效项");
    void refresh();
  }
}, { immediate: true });

watch(filter, () => {
  previewId.value = filtered.value[0]?.id ?? null;
});

// 小窗只有两种形态：完整小窗（340×528）与贴边 56×56 悬浮标。
// 「收起」直接贴边成悬浮标，不再进单张预览的折叠小窗；
// 点击悬浮标才由 slideInTray 展开回完整小窗（悬停不展开）。
// 完整小窗位置钳制：整个窗口必须落在工作区内（不含任务栏），旧位置在屏外自动拉回
async function clampTrayIntoWorkArea() {
  try {
    const win = getCurrentWindow();
    const [pos, size, mon] = await Promise.all([win.outerPosition(), win.outerSize(), currentMonitor()]);
    if (!mon) return;
    const wa = mon.workArea;
    const x = clamp(pos.x, wa.position.x, Math.max(wa.position.x, wa.position.x + wa.size.width - size.width));
    const y = clamp(pos.y, wa.position.y, Math.max(wa.position.y, wa.position.y + wa.size.height - size.height));
    if (x !== pos.x || y !== pos.y) await win.setPosition(new PhysicalPosition(x, y)).catch(() => {});
    fullPos = { x, y };
    cachedPos = { x, y };
    if (size.width > 120 * (cachedScale || 1)) fullSize = { width: size.width, height: size.height };
  } catch { /* 钳制失败不阻断 */ }
}
async function ensureFullTraySize() {
  lastInsideAt = Date.now();
  if (dockTransition || dockedEdge.value) return; // 贴边/动画中不叠加改尺寸，防两套尺寸状态打架
  dockCooldownUntil = Date.now() + DOCK_COOLDOWN_MS;
  try {
    const win = getCurrentWindow();
    await win.setSize(new LogicalSize(340, 528));
    await clampTrayIntoWorkArea();
  } catch { /* 窗口尺寸调整失败不阻断 */ }
  lastInsideAt = Date.now();
}
async function collapseToDock() {
  if (dockTransition) { pendingTrayAction = "collapse"; return; }
  if (dockedEdge.value) return;
  quickMenu.value = "";
  if (edgeDropTimer) { clearTimeout(edgeDropTimer); edgeDropTimer = null; }
  if (expandTimer) { clearTimeout(expandTimer); expandTimer = null; }
  lastInsideAt = Date.now();
  // force：点「收起」是明确指令，不等鼠标离开计时；贴边后鼠标若正压在图标上，
  // dockToEdge 内已有 dockSuppressUntilLeave 防立刻悬停展开的循环闪烁
  await dockToEdge(true);
  if (!dockedEdge.value) {
    // 自动重试一次（窗口 IPC 瞬时失败很常见），还不行才提示并记日志
    await new Promise((r) => setTimeout(r, 300));
    await dockToEdge(true);
  }
  if (!dockedEdge.value) {
    logErr("collapse", `收起失败: ${lastDockFail || "unknown"}`);
    say("收起失败，请再点一次收起");
  }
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

async function pinItem(it: BatchItem | null) {
  if (!it || isVideo(it)) { say("先选一张图片再贴图"); return; }
  say("正在贴图置顶…");
  try {
    const dataUrl = await invoke<string>("read_image_base64", { path: it.path });
    await invoke("pin_image", { dataUrl, width: it.width || 0, height: it.height || 0 });
    say("已贴图置顶");
  } catch (e) {
    say("贴图失败：" + e);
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
    if (!(await mainExists())) await invoke("queue_main_intent", { intent: { type: "tray-open-item", path: it.path, source: it.source || "", kind: it.kind } }).catch(() => {});
    await emitTo("main", "tray-open-item", { path: it.path, source: it.source || "", kind: it.kind }).catch(() => {});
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
    if (!r.trashId) say(r.message);
    pushUndo(r.trashId, r.count, r.expiresInSec);
    if (previewId.value === id) previewId.value = null;
    await refresh(true); // 自己删的，删空立即生效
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
    if (!r.trashId) say(r.message);
    pushUndo(r.trashId, r.count, r.expiresInSec);
    checked.value = [];
    await refresh(true); // 自己删的，删空立即生效
    void emit("assets-changed").catch(() => {});
  } catch (e) {
    say("删除失败：" + e);
  }
}

async function clearAll() {
  if (!items.value.length) return;
  try {
    const r = await invoke<{ ok: boolean; message: string }>("clear_batch");
    say(r.message);
      previewId.value = null;
    await refresh(true); // 自己清空，立即生效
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
  }
  pressStart = null;
}

async function openMain() {
  await invoke("show_main_window").catch(() => {});
}

// 标题区按住拖动小窗到任意位置：只用手动 pointer 拖动（不用，
/// 两套一起会互相抢）。pointerdown 同步用缓存坐标/缩放比记起点并立刻捕获指针，
/// 快速点击不会被异步取坐标吞掉；move 用 rAF 合并，松手才保存。
let headDrag: { sx: number; sy: number; wx: number; wy: number; scale: number; moved: boolean; pointerId: number; el: HTMLElement | null; raf: number; lx: number; ly: number } | null = null;
let savePosTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleSaveTrayPos() {
  if (savePosTimer) clearTimeout(savePosTimer);
  savePosTimer = setTimeout(() => {
    // 防抖触发时再查状态：过渡/拖动中不存（落点会显式存），其余形态后端按尺寸判存 full 或 iconY
    if (dockTransition || headDrag || iconDrag) return;
    void invoke("save_tray_position").catch(() => {});
  }, 350);
}
function onHeadPointerDown(e: PointerEvent) {
  if (e.button !== 0) return;
  if ((e.target as HTMLElement).closest("button")) return;
  e.preventDefault();
  lastInsideAt = Date.now();
  if (dockTransition) { pendingTrayAction = "expand"; return; }
  if (dockedEdge.value) { void slideInTray(); return; }
  const el = e.currentTarget as HTMLElement;
  try { el.setPointerCapture(e.pointerId); } catch { /* 捕获失败靠 window 事件兜底 */ }
  const sc = cachedScale || 1;
  const wx = cachedPos?.x ?? Math.round((e.screenX - e.offsetX) * sc);
  const wy = cachedPos?.y ?? Math.round((e.screenY - e.offsetY) * sc);
  headDrag = { sx: e.screenX, sy: e.screenY, wx, wy, scale: sc, moved: false, pointerId: e.pointerId, el, raf: 0, lx: e.screenX, ly: e.screenY };
  // 后台校准缓存（不阻塞按下判定）：没拖动时把起点坐标对齐真实窗口位置
  void refreshTrayCache().then(() => {
    if (headDrag && !headDrag.moved && cachedPos) { headDrag.wx = cachedPos.x; headDrag.wy = cachedPos.y; headDrag.scale = cachedScale || headDrag.scale; }
  });
}
function onHeadPointerMove(e: PointerEvent) {
  if (!headDrag || e.pointerId !== headDrag.pointerId) return;
  headDrag.lx = e.screenX; headDrag.ly = e.screenY;
  if (headDrag.raf) return;
  headDrag.raf = requestAnimationFrame(() => {
    const d = headDrag; if (!d) return; d.raf = 0;
    const dx = (d.lx - d.sx) * d.scale;
    const dy = (d.ly - d.sy) * d.scale;
    if (!d.moved && Math.hypot(dx, dy) < 3) return;
    d.moved = true;
    const nx = Math.round(d.wx + dx), ny = Math.round(d.wy + dy);
    cachedPos = { x: nx, y: ny };
    void getCurrentWindow().setPosition(new PhysicalPosition(nx, ny)).catch(() => {});
  });
}
function endHeadDrag(cancelled: boolean) {
  const d = headDrag; headDrag = null;
  if (d?.raf) cancelAnimationFrame(d.raf);
  if (d?.el) { try { d.el.releasePointerCapture(d.pointerId); } catch { /* 已释放 */ } }
  lastInsideAt = Date.now();
  if (!d?.moved || cancelled) return;
  void clampTrayIntoWorkArea().then(() => invoke("save_tray_position").catch(() => {}));
}
function onHeadPointerUp(e: PointerEvent) { if (!headDrag || e.pointerId === headDrag.pointerId) endHeadDrag(false); }
function onHeadPointerCancel(e: PointerEvent) { if (!headDrag || e.pointerId === headDrag.pointerId) endHeadDrag(true); }

// ===== 贴边自动隐藏（悬浮图标标）=====
// 鼠标不在小窗上 3 秒后，小窗缩成 56×56 框选圆环悬浮标，只贴屏幕右侧；
// 悬停不展开，点击图标才滑回完整小窗，离开后再次计时缩回右侧。
// 完整显示位置/尺寸单独记 fullPos/fullSize，贴边/动画期间不写 tray-pos.json。
// 按住图标只能沿右侧上下拖，松手吸附右侧，展开位置随之更新。
type DockEdge = "left" | "right" | "top" | "bottom";
const dockedEdge = ref<DockEdge | null>(null);
let fullPos: { x: number; y: number } | null = null;
let fullSize: { width: number; height: number } | null = null; // 物理像素
let dockPollTimer: ReturnType<typeof setInterval> | null = null;
let dockTransition = false; // 缩成图标/展开动画中，防重复触发
let expandTimer: ReturnType<typeof setTimeout> | null = null; // 悬停图标稍等再展开，留出按住拖图标的时机
let lastInsideAt = Date.now();
let summonGraceUntil = 0;
let edgeDropTimer: ReturnType<typeof setTimeout> | null = null;
let dockSuppressUntilLeave = false; // 贴边完成瞬间鼠标已在图标上时，先离开一次才允许悬停展开，防展开/收起循环
let dockGen = 0; // 状态机代次号：新过渡作废旧动画，旧动画落点不再改状态
let lastDockFail = ""; // 最近一次收起/展开失败原因（记日志用，不甩给用户）
let pendingTrayAction: "expand" | "collapse" | null = null; // 过渡期点击排队，过渡结束执行
let cachedScale = 1;
let cachedPos: { x: number; y: number } | null = null;
let cachedWorkArea: { position: { x: number; y: number }; size: { width: number; height: number } } | null = null;
async function refreshTrayCache() {
  try {
    const win = getCurrentWindow();
    const [pos, scale, mon] = await Promise.all([
      win.outerPosition(), win.scaleFactor().catch(() => cachedScale), currentMonitor().catch(() => null),
    ]);
    cachedPos = { x: pos.x, y: pos.y };
    if (scale) cachedScale = scale;
    if (mon) cachedWorkArea = mon.workArea;
  } catch { /* 缓存刷新失败保留旧值 */ }
}
function runPendingTrayAction() {
  const a = pendingTrayAction; pendingTrayAction = null;
  if (a === "expand" && dockedEdge.value) void slideInTray();
  else if (a === "collapse" && !dockedEdge.value) void dockToEdge(true);
}
let dockPollInFlight = false; // 轮询防重入：IPC 慢时多轮并发会拿新旧矩形混判 inside/outside，是闪烁主因
let dockCooldownUntil = 0; // 状态切换后冷却期，轮询/pointer 事件一律不触发新切换
let iconHoverSince = 0; // 图标悬停稳定计时，连续在图标内才展开
const DOCK_IDLE_MS = 3000;
const DOCK_COOLDOWN_MS = 700;
const DOCK_ICON_LOGICAL = 56; // 悬浮标尺寸（逻辑像素）
const DOCK_ICON_MARGIN = 6; // 图标离屏幕边缘的距离（逻辑像素）

function noteTrayInside() {
  // 悬停不展开不预览：只有点击悬浮标才打开预览小窗
  lastInsideAt = Date.now();
}
function dockBusy() {
  // 注意：不能把 document.hasFocus() 算忙——点过/拖过小窗后它一直有焦点，
  // 鼠标离开也永不贴边（旧版感觉「贴边很慢/不贴」的根因）。只认真实操作中状态。
  return !!headDrag || !!iconDrag || dragBusy.value || !!confirmMsg.value || !!quickMenu.value
    || !!checkDragSel || !!pressStart;
}
// 位置+尺寸一起动画：rAF 驱动 + 单飞 IPC（上一帧没回来只保留最新帧，不堆请求），
// 落点 await 对齐后才返回；代次号不符说明已被新过渡作废，立即停。
async function animateTrayTo(tx: number, ty: number, tw: number, th: number, gen: number): Promise<boolean> {
  const win = getCurrentWindow();
  let from: { x: number; y: number }, fromSize: { width: number; height: number };
  try {
    const [p, sz] = await Promise.all([win.outerPosition(), win.outerSize()]);
    from = p; fromSize = sz;
  } catch (e) {
    // 窗口 IPC 瞬时失败不能让收起直接判死：用缓存位置+前端尺寸兜底
    lastDockFail = `animate outerPosition/outerSize: ${String(e)}`;
    const sc = cachedScale || 1;
    from = cachedPos || { x: tx, y: ty };
    fromSize = {
      width: Math.round(window.innerWidth * sc),
      height: Math.round(window.innerHeight * sc),
    };
  }
  if (gen !== dockGen) return false;
  const dur = 190;
  const t0 = performance.now();
  let inFlight = false;
  let latest: { x: number; y: number; w: number; h: number } | null = null;
  const sendLatest = () => {
    if (inFlight || !latest || gen !== dockGen) return;
    const f = latest; latest = null; inFlight = true;
    void Promise.all([
      win.setPosition(new PhysicalPosition(f.x, f.y)).catch(() => {}),
      win.setSize(new PhysicalSize(f.w, f.h)).catch(() => {}),
    ]).finally(() => { inFlight = false; sendLatest(); });
  };
  await new Promise<void>((resolve) => {
    const tick = () => {
      if (gen !== dockGen) { resolve(); return; }
      const k = Math.min(1, (performance.now() - t0) / dur);
      const e = 1 - Math.pow(1 - k, 3);
      latest = {
        x: Math.round(from.x + (tx - from.x) * e),
        y: Math.round(from.y + (ty - from.y) * e),
        w: Math.max(40, Math.round(fromSize.width + (tw - fromSize.width) * e)),
        h: Math.max(40, Math.round(fromSize.height + (th - fromSize.height) * e)),
      };
      sendLatest();
      if (k >= 1) { resolve(); return; }
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  if (gen !== dockGen) { lastDockFail = "animate gen changed"; return false; }
  // 落点精确对齐并等它真正生效，再切状态；物理尺寸失败换逻辑尺寸兜底
  const sc = cachedScale || 1;
  await win.setSize(new PhysicalSize(tw, th)).catch(async (e) => {
    lastDockFail = `setSize physical: ${String(e)}`;
    await win.setSize(new LogicalSize(Math.round(tw / sc), Math.round(th / sc))).catch(() => {});
  });
  await win.setPosition(new PhysicalPosition(tx, ty)).catch(async (e) => {
    lastDockFail = `setPosition physical: ${String(e)}`;
    await win.setPosition(new LogicalPosition(Math.round(tx / sc), Math.round(ty / sc))).catch(() => {});
  });
  cachedPos = { x: tx, y: ty };
  return gen === dockGen;
}
// 过渡结束校验实际尺寸：与目标形态不符就强制对齐，防内容与窗口尺寸错位卡死
async function alignTrayShape(icon: boolean) {
  const win = getCurrentWindow();
  const sc = cachedScale || 1;
  const tw = Math.round((icon ? DOCK_ICON_LOGICAL : 340) * sc);
  const th = Math.round((icon ? DOCK_ICON_LOGICAL : 528) * sc);
  try {
    const size = await win.outerSize();
    if (Math.abs(size.width - tw) > 2 || Math.abs(size.height - th) > 2) {
      await win.setSize(new PhysicalSize(tw, th)).catch(() => {});
    }
    if (icon && cachedWorkArea) {
      const wa = cachedWorkArea;
      const margin = Math.round(DOCK_ICON_MARGIN * sc);
      const pos = await win.outerPosition();
      const x = wa.position.x + wa.size.width - tw - margin;
      const y = clamp(pos.y, wa.position.y + margin, Math.max(wa.position.y + margin, wa.position.y + wa.size.height - th - margin));
      if (x !== pos.x || y !== pos.y) await win.setPosition(new PhysicalPosition(x, y)).catch(() => {});
      cachedPos = { x, y };
    } else {
      await clampTrayIntoWorkArea();
    }
  } catch { /* 对齐失败下轮自愈/唤起再修 */ }
}
function clamp(v: number, lo: number, hi: number) { return Math.min(Math.max(v, lo), hi); }
// 图标贴边位置：贴靠边内侧留边距，另一轴对齐完整窗口中心并钳制在工作区内
function iconPosFor(edge: DockEdge, wa: { position: { x: number; y: number }; size: { width: number; height: number } },
  icon: number, margin: number, cx: number, cy: number) {
  let x = clamp(Math.round(cx - icon / 2), wa.position.x + margin, wa.position.x + wa.size.width - icon - margin);
  let y = clamp(Math.round(cy - icon / 2), wa.position.y + margin, wa.position.y + wa.size.height - icon - margin);
  if (edge === "left") x = wa.position.x + margin;
  if (edge === "right") x = wa.position.x + wa.size.width - icon - margin;
  if (edge === "top") y = wa.position.y + margin;
  if (edge === "bottom") y = wa.position.y + wa.size.height - icon - margin;
  return { x, y };
}
async function dockToEdge(force = false) {
  if (dockTransition) { pendingTrayAction = "collapse"; return; }
  if (dockedEdge.value || (!force && dockBusy())) return;
  const gen = ++dockGen;
  dockTransition = true;
  const win = getCurrentWindow();
  try {
    // force 是用户点「收起」：窗口明明在眼前，isVisible IPC 失败/误报
    // 不能把收起判死（旧版 catch=>false 直接返回，正是收起失败来源）
    if (!force && !(await win.isVisible().catch(() => true))) { dockTransition = false; return; }
    const scale = await win.scaleFactor().catch(() => cachedScale);
    const sc0 = scale || 1;
    const pos = await win.outerPosition().catch((e) => {
      lastDockFail = `dock outerPosition: ${String(e)}`;
      return cachedPos || { x: 0, y: 0 };
    });
    const size = await win.outerSize().catch((e) => {
      lastDockFail = `dock outerSize: ${String(e)}`;
      return {
        width: Math.round(window.innerWidth * sc0),
        height: Math.round(window.innerHeight * sc0),
      };
    });
    const mon = await currentMonitor().catch((e) => {
      lastDockFail = `dock currentMonitor: ${String(e)}`;
      return null;
    });
    if (gen !== dockGen) { lastDockFail = "dock gen changed"; return; }
    // 显示器拿不到用缓存工作区，再不行用屏幕可用区估算，不直接放弃
    const wa = mon?.workArea || cachedWorkArea || {
      position: { x: 0, y: 0 },
      size: {
        width: Math.round((window.screen?.availWidth || 1920) * sc0),
        height: Math.round((window.screen?.availHeight || 1080) * sc0),
      },
    };
    cachedWorkArea = wa;
    const sc = scale || 1; cachedScale = sc;
    const icon = Math.round(DOCK_ICON_LOGICAL * sc);
    const margin = Math.round(DOCK_ICON_MARGIN * sc);
    const edge: DockEdge = "right";
    // 只在完整尺寸时记 fullSize，图标尺寸绝不冒充完整尺寸
    if (size.width > 120 * sc) fullSize = { width: size.width, height: size.height };
    const fs = fullSize || { width: Math.round(340 * sc), height: Math.round(528 * sc) };
    fullPos = {
      x: wa.position.x + wa.size.width - fs.width - margin,
      y: clamp(Math.round(pos.y + size.height / 2 - fs.height / 2), wa.position.y + margin, Math.max(wa.position.y + margin, wa.position.y + wa.size.height - fs.height - margin)),
    };
    const ip = iconPosFor(edge, wa, icon, margin, pos.x + size.width / 2, pos.y + size.height / 2);
    const ok = await animateTrayTo(ip.x, ip.y, icon, icon, gen);
    if (gen !== dockGen) { lastDockFail = "dock gen changed after animate"; return; }
    if (!ok) {
      // 动画失败直达兜底：直接设图标尺寸+右侧位置，不动画也要收起
      await win.setSize(new PhysicalSize(icon, icon)).catch(() => {});
      await win.setPosition(new PhysicalPosition(ip.x, ip.y)).catch(() => {});
      cachedPos = { x: ip.x, y: ip.y };
    }
    dockedEdge.value = edge;
    await alignTrayShape(true);
    void invoke("save_tray_position").catch(() => {}); // 后端按图标尺寸只存 iconY
    try {
      const cur = await cursorPosition();
      if (cur.x >= ip.x && cur.x <= ip.x + icon && cur.y >= ip.y && cur.y <= ip.y + icon) {
        dockSuppressUntilLeave = true;
      }
    } catch { /* 拿不到光标就靠冷却 */ }
  } catch (e) { lastDockFail = `dockToEdge: ${String(e)}`; }
  if (gen === dockGen) {
    dockTransition = false;
    dockCooldownUntil = Date.now() + DOCK_COOLDOWN_MS;
    iconHoverSince = 0;
    runPendingTrayAction();
  }
}
async function slideInTray() {
  lastInsideAt = Date.now();
  if (dockTransition) { pendingTrayAction = "expand"; return; }
  if (!dockedEdge.value) return;
  if (expandTimer) { clearTimeout(expandTimer); expandTimer = null; }
  const gen = ++dockGen;
  dockTransition = true;
  const win = getCurrentWindow();
  try {
    const [pos, cur, mon, scale] = await Promise.all([
      win.outerPosition(), cursorPosition().catch(() => null),
      currentMonitor().catch(() => null), win.scaleFactor().catch(() => cachedScale),
    ]);
    if (gen !== dockGen) return;
    const sc = scale || 1; cachedScale = sc;
    if (mon) cachedWorkArea = mon.workArea;
    const ts = {
      width: Math.max(fullSize?.width || 0, Math.round(340 * sc)),
      height: Math.max(fullSize?.height || 0, Math.round(528 * sc)),
    };
    fullSize = { ...ts };
    let target = fullPos ? { ...fullPos } : { x: pos.x, y: pos.y };
    if (mon) {
      const wa = mon.workArea;
      if (cur) {
        const pad = Math.round(24 * sc);
        if (cur.x < target.x + pad) target.x = cur.x - pad;
        if (cur.x > target.x + ts.width - pad) target.x = cur.x - ts.width + pad;
        if (cur.y < target.y + pad) target.y = cur.y - pad;
        if (cur.y > target.y + ts.height - pad) target.y = cur.y - ts.height + pad;
      }
      target.x = clamp(target.x, wa.position.x, Math.max(wa.position.x, wa.position.x + wa.size.width - ts.width));
      target.y = clamp(target.y, wa.position.y, Math.max(wa.position.y, wa.position.y + wa.size.height - ts.height));
      fullPos = { ...target };
    }
    dockedEdge.value = null; // 内容先显示再长大，不闪透明空框
    const ok = await animateTrayTo(target.x, target.y, ts.width, ts.height, gen);
    if (!ok || gen !== dockGen) return;
    await alignTrayShape(false);
    void invoke("save_tray_position").catch(() => {}); // 后端按完整尺寸存 fullX/fullY
  } catch { dockedEdge.value = null; }
  if (gen === dockGen) {
    dockTransition = false;
    dockCooldownUntil = Date.now() + DOCK_COOLDOWN_MS;
    iconHoverSince = 0;
    lastInsideAt = Date.now();
    runPendingTrayAction();
  }
}
// 唤起分两种：expand=true 手动打开（左侧按钮/托盘菜单）完整显示；
// expand=false 截屏后静默唤起：只缩到右侧悬浮标，不弹预览，点击悬浮标才展开
async function onTraySummon(expand = true) {
  void refreshTrayCache();
  if (dockTransition) { pendingTrayAction = expand ? "expand" : "collapse"; return; }
  if (!expand) {
    await refresh().catch(() => {}); // 更新批次数据
    if (!dockedEdge.value) {
      // 后端静默唤起时已把隐藏窗口设成右侧图标尺寸：直接认图标态，
      // 不能走 dockToEdge（会把 56px 误记为完整尺寸）
      try {
        const win = getCurrentWindow();
        const [size, scale, mon] = await Promise.all([
          win.outerSize(), win.scaleFactor().catch(() => 1), currentMonitor().catch(() => null),
        ]);
        const sc = scale || 1;
        if (size.width <= 120 * sc) {
          fullSize = { width: Math.round(340 * sc), height: Math.round(528 * sc) };
          if (mon) {
            const wa = mon.workArea;
            fullPos = {
              x: wa.position.x + wa.size.width - fullSize.width - Math.round(DOCK_ICON_MARGIN * sc),
              y: clamp(Math.round(wa.position.y + wa.size.height / 2 - fullSize.height / 2), wa.position.y, Math.max(wa.position.y, wa.position.y + wa.size.height - fullSize.height)),
            };
          }
          dockedEdge.value = "right";
          dockCooldownUntil = Date.now() + DOCK_COOLDOWN_MS;
          return;
        }
      } catch { /* fallthrough */ }
      await dockToEdge(true);
    }
    return;
  }
  summonGraceUntil = Date.now() + DOCK_IDLE_MS;
  lastInsideAt = Date.now();
  dockSuppressUntilLeave = false;
  try {
    const win = getCurrentWindow();
    const [pos, size, scale] = await Promise.all([
      win.outerPosition(), win.outerSize(), win.scaleFactor().catch(() => 1),
    ]);
    if (dockedEdge.value) {
      // 后端若已把窗口放回完整位置尺寸（隐藏态唤起），以当前位置为准；
      // 仍是图标尺寸则滑回完整小窗（截屏后主动唤起必须完整显示）
      if (size.width > 120 * (scale || 1)) {
        dockedEdge.value = null;
        await clampTrayIntoWorkArea();
        return;
      }
      await slideInTray();
      return;
    }
    if (size.width > 120 * (scale || 1)) {
      // 已是完整尺寸：钳回工作区内稳稳停住，不自动缩回
      await clampTrayIntoWorkArea();
      return;
    }
  } catch { /* fallthrough */ }
  await slideInTray();
}
// ===== 悬浮标拖动：pointerdown 同步记起点+捕获指针，快速点击不丢；
// move rAF 合并只沿右侧上下；松手吸附右侧并保存 iconY；pointercancel 清理不误展开 =====
let iconDrag: { sx: number; sy: number; wx: number; wy: number; scale: number; moved: boolean; pointerId: number; el: HTMLElement | null; raf: number; ly: number } | null = null;
function onIconPointerDown(e: PointerEvent) {
  if (e.button !== 0 || !dockedEdge.value) return;
  e.preventDefault();
  if (expandTimer) { clearTimeout(expandTimer); expandTimer = null; }
  if (dockTransition) { pendingTrayAction = "expand"; return; }
  const el = e.currentTarget as HTMLElement;
  try { el.setPointerCapture(e.pointerId); } catch { /* 捕获失败靠 window 事件兜底 */ }
  const sc = cachedScale || 1;
  iconDrag = {
    sx: e.screenX, sy: e.screenY,
    wx: cachedPos?.x ?? Math.round((e.screenX - e.offsetX) * sc),
    wy: cachedPos?.y ?? Math.round((e.screenY - e.offsetY) * sc),
    scale: sc, moved: false, pointerId: e.pointerId, el, raf: 0, ly: e.screenY,
  };
  void refreshTrayCache().then(() => {
    if (iconDrag && !iconDrag.moved && cachedPos) {
      iconDrag.wx = cachedPos.x; iconDrag.wy = cachedPos.y; iconDrag.scale = cachedScale || iconDrag.scale;
    }
  });
}
function onIconPointerMove(e: PointerEvent) {
  if (!iconDrag || e.pointerId !== iconDrag.pointerId) return;
  iconDrag.ly = e.screenY;
  if (iconDrag.raf) return;
  iconDrag.raf = requestAnimationFrame(() => {
    const d = iconDrag; if (!d) return; d.raf = 0;
    const dy = (d.ly - d.sy) * d.scale;
    if (!d.moved && Math.abs(dy) < 4) return;
    d.moved = true;
    const ny = Math.round(d.wy + dy);
    cachedPos = { x: d.wx, y: ny };
    void getCurrentWindow().setPosition(new PhysicalPosition(Math.round(d.wx), ny)).catch(() => {});
  });
}
async function snapIconToEdge() {
  dockSuppressUntilLeave = true;
  const gen = ++dockGen;
  dockTransition = true;
  try {
    const win = getCurrentWindow();
    const [pos, mon, scale] = await Promise.all([
      win.outerPosition(), currentMonitor(), win.scaleFactor().catch(() => cachedScale),
    ]);
    if (gen !== dockGen) return;
    if (!mon) return;
    const wa = mon.workArea; cachedWorkArea = wa;
    const sc = scale || 1; cachedScale = sc;
    const icon = Math.round(DOCK_ICON_LOGICAL * sc);
    const margin = Math.round(DOCK_ICON_MARGIN * sc);
    const cy = pos.y + icon / 2;
    const ip = iconPosFor("right", wa, icon, margin, pos.x + icon / 2, cy);
    const fs = fullSize || { width: Math.round(340 * sc), height: Math.round(528 * sc) };
    fullPos = {
      x: wa.position.x + wa.size.width - fs.width - margin,
      y: clamp(Math.round(cy - fs.height / 2), wa.position.y + margin, Math.max(wa.position.y + margin, wa.position.y + wa.size.height - fs.height - margin)),
    };
    dockedEdge.value = "right";
    const ok = await animateTrayTo(ip.x, ip.y, icon, icon, gen);
    if (!ok || gen !== dockGen) return;
    await alignTrayShape(true);
    void invoke("save_tray_position").catch(() => {}); // 保存拖完的 iconY，下次静默唤起回这里
  } catch { /* 吸附失败自愈轮询兜底 */ }
  if (gen === dockGen) {
    dockTransition = false;
    dockCooldownUntil = Date.now() + DOCK_COOLDOWN_MS;
    runPendingTrayAction();
  }
}
function endIconDrag(cancelled: boolean) {
  const drag = iconDrag; iconDrag = null;
  if (drag?.raf) cancelAnimationFrame(drag.raf);
  if (drag?.el) { try { drag.el.releasePointerCapture(drag.pointerId); } catch { /* 已释放 */ } }
  if (!drag) return;
  lastInsideAt = Date.now();
  if (!drag.moved) {
    if (!cancelled) void slideInTray(); // 没拖动算点击，立即展开
    return;
  }
  void snapIconToEdge();
}
function onIconPointerUp(e: PointerEvent) { if (!iconDrag || e.pointerId === iconDrag.pointerId) endIconDrag(false); }
function onIconPointerCancel(e: PointerEvent) { if (!iconDrag || e.pointerId === iconDrag.pointerId) endIconDrag(true); }
let idleCheckAt = 0;
async function dockPoll() {
  // 展开态闲置收悬浮标：鼠标离开小窗满 3 分钟且没在操作，自动缩成右侧悬浮标；
  // 鼠标在小窗上/有菜单/拖动中不收，新截图静默唤起悬浮标、点悬浮标展开
  if (!dockedEdge.value) {
    const now = Date.now();
    if (now - idleCheckAt < 2000 || dockTransition || headDrag || iconDrag) return;
    idleCheckAt = now;
    if (dockBusy() || packMenu.value || confirmMsg.value) { lastInsideAt = now; return; }
    try {
      const win = getCurrentWindow();
      if (!(await win.isVisible().catch(() => false))) return;
      const [pos, size, cur] = await Promise.all([win.outerPosition(), win.outerSize(), cursorPosition()]);
      const inside = cur.x >= pos.x && cur.x <= pos.x + size.width && cur.y >= pos.y && cur.y <= pos.y + size.height;
      if (inside) { lastInsideAt = now; return; }
      if (now - lastInsideAt >= 180000 && now >= summonGraceUntil) await dockToEdge(true);
    } catch { /* 轮询失败静默 */ }
    return;
  }
  // 悬浮标态：拖动/过渡期自愈停用，防把正在拖的图标拽回去闪烁
  if (iconDrag || headDrag) return;
  if (dockPollInFlight || dockTransition) return;
  if (Date.now() < dockCooldownUntil) { lastInsideAt = Date.now(); return; }
  dockPollInFlight = true;
  const win = getCurrentWindow();
  try {
    if (!(await win.isVisible().catch(() => false))) return;
    const [pos, size, cur] = await Promise.all([win.outerPosition(), win.outerSize(), cursorPosition()]);
    if (dockTransition || iconDrag || !dockedEdge.value) return; // IPC 期间状态已变，本轮作废
    cachedPos = { x: pos.x, y: pos.y };
    // 悬浮标尺寸自愈：被撑大/拉不回时立刻拉回 56×56 并贴回右侧屏内
    const icon = Math.round(DOCK_ICON_LOGICAL * (cachedScale || 1));
    if (Math.abs(size.width - icon) > 2 || Math.abs(size.height - icon) > 2) {
      await alignTrayShape(true);
      return;
    }
    const stay = 18;
    const insideStay = cur.x >= pos.x - stay && cur.x <= pos.x + size.width + stay
      && cur.y >= pos.y - stay && cur.y <= pos.y + size.height + stay;
    if (!insideStay) {
      dockSuppressUntilLeave = false;
      iconHoverSince = 0;
      if (expandTimer) { clearTimeout(expandTimer); expandTimer = null; }
      return;
    }
    lastInsideAt = Date.now();
    iconHoverSince = 0; // 悬停不展开，只有点击才展开
  } catch { /* 轮询失败静默 */ } finally { dockPollInFlight = false; }
}

async function restoreFullBeforeClose() {
  // 关闭/隐藏前先存当前形态位置（后端按尺寸判：图标只存 iconY、完整存 full），
  // 再回完整位置尺寸，绝不把图标坐标存成小窗位置
  dockGen++; // 作废进行中的动画
  pendingTrayAction = null;
  if (expandTimer) { clearTimeout(expandTimer); expandTimer = null; }
  await withTimeout(invoke("save_tray_position"), 600).catch(() => {});
  if (dockedEdge.value && fullPos) {
    const win = getCurrentWindow();
    if (fullSize) await win.setSize(new PhysicalSize(fullSize.width, fullSize.height)).catch(() => {});
    await win.setPosition(new PhysicalPosition(fullPos.x, fullPos.y)).catch(() => {});
    cachedPos = { ...fullPos };
  }
  dockedEdge.value = null;
  dockTransition = false;
}
/** 用户点 × / Esc：真关闭小窗（窗口销毁，不留悬浮标、不在后台启用）；再打开时后端重建。 */
async function closePanel() {
  // 每一步带超时：旧版 await save_tray_position/close_tray 无超时，
  // 任一 invoke 卡住或失败被 catch 吞掉，用户点关闭就没反应
  await withTimeout(restoreFullBeforeClose(), 800).catch((e) => {
    logErr("close-restore", `关闭前恢复失败: ${String(e)}`);
  });
  try {
    await withTimeout(invoke("close_tray"), 1500);
  } catch (e) {
    logErr("close", `close_tray 失败: ${String(e)}，前端强制 destroy`);
    const win = getCurrentWindow();
    await win.close().catch(() => {});
    await (win as unknown as { destroy?: () => Promise<void> }).destroy?.().catch(() => {});
  }
}
/** 截屏等流程临时让开：只收起不销毁，截完后端重新打开（悬浮标/完整小窗）。 */
async function hide() {
  await withTimeout(restoreFullBeforeClose(), 800).catch(() => {});
  await withTimeout(invoke("hide_tray"), 1000).catch((e) => {
    logErr("hide", `hide_tray 失败: ${String(e)}`);
  });
  await getCurrentWindow().hide().catch(() => {});
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") void closePanel();
  else if (e.key === "ArrowLeft") stepPreview(-1);
  else if (e.key === "ArrowRight") stepPreview(1);
}

// ===== 快捷操作区（定版）：一排 框选截屏 / 贴图 / 录屏 / 更多 =====
// 整屏 / 长截图 / 延时 / 固定区域 / 区域录屏 / 按标记切段收进「更多」，固定区域悬停预览不变
// 全部经 tray-quick-action 事件通知主窗走现有流程；除「截取整屏」外点完隐藏小窗不挡画面，
// 「截取整屏」截当前画面原样，小窗保持显示、会出现在截图里
const recording = ref(false);
const recStopping = ref(false);
const recElapsedSec = ref(0);
function fmtRecElapsed(sec: number) { const t = Math.max(0, Math.floor(sec)); return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`; }
const quickMenu = ref<"" | "more">("");
const longDirMenu = ref(false); // 手动方向备用折叠
const longModeMenu = ref(false); // 右键长截图选自动/手动
function longMode(): "auto" | "manual" { try { return localStorage.getItem("annot.longMode") === "manual" ? "manual" : "auto"; } catch { return "auto"; } }
function setLongMode(m: "auto" | "manual") { try { localStorage.setItem("annot.longMode", m); } catch { /* ignore */ } longModeMenu.value = false; say(m === "manual" ? "长截图已切手动：框选后自己滚，Enter 结束" : "长截图已切自动：框选后自己滚自己拼"); }
// 固定区域右键菜单：微调 / 删除（都交主窗走现有流程，删除在主窗弹确认卡）
const presetMenu = ref<{ x: number; y: number; id: string; name: string } | null>(null);
function openPresetMenu(e: MouseEvent, pr: (typeof presets.value)[number]) {
  e.preventDefault(); e.stopPropagation();
  hideRegionPreview();
  presetMenu.value = { x: Math.min(e.clientX, window.innerWidth - 160), y: Math.min(e.clientY, window.innerHeight - 110), id: pr.id, name: pr.name || "未命名区域" };
}
const presets = ref<{ id: string; name: string; hotkey?: string; monitor?: number; x1?: number; y1?: number; x2?: number; y2?: number }[]>([]);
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
  try {
    const st = await invoke<{ recording: boolean; stopping: boolean; elapsedSec?: number }>("recording_bar_status");
    recording.value = st.recording || st.stopping;
    recStopping.value = st.stopping;
    if (recording.value && st.elapsedSec) recElapsedSec.value = st.elapsedSec;
    if (!recording.value) recElapsedSec.value = 0;
  } catch { /* ignore */ }
}
async function loadPresets() {
  try {
    const st = await invoke<{ regionPresets?: typeof presets.value; shortcuts?: Record<string, string> }>("get_settings");
    // 内容没变不换数组：3 秒轮询换新对象会让更多菜单条目重渲染，
    // 鼠标正悬停时 mouseleave/mouseenter 错乱，预览框出不来或收不回
    if (JSON.stringify(st.regionPresets || []) !== JSON.stringify(presets.value)) presets.value = st.regionPresets || [];
    if (JSON.stringify(st.shortcuts || {}) !== JSON.stringify(shortcuts.value)) shortcuts.value = st.shortcuts || {};
  } catch { presets.value = []; }
}
// 小窗按钮规矩（2026-12-24 用户定）：除「主窗」按钮（及点放大进画布）外一律不弹主窗，点了直接干活。
// - 截屏/录屏类（overlay/full/fixed/fixed-rec/record/long）：小窗常驻或交主窗后台处理，不弹主窗。
// - 小窗内完成（收起贴边/切换/贴图/复制/删除/批量删/清空/拖出/撤销/删固定区域）：不弹主窗。
// - 需主窗界面（自由拼接/管理·微调固定区域/打包未配置）：排队意图+提示点「主窗」，不自动弹。
// - 按标记切段只留主窗（录音/录像页），小窗「更多」不再有此入口。
// ===== 低内存常驻处理：主窗不存在时小窗接手截屏/录屏/热键，截完只进小窗不建主窗 =====
async function mainExists(): Promise<boolean> {
  try { return await invoke<boolean>("main_window_exists"); } catch { return true; }
}
interface CaptureCfg { delaySec: number; monitorMode: string; saveHistory: boolean; flash: boolean; autoCopy: boolean }
async function captureCfg(): Promise<CaptureCfg> {
  try {
    const st = await invoke<{ capture?: Partial<CaptureCfg> }>("get_settings");
    return { delaySec: 3, monitorMode: "cursor", saveHistory: true, flash: true, autoCopy: true, ...(st.capture || {}) };
  } catch { return { delaySec: 3, monitorMode: "cursor", saveHistory: true, flash: true, autoCopy: true }; }
}
async function residentSaveShot(dataUrl: string, width: number, height: number, source: string, original = true) {
  const cfg = await captureCfg();
  const path = await invoke<string>("save_canvas_png", { dataUrl });
  const failures: string[] = [];
  try { await invoke("add_batch_item", { path, width, height, kind: "image", original }); }
  catch (e) { failures.push("加入小窗失败：" + e); }
  await invoke("show_tray", { expand: false }).catch(() => {});
  if (cfg.saveHistory) {
    try { await invoke("save_asset", { path, thumb: path, width, height, source, meta: JSON.stringify({ original }) }); }
    catch (e) { failures.push("写入历史库失败：" + e); }
  }
  void emit("assets-changed").catch(() => {});
  await refresh();
  let note = "";
  if (cfg.autoCopy) {
    try { await invoke<string>("copy_image_to_clipboard", { dataUrl }); note = "，已复制到剪贴板，可直接粘贴"; }
    catch (e) { note = `，自动复制失败（${e}），截图已保存`; }
  }
  if (cfg.flash) invoke("trigger_flash").catch(() => {});
  // 任一子步骤失败只报失败，不再紧跟一句成功把失败盖掉
  if (failures.length) say(`截图文件已保存，但${failures.join("；")}${note}`);
  else say(`已截取 ${width}×${height} 并加入小窗${note}`);
}
async function residentFullShot() {
  try {
    const cfg = await captureCfg();
    const dataUrl = await invoke<string>("capture_full_base64", { monitor: cfg.monitorMode === "cursor" ? -1 : undefined });
    const img = new Image();
    await new Promise<void>((res, rej) => { img.onload = () => res(); img.onerror = () => rej(new Error("图片载入失败")); img.src = dataUrl; });
    await residentSaveShot(dataUrl, img.naturalWidth, img.naturalHeight, "full");
  } catch (e) { say("截屏失败：" + e); }
}
async function residentOverlay() {
  try {
    await hide();
    await new Promise((r) => setTimeout(r, 180));
    await invoke("open_overlay");
  } catch (e) { say("打开选区失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
}
async function residentDelay() {
  const cfg = await captureCfg();
  const sec = Math.max(0, Math.min(60, Math.round(cfg.delaySec ?? 3)));
  if (sec === 0) { await residentFullShot(); return; }
  try {
    await hide();
    await invoke("open_countdown", { seconds: sec });
  } catch (e) { say("启动延时截图失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
}
async function residentStartRecording(region: { monitor: number; x: number; y: number; width: number; height: number } | null) {
  const mic = localStorage.getItem("annot.recMic") !== "0";
  const sys = localStorage.getItem("annot.recSys") !== "0";
  if (!mic && !sys) { say("麦克风和系统声音都关着，先打开一个再录"); return; }
  try {
    await hide();
    await new Promise((r) => setTimeout(r, 260));
    const st = await invoke<{ systemAudioMessage: string; micMessage: string }>("start_recording", { systemAudio: sys, mic, fps: 12, region });
    recording.value = true;
    say(`录屏中：${st.systemAudioMessage}；${st.micMessage}。停止点小窗「停止」或托盘右键`);
  } catch (e) { say("启动录屏失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
}
async function residentRecordToggle() {
  if (recording.value) {
    try { await invoke("stop_recording_bar"); } catch (e) { say("停止录屏失败：" + e); }
  } else {
    await residentStartRecording(null);
  }
}
/** 主窗不存在时处理小窗快捷动作；返回 true 表示已处理不用再发主窗 */
async function residentQuick(action: string, extra: Record<string, string>): Promise<boolean> {
  if (await mainExists()) return false;
  if (action === "overlay") { await residentOverlay(); return true; }
  if (action === "full") { await residentFullShot(); return true; }
  if (action === "delay") { await residentDelay(); return true; }
  if (action === "record") { await residentRecordToggle(); return true; }
  if (action === "fixed" && extra.presetId) {
    try { await hide(); await invoke("capture_region_preset", { id: extra.presetId }); }
    catch (e) { say("固定区域截取失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
    return true;
  }
  if (action === "fixed-rec" && extra.presetId) {
    const pr = presets.value.find((x) => x.id === extra.presetId);
    if (!pr) { say("固定区域预设不存在，去主窗设置里重新添加"); return true; }
    await residentStartRecording({ monitor: pr.monitor || 0, x: pr.x1 || 0, y: pr.y1 || 0, width: (pr.x2 || 0) - (pr.x1 || 0), height: (pr.y2 || 0) - (pr.y1 || 0) });
    return true;
  }
  if (action === "long") { await residentLongOverlay(); return true; }
  return false;
}
// ===== 小窗常驻长截图：点长截图/热键直接框选采集，不建不弹主窗 =====
// 旧流程排队意图建主窗→主窗闪一下再最小化采集（2026-12-24 用户真机）。
// 现在采集循环住在小窗（常驻），悬浮条控制、拼接、入批次都在这里完成；
// 主窗里点长截图仍走主窗流程，靠 annot.longOwner 标记区分事件归属防双跑。
type LongDir = "up" | "down" | "left" | "right";
interface LongRegion { x: number; y: number; width: number; height: number; monitorX: number; monitorY: number; scaleFactor: number; direction?: string }
const LONG_BASE_FRAMES = 24;
let longBusy = false;
let longPaused = false;
let longStop = false;
let longCancel = false;
let longDir: LongDir = "down";
let longTotal = LONG_BASE_FRAMES;
let longCount = 0;
let longMessage = "";
let longHeight = 0;
let longPendingReturn: { axis: "vertical" | "horizontal"; sign: number; label: string } | null = null;
function longSleep(ms: number) { return new Promise((r) => setTimeout(r, ms)); }
function claimLong(owner: "tray" | "main") {
  try { localStorage.setItem("annot.longOwner", JSON.stringify({ owner, ts: Date.now() })); } catch { /* ignore */ }
}
function syncLongBarTray() {
  invoke("update_long_bar", { count: longCount, total: longTotal, paused: longPaused, direction: longDir, message: longMessage, height: longHeight }).catch(() => {});
}
async function residentLongOverlay(presetDir?: LongDir) {
  if (longBusy) { say("长截图正在采集，用悬浮条暂停/停止"); return; }
  // 自动截预选方向：框选确认后直接按此方向小步自动滚动到边，不用再点框边箭头
  try {
    if (presetDir) localStorage.setItem("annot.longPresetDir", presetDir);
    else localStorage.removeItem("annot.longPresetDir");
  } catch { /* ignore */ }
  claimLong("tray");
  try { localStorage.setItem("annot.longClaim", String(Date.now())); } catch { /* ignore */ }
  try {
    await hide();
    await longSleep(180);
    await invoke("open_overlay", { mode: "long" });
  } catch (e) { say("打开长截图选区失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
}
function handleLongBarTray(action: string, direction?: string) {
  if (!longBusy) return;
  if (action === "pause") { longPaused = true; longMessage = "已暂停，可手动滚动或换方向"; }
  else if (action === "resume") { longPaused = false; longMessage = longPendingReturn ? `继续后先${longPendingReturn.label}` : ""; }
  else if (action === "stop") { longStop = true; longPaused = false; }
  else if (action === "cancel") { longCancel = true; longPaused = false; }
  else if (action === "dir" && (direction === "up" || direction === "down" || direction === "left" || direction === "right")) {
    if (!longPaused) return;
    const prev = longDir;
    const prevVert = prev === "up" || prev === "down";
    const nextVert = direction === "up" || direction === "down";
    longDir = direction;
    if (prevVert !== nextVert && longCount >= 2) {
      // 换轴开新列/新行：继续后先自动回起点（顶部/最左），右侧列行对齐，
      // 不在底部空白处向右截（2026-12-24 费用表真机）；帧数上限同步放宽一列
      longPendingReturn = prevVert
        ? { axis: "vertical", sign: prev === "down" ? -1 : 1, label: prev === "down" ? "回到顶部" : "回到底部" }
        : { axis: "horizontal", sign: prev === "right" ? -1 : 1, label: prev === "right" ? "回到最左" : "回到最右" };
      longTotal = Math.min(72, longTotal + LONG_BASE_FRAMES);
      longMessage = `已换${direction === "right" ? "→" : direction === "left" ? "←" : direction === "down" ? "↓" : "↑"}，继续后先${longPendingReturn.label}再截新列`;
    } else {
      longPendingReturn = null;
      longMessage = "已换方向，点继续采集";
    }
  }
  syncLongBarTray();
}
async function residentLongCapture(region: LongRegion, scroll: LongDir) {
  if (longBusy) return;
  claimLong("tray");
  longBusy = true; longPaused = false; longStop = false; longCancel = false;
  longDir = scroll; longTotal = LONG_BASE_FRAMES; longCount = 0; longMessage = ""; longHeight = 0;
  const manual = longMode() === "manual";
  longPendingReturn = null;
  const shots: string[] = [];
  const dirs: LongDir[] = [];
  const cx = Math.round(region.monitorX + (region.x + region.width / 2) * region.scaleFactor);
  const cy = Math.round(region.monitorY + (region.y + region.height / 2) * region.scaleFactor);
  const grab = () => invoke<{ path: string; width: number; height: number }>("capture_region", { x: region.x, y: region.y, width: region.width, height: region.height });
  const scrollStep = (axis: "vertical" | "horizontal", sign: number) =>
    invoke<{ sent: boolean; message: string }>("auto_scroll_step", { direction: axis, notches: 1 * sign, x: cx, y: cy });
  try {
    await hide();
    await longSleep(260);
    const first = await grab();
    shots.push(first.path); longCount = 1;
    let prev = first.path;
    let sameRun = 0;
    longHeight = first.height;
    await invoke("show_long_bar", { count: 1, total: longTotal, paused: false, direction: longDir, message: manual ? "手动模式：自己滚动页面，Enter 结束" : "", height: longHeight }).catch(() => {});
    while (shots.length < longTotal) {
      if (longCancel || longStop) break;
      if (longPaused) { await longSleep(150); continue; }
      if (!manual) {
        // PixWit 式：鼠标移出选区暂停，移回继续
        const cur = await cursorPosition().catch(() => null);
        if (cur) {
          const rx = region.monitorX + region.x * region.scaleFactor, ry = region.monitorY + region.y * region.scaleFactor;
          const rw = region.width * region.scaleFactor, rh = region.height * region.scaleFactor;
          if (cur.x < rx || cur.x > rx + rw || cur.y < ry || cur.y > ry + rh) {
            if (longMessage !== "鼠标移出选区已暂停，移回继续") { longMessage = "鼠标移出选区已暂停，移回继续"; syncLongBarTray(); }
            await longSleep(200); continue;
          }
          if (longMessage === "鼠标移出选区已暂停，移回继续") { longMessage = ""; syncLongBarTray(); }
        }
      }
      if (longPendingReturn) {
        // 自动回起点：反向滚动直到画面连续不变（到顶/到最左），不抓帧
        const ret: { axis: "vertical" | "horizontal"; sign: number; label: string } = longPendingReturn;
        longPendingReturn = null;
        longMessage = `正在${ret.label}…`;
        syncLongBarTray();
        let retPrev = prev;
        let retSame = 0;
        for (let k = 0; k < 160 && !longStop && !longCancel && !longPaused; k++) {
          const st = await scrollStep(ret.axis, ret.sign);
          if (!st.sent) break;
          await longSleep(650);
          const t = await grab();
          const same = await invoke<boolean>("files_same", { a: retPrev, b: t.path }).catch(() => false);
          retPrev = t.path;
          if (same) { retSame += 1; if (retSame >= 2) break; } else retSame = 0;
        }
        if (longPaused) { longPendingReturn = ret; continue; }
        prev = retPrev;
        longMessage = `${ret.label}完成，截新列中`;
        syncLongBarTray();
        if (longStop || longCancel) break;
      }
      const dir = longDir;
      const horizontal = dir === "left" || dir === "right";
      const sign = dir === "up" || dir === "left" ? -1 : 1;
      if (!manual) {
        const st = await scrollStep(horizontal ? "horizontal" : "vertical", sign);
        if (!st.sent) break; // 滚不动自动停，直接拼接（QQ 式）
      }
      await longSleep(500); // PixWit 式每 0.5 秒滚一次/采一帧
      const r = await grab();
      const same = await invoke<boolean>("files_same", { a: prev, b: r.path }).catch(() => false);
      if (same) {
        sameRun += 1;
        if (!manual && sameRun >= 3) break; // 自动：画面连续不变=滚到底自动停；手动等 Enter
      } else {
        sameRun = 0;
        shots.push(r.path);
        dirs.push(dir);
        prev = r.path;
        longCount = shots.length;
        // 控制条显示真高度：实测当前拼接高度（不落盘）
        try {
          const pv = await invoke<{ height: number; width: number }>("stitch_files", { paths: shots, direction: "vertical", adjusts: [], save: false, directions: dirs });
          longHeight = horizontal ? pv.width : pv.height;
        } catch { /* 高度测不到不阻断采集 */ }
        syncLongBarTray();
      }
    }
  } catch (e) {
    say("长截图采集失败：" + e);
  } finally {
    await invoke("hide_long_bar").catch(() => {});
    longBusy = false; longPaused = false;
  }
  if (longCancel) { say("已取消长截图，未拼接"); await invoke("show_tray", { expand: false }).catch(() => {}); return; }
  if (shots.length < 2) { say(`只抓到 ${shots.length} 屏，目标页面可能未响应滚动`); await invoke("show_tray", { expand: true }).catch(() => {}); return; }
  try {
    const r = await invoke<{ dataUrl: string; savedPath: string; width: number; height: number; screens: number }>("stitch_files", {
      paths: shots, direction: "vertical", adjusts: [], save: true, directions: dirs,
    });
    const failures: string[] = [];
    if (r.savedPath) {
      // 存拼接会话（各屏原图+逐段方向）：长图放大进画布后「调整拼接」靠它微调拼缝/屏标签
      try { localStorage.setItem("annot.longSession", JSON.stringify({ savedPath: r.savedPath, shots, dirs, ts: Date.now() })); } catch { /* ignore */ }
      try { await invoke("add_batch_item", { path: r.savedPath, width: r.width, height: r.height, kind: "image", original: true }); } // 长图第一次拼好未编辑，标「原」
      catch (e) { failures.push("加入小窗失败：" + e); }
      // PixWit 式完成：自动贴图 + 复制 + 存历史
      try { await invoke("save_asset", { path: r.savedPath, thumb: r.savedPath, width: r.width, height: r.height, source: "long", meta: JSON.stringify({ screens: r.screens, original: true }) }); }
      catch (e) { failures.push("写入历史库失败：" + e); }
      if (r.dataUrl) {
        try { await invoke("copy_image_to_clipboard", { dataUrl: r.dataUrl }); }
        catch (e) { failures.push("复制到剪贴板失败：" + e); }
        try { await invoke("pin_image", { dataUrl: r.dataUrl, width: r.width, height: r.height }); }
        catch (e) { failures.push("贴图失败：" + e); }
      }
    } else {
      failures.push("拼接没返回保存路径，未进小窗");
    }
    void emit("assets-changed").catch(() => {});
    await refresh();
    await invoke("show_tray", { expand: false }).catch(() => {});
    // 任一子步骤失败只报失败，不再报「已进小窗」把失败盖掉
    if (failures.length) say(r.savedPath ? `长截图已拼好并保存到 ${r.savedPath}，但${failures.join("；")}` : `长截图拼接失败：${failures.join("；")}`);
    else say(`长截图拼好：${r.screens} 屏 → ${r.width}×${r.height}，已进小窗`);
  } catch (e) {
    say("长截图拼接失败：" + e);
    await invoke("show_tray", { expand: true }).catch(() => {});
  }
}
// 小窗常驻取字（主窗不存在时）：框选→识别→全文复制，不建主窗
async function residentOcrOverlay() {
  try { localStorage.setItem("annot.ocrClaim", String(Date.now())); } catch { /* ignore */ }
  try {
    await hide();
    await longSleep(180);
    await invoke("open_overlay", { mode: "ocr" });
  } catch (e) { say("打开取字框选失败：" + e); await invoke("show_tray", { expand: true }).catch(() => {}); }
}
// OCR 行组装：优先用后端按行列组装好的 fullText（行内列间制表符/空格分隔），
// 只 trim 行首尾、保留行内分隔，表格粘贴才不粘连；fullText 为空才回退逐块拼行。
function ocrLinesFromResp(fullText?: string | null, blocks?: { text?: string }[] | null): string[] {
  const ft = String(fullText || "");
  if (ft.trim()) return ft.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
  return (blocks || []).map((b) => String(b?.text || "").trim()).filter(Boolean);
}
async function residentOcrCrop(p: { dataUrl: string; width: number; height: number; ocrDataUrl?: string }) {
  try {
    const st = await invoke<{ ocr?: { engine?: string } }>("get_settings").catch(() => ({} as { ocr?: { engine?: string } }));
    // 优先用框选层外扩 6px 的图识别，选区贴边不切字；旧载荷回退原图
    const r = await invoke<{ fullText?: string; blocks?: { text?: string }[] }>("ocr_image_base64", { dataUrl: p.ocrDataUrl || p.dataUrl, engine: st.ocr?.engine || null });
    const text = ocrLinesFromResp(r.fullText, r.blocks).join("\n");
    await invoke("show_tray", { expand: false }).catch(() => {});
    if (!text) { say("没识别到文字，换个区域再试"); return; }
    try { await navigator.clipboard.writeText(text); say(`已取字 ${text.length} 字并复制到剪贴板，可直接粘贴`); }
    catch { say("已取字但复制失败：" + text.slice(0, 60)); }
  } catch (e) {
    await invoke("show_tray", { expand: true }).catch(() => {});
    say("取字失败：" + e);
  }
}
async function registerResidentListeners() {
  const guard = async () => !(await mainExists());
  try {
    await listen("global-hotkey-shot", async () => { if (await guard()) await residentOverlay(); });
    await listen<{ action: string }>("global-hotkey-action", async (ev) => {
      const a = ev.payload.action;
      // 长截图热键小窗常驻接管（主窗在不在都不弹主窗）；取字主窗不在时小窗接管
      if (a === "longShot") { await residentLongOverlay(); return; }
      if (a === "directOcr" && !(await mainExists())) { await residentOcrOverlay(); return; }
      if (!(await guard())) return;
      if (a === "fullShot") await residentFullShot();
      else if (a === "delayShot") await residentDelay();
      else if (a === "recordToggle") await residentRecordToggle();
      else if (a === "pinClipboard") {
        say("正在贴图置顶…");
        try { await invoke("pin_clipboard_image"); say("剪贴板图片已贴图置顶"); } catch (e) { say(String(e)); }
      }
    });
    await listen("tray-start-recording", async () => { if (await guard()) await residentStartRecording(null); });
    await listen<string>("tray-start-region-recording", async (ev) => {
      if (!(await guard())) return;
      await loadPresets();
      const pr = presets.value.find((x) => x.id === ev.payload);
      if (!pr) { say("固定区域预设不存在，去主窗设置里重新添加"); return; }
      await residentStartRecording({ monitor: pr.monitor || 0, x: pr.x1 || 0, y: pr.y1 || 0, width: (pr.x2 || 0) - (pr.x1 || 0), height: (pr.y2 || 0) - (pr.y1 || 0) });
    });
    await listen<{ dataUrl: string; width: number; height: number; annotated?: boolean }>("overlay-cropped", async (ev) => {
      if (!(await guard())) return;
      try { await residentSaveShot(ev.payload.dataUrl, ev.payload.width, ev.payload.height, "overlay", !ev.payload.annotated); }
      catch (e) { say("接收选区失败：" + e); }
    });
    await listen<{ path: string; width: number; height: number }>("overlay-saved", async (ev) => {
      if (!(await guard())) return;
      await refresh();
      void emit("assets-changed").catch(() => {});
      const cfg = await captureCfg();
      let note = "";
      if (cfg.autoCopy) {
        try {
          const dataUrl = await invoke<string>("read_image_base64", { path: ev.payload.path });
          await invoke<string>("copy_image_to_clipboard", { dataUrl });
          note = "，已复制到剪贴板";
        } catch (e) { note = `，自动复制失败（${e}）`; }
      }
      say(`已保存并入库（${ev.payload.width}×${ev.payload.height}）${note}`);
    });
    await listen<{ name: string; dataUrl: string; width: number; height: number }>("region-captured", async (ev) => {
      if (!(await guard())) return;
      try { await residentSaveShot(ev.payload.dataUrl, ev.payload.width, ev.payload.height, "region"); }
      catch (e) { say("接收固定区域截图失败：" + e); }
    });
    await listen<number>("countdown-fire", async () => {
      if (!(await guard())) return;
      await new Promise((r) => setTimeout(r, 140));
      await residentFullShot();
    });
    await listen("countdown-cancelled", async () => { if (await guard()) say("已取消延时截图"); });
    await listen<{ savedPath?: string; videoPath?: string; message?: string }>("recording-finished", async (ev) => {
      if (!(await guard())) return;
      const vp = ev.payload.savedPath || ev.payload.videoPath;
      if (vp) {
        try { await invoke("add_batch_item", { path: vp, width: 0, height: 0, kind: "video" }); } catch { /* ignore */ }
      }
      recording.value = false;
      await refresh();
      await invoke("show_tray", { expand: false }).catch(() => {});
      say(ev.payload.message || "录屏已保存，进小窗视频里看");
    });
    await listen<string>("tray-toast", async (ev) => { if (await guard()) say(ev.payload); });
    await listen<{ action: string }>("overlay-action", async (ev) => {
      // 覆盖层工具条「长截图」直接进小窗常驻框选，不弹主窗；「历史库」需主窗界面
      if (ev.payload.action === "long") { await residentLongOverlay(); return; }
      if (!(await guard())) return;
      // 历史库在主窗：排队+提示点主窗，不自动弹（小窗规矩）
      await invoke("queue_main_intent", { intent: { type: "overlay-action", action: ev.payload.action } }).catch(() => {});
      say("历史库在主窗，点小窗上方「主窗」打开");
    });
    await listen("overlay-long-region", async (ev) => {
      // 小窗发起的长截图选区回传：小窗自己采集拼接；主窗发起的归主窗（owner 标记）
      let owner = "";
      try { owner = JSON.parse(localStorage.getItem("annot.longOwner") || "{}").owner || ""; } catch { /* ignore */ }
      if (owner !== "tray") return;
      const r = ev.payload as LongRegion;
      let scroll: LongDir = r.direction === "up" || r.direction === "left" || r.direction === "right" ? r.direction : "down";
      try {
        const preset = localStorage.getItem("annot.longPresetDir");
        if (preset === "up" || preset === "down" || preset === "left" || preset === "right") scroll = preset;
        localStorage.removeItem("annot.longPresetDir");
      } catch { /* ignore */ }
      await residentLongCapture(r, scroll);
    });
    await listen<{ action: string; direction?: string }>("long-bar-control", async (ev) => {
      let owner = "";
      try { owner = JSON.parse(localStorage.getItem("annot.longOwner") || "{}").owner || ""; } catch { /* ignore */ }
      if (owner === "tray") handleLongBarTray(ev.payload.action, ev.payload.direction);
    });
    await listen("overlay-ocr-crop", async (ev) => {
      if (!(await guard())) return;
      await residentOcrCrop(ev.payload as { dataUrl: string; width: number; height: number; ocrDataUrl?: string });
    });
  } catch { /* ignore */ }
}

// 多选拼接：自由拼接画布在主窗——排队意图+提示点「主窗」，不自动弹（小窗规矩）
const checkedImages = computed(() => items.value.filter((i) => checked.value.includes(i.id) && !isVideo(i)));
async function openCollage() {
  const paths = checkedImages.value.map((i) => i.path);
  if (paths.length < 2) { say("先勾选至少 2 张图片再拼接"); return; }
  try {
    await invoke("queue_main_intent", { intent: { type: "tray-collage", paths } }).catch(() => {});
    say(`已备好 ${paths.length} 张拼接，点小窗上方「主窗」打开自由拼接`);
  } catch (e) { say("打开拼接失败：" + e); }
}
// 底部「打包给 AI」：勾选了打勾选的，没勾打当前预览；交主窗走链接包流程，
/// 未配置时主窗弹到前面直达设置→AI 链接包六步卡（不虚）
const packSending = ref(false);
// 小窗打包进度：实际上传在主窗，进度事件广播过来，按钮本身变进度条跟到完成
interface PackProgress { stage: string; file: string; uploadedBytes: number; totalBytes: number; percent: number }
const packProgress = ref<PackProgress | null>(null);
let unlistenPackProgress: (() => void) | null = null;
let packStallTimer: ReturnType<typeof setTimeout> | null = null;
function packPct(): number {
  const p = packProgress.value;
  if (!p) return 5;
  if (p.stage === "keyframes") return 8;
  if (p.stage === "verify") return 96;
  if (p.stage === "done") return 100;
  return Math.max(0, Math.min(100, p.percent || 0));
}
function packBtnText(): string {
  const p = packProgress.value;
  if (!p) return "打包中…";
  if (p.stage === "keyframes") return "抽关键帧…";
  if (p.stage === "verify") return "验证链接…";
  if (p.stage === "done") return "打包完成";
  return `打包中 ${p.percent}%`;
}
function endPackProgress() {
  if (packStallTimer) { clearTimeout(packStallTimer); packStallTimer = null; }
  packSending.value = false;
  packProgress.value = null;
}
async function ensurePackProgressListener() {
  if (unlistenPackProgress) return;
  unlistenPackProgress = await listen<PackProgress>("ai-link-progress", (e) => {
    if (!packSending.value) return;
    packProgress.value = e.payload;
    if (packStallTimer) clearTimeout(packStallTimer);
    if (["done", "error", "failed", "cancelled"].includes(e.payload.stage)) {
      packStallTimer = setTimeout(endPackProgress, 700);
    } else {
      // 长时间没进度（主窗失败/未配置去设置了）：恢复按钮，不卡死
      packStallTimer = setTimeout(endPackProgress, 90000);
    }
  }).catch(() => null);
}
type PackScope = "none" | "marks" | "full";
interface PackTranscriptInfo { hasMarks: boolean; markCount: number; hasTranscript: boolean; marksText: string; fullText: string }
const packMenu = ref<{ paths: string[]; info: PackTranscriptInfo; scope: PackScope } | null>(null);
const isMediaItem = (it: BatchItem) => isVideo(it) || /\.(mp3|wav|m4a|aac|flac|ogg)$/i.test(it.path);
async function sendPack(paths: string[], scope?: PackScope) {
  if (packSending.value) return;
  packSending.value = true;
  try {
    // 主窗不存在时先把意图排队，建好主窗后它自己取；存在时事件直达
    const hasMain = await mainExists();
    if (!hasMain) await invoke("queue_main_intent", { intent: { type: "tray-pack", paths, scope: scope || null } }).catch(() => {});
    await emitTo("main", "tray-pack", { paths, scope }).catch(() => {});
    // 主窗已存在后台打包不弹；不存在排队意图，点「主窗」后自动打包（未配置直达设置六步卡），不自动弹
    say(hasMain ? "已交主窗后台打包，链接生成后自动复制" : "已排队打包，点小窗上方「主窗」后自动开始");
    if (hasMain) {
      // 按钮保持进度条跟主窗上传；8 秒没等到进度（未配置/失败）恢复
      await ensurePackProgressListener();
      if (packStallTimer) clearTimeout(packStallTimer);
      packStallTimer = setTimeout(() => { if (!packProgress.value) endPackProgress(); }, 8000);
    } else {
      packSending.value = false;
    }
  } catch (e) { say("打包失败：" + e); endPackProgress(); }
}
async function packForAi() {
  const targets = checked.value.length
    ? items.value.filter((i) => checked.value.includes(i.id))
    : preview.value ? [preview.value] : [];
  if (!targets.length) { say("先截一张图，或勾选要打包的项"); return; }
  const paths = targets.map((i) => i.path);
  // 图片直接打包不弹；视频/录音先弹小菜单选转写范围（与主窗同一套）
  if (!targets.some(isMediaItem)) { await sendPack(paths); return; }
  // 未配置对象存储先交主窗直达设置六步卡，不弹菜单让用户白选
  try {
    const st = await invoke<{ configured: boolean }>("ai_link_status");
    if (!st.configured) { await sendPack(paths, "none"); return; }
  } catch { /* 查不到照常弹菜单，主窗还会兜底 */ }
  let info: PackTranscriptInfo = { hasMarks: false, markCount: 0, hasTranscript: false, marksText: "", fullText: "" };
  // path 是批次副本，找转写要用原文件 source 对回录屏会话
  const lookup = targets.map((i) => i.source || i.path);
  try { info = await invoke<PackTranscriptInfo>("pack_transcript_info", { paths: lookup }); } catch { /* 查不到按无转写 */ }
  packMenu.value = { paths, info, scope: info.hasMarks && info.marksText.trim() ? "marks" : "none" };
}
async function confirmPackMenu() {
  const m = packMenu.value;
  if (!m) return;
  packMenu.value = null;
  await sendPack(m.paths, m.scope);
}
// 按标记切段只留主窗录音/录像页，小窗不再有入口（2026-12-24 用户定）
let regionPreviewTimer: ReturnType<typeof setTimeout> | null = null;
let regionHeartbeat: ReturnType<typeof setInterval> | null = null;
function stopRegionHeartbeat() {
  if (regionHeartbeat) { clearInterval(regionHeartbeat); regionHeartbeat = null; }
}
let regionHoverPreset: (typeof presets.value)[number] | null = null;
let regionHoverMoveAt = 0;
// mouseleave 兜底：元素被删/菜单重渲染/窗口切换时 mouseleave 可能不发，
// 心跳却一直续期把框钉在桌面。悬停期间监听 pointermove，
// 鼠标不在悬停条目上（或 2.5 秒没动静）就主动收框。
function onRegionHoverMove(e: PointerEvent) {
  if (!regionHoverPreset) return;
  const el = (e.target as HTMLElement | null)?.closest?.("[data-region-hover]");
  if (el && (el as HTMLElement).dataset.regionHover === regionHoverPreset.id) {
    regionHoverMoveAt = Date.now();
  } else {
    hideRegionPreview();
  }
}
function invokeShowRegionPreview(pr: (typeof presets.value)[number]) {
  void invoke("show_region_preview", {
    name: pr.name || "固定区域", monitor: pr.monitor || 0,
    x1: Math.round(pr.x1 || 0), y1: Math.round(pr.y1 || 0), x2: Math.round(pr.x2 || 0), y2: Math.round(pr.y2 || 0),
  }).catch((e) => { logErr("region-preview", "固定区域悬停预览显示失败：" + e); say("区域预览框显示失败"); });
}
function showRegionPreview(pr: (typeof presets.value)[number]) {
  if (regionHoverPreset?.id === pr.id && regionHeartbeat) { regionHoverMoveAt = Date.now(); return; }
  regionHoverPreset = pr;
  regionHoverMoveAt = Date.now();
  window.addEventListener("pointermove", onRegionHoverMove, true);
  void invoke("write_app_log", { level: "信息", module: "固定区域预览", message: `小窗悬停触发 name=${pr.name || ""} monitor=${pr.monitor || 0} x1=${pr.x1} y1=${pr.y1} x2=${pr.x2} y2=${pr.y2}` }).catch(() => {});
  if (regionPreviewTimer) clearTimeout(regionPreviewTimer);
  regionPreviewTimer = setTimeout(() => {
    if (regionHoverPreset !== pr) return;
    invokeShowRegionPreview(pr);
    // 悬停心跳：后端看门狗靠它判断还在悬停；心跳一停 1.2 秒内自动收框。
    // 每 800ms 顺带重显一次自愈：hide/show 都是 async 命令后端执行可能乱序，
    // 旧 hide 若后到把新框误杀，下一拍重显回来；移开后 regionHoverPreset 清空不再重显。
    stopRegionHeartbeat();
    let beats = 0;
    regionHeartbeat = setInterval(() => {
      void invoke("region_preview_heartbeat").catch(() => {});
      beats += 1;
      if (Date.now() - regionHoverMoveAt > 2500) { hideRegionPreview(); return; }
      if (beats % 2 === 0 && regionHoverPreset === pr) invokeShowRegionPreview(pr);
    }, 400);
  }, 60);
}
function hideRegionPreview() {
  regionHoverPreset = null;
  window.removeEventListener("pointermove", onRegionHoverMove, true);
  if (regionPreviewTimer) { clearTimeout(regionPreviewTimer); regionPreviewTimer = null; }
  stopRegionHeartbeat();
  void invoke("hide_region_preview").catch(() => { /* ignore */ });
  // 不再补发延迟 hide：后端代次已防旧 show 复活，延迟 hide 反而可能
  // async 乱序后到、误杀刚显示的新框（2026-12-24 悬停不出框嫌疑）
}
// 菜单收起/窗口失焦都收框，不等 mouseleave
watch(quickMenu, (v) => { if (!v) hideRegionPreview(); });
async function deletePresetInTray(id: string) {
  hideRegionPreview();
  const pr = presets.value.find((x) => x.id === id);
  if (!pr) { say("固定区域不存在"); return; }
  if (!(await askConfirm(`删除固定区域「${pr.name || "未命名"}」？`))) return;
  try {
    // 取完整设置只滤掉这一条再 patch 保存，不丢其他字段；小窗内完成不弹主窗
    const st = await invoke<{ regionPresets?: unknown[] }>("get_settings");
    const list = (st.regionPresets || []).filter((x) => (x as { id?: string }).id !== id);
    await invoke("set_settings", { patch: { regionPresets: list } });
    await loadPresets();
    say(`已删除固定区域「${pr.name || "未命名"}」`);
  } catch (e) { say("删除固定区域失败：" + e); }
}
async function quick(action: string, extra: Record<string, string> = {}) {
  hideRegionPreview();
  quickMenu.value = "";
  // 长截图小窗常驻：主窗在不在都直接框选，不经主窗闪一下再缩小
  if (action === "long") { await residentLongOverlay(); return; }
  if (action === "long-auto") {
    const d = extra.dir;
    await residentLongOverlay(d === "up" || d === "left" || d === "right" ? d : "down");
    return;
  }
  // 需主窗界面：提示点「主窗」，不自动弹（小窗规矩）；删除在小窗内确认完成
  if (action === "fixed-manage") { say("固定区域在主窗设置里管理，点小窗上方「主窗」→ 设置 → 固定区域"); return; }
  if (action === "fixed-adjust") { say("微调固定区域在主窗里，点小窗上方「主窗」→ 设置 → 固定区域"); return; }
  if (action === "fixed-delete" && extra.presetId) { await deletePresetInTray(extra.presetId); return; }
  if (await residentQuick(action, extra)) return;
  try {
    await emitTo("main", "tray-quick-action", { action, ...extra });
  } catch (e) {
    say("操作失败：" + e);
    return;
  }
  if (action !== "full") await hide();
}

let unlistenMoved: (() => void) | null = null;
let unlistenScale: (() => void) | null = null;
let unlistenSummon: (() => void) | null = null;
onMounted(async () => {
  // 挂载落日志：小窗关掉又自己回来时，靠这行+后端 show_tray 行查复活来源
  void invoke("write_app_log", { level: "信息", module: "预览小窗", message: "小窗前端已挂载" }).catch(() => {});
  void registerResidentListeners();
  window.addEventListener("keydown", onKeydown);
  // 不监听 blur 收框：预览窗 show() 会抢焦点触发本窗 blur，一出框就被自己收掉
  // （2026-12-24 回归）。漏隐藏由后端心跳看门狗兜底，菜单收起走 watch。
  window.addEventListener("pointermove", onCardPointerMove);
  window.addEventListener("pointermove", onHeadPointerMove);
  window.addEventListener("pointermove", onIconPointerMove);
  window.addEventListener("pointerup", onIconPointerUp);
  window.addEventListener("pointercancel", onIconPointerCancel);
  window.addEventListener("pointerup", onHeadPointerUp);
  window.addEventListener("pointercancel", onHeadPointerCancel);
  void refreshTrayCache();
  // DPI/跨屏缩放变化：更新缓存缩放比并把当前形态尺寸对齐（逻辑像素不变、物理像素换算）
  try {
    unlistenScale = await getCurrentWindow().onScaleChanged(({ payload }) => {
      cachedScale = payload.scaleFactor || cachedScale;
      void refreshTrayCache().then(() => { if (!dockTransition && !iconDrag && !headDrag) void alignTrayShape(!!dockedEdge.value); });
    });
  } catch { /* ignore */ }
  // 任何方式移动小窗都防抖记住位置（手动拖/原生拖/系统移动）
  try { unlistenMoved = await getCurrentWindow().onMoved(({ payload }) => { cachedPos = { x: payload.x, y: payload.y }; scheduleSaveTrayPos(); }); } catch { /* ignore */ }
  // 贴边自动隐藏：轮询鼠标与窗口矩形（窗口大半在屏外时 pointer 事件不可靠）
  lastInsideAt = Date.now();
  dockPollTimer = setInterval(() => { void dockPoll(); }, 180);
  try { unlistenSummon = await listen<{ expand?: boolean }>("tray-summon", (ev) => { void onTraySummon(ev.payload?.expand !== false); }); } catch { /* ignore */ }
  // 关闭后重建的小窗若以悬浮标尺寸打开（截屏后静默唤起），直接认悬浮标态，别撑成完整小窗
  try {
    const win = getCurrentWindow();
    const [size, scale] = await Promise.all([win.outerSize(), win.scaleFactor().catch(() => 1)]);
    if (size.width <= 120 * (scale || 1)) {
      dockedEdge.value = "right";
      fullSize = { width: Math.round(340 * (scale || 1)), height: Math.round(528 * (scale || 1)) };
    }
  } catch { /* ignore */ }
  if (!dockedEdge.value) void ensureFullTraySize();
  await refresh();
  void refreshRecording();
  void loadPresets();
  // 录制状态随真实状态变：轮询 + 停止事件（录制中打开小窗能看到「停止录屏」）
  recTimer = setInterval(() => { void refreshRecording(); }, 1000);
  // 兜底轮询：batch-changed 事件万一漏收（小窗后开/事件竞态），3 秒内也会同步到新截/新录
  batchTimer = setInterval(() => { void refresh(); void loadPresets(); }, 3000);
  try {
    unlistenBatch = await listen("batch-changed", () => { void refresh(); });
    unlistenRecStop = await listen("recording-stopped", () => { recording.value = false; recStopping.value = false; recElapsedSec.value = 0; void refresh(); });
    await listen<{ recording: boolean; stopping: boolean; elapsedSec?: number }>("recording-bar-state", (ev) => {
      recording.value = ev.payload.recording || ev.payload.stopping;
      recStopping.value = ev.payload.stopping;
      if (recording.value && ev.payload.elapsedSec) recElapsedSec.value = ev.payload.elapsedSec;
      if (!recording.value) recElapsedSec.value = 0;
    });
    await listen<string>("recording-stop-error", (ev) => {
      recording.value = false; recStopping.value = false; recElapsedSec.value = 0;
      say("录屏保存失败：" + ev.payload);
    });
    unlistenAssets = await listen("assets-changed", () => { void refresh(); });
  } catch { /* ignore */ }
});

onUnmounted(() => {
  hideRegionPreview();
  window.removeEventListener("keydown", onKeydown);
  window.removeEventListener("pointermove", onCardPointerMove);
  window.removeEventListener("pointermove", onHeadPointerMove);
  window.removeEventListener("pointermove", onIconPointerMove);
  window.removeEventListener("pointerup", onIconPointerUp);
  window.removeEventListener("pointercancel", onIconPointerCancel);
  window.removeEventListener("pointerup", onHeadPointerUp);
  window.removeEventListener("pointercancel", onHeadPointerCancel);
  dockGen++;
  if (unlistenScale) { try { unlistenScale(); } catch { /* ignore */ } }
  if (unlistenMoved) { try { unlistenMoved(); } catch { /* ignore */ } }
  if (unlistenSummon) { try { unlistenSummon(); } catch { /* ignore */ } }
  if (expandTimer) clearTimeout(expandTimer);
  if (dockPollTimer) clearInterval(dockPollTimer);
  if (edgeDropTimer) clearTimeout(edgeDropTimer);
  if (savePosTimer) clearTimeout(savePosTimer);
  if (unlistenBatch) { try { unlistenBatch(); } catch { /* ignore */ } }
  if (unlistenRecStop) { try { unlistenRecStop(); } catch { /* ignore */ } }
  if (unlistenAssets) { try { unlistenAssets(); } catch { /* ignore */ } }
  if (recTimer) clearInterval(recTimer);
  if (batchTimer) clearInterval(batchTimer);
  if (msgTimer) clearTimeout(msgTimer);
  if (undoTimer) clearInterval(undoTimer);
});
</script>

<template>
  <div class="tray" :class="dockedEdge ? 'docked docked-' + dockedEdge : ''" @pointerenter="noteTrayInside">
    <div v-if="dockedEdge" class="dock-icon" title="预览小窗（点击展开 · 按住沿右侧上下拖动）" @pointerdown="onIconPointerDown">
      <svg viewBox="0 0 64 64" class="dock-svg" aria-hidden="true">
        <rect x="2" y="2" width="60" height="60" rx="15" fill="#2563eb" />
        <path d="M24 13 H13 V24 M40 13 H51 V24 M24 51 H13 V40 M40 51 H51 V40" fill="none" stroke="#ffffff" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M42.7 27.2 L30.3 39.6 L22.7 41.2 L24.3 33.6 L36.7 21.2 Z" fill="#ffffff" />
        <path d="M30.3 39.6 L22.7 41.2 L24.3 33.6 Z" fill="#1e40af" />
        <path d="M40.1 29.7 L34.2 23.8" stroke="#1e40af" stroke-width="1.9" />
      </svg>
    </div>
    <div class="head" title="按住标题区可拖动小窗到任意位置" @pointerdown="onHeadPointerDown">
      <div class="title">预览小窗 <b>{{ items.length }}</b> 项</div>
      <div class="hbtns">
        <button title="收起到右侧悬浮标（点击悬浮标展开）" @click="collapseToDock">收起</button>
        <button title="显示主窗口" @click="openMain">主窗</button>
        <button title="关闭小窗（素材保留，再打开从主窗左侧或托盘菜单）" @click="closePanel">×</button>
      </div>
    </div>

    <div class="quick">
      <button :title="keyTitle('overlay')" @click="quick('overlay')">框选截屏</button>
      <button title="把当前预览图贴到桌面置顶" @click="pinItem(preview)">贴图</button>
      <button :class="{ rec: recording }" :disabled="recStopping" :title="keyTitle('recordToggle')" @click="quick('record')">
        {{ recStopping ? '正在保存…' : recording ? `■ 停止 ${fmtRecElapsed(recElapsedSec)}` : '● 录屏' }}
      </button>
      <span class="qwrap">
        <button title="整屏 / 长截图 / 延时 / 固定区域" @click="quickMenu = quickMenu === 'more' ? '' : 'more'; if (!quickMenu) hideRegionPreview(); loadPresets()">更多 ▾</button>
        <span v-if="quickMenu === 'more'" class="qmenu right more" @mouseleave="hideRegionPreview">
          <button :title="keyTitle('fullShot')" @click="quick('full')">截取整屏</button>
          <button :title="keyTitle('longShot') + '；左键按上次模式直接截，右键选自动/手动'" @click="quick('long')" @contextmenu.prevent="longModeMenu = !longModeMenu">长截图（{{ longMode() === 'manual' ? '手动' : '自动' }}）</button>
          <template v-if="longModeMenu">
            <button @click="setLongMode('auto')">自动滚动（默认）</button>
            <button @click="setLongMode('manual')">手动滚动（自己滚）</button>
          </template>
          <button class="qdim" title="手动方向备用：一般不用，点长截图自动向下截" @click="longDirMenu = !longDirMenu">手动方向（备用）{{ longDirMenu ? '▴' : '▾' }}</button>
          <template v-if="longDirMenu">
            <button @click="quick('long-auto', { dir: 'down' })">手动 ↓ 向下截</button>
            <button @click="quick('long-auto', { dir: 'right' })">手动 → 向右截</button>
            <button @click="quick('long-auto', { dir: 'up' })">手动 ↑ 向上截</button>
            <button @click="quick('long-auto', { dir: 'left' })">手动 ← 向左截</button>
          </template>
          <button :title="keyTitle('delayShot')" @click="quick('delay')">延时截图</button>
          <span class="qlabel" :title="fixedTitle()">固定区域</span>
          <template v-for="pr in presets" :key="pr.id">
            <button :data-region-hover="pr.id" title="左键截取 · 右键微调/删除" @mouseenter="showRegionPreview(pr)" @pointerover="showRegionPreview(pr)" @mouseleave="hideRegionPreview" @click="quick('fixed', { presetId: pr.id })" @contextmenu="openPresetMenu($event, pr)">截取：{{ pr.name || '未命名区域' }}</button>
            <button :data-region-hover="pr.id" :disabled="recording" title="左键区域录屏 · 右键微调/删除" @mouseenter="showRegionPreview(pr)" @pointerover="showRegionPreview(pr)" @mouseleave="hideRegionPreview" @click="quick('fixed-rec', { presetId: pr.id })" @contextmenu="openPresetMenu($event, pr)">● 区域录屏：{{ pr.name || '未命名区域' }}</button>
          </template>
          <button v-if="!presets.length" @click="quick('fixed-manage')">还没有固定区域，去添加…</button>
          <button v-else class="qdim" @click="quick('fixed-manage')">管理固定区域…</button>
        </span>
      </span>
    </div>

    <div v-if="presetMenu" class="preset-ctx-backdrop" @mousedown="presetMenu = null" @contextmenu.prevent="presetMenu = null">
      <div class="preset-ctx-menu" :style="{ left: presetMenu.x + 'px', top: presetMenu.y + 'px' }" @mousedown.stop>
        <div class="preset-ctx-title">{{ presetMenu.name }}</div>
        <button @click="quick('fixed-adjust', { presetId: presetMenu.id }); presetMenu = null">微调区域…</button>
        <button class="danger" @click="quick('fixed-delete', { presetId: presetMenu.id }); presetMenu = null">删除</button>
      </div>
    </div>

    <div class="tabs">
      <button :class="{ on: filter === 'image' }" @click="filter = 'image'">图片 {{ imageCount }}</button>
      <button :class="{ on: filter === 'video' }" @click="filter = 'video'">视频 {{ videoCount }}</button>
      <span v-if="checked.length" class="tabs-hint checked-hint">已勾选 {{ checked.length }} 项</span>
      <button v-if="checked.length" class="tabs-cancel" title="一键取消全部勾选" @click="checked = []">取消勾选({{ checked.length }})</button>
      <span v-else class="tabs-hint">最新在前 · 按住图片拖出</span>
    </div>

    <!-- 完整小窗：大预览 + 倒序列表（收起直接贴边悬浮标，无单预览折叠态） -->
      <div
        v-if="preview"
        class="pv" :class="{ dragging: preview && draggingIds.includes(preview.id) }"
        :title="itemHoverTitle(preview)"
        @pointerdown="onCardPointerDown($event, preview)"
        @dblclick="openInMain(preview)"
      >
        <img v-if="previewSrc" :src="previewSrc" class="pv-img" draggable="false" alt="预览" />
        <div v-else-if="isVideo(preview)" class="video-ph">▶ 视频<br /><span>双击定位播放 · 按住拖出</span></div>
        <span v-if="preview.original && !isVideo(preview)" class="orig-badge" title="原图：第一次截屏、未编辑">原</span>
        <span v-if="!isVideo(preview) && preview.width && preview.height && Math.max(preview.width, preview.height) / Math.min(preview.width, preview.height) > 2.2" class="orig-badge" style="left:auto;right:8px;background:#2563eb" title="长截图拼好的长图，点放大进画布编辑">长图</span>
        <span v-if="isVideo(preview)" class="vbadge">▶<template v-if="fmtDur(preview.durationSec)"> {{ fmtDur(preview.durationSec) }}</template><template v-if="itemTimeBadge(preview)"> · {{ itemTimeBadge(preview) }}</template></span>
        <span v-else-if="itemTimeBadge(preview)" class="time-badge">{{ itemTimeBadge(preview) }}</span>
        <div v-else class="pv-loading">加载中…</div>
      </div>
      <div v-else class="empty">
        还没有{{ filter === 'video' ? '视频' : '图片' }}。<br />
        {{ filter === 'video' ? '点上方「录屏」，录完会出现在这里。' : '点上方「框选截屏」截一张，就会出现在这里。' }}
      </div>

      <div v-if="preview" class="pvnav">
        <button @click="stepPreview(-1)">‹</button>
        <span>{{ previewIndex + 1 }} / {{ filtered.length }}<template v-if="isVideo(preview) && fmtDur(preview.durationSec)"> · {{ fmtDur(preview.durationSec) }}</template><template v-if="isVideo(preview) && fmtTime(preview.createdAt)"> · {{ fmtTime(preview.createdAt) }}</template><template v-else-if="preview.width"> · {{ preview.width }}×{{ preview.height }}</template></span>
        <button @click="stepPreview(1)">›</button>
        <button class="pri" @click="openInMain(preview)">{{ isVideo(preview) ? '定位播放' : '放大进画布' }}</button>
        <button v-if="!isVideo(preview)" @click="copyItem(preview)">复制</button>
        <button class="danger" @click="removeItem(preview.id)">删除</button>
      </div>

      <div v-if="filtered.length" ref="gridEl" class="grid">
        <div
          v-for="it in filtered"
          :key="it.id"
          class="card"
          :class="{ sel: preview && it.id === preview.id, checked: checked.includes(it.id), dragging: draggingIds.includes(it.id) }"
          :title="itemHoverTitle(it)"
          @pointerdown="onCardPointerDown($event, it)"
          @pointerup="onCardPointerUp(it)"
          :data-tray-id="it.id"
          @dblclick="openInMain(it)"
          @contextmenu.prevent="removeItem(it.id)"
        >
          <img v-if="thumbs[it.id]" :src="thumbs[it.id]" draggable="false" alt="缩略图" />
          <div v-else-if="isVideo(it)" class="video-mini">▶</div>
          <div v-else class="mini-loading">…</div>
          <span v-if="it.original && !isVideo(it)" class="orig-badge small" title="原图：第一次截屏、未编辑">原</span>
          <span v-if="!isVideo(it) && it.width && it.height && Math.max(it.width, it.height) / Math.min(it.width, it.height) > 2.2" class="orig-badge small" style="left:auto;right:6px;background:#2563eb" title="长截图拼好的长图">长图</span>
          <span v-if="isVideo(it)" class="vbadge small">▶<template v-if="fmtDur(it.durationSec)"> {{ fmtDur(it.durationSec) }}</template><template v-if="itemTimeBadge(it)"> · {{ itemTimeBadge(it) }}</template></span>
          <span v-else-if="itemTimeBadge(it)" class="time-badge small">{{ itemTimeBadge(it) }}</span>
          <label class="card-check" title="勾选后点下方删除直接生效；按住下拉扫过可一键多选" @pointerdown="onCheckPointerDown($event, it.id)" @click.stop.prevent @dblclick.stop>
            <input type="checkbox" :checked="checked.includes(it.id)" @change="toggleCheck(it.id)" />
          </label>
        </div>
      </div>

      <div v-if="packMenu" class="pack-menu" role="dialog" aria-label="打包给 AI 转写范围">
        <div class="pack-menu-title">打包给 AI · 转写稿带多少</div>
        <div class="pack-menu-note">{{ packMenu.info.hasTranscript ? (packMenu.info.hasMarks ? `有 ${packMenu.info.markCount} 个标记，默认只带标记段` : "没有标记，默认不带转写") : "这条还没有转写稿，只能不带" }}</div>
        <div class="pack-menu-btns">
          <button :class="{ on: packMenu.scope === 'none' }" @click="packMenu.scope = 'none'">不带转写</button>
          <button :class="{ on: packMenu.scope === 'marks' }" :disabled="!packMenu.info.marksText.trim()" @click="packMenu.scope = 'marks'">只带标记段</button>
          <button :class="{ on: packMenu.scope === 'full' }" :disabled="!packMenu.info.fullText.trim()" @click="packMenu.scope = 'full'">带全部</button>
        </div>
        <div class="pack-menu-btns">
          <button @click="packMenu = null">取消</button>
          <button class="pri" :class="{ 'pack-progress-btn': packSending }" :style="packSending ? { '--pack-pct': packPct() + '%' } : undefined" :disabled="packSending" @click="confirmPackMenu"><span>{{ packSending ? packBtnText() : '开始打包' }}</span></button>
        </div>
      </div>
      <div class="foot">
        <span class="hint" title="勾选框按住扫选 · 按住已勾选图片拖出全部">已勾选 {{ checked.length }} 项</span>
        <span class="foot-btns">
          <button title="勾选至少 2 张图片，放上画布自由拖动拼接" @click="openCollage">拼接{{ checkedImages.length >= 2 ? `(${checkedImages.length})` : '' }}</button>
          <button class="pri" :class="{ 'pack-progress-btn': packSending }" :style="packSending ? { '--pack-pct': packPct() + '%' } : undefined" :disabled="packSending" title="勾选了打包勾选的，没勾打包当前预览，生成链接发给 AI" @click="packForAi"><span>{{ packSending ? packBtnText() : '打包给 AI' }}</span></button>
          <button class="danger" title="删除勾选项的原文件（60 秒内可撤销）" @click="removeChecked">删除{{ checked.length ? `(${checked.length})` : '' }}</button>
          <button class="danger" :disabled="!items.length" @click="clearAll">清空</button>
        </span>
      </div>

    <div v-if="undoList.length || msg" class="feedback-stack in-flow">
      <div v-for="u in undoList" :key="u.trashId" class="feedback-toast undo" :class="{ urgent: u.left <= 3 }" role="alert">
        <span class="feedback-icon" aria-hidden="true">↩</span>
        <span class="feedback-text">已删除 {{ u.count }} 项 · <b class="undo-count">{{ u.left }}</b> 秒后删除</span>
        <button class="undo-btn" @click="doUndo(u)">撤销</button>
        <button class="undo-btn undo-confirm" title="不等倒计时，立刻真删" @click="confirmDelete(u)">确认</button>
        <button class="feedback-close" title="关闭提示（文件仍保留到倒计时结束）" @click="dismissUndo(u)">×</button>
        <span class="undo-progress" :style="{ width: (u.left / u.total * 100) + '%' }"></span>
      </div>
      <div v-if="msg" class="feedback-toast" :class="msgKind" :role="msgKind === 'err' ? 'alert' : 'status'" aria-live="polite">
        <span class="feedback-icon" aria-hidden="true">{{ feedbackIcon(msgKind) }}</span>
        <span class="feedback-text">{{ msg }}</span>
        <button class="feedback-close" title="关闭提示" @click="dismissMsg">×</button>
      </div>
    </div>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>

<style scoped>
.tray {
  width: 100vw; height: 100vh; box-sizing: border-box;
  background: #ffffff;
  color: var(--ink, #18273a);
  border-radius: 16px; padding: 12px; display: flex; flex-direction: column; gap: 8px;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif); font-size: 12px;
  overflow: hidden; user-select: none;
  border: 1px solid #d4dbe4; box-shadow: 0 8px 24px rgba(18, 44, 84, .18);
}
.tray.docked {
  background: transparent; padding: 0; border: none; border-radius: 0;
  -webkit-backdrop-filter: none; backdrop-filter: none; box-shadow: none;
}
.tray.docked > *:not(.dock-icon) { display: none !important; }
.dock-icon {
  position: relative; width: 100vw; height: 100vh; cursor: pointer; touch-action: none;
  box-sizing: border-box; padding: 3px; /* 留边距，悬停放大不被窗口裁掉 */
}
.dock-svg { width: 100%; height: 100%; display: block; pointer-events: none; transition: transform .15s ease; }
.dock-icon:hover .dock-svg { transform: scale(1.06); }
.dock-icon:active { cursor: grabbing; }
.dock-icon:active .dock-svg { transform: scale(.98); }
.head { display: flex; align-items: center; justify-content: space-between; padding: 0 4px; cursor: grab; touch-action: none; }
.head:active { cursor: grabbing; }
.title { font-size: 13px; font-weight: 600; color: var(--ink, #18273a); letter-spacing: .2px; }
.title b { color: var(--blue-deep, #1f5fd0); font-size: 15px; margin: 0 2px; font-variant-numeric: tabular-nums; }
.hbtns { display: flex; gap: 4px; }
.hbtns button, .foot button, .pvnav button, .tabs button {
  background: #ffffff; color: var(--ink-2, #4d5d70);
  border: 1px solid #d4dbe4; border-radius: 9px;
  padding: 4px 9px; font-size: 11px; cursor: pointer; font-family: inherit;
  transition: color .15s ease, background .15s ease, box-shadow .15s ease;
}
.hbtns button:hover, .foot button:hover, .pvnav button:hover, .tabs button:hover {
  color: var(--ink, #18273a); background: #f1f4f8;
}
button:disabled { opacity: .42; cursor: default; }
.quick { display: flex; flex-wrap: nowrap; gap: 5px; padding: 0 2px; }
.quick > button, .qwrap > button {
  flex: 1.15 1 0; min-width: 0; white-space: nowrap; overflow: hidden;
  background: #ffffff; color: var(--ink-2, #4d5d70);
  border: 1px solid #d4dbe4; border-radius: 9px; padding: 6px 1px; font-size: 11px; cursor: pointer; font-family: inherit;
}
.quick > button:hover, .qwrap > button:hover {
  color: var(--ink, #18273a); background: #f1f4f8;
}
.quick button.rec { color: #fff; font-weight: 600; background: #dc2626; border-color: #dc2626; }
.qwrap { position: relative; flex: .78 1 0; min-width: 0; display: flex; }
.qwrap > button { width: 100%; }
.qmenu {
  position: absolute; top: calc(100% + 4px); left: 0; z-index: 20; min-width: 132px;
  display: flex; flex-direction: column; gap: 2px; padding: 4px;
  background: #ffffff; border: 1px solid #dfe4ec; border-radius: 12px;
  box-shadow: 0 8px 24px rgba(18, 44, 84, .18);
}
.qmenu.right { left: auto; right: 0; }
.qmenu.more { min-width: 176px; max-width: 240px; max-height: 264px; overflow-y: auto; }
.qmenu.more button { overflow: hidden; text-overflow: ellipsis; }
.qmenu .qlabel { padding: 5px 8px 1px; font-size: 10.5px; font-weight: 600; color: var(--ink-3, #7f8da0); }
.qmenu button {
  text-align: left; background: transparent; border: 0; border-radius: 7px;
  padding: 6px 8px; font-size: 11.5px; color: var(--ink-2, #4d5d70); cursor: pointer; font-family: inherit; white-space: nowrap;
}
.qmenu button:hover { background: #e9f1fc; color: var(--blue-deep, #1f5fd0); }
.qmenu button.qdim { color: var(--ink-3, #7f8da0); font-size: 10.5px; }
.tabs { display: flex; align-items: center; gap: 5px; padding: 0 2px; }
.tabs button.on {
  color: #fff; font-weight: 600;
  background: #2563eb; border-color: #2563eb;
}
.tabs-hint { margin-left: auto; font-size: 10px; color: var(--ink-3, #7f8da0); white-space: nowrap; }
.tabs-hint.checked-hint { color: #0a8a6d; font-weight: 700; font-size: 11px; }
.tabs-cancel { white-space: nowrap; }
.pv { position: relative; flex: 0 0 168px; min-height: 0; background: #eaf0f8; border-radius: 12px; display: flex; align-items: center; justify-content: center; overflow: hidden; cursor: grab; }
.pv:active { cursor: grabbing; }
.pv-img { max-width: 100%; max-height: 100%; object-fit: contain; pointer-events: none; }
.pv .dim {
  position: absolute; right: 6px; bottom: 6px; font-size: 10px;
  background: #ffffff; padding: 1px 5px; border-radius: 6px; color: var(--ink-3, #7f8da0);
  font-variant-numeric: tabular-nums;
}
.video-ph { text-align: center; color: var(--blue-deep, #1f5fd0); font-size: 15px; font-weight: 600; line-height: 1.7; pointer-events: none; }
.video-ph span { font-size: 10.5px; font-weight: 400; color: var(--ink-3, #7f8da0); }
.vbadge { position: absolute; left: 6px; bottom: 6px; font-size: 10.5px; font-weight: 600; background: rgba(24,39,58,.78); color: #fff; padding: 2px 7px; border-radius: 6px; font-variant-numeric: tabular-nums; pointer-events: none; }
.vbadge.small { left: 4px; bottom: 4px; font-size: 9.5px; padding: 1px 5px; }
.time-badge { position: absolute; left: 6px; bottom: 6px; font-size: 10px; font-weight: 600; background: rgba(24,39,58,.72); color: #fff; padding: 1px 6px; border-radius: 6px; font-variant-numeric: tabular-nums; pointer-events: none; }
.time-badge.small { left: 4px; bottom: 4px; font-size: 9.5px; padding: 1px 5px; }
.video-mini { font-size: 20px; color: var(--blue-deep, #1f5fd0); pointer-events: none; }
.pvnav { display: flex; align-items: center; justify-content: center; flex-wrap: wrap; gap: 5px; font-size: 11px; color: var(--ink-2, #4d5d70); font-variant-numeric: tabular-nums; }
.pvnav .pri, .foot .pri {
  color: #fff; font-weight: 600;
  background: #2563eb; border-color: #2563eb;
}
.pvnav .danger { color: var(--danger-deep, #b94949); font-weight: 600; }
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
  background: #ffffff; padding: 0 4px; border-radius: 5px; color: var(--ink-3, #7f8da0);
  font-variant-numeric: tabular-nums; pointer-events: none;
}
.mini-loading, .pv-loading { color: var(--ink-3, #7f8da0); font-size: 11px; }
.empty { flex: 1; display: flex; align-items: center; justify-content: center; text-align: center; color: var(--ink-3, #7f8da0); line-height: 1.8; font-size: 11.5px; padding: 0 12px; }
.foot { display: flex; align-items: center; justify-content: space-between; gap: 6px; padding: 0 2px; }
.pack-menu { border: 1px solid var(--line, #d8e2ef); border-radius: 12px; padding: 8px; display: flex; flex-direction: column; gap: 6px; background: var(--card, rgba(255,255,255,.7)); }
.pack-menu-title { font-weight: 700; }
.pack-menu-note { opacity: .75; }
.pack-menu-btns { display: flex; gap: 6px; }
.pack-menu-btns button { flex: 1; border: 1px solid var(--line, #d8e2ef); background: transparent; color: inherit; border-radius: 8px; padding: 6px 4px; cursor: pointer; font: inherit; }
.pack-menu-btns button.on { background: #2563eb; color: #fff; border-color: #2563eb; }
.pack-menu-btns button:disabled { opacity: .4; cursor: default; }
.pack-menu-btns button.pri { background: #2563eb; color: #fff; border-color: #2563eb; }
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
  background: #ffffff; cursor: pointer; box-shadow: 0 1px 4px rgba(20, 28, 45, .25);
}
.card-check input { width: 14px; height: 14px; cursor: pointer; }
.card, .pv { touch-action: none; }
.card img, .pv-img { -webkit-user-drag: none; }
.foot .danger { color: var(--danger-deep, #b94949); font-weight: 600; }
.qmenu button.danger { color: var(--danger-deep, #b94949); }
.qmenu button.danger:hover { background: rgba(212,92,92,.1); color: var(--danger-deep, #b94949); }
/* 提示/撤销条样式已并入全局统一反馈（styles.css .feedback-*） */
.orig-badge{position:absolute;left:6px;top:6px;z-index:3;padding:1px 7px;border-radius:999px;background:#00b894;color:#fff;font-size:11px;font-weight:700;line-height:1.5;box-shadow:0 1px 4px rgba(20,28,45,.35);pointer-events:none}
.orig-badge.small{left:auto;right:4px;top:4px;padding:0 6px;font-size:10px}
</style>
