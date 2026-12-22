<script setup lang="ts">
// 应用内小确认卡：替代 window.confirm 的系统大弹窗（tauri.localhost 显示…），
// 尺寸贴合所在窗口——小窗里就是小卡片，不占满、不抢系统弹窗。
defineProps<{ message: string; confirmText?: string }>();
const emit = defineEmits<{ (e: "confirm"): void; (e: "cancel"): void }>();
</script>

<template>
  <div class="app-confirm-mask" role="alertdialog" aria-modal="true" @click.self="emit('cancel')">
    <div class="app-confirm-card">
      <p class="app-confirm-msg">{{ message }}</p>
      <div class="app-confirm-btns">
        <button class="app-confirm-btn" @click="emit('cancel')">取消</button>
        <button class="app-confirm-btn danger" autofocus @click="emit('confirm')">{{ confirmText || "删除" }}</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.app-confirm-mask {
  position: fixed; inset: 0; z-index: 999;
  display: flex; align-items: center; justify-content: center;
  background: rgba(24, 39, 58, .28); padding: 14px; box-sizing: border-box;
}
.app-confirm-card {
  width: min(300px, 100%); box-sizing: border-box;
  background: rgba(255, 255, 255, .98); border-radius: 14px; padding: 14px;
  box-shadow: 0 16px 40px -14px rgba(18, 44, 84, .5), inset 0 0 0 1px rgba(28, 52, 86, .1);
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
}
.app-confirm-msg {
  margin: 0 0 12px; font-size: 12.5px; line-height: 1.65;
  color: var(--ink, #18273a); white-space: pre-line; overflow-wrap: anywhere;
}
.app-confirm-btns { display: flex; justify-content: flex-end; gap: 8px; }
.app-confirm-btn {
  border: 0; border-radius: 8px; padding: 6px 14px; font-size: 12px; cursor: pointer;
  font-family: inherit; background: rgba(28, 52, 86, .08); color: var(--ink-2, #4d5d70);
}
.app-confirm-btn:hover { background: rgba(28, 52, 86, .14); }
.app-confirm-btn.danger { background: #d64545; color: #fff; font-weight: 600; }
.app-confirm-btn.danger:hover { background: #c23a3a; }
</style>
