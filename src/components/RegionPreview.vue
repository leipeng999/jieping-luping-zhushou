<script setup lang="ts">
// 固定区域悬停预览框：透明置顶窗只画框线+区域名，鼠标穿透（后端设置），
// 内容保护不进截屏。位置/尺寸由后端按预设坐标定位，本组件只显示标签。
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface PreviewInfo { name: string; width: number; height: number }
const info = ref<PreviewInfo | null>(null);
let unlisten: (() => void) | null = null;

onMounted(async () => {
  void invoke("write_app_log", { level: "信息", module: "固定区域预览", message: "预览窗前端已挂载" }).catch(() => {});
  try {
    unlisten = await listen<PreviewInfo>("region-preview-info", (ev) => { info.value = ev.payload; });
  } catch { /* ignore */ }
  try {
    const p = await invoke<PreviewInfo | null>("region_preview_payload");
    if (p) info.value = p;
  } catch { /* ignore */ }
});
onUnmounted(() => { if (unlisten) { try { unlisten(); } catch { /* ignore */ } } });
</script>

<template>
  <div class="rp">
    <div class="rp-frame"></div>
    <div v-if="info" class="rp-label">
      {{ info.name || "固定区域" }} · {{ info.width }}×{{ info.height }}
    </div>
  </div>
</template>

<style scoped>
.rp {
  position: fixed;
  inset: 0;
  background: transparent;
  pointer-events: none;
  user-select: none;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
}
.rp-frame {
  position: absolute;
  inset: 0;
  box-sizing: border-box;
  border: 2px solid #2f7cf6;
  outline: 1px solid rgba(255, 255, 255, .85);
  outline-offset: -3px;
  background: rgba(47, 124, 246, .08);
}
.rp-label {
  position: absolute;
  top: 4px;
  left: 4px;
  max-width: calc(100% - 8px);
  padding: 2px 8px;
  border-radius: 999px;
  background: #0d1522;
  color: #e8eef8;
  font-size: 12px;
  line-height: 1.5;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
