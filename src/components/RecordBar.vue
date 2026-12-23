<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize, PhysicalPosition } from "@tauri-apps/api/window";
import { feedbackDuration, feedbackIcon } from "../feedback";

// 录屏控制悬浮条（第7项）：独立小窗 recordbar，置顶/半透明/可拖动，
// 后端已开内容保护（WDA_EXCLUDEFROMCAPTURE），不进录屏画面。
// 状态以 recording_bar_status 轮询为准（窗口刚建可能错过事件），
// recording-bar-state 事件做即时更新。

interface BarStatus {
  recording: boolean;
  paused: boolean;
  elapsedSec: number;
  stopping: boolean;
  systemOn: boolean;
  micOn: boolean;
  systemAvailable: boolean;
  micAvailable: boolean;
  marking?: boolean;
  markIndex?: number;
  markElapsedSec?: number;
}
interface AudioResult {
  status: BarStatus;
  systemApplied: boolean;
  micApplied: boolean;
  message: string;
}

const status = ref<BarStatus>({
  recording: true, paused: false, elapsedSec: 0, stopping: false,
  systemOn: false, micOn: false, systemAvailable: false, micAvailable: false,
});
// 默认小胶囊只露红点+计时，悬停展开控制按钮，移开收起
const expanded = ref(false);
let collapseTimer: ReturnType<typeof setTimeout> | null = null;
const SMALL = { w: 124, h: 42 };
const MARK_W = 252; // 正在标记时胶囊加宽露「正在标记第 N 段 mm:ss」
const BIG = { w: 380, h: 48 };
let curW = SMALL.w;

async function setBarSize(w: number, h: number) {
  if (w === curW) return;
  const win = getCurrentWindow();
  try {
    // 右边缘锚定：展开往左长、收起往右缩，不会长出屏幕右界
    const [pos, sf] = await Promise.all([win.outerPosition(), win.scaleFactor()]);
    const dx = Math.round((curW - w) * sf);
    await win.setSize(new LogicalSize(w, h));
    if (dx !== 0) await win.setPosition(new PhysicalPosition(pos.x + dx, pos.y));
    curW = w;
  } catch { /* 缩放失败保留现尺寸，按钮仍可点 */ }
}
function expand() {
  if (collapseTimer) { clearTimeout(collapseTimer); collapseTimer = null; }
  if (!expanded.value) {
    expanded.value = true;
    void setBarSize(BIG.w, BIG.h);
  }
}
function scheduleCollapse() {
  if (status.value.stopping) return;
  if (collapseTimer) clearTimeout(collapseTimer);
  collapseTimer = setTimeout(() => {
    expanded.value = false;
    void setBarSize(status.value.marking ? MARK_W : SMALL.w, SMALL.h);
  }, 400);
}
const markFlash = ref("");
let markFlashTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenMarkSeg: (() => void) | null = null;
const markTimeText = computed(() => {
  const sec = Math.max(0, Math.floor(status.value.markElapsedSec || 0));
  return `${String(Math.floor(sec / 60)).padStart(2, "0")}:${String(sec % 60).padStart(2, "0")}`;
});
const busy = ref(false);
const errMsg = ref("");
let pollTimer: ReturnType<typeof setInterval> | null = null;
let unlistenState: (() => void) | null = null;
let unlistenShow: (() => void) | null = null;
let errTimer: ReturnType<typeof setTimeout> | null = null;

