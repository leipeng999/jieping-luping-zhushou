<script setup lang="ts">
// 贴纸面板：内置分类（标记/数字/箭头/提示，全部矢量 SVG）+ 自定义贴纸（导入 PNG/JPG/WebP/GIF，存 stickers.rs 目录）
import { ref, computed, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { BUILTIN_STICKERS } from "../editor/stickers";
import { StickerChoice } from "../editor/types";
import AppConfirm from "./AppConfirm.vue";

interface CustomSticker {
  id: string; name: string; category: string; path: string;
  width: number; height: number; createdAt: string;
}

const props = defineProps<{ selected?: StickerChoice | null; defaultCategory?: string }>();
const emit = defineEmits<{
  (e: "pick", s: StickerChoice): void;
  (e: "toast", msg: string): void;
}>();

const activeCat = ref(props.defaultCategory || BUILTIN_STICKERS[0].name);
const custom = ref<CustomSticker[]>([]);
const customImgs = ref<Record<string, string>>({});
const manage = ref(false);
const importing = ref(false);

const customCats = computed(() => Array.from(new Set(custom.value.map((c) => c.category))));
const allCats = computed(() => [...BUILTIN_STICKERS.map((c) => c.name), ...customCats.value.map((c) => "自定义:" + c)]);
const currentBuiltin = computed(() => BUILTIN_STICKERS.find((c) => c.name === activeCat.value) || null);
const currentCustom = computed(() =>
  activeCat.value.startsWith("自定义:")
    ? custom.value.filter((c) => c.category === activeCat.value.slice("自定义:".length))
    : custom.value,
);
const isCustomTab = computed(() => activeCat.value.startsWith("自定义:") || activeCat.value === "全部自定义");

function pickBuiltin(s: StickerChoice) {
  emit("pick", s);
  emit("toast", `已选择贴纸：${s.name}（点击画布放置）`);
}
function pickCustom(c: CustomSticker) {
  emit("pick", {
    kind: "image",
    src: customImgs.value[c.id] || "",
    name: c.name,
    naturalW: c.width,
    naturalH: c.height,
  });
  emit("toast", `已选择贴纸：${c.name}（点击画布放置）`);
}

async function refreshCustom() {
  try {
    custom.value = await invoke<CustomSticker[]>("list_custom_stickers");
    for (const c of custom.value) {
      if (!customImgs.value[c.id]) {
        try {
          customImgs.value[c.id] = await invoke<string>("read_image_base64", { path: c.path });
        } catch { /* 文件缺失时留空 */ }
      }
    }
  } catch (e) {
    emit("toast", "读取自定义贴纸失败：" + e);
  }
}

async function importFiles() {
  if (importing.value) return;
  importing.value = true;
  try {
    const files = await invoke<string[]>("pick_image_files", { multi: false });
    if (!files || !files.length) return;
    const path = files[0];
    const dataUrl = await invoke<string>("read_image_base64", { path });
    const base = path.split(/[\\/]/).pop() || "贴纸";
    const name = base.replace(/\.[^.]+$/, "");
    const cat = activeCat.value.startsWith("自定义:")
      ? activeCat.value.slice("自定义:".length)
      : (isCustomTab.value ? "自定义" : "自定义");
    const rec = await invoke<CustomSticker>("import_sticker", { name, category: cat, dataUrl });
    await refreshCustom();
    activeCat.value = "自定义:" + rec.category;
    emit("toast", `已导入自定义贴纸「${rec.name}」${rec.width}×${rec.height}（保存在本机贴纸库）`);
  } catch (e) {
    emit("toast", "导入贴纸失败：" + e);
  } finally {
    importing.value = false;
  }
}

// 应用内确认（与主窗/小窗/历史库同一确认卡，替代系统 confirm 大弹窗）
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
async function removeCustom(c: CustomSticker) {
  if (!(await askConfirm(`删除自定义贴纸「${c.name}」？\n会同时删除本机贴纸文件，不可恢复。`))) return;
  try {
    const msg = await invoke<string>("delete_sticker", { id: c.id });
    delete customImgs.value[c.id];
    await refreshCustom();
    emit("toast", msg);
  } catch (e) {
    emit("toast", "删除失败：" + e);
  }
}

watch(() => props.defaultCategory, (v) => { if (v) activeCat.value = v; });
onMounted(refreshCustom);
defineExpose({ refreshCustom });
</script>

<template>
  <div class="sticker-panel" role="region" aria-label="贴纸面板">
    <div class="sp-head">
      <div class="sp-cats" role="tablist" aria-label="贴纸分类">
        <button
          v-for="c in allCats"
          :key="c"
          class="seg-btn"
          :class="{ on: activeCat === c }"
          role="tab"
          :aria-selected="activeCat === c"
          @click="activeCat = c"
        >{{ c.replace('自定义:', '') }}</button>
      </div>
      <span class="spacer"></span>
      <button class="btn sm" :disabled="importing" title="从本机图片导入贴纸" @click="importFiles">{{ importing ? '导入中…' : '导入贴纸' }}</button>
      <button class="btn sm" :class="{ on: manage }" title="管理自定义贴纸" @click="manage = !manage">{{ manage ? '完成管理' : '管理' }}</button>
    </div>

    <div v-if="currentBuiltin && !isCustomTab" class="sp-grid">
      <button
        v-for="s in currentBuiltin.items"
        :key="s.name"
        class="sp-item"
        :class="{ on: selected && selected.name === s.name }"
        :title="s.name"
        :aria-label="s.name"
        :aria-pressed="!!selected && selected.name === s.name"
        @click="pickBuiltin(s)"
      >
        <span v-if="s.kind === 'emoji'" class="sp-emoji">{{ s.emoji }}</span>
        <img v-else :src="s.src" :alt="s.name" draggable="false" />
      </button>
    </div>

    <div v-else-if="currentCustom.length" class="sp-grid">
      <!-- 自定义贴纸项用 div[role=button]：内部还需放删除按钮，避免 button 嵌套 button 的非法 DOM -->
      <div
        v-for="c in currentCustom"
        :key="c.id"
        class="sp-item custom"
        :class="{ on: selected && selected.name === c.name }"
        role="button"
        tabindex="0"
        :title="`${c.name} · ${c.width}×${c.height}`"
        :aria-label="c.name"
        :aria-pressed="!!selected && selected.name === c.name"
        @click="manage ? null : pickCustom(c)"
        @keydown.enter.prevent="manage ? null : pickCustom(c)"
        @keydown.space.prevent="manage ? null : pickCustom(c)"
      >
        <img v-if="customImgs[c.id]" :src="customImgs[c.id]" :alt="c.name" draggable="false" />
        <span v-else class="sp-missing">?</span>
        <button v-if="manage" class="sp-del" type="button" title="删除该自定义贴纸" @click.stop="removeCustom(c)">×</button>
      </div>
    </div>
    <div v-else class="sp-empty">还没有自定义贴纸。点右上「导入贴纸」添加本机 PNG / JPG / WebP / GIF 图片。</div>

    <div class="sp-foot">
      <span v-if="selected">当前贴纸：<b>{{ selected.name }}</b> · 原始尺寸 {{ selected.naturalW }} × {{ selected.naturalH }} px</span>
      <span v-else>未选择贴纸（点上方网格中的贴纸）</span>
      <span class="sp-hint">点击画布放置 · 拖动移动 · 拖角缩放 · Delete 删除</span>
    </div>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>
