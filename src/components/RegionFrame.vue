<script setup lang="ts">
// 区域录屏边框框：透明置顶窗只画红框+四角标+状态小牌，鼠标穿透（后端设置），
// 内容保护强制开（后端 set_content_protected(true)），不进录像、不挡点击。
// 窗口由后端按录制区域外扩 6 逻辑像素定位，边框内沿与录制区域严丝合缝。
// 状态以 recording_bar_status 轮询为准（窗口刚建可能错过事件），
// recording-bar-state 事件做即时更新；暂停/继续/停止都以后端真实状态为准。
// 控制（时长/暂停/停止/打标记提示）复用已有录屏悬浮条，它被后端对齐到
// 区域上边外侧；这里的小牌只标明录制中/已暂停/正在保存。
import { ref, computed, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface BarStatus {
  recording: boolean;
  paused: boolean;
  elapsedSec: number;
  stopping: boolean;
}

const status = ref<BarStatus>({ recording: true, paused: false, elapsedSec: 0, stopping: false });
let pollTimer: ReturnType<typeof setInterval> | null = null;
let unlistenState: (() => void) | null = null;
let unlistenShow: (() => void) | null = null;

const timeText = computed(() => {
  const s = Math.max(0, Math.floor(status.value.elapsedSec));
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
});
const labelText = computed(() => {
  if (status.value.stopping) return "正在保存…";
  if (status.value.paused) return `已暂停 ${timeText.value}`;
  return `录制中 ${timeText.value}`;
});
// 后端停止时会销毁本窗；万一状态先到，立即撤框，不留假框
const visible = computed(() => status.value.recording || status.value.stopping);

function applyStatus(next: BarStatus) {
  // 保存中不被轮询打回（与悬浮条同一口径）：本地 stopping 期间
  // 只接受仍是 stopping 的状态，时长取较大者
  if (status.value.stopping && !next.stopping) return;
  if (next.stopping && next.elapsedSec < status.value.elapsedSec) {
    next = { ...next, elapsedSec: status.value.elapsedSec };
  }
  status.value = next;
}

async function refresh() {
  try {
    applyStatus(await invoke<BarStatus>("recording_bar_status"));
  } catch { /* 轮询失败保留旧状态，下次再试 */ }
}

onMounted(async () => {
  void refresh();
  pollTimer = setInterval(() => { void refresh(); }, 500);
  try {
    unlistenState = await listen<BarStatus>("recording-bar-state", (ev) => {
      applyStatus(ev.payload);
    });
    unlistenShow = await listen("region-frame-show", () => { void refresh(); });
  } catch { /* 轮询兜底 */ }
});
onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer);
  if (unlistenState) { try { unlistenState(); } catch { /* ignore */ } }
  if (unlistenShow) { try { unlistenShow(); } catch { /* ignore */ } }
});
</script>

<template>
  <div
    v-if="visible"
    class="rf"
    :class="{ paused: status.paused && !status.stopping, stopping: status.stopping }"
    aria-hidden="true"
  >
    <div class="rf-frame"></div>
    <span class="rf-corner tl"></span>
    <span class="rf-corner tr"></span>
    <span class="rf-corner bl"></span>
    <span class="rf-corner br"></span>
    <div class="rf-label">
      <span class="rf-dot"></span>{{ labelText }}
    </div>
  </div>
</template>

<style scoped>
.rf {
  position: fixed;
  inset: 0;
  background: transparent;
  pointer-events: none;
  user-select: none;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
  /* 录制中红框；暂停橙黄虚线框（与悬浮条暂停点同色系），框也跟着暂停 */
  --rf-color: #ff3b30;
}
.rf.paused { --rf-color: #ff9500; }
.rf.stopping { --rf-color: #8e8e93; }
/* 窗口外扩 6 逻辑像素：边框占外侧 3~6px，内沿正好贴录制区域边缘，
   不遮挡录制内容；框内完全透明，框外不变暗 */
.rf-frame {
  position: absolute;
  inset: 3px;
  box-sizing: border-box;
  border: 3px solid var(--rf-color);
  border-radius: 2px;
  outline: 1px solid rgba(255, 255, 255, .85);
  outline-offset: 0;
  background: transparent;
}
.rf.paused .rf-frame { border-style: dashed; }
.rf-corner {
  position: absolute;
  width: 22px;
  height: 22px;
  box-sizing: border-box;
  border: 0 solid var(--rf-color);
}
.rf-corner.tl { top: 1px; left: 1px; border-top-width: 5px; border-left-width: 5px; border-top-left-radius: 4px; }
.rf-corner.tr { top: 1px; right: 1px; border-top-width: 5px; border-right-width: 5px; border-top-right-radius: 4px; }
.rf-corner.bl { bottom: 1px; left: 1px; border-bottom-width: 5px; border-left-width: 5px; border-bottom-left-radius: 4px; }
.rf-corner.br { bottom: 1px; right: 1px; border-bottom-width: 5px; border-right-width: 5px; border-bottom-right-radius: 4px; }
.rf-label {
  position: absolute;
  top: 10px;
  left: 10px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 2px 10px;
  border-radius: 999px;
  background: #0d1522;
  color: #e8eef8;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.6;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.rf-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--rf-color);
  animation: rf-pulse 1.4s ease-in-out infinite;
}
.rf.paused .rf-dot, .rf.stopping .rf-dot { animation: none; }
@keyframes rf-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.45; }
}
</style>
