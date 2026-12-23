<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, emitTo } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

// 长截图控制悬浮条：独立小窗 longbar，置顶/半透明/可拖动，
// 后端已开内容保护（WDA_EXCLUDEFROMCAPTURE），不进抓帧画面。
// 状态以 long_bar_status 轮询为准（窗口刚建可能错过事件），
// long-bar-state 事件做即时更新；按钮动作 emit 给主窗处理采集循环。
// 方向按钮只在暂停时可用：暂停后换方向再继续，即中途换向（如向下接完再向左）。

type ScrollDir = "up" | "down" | "left" | "right";
interface BarStatus {
  count: number;
  total: number;
  paused: boolean;
  direction: ScrollDir;
  message: string;
}

const status = ref<BarStatus>({ count: 0, total: 12, paused: false, direction: "down", message: "" });
let pollTimer: ReturnType<typeof setInterval> | null = null;
let unlistenState: (() => void) | null = null;

const DIRS: { id: ScrollDir; arrow: string; label: string }[] = [
  { id: "up", arrow: "↑", label: "向上" },
  { id: "down", arrow: "↓", label: "向下" },
  { id: "left", arrow: "←", label: "向左" },
  { id: "right", arrow: "→", label: "向右" },
];
const dirArrow = computed(() => DIRS.find((d) => d.id === status.value.direction)?.arrow || "↓");

async function refresh() {
  try {
    status.value = await invoke<BarStatus>("long_bar_status");
  } catch { /* 轮询失败保留旧状态 */ }
}

function send(action: string, direction?: ScrollDir) {
  // 本地先更新即时反馈，主窗处理后会广播权威状态覆盖
  if (action === "pause") status.value = { ...status.value, paused: true, message: "已暂停，可手动滚动或换方向" };
  else if (action === "resume") status.value = { ...status.value, paused: false, message: "" };
  else if (action === "dir" && direction) status.value = { ...status.value, direction };
  emitTo("main", "long-bar-control", { action, direction }).catch(() => { /* ignore */ });
}

function onBtn(e: MouseEvent, action: string, direction?: ScrollDir) {
  (e.currentTarget as HTMLElement | null)?.blur();
  send(action, direction);
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === " " || e.code === "Space") {
    e.preventDefault();
    send(status.value.paused ? "resume" : "pause");
  } else if (e.key === "Escape") {
    e.preventDefault();
    send("cancel");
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
  pollTimer = setInterval(() => { void refresh(); }, 400);
  window.addEventListener("keydown", onKeydown);
  try {
    unlistenState = await listen<BarStatus>("long-bar-state", (ev) => {
      status.value = ev.payload;
    });
  } catch { /* 轮询兜底 */ }
});

onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer);
  window.removeEventListener("keydown", onKeydown);
  if (unlistenState) { try { unlistenState(); } catch { /* ignore */ } }
});
</script>

<template>
  <div
    class="lb"
    :class="{ paused: status.paused }"
    role="toolbar"
    aria-label="长截图控制"
    @mousedown="onDragStart"
  >
    <span class="lb-dot" aria-hidden="true"></span>
    <span class="lb-count" :title="status.message || (status.paused ? '已暂停' : '采集中')">
      已抓 {{ status.count }}/{{ status.total }} 屏 {{ dirArrow }}
    </span>
    <span v-if="status.message" class="lb-msg">{{ status.message }}</span>
    <span class="lb-dirs" role="group" aria-label="滚动方向（暂停后可换）">
      <button
        v-for="d in DIRS"
        :key="d.id"
        class="lb-dir"
        :class="{ on: status.direction === d.id }"
        :disabled="!status.paused"
        :title="status.paused ? `换成${d.label}滚动，点继续后生效` : '先暂停，才能换方向'"
        @click="onBtn($event, 'dir', d.id)"
      >{{ d.arrow }}</button>
    </span>
    <button
      class="lb-btn"
      :title="status.paused ? '继续自动滚动采集（空格）' : '暂停：停止滚动和抓帧，可手动滚动页面（空格）'"
      @click="onBtn($event, status.paused ? 'resume' : 'pause')"
    >
      <svg v-if="!status.paused" viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M7 5h4v14H7zM13 5h4v14h-4z" fill="currentColor" /></svg>
      <svg v-else viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M8 5v14l11-7z" fill="currentColor" /></svg>
      <span>{{ status.paused ? "继续" : "暂停" }}</span>
    </button>
    <button class="lb-btn lb-stop" title="停止采集，已抓的屏直接拼接" @click="onBtn($event, 'stop')">
      <svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" /></svg>
      <span>停止拼接</span>
    </button>
    <button class="lb-btn lb-cancel" title="取消长截图，不拼接（Esc）" @click="onBtn($event, 'cancel')">
      <span>取消</span>
    </button>
  </div>
</template>

<style scoped>
.lb {
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 0 12px;
  box-sizing: border-box;
  border-radius: 999px;
  background: linear-gradient(180deg, #232f47, #141c2c);
  border: 1px solid rgba(255, 255, 255, 0.18);
  /* 实色胶囊不用毛玻璃：透明加毛玻璃加内容保护抓帧变黑框 */
  color: #eef3fb;
  font-family: "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif;
  user-select: none;
  cursor: grab;
  overflow: hidden;
  white-space: nowrap;
}
.lb:active { cursor: grabbing; }
.lb-dot {
  flex: 0 0 auto;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: #35c759;
  box-shadow: 0 0 0 3px rgba(53, 199, 89, 0.22);
  animation: lb-pulse 1.4s ease-in-out infinite;
}
.lb.paused .lb-dot {
  background: #ffb020;
  box-shadow: 0 0 0 3px rgba(255, 176, 32, 0.22);
  animation: none;
}
@keyframes lb-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.45; }
}
.lb-count {
  flex: 0 0 auto;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
}
.lb-msg {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  font-size: 12px;
  color: #ffd479;
}
.lb-dirs {
  flex: 0 0 auto;
  display: inline-flex;
  gap: 3px;
  margin-left: auto;
}
.lb-dir {
  width: 28px;
  height: 28px;
  padding: 0;
  border: 1px solid rgba(255, 255, 255, 0.16);
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.08);
  color: #eef3fb;
  font-family: inherit;
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}
.lb-dir.on {
  background: #2f7bff;
  border-color: rgba(255, 255, 255, 0.35);
  font-weight: 700;
}
.lb-dir:disabled { opacity: 0.45; cursor: default; }
.lb-dir:not(:disabled):hover { background: rgba(255, 255, 255, 0.22); }
.lb-dir.on:not(:disabled):hover { background: #2f7bff; }
.lb-btn {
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
.lb-btn:hover { background: rgba(255, 255, 255, 0.20); }
.lb-stop {
  background: rgba(47, 123, 255, 0.88);
  border-color: rgba(255, 255, 255, 0.22);
  font-weight: 600;
}
.lb-stop:hover { background: rgba(47, 123, 255, 1); }
.lb-cancel { padding: 0 10px; color: #ffb3b5; }
</style>