const timeText = computed(() => {
  const s = Math.max(0, Math.floor(status.value.elapsedSec));
  const m = Math.floor(s / 60);
  const sec = s % 60;
  return `${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
});

function flashErr(e: unknown) {
  expand();
  errMsg.value = typeof e === "string" ? e : String(e);
  if (errTimer) clearTimeout(errTimer);
  if (collapseTimer) clearTimeout(collapseTimer);
  errTimer = setTimeout(() => { errMsg.value = ""; }, feedbackDuration(errMsg.value, "err"));
}

function applyStatus(next: BarStatus) {
  // 保存中绝不被轮询/事件打回 00 秒：后端停止时先清空录制状态，
  // 旧版轮询拿到 elapsed=0 覆盖了「保存中」。本地 stopping 期间只接受
  // 仍是 stopping 的状态（时长取较大者），直到 stop() 自己结束。
  if (status.value.stopping && !next.stopping) return;
  if (next.stopping && next.elapsedSec < status.value.elapsedSec) {
    next = { ...next, elapsedSec: status.value.elapsedSec };
  }
  const wasMarking = !!status.value.marking;
  status.value = next;
  if (!expanded.value && !!next.marking !== wasMarking) {
    void setBarSize(next.marking ? MARK_W : SMALL.w, SMALL.h);
  }
}

async function refresh() {
  try {
    applyStatus(await invoke<BarStatus>("recording_bar_status"));
  } catch { /* 轮询失败保留旧状态，下次再试 */ }
}

async function togglePause() {
  if (busy.value || status.value.stopping) return;
  busy.value = true;
  try {
    status.value = await invoke<BarStatus>(
      status.value.paused ? "resume_recording" : "pause_recording",
    );
  } catch (e) {
    flashErr(e);
    void refresh();
  } finally {
    busy.value = false;
  }
}

async function toggleAudio(kind: "system" | "mic") {
  if (busy.value || status.value.stopping) return;
  const on = kind === "system" ? !status.value.systemOn : !status.value.micOn;
  busy.value = true;
  try {
    const r = await invoke<AudioResult>("set_recording_audio",
      kind === "system" ? { system: on } : { mic: on });
    status.value = r.status;
    const applied = kind === "system" ? r.systemApplied : r.micApplied;
    if (!applied) flashErr(r.message);
  } catch (e) {
    flashErr(e);
    void refresh();
  } finally {
    busy.value = false;
  }
}

async function stop() {
  if (busy.value || status.value.stopping) return;
  busy.value = true;
  expand();
  status.value = { ...status.value, stopping: true };
  try {
    // 后端收悬浮条、发 recording-finished 给主窗并弹主窗；这里只等结果
    await invoke("stop_recording_bar");
  } catch (e) {
    flashErr(e);
    status.value = { ...status.value, stopping: false };
    void refresh();
  } finally {
    busy.value = false;
  }
}

function onDragStart(e: MouseEvent) {
  if (e.button !== 0) return;
  const t = e.target as HTMLElement | null;
  if (t && typeof t.closest === "function" && t.closest("button")) return;
  getCurrentWindow().startDragging().catch(() => { /* ignore */ });
}

onMounted(async () => {
  void refresh();
  pollTimer = setInterval(() => { void refresh(); }, 500);
  try {
    unlistenState = await listen<BarStatus>("recording-bar-state", (ev) => {
      applyStatus(ev.payload);
    });
    unlistenShow = await listen("recording-bar-show", () => { void refresh(); });
    unlistenMarkSeg = await listen<{ opened: boolean; message: string }>("mark-segment", (ev) => {
      markFlash.value = ev.payload.message;
      expand();
      if (markFlashTimer) clearTimeout(markFlashTimer);
      markFlashTimer = setTimeout(() => { markFlash.value = ""; scheduleCollapse(); }, 2600);
      void refresh();
    });
  } catch { /* 轮询兜底 */ }
});

onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer);
  if (errTimer) clearTimeout(errTimer);
  if (collapseTimer) clearTimeout(collapseTimer);
  if (unlistenState) { try { unlistenState(); } catch { /* ignore */ } }
  if (unlistenShow) { try { unlistenShow(); } catch { /* ignore */ } }
  if (unlistenMarkSeg) { try { unlistenMarkSeg(); } catch { /* ignore */ } }
  if (markFlashTimer) clearTimeout(markFlashTimer);
});
</script>

<template>
  <div
    class="rb"
    :class="{ paused: status.paused, stopping: status.stopping, expanded }"
    role="toolbar"
    aria-label="录屏控制"
    @mousedown="onDragStart"
    @mouseenter="expand"
    @mouseleave="scheduleCollapse"
  >
    <span class="rb-dot" :class="{ marking: status.marking }" aria-hidden="true"></span>
    <span v-if="status.marking" class="rb-mark" role="status">正在标记第 {{ status.markIndex }} 段 {{ markTimeText }}</span>
    <span class="rb-time" :title="status.stopping ? '正在保存' : status.paused ? '已暂停' : '录屏中'">{{ timeText }}</span>
    <span v-if="status.stopping" class="rb-saving" role="status">正在保存…</span>
    <button
      v-if="!status.stopping && expanded"
      class="rb-btn"
      :disabled="busy || status.stopping"
      :title="status.paused ? '继续录屏' : '暂停录屏'"
      @click="togglePause"
    >
      <svg v-if="!status.paused" viewBox="0 0 24 24" width="15" height="15" aria-hidden="true"><path d="M7 5h4v14H7zM13 5h4v14h-4z" fill="currentColor" /></svg>
      <svg v-else viewBox="0 0 24 24" width="15" height="15" aria-hidden="true"><path d="M8 5v14l11-7z" fill="currentColor" /></svg>
      <span>{{ status.paused ? "继续" : "暂停" }}</span>
    </button>
    <button
      v-if="expanded && !status.stopping"
      class="rb-btn rb-icon"
      :class="{ off: !status.systemOn }"
      :disabled="busy"
      :aria-pressed="status.systemOn"
      :title="status.systemAvailable
        ? (status.systemOn ? '系统声音录制中，点击静音' : '系统声音已静音，点击恢复')
        : '本次没录系统声音，点击开启下次生效'"
      @click="toggleAudio('system')"
    >
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 5 6 9H3v6h3l5 4z" fill="currentColor" stroke="none"/><path v-if="status.systemOn" d="M15.5 8.5a5 5 0 0 1 0 7M18.4 5.6a9 9 0 0 1 0 12.8"/><path v-else d="m16 9 6 6M22 9l-6 6"/></svg>
    </button>
    <button
      v-if="expanded && !status.stopping"
      class="rb-btn rb-icon"
      :class="{ off: !status.micOn }"
      :disabled="busy"
      :aria-pressed="status.micOn"
      :title="status.micAvailable
        ? (status.micOn ? '麦克风录制中，点击静音' : '麦克风已静音，点击恢复')
        : '本次没录麦克风，点击开启下次生效'"
      @click="toggleAudio('mic')"
    >
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/><path v-if="!status.micOn" d="m4 4 16 16"/></svg>
    </button>
    <button
      v-if="expanded || status.stopping"
      class="rb-btn rb-stop"
      :disabled="busy || status.stopping"
      title="停止录屏并打开主窗"
      @click="stop"
    >
      <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" /></svg>
      <span>{{ status.stopping ? "保存中…" : "停止" }}</span>
    </button>
    <div v-if="markFlash" class="feedback-toast rb-err" role="status">
      <span class="feedback-text">{{ markFlash }}</span>
    </div>
    <div v-if="errMsg" class="feedback-toast err rb-err" role="alert">
      <span class="feedback-icon" aria-hidden="true">{{ feedbackIcon("err") }}</span>
      <span class="feedback-text">{{ errMsg }}</span>
      <button class="feedback-close" title="关闭提示" @click="errMsg = ''">×</button>
    </div>
  </div>
</template>

<style scoped>
.rb {
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 12px;
  justify-content: center;
  box-sizing: border-box;
  border-radius: 999px;
  background: linear-gradient(180deg, #232f47, #141c2c);
  border: 1px solid rgba(255, 255, 255, 0.18);
  /* 实色胶囊不用毛玻璃：透明加毛玻璃加内容保护抓屏变黑框 */
  color: #eef3fb;
  font-family: "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif;
  user-select: none;
  cursor: grab;
  overflow: visible;
}
.rb:active { cursor: grabbing; }
.rb-dot {
  flex: 0 0 auto;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: #ff4d4f;
  box-shadow: 0 0 0 3px rgba(255, 77, 79, 0.22);
  animation: rb-pulse 1.4s ease-in-out infinite;
}
.rb.paused .rb-dot {
  background: #ffb020;
  box-shadow: 0 0 0 3px rgba(255, 176, 32, 0.22);
  animation: none;
}
@keyframes rb-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.45; }
}
.rb-time {
  flex: 0 0 auto;
  font-size: 14px;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
  letter-spacing: 0.4px;
}
.rb-saving { flex: 0 0 auto; font-size: 13px; font-weight: 600; color: #ffd479; }
.rb-dot.marking { animation: rb-mark-blink 0.7s ease-in-out infinite; box-shadow: 0 0 0 5px rgba(255, 77, 79, 0.35); }
@keyframes rb-mark-blink { 0%, 100% { opacity: 1; transform: scale(1.25); } 50% { opacity: 0.35; transform: scale(0.9); } }
.rb-mark { flex: 0 0 auto; font-size: 13px; font-weight: 700; color: #ffb3b5; font-variant-numeric: tabular-nums; white-space: nowrap; }
.rb.stopping .rb-dot { background: #ffb020; animation: none; }
.rb-btn {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 32px;
  padding: 0 12px;
  border: 1px solid rgba(255, 255, 255, 0.16);
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.10);
  color: #eef3fb;
  font-family: inherit;
  font-size: 13px;
  cursor: pointer;
}
.rb-btn:hover:not(:disabled) { background: rgba(255, 255, 255, 0.20); }
.rb-btn:disabled { opacity: 0.55; cursor: default; }
.rb-stop {
  background: rgba(255, 77, 79, 0.82);
  border-color: rgba(255, 255, 255, 0.22);
  font-weight: 600;
}
.rb-stop:hover:not(:disabled) { background: rgba(255, 77, 79, 0.95); }
.rb-icon { padding: 0 9px; }
.rb-icon.off { opacity: 0.55; color: #ffb3b5; }
.rb-err {
  /* 统一反馈条样式（全局 .feedback-toast.err），只保留胶囊上方定位 */
  position: absolute;
  left: 50%;
  bottom: calc(100% - 4px); z-index: 2;
  transform: translateX(-50%);
  width: max-content; max-width: 260px;
  font-size: 12px;
}
</style>
