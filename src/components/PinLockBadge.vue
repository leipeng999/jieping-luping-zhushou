<script setup lang="ts">
// 锁定贴图的小锁入口：贴图本体锁定后整窗鼠标穿透，小锁必须是独立小窗
// （label = pinlock1..pinlock8，对应 pin1..pin8），贴在贴图右上角，
// 半透明不抢眼，点它解锁（后端关小锁窗、贴图恢复接收鼠标）。
import { ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const label = getCurrentWindow().label;
const pinLabel = label.replace(/^pinlock/, "pin");
const busy = ref(false);

async function unlock() {
  if (busy.value) return;
  busy.value = true;
  try {
    await invoke("unlock_pin", { label: pinLabel });
    // 后端会关掉本小锁窗；万一没关，恢复可点状态
  } catch {
    busy.value = false;
  }
}
</script>

<template>
  <button
    type="button"
    class="pin-lock-badge"
    title="贴图已锁定，点此解锁"
    aria-label="解锁贴图"
    @click="unlock"
  >
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true">
      <rect x="5" y="11" width="14" height="9" rx="2" fill="currentColor" stroke="none" />
      <path d="M8 11V8a4 4 0 0 1 8 0v3" />
    </svg>
  </button>
</template>

<style scoped>
.pin-lock-badge {
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: rgba(13, 21, 34, 0.45);
  color: rgba(255, 255, 255, 0.85);
  cursor: pointer;
  opacity: 0.55;
  transition: opacity 0.15s ease, background 0.15s ease;
}
.pin-lock-badge:hover {
  opacity: 1;
  background: rgba(46, 124, 246, 0.9);
  color: #fff;
}
</style>
