<script setup lang="ts">
// 浮动批次托盘：本批总数 / 最近两项缩略图 / 预览（左右切换、复制、定位、右键删除）/ 清空
import { ref, computed, watch, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

interface BatchItem {
  id: string;
  path: string;
  thumb: string;
  kind: string;
  createdAt: string;
  width: number;
  height: number;
}

const items = ref<BatchItem[]>([]);
const thumbs = ref<Record<string, string>>({});
const previewId = ref<string | null>(null);
const previewSrc = ref("");
const msg = ref("");
let msgTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenBatch: (() => void) | null = null;

const recent = computed(() => items.value.slice(-2).reverse());
const preview = computed<BatchItem | null>(() => items.value.find((i) => i.id === previewId.value) || null);
const previewIndex = computed(() => items.value.findIndex((i) => i.id === previewId.value));

/// ms=0 时保持显示，直到下一次 say() 覆盖（拖拽中提示不提前消失）
function say(text: string, ms = 2400) {
  msg.value = text;
  if (msgTimer) { clearTimeout(msgTimer); msgTimer = null; }
  if (ms > 0) msgTimer = setTimeout(() => (msg.value = ""), ms);
}

async function loadThumbs() {
  for (const it of items.value) {
    if (thumbs.value[it.id]) continue;
    try {
      thumbs.value[it.id] = await invoke<string>("read_image_base64", { path: it.thumb || it.path });
    } catch { /* 忽略 */ }
  }
}

async function refresh() {
  try {
    items.value = await invoke<BatchItem[]>("list_batch");
  } catch (e) {
    items.value = [];
    say("读取批次失败：" + e);
  }
  if (previewId.value && !items.value.some((i) => i.id === previewId.value)) {
    previewId.value = items.value.length ? items.value[items.value.length - 1].id : null;
  }
  void loadThumbs();
}

watch(previewId, async (id) => {
  previewSrc.value = "";
  const it = items.value.find((i) => i.id === id);
  if (!it) return;
  try {
    previewSrc.value = await invoke<string>("read_image_base64", { path: it.path });
  } catch (e) {
    say("读取预览失败：" + e);
  }
});

function openPreview(id: string) {
  previewId.value = id;
}
function closePreview() {
  previewId.value = null;
}
function stepPreview(delta: number) {
  const n = items.value.length;
  if (!n) return;
  const cur = previewIndex.value < 0 ? n - 1 : previewIndex.value;
  const next = (cur + delta + n) % n;
  previewId.value = items.value[next].id;
}

async function copyItem(it: BatchItem | null) {
  if (!it) return;
  try {
    const dataUrl = await invoke<string>("read_image_base64", { path: it.path });
    const r = await invoke<string>("copy_image_to_clipboard", { dataUrl });
    say(r);
  } catch (e) {
    say("复制失败：" + e);
  }
}

async function locateItem(it: BatchItem | null) {
  if (!it) return;
  const dir = it.path.replace(/[\\/][^\\/]+$/, "");
  try {
    await invoke("open_folder", { path: dir });
  } catch (e) {
    say("打开位置失败：" + e);
  }
}

async function removeItem(id: string) {
  try {
    const r = await invoke<{ ok: boolean; message: string }>("remove_batch_item", { id });
    say(r.message);
    await refresh();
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
    await refresh();
  } catch (e) {
    say("清空失败：" + e);
  }
}

// 整批/单张拖出：按住即进入系统拖放（DoDragDrop + CF_HDROP），拖到资源管理器/聊天窗口即落地为真实文件
const dragBusy = ref(false);
async function dragOut(ids?: string[]) {
  if (dragBusy.value) return; // 拖拽未结束前忽略重复按下，避免并发启动两次系统拖放
  if (!items.value.length) { say("批次为空，先截几张图"); return; }
  dragBusy.value = true;
  say("拖到资源管理器或聊天窗口后松手（Esc 取消）…", 0);
  try {
    const r = await invoke<string>("drag_out_batch", { ids: ids && ids.length ? ids : null });
    say(r);
  } catch (e) {
    say("拖出失败：" + e);
    // 兜底：提示可用复制图片
  } finally {
    dragBusy.value = false;
  }
}

async function openMain() {
  await invoke("show_main_window").catch(() => {});
}

async function hide() {
  await invoke("hide_tray").catch(() => {});
  await getCurrentWindow().hide().catch(() => {});
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    if (previewId.value) closePreview();
    else void hide();
  } else if (previewId.value && e.key === "ArrowLeft") {
    stepPreview(-1);
  } else if (previewId.value && e.key === "ArrowRight") {
    stepPreview(1);
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  await refresh();
  try {
    unlistenBatch = await listen("batch-changed", () => { void refresh(); });
  } catch { /* ignore */ }
});

onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  if (unlistenBatch) { try { unlistenBatch(); } catch { /* ignore */ } }
  if (msgTimer) clearTimeout(msgTimer);
});
</script>

<template>
  <div class="tray">
    <div class="head">
      <div class="title">本批素材 <b>{{ items.length }}</b> 项</div>
      <div class="hbtns">
        <button title="显示主窗口" @click="openMain">主窗</button>
        <button title="隐藏托盘（素材保留）" @click="hide">×</button>
      </div>
    </div>

    <template v-if="preview">
      <div class="pv">
        <img v-if="previewSrc" :src="previewSrc" class="pv-img" draggable="false" alt="预览" />
        <div v-else class="pv-loading">加载中…</div>
      </div>
      <div class="pvnav">
        <button @click="stepPreview(-1)">‹</button>
        <span>{{ previewIndex + 1 }} / {{ items.length }} · {{ preview.width }}×{{ preview.height }}</span>
        <button @click="stepPreview(1)">›</button>
      </div>
      <div class="acts">
        <button class="pri" title="按住拖到资源管理器 / 聊天窗口" @mousedown.left.prevent="dragOut([preview.id])">拖出此图</button>
        <button @click="copyItem(preview)">复制图片</button>
        <button @click="locateItem(preview)">定位文件</button>
        <button class="danger" @click="removeItem(preview.id)">删除这张</button>
        <button @click="closePreview">返回</button>
      </div>
    </template>

    <template v-else>
      <div v-if="recent.length" class="grid">
        <div
          v-for="it in recent"
          :key="it.id"
          class="card"
          title="点击预览 · 右键删除这张"
          @click="openPreview(it.id)"
          @contextmenu.prevent="removeItem(it.id)"
        >
          <img v-if="thumbs[it.id]" :src="thumbs[it.id]" draggable="false" alt="缩略图" />
          <div v-else class="mini-loading">…</div>
          <span class="dim">{{ it.width }}×{{ it.height }}</span>
          <span class="drag-dot" title="按住拖到资源管理器 / 聊天窗口（落地为真实文件）" @mousedown.left.prevent.stop="dragOut([it.id])" @click.stop>拖</span>
        </div>
        <div v-if="recent.length === 1" class="card ghost">
          <span>下一张截图</span>
        </div>
      </div>
      <div v-else class="empty">
        还没有素材。<br />截屏后按 Ctrl+S 保存，会自动加入本批；<br />可连续切窗口截多张，再整批处理。
      </div>
      <div class="foot">
        <span class="hint">点图预览 · 右键删除 · 按住「拖」拖出</span>
        <span class="foot-btns">
          <button :disabled="!items.length" title="按住拖到资源管理器 / 聊天窗口，一次拖出本批全部文件" @mousedown.left.prevent="dragOut()">拖出整批</button>
          <button :disabled="!items.length" @click="clearAll">清空</button>
        </span>
      </div>
    </template>

    <div class="msg" :class="{ on: msg }">{{ msg }}</div>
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
.head { display: flex; align-items: center; justify-content: space-between; padding: 0 4px; }
.title { font-size: 13px; font-weight: 600; color: var(--ink, #18273a); letter-spacing: .2px; }
.title b { color: var(--blue-deep, #1f5fd0); font-size: 15px; margin: 0 2px; font-variant-numeric: tabular-nums; }
.hbtns { display: flex; gap: 4px; }
.hbtns button, .foot button, .acts button, .pvnav button {
  background: rgba(255, 255, 255, .45); color: var(--ink-2, #4d5d70);
  box-shadow: inset 0 0 0 1px rgba(28, 52, 86, .14), inset 0 1px 0 rgba(255, 255, 255, .6);
  border: 0; border-radius: 8px;
  padding: 4px 9px; font-size: 11px; cursor: pointer; font-family: inherit;
  transition: color .15s ease, background .15s ease, box-shadow .15s ease;
}
.hbtns button:hover, .foot button:hover, .acts button:hover, .pvnav button:hover {
  color: var(--blue-deep, #1f5fd0); background: rgba(255, 255, 255, .85);
  box-shadow: inset 0 0 0 1px rgba(46, 124, 246, .32);
}
button:disabled { opacity: .42; cursor: default; }
.grid { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; flex: 1; min-height: 0; }
.card {
  position: relative; background: var(--soft, #f2f6fb); border-radius: 12px;
  overflow: hidden; cursor: pointer; display: flex; align-items: center; justify-content: center;
  min-height: 120px; transition: background .16s ease;
}
.card:hover { background: #e9f1fc; }
.card img { width: 100%; height: 100%; max-height: 150px; object-fit: contain; }
.card.ghost { background: rgba(242, 246, 251, .5); color: var(--ink-3, #7f8da0); cursor: default; font-size: 11px; }
.card .dim {
  position: absolute; right: 6px; bottom: 6px; font-size: 10px;
  background: rgba(255, 255, 255, .82); padding: 1px 5px; border-radius: 6px; color: var(--ink-3, #7f8da0);
  font-variant-numeric: tabular-nums;
}
.mini-loading, .pv-loading { color: var(--ink-3, #7f8da0); font-size: 11px; }
.empty { flex: 1; display: flex; align-items: center; justify-content: center; text-align: center; color: var(--ink-3, #7f8da0); line-height: 1.8; font-size: 11.5px; padding: 0 12px; }
.foot { display: flex; align-items: center; justify-content: space-between; gap: 6px; padding: 0 2px; }
.hint {
  flex: 1 1 auto; min-width: 0; color: var(--ink-3, #7f8da0); font-size: 10.5px; line-height: 1.3;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.foot button { white-space: nowrap; flex: none; }
.pv { flex: 1; min-height: 0; background: #eaf0f8; border-radius: 12px; display: flex; align-items: center; justify-content: center; overflow: hidden; }
.pv-img { max-width: 100%; max-height: 100%; object-fit: contain; }
.pvnav { display: flex; align-items: center; justify-content: center; gap: 10px; font-size: 11px; color: var(--ink-2, #4d5d70); font-variant-numeric: tabular-nums; }
.acts { display: flex; flex-wrap: wrap; gap: 5px; justify-content: center; }
.acts button { white-space: nowrap; }
.acts .pri {
  color: #fff; font-weight: 600;
  background: linear-gradient(180deg, rgba(86, 156, 255, .95), rgba(40, 114, 241, .95));
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .4), 0 0 0 1px rgba(28, 86, 200, .28), 0 8px 16px -12px rgba(40, 114, 241, .7);
}
.acts .pri:hover { color: #fff; background: linear-gradient(180deg, #68a8ff, #367ef6); box-shadow: inset 0 1px 0 rgba(255, 255, 255, .5), 0 0 0 1px rgba(28, 86, 200, .32); }
.acts .danger { color: var(--danger, #d45c5c); }
.acts .danger:hover { color: var(--danger-deep, #b94949); background: rgba(212, 92, 92, .08); box-shadow: inset 0 0 0 1px rgba(212, 92, 92, .34); }
.drag-dot {
  position: absolute; left: 6px; top: 6px; padding: 1px 7px; font-size: 10px; line-height: 16px;
  color: #fff; border-radius: 6px; cursor: grab; user-select: none;
  background: linear-gradient(180deg, rgba(86, 156, 255, .92), rgba(40, 114, 241, .92));
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, .4), 0 4px 10px -6px rgba(40, 114, 241, .8);
}
.drag-dot:active { cursor: grabbing; }
.foot-btns { display: flex; gap: 4px; flex: 0 0 auto; }
.msg {
  min-height: 14px; padding: 0 2px; font-size: 10.5px; color: #1f8076; text-align: center;
  opacity: 0; transition: opacity .15s; line-height: 14px; overflow-wrap: anywhere;
}
.msg.on { opacity: 1; }
</style>
