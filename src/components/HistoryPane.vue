<script setup lang="ts">
// 历史库工作区：左侧列表（懒加载缩略图、置顶星标、勾选）+ 右侧大图预览与元信息 + 底部操作条
import { ref, computed, onMounted, onUnmounted, nextTick } from "vue";
import { invoke } from "@tauri-apps/api/core";

interface AssetRecord {
  id: string; path: string; thumb: string; createdAt: string; width: number; height: number; bytes: number;
  pinned: boolean; source: string; meta: string;
}

const props = defineProps<{ rootDir?: string; active?: boolean }>();
const emit = defineEmits<{
  (e: "edit", a: AssetRecord): void;
  (e: "toast", msg: string): void;
  (e: "changed"): void;
}>();

const list = ref<AssetRecord[]>([]);
const thumbs = ref<Record<string, string>>({});
const loading = ref(false);
const selectedId = ref("");
const checked = ref<string[]>([]);
const previewUrl = ref("");
const previewZoom = ref(100);
const previewLoading = ref(false);

const current = computed(() => list.value.find((a) => a.id === selectedId.value) || null);
const allChecked = computed(() => list.value.length > 0 && checked.value.length === list.value.length);

const SRC_LABELS: Record<string, string> = {
  shot: "截屏", delay: "延时", long: "长图", region: "固定区域", gif: "GIF", import: "本地导入", ocr: "取字", translate: "翻译",
};
function sourceLabel(a: AssetRecord): string {
  if (!a.source) return "";
  if (a.source === "delay") {
    try {
      const m = JSON.parse(a.meta || "{}");
      if (m.delaySec) return `延时 ${m.delaySec}s`;
    } catch { /* ignore */ }
  }
  if (a.source === "region") {
    try {
      const m = JSON.parse(a.meta || "{}");
      if (m.preset) return `固定区域·${m.preset}`;
    } catch { /* ignore */ }
  }
  if (a.source === "gif") {
    try {
      const m = JSON.parse(a.meta || "{}");
      if (m.fps) return `GIF ${m.durationSec || "?"}s ${m.fps}fps`;
    } catch { /* ignore */ }
  }
  return SRC_LABELS[a.source] || a.source;
}
function metaPairs(a: AssetRecord): { k: string; v: string }[] {
  try {
    const m = JSON.parse(a.meta || "{}");
    if (!m || typeof m !== "object") return [];
    return Object.keys(m).map((k) => ({ k, v: String(m[k]) }));
  } catch {
    return [];
  }
}
function fmtBytes(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(2)} MB`;
}
function fmtDate(iso: string) {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso.slice(0, 16);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}
function fileName(p: string) {
  const i = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
  return i >= 0 ? p.slice(i + 1) : p;
}

async function loadThumb(id: string) {
  if (thumbs.value[id]) return;
  const a = list.value.find((x) => x.id === id);
  if (!a) return;
  try {
    const url = await invoke<string>("read_image_base64", { path: a.thumb || a.path });
    thumbs.value = { ...thumbs.value, [id]: url };
  } catch {
    try {
      const url = await invoke<string>("read_image_base64", { path: a.path });
      thumbs.value = { ...thumbs.value, [id]: url };
    } catch { /* 文件已丢失：留占位 */ }
  }
}

let observer: IntersectionObserver | null = null;
const pendingIds = new Map<Element, string>();
function bindObserver() {
  if (observer) return;
  observer = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (!e.isIntersecting) continue;
        const id = pendingIds.get(e.target);
        if (id) {
          observer?.unobserve(e.target);
          pendingIds.delete(e.target);
          void loadThumb(id);
        }
      }
    },
    { rootMargin: "160px" },
  );
}
const vLazy = {
  mounted(el: HTMLElement, binding: { value: string }) {
    el.dataset.thumbId = binding.value;
    bindObserver();
    pendingIds.set(el, binding.value);
    observer?.observe(el);
  },
  updated(el: HTMLElement, binding: { value: string }) {
    if (el.dataset.thumbId !== binding.value) {
      el.dataset.thumbId = binding.value;
      bindObserver();
      pendingIds.set(el, binding.value);
      observer?.observe(el);
    }
  },
  unmounted(el: HTMLElement) {
    pendingIds.delete(el);
    observer?.unobserve(el);
  },
};

async function loadPreview(a: AssetRecord) {
  previewLoading.value = true;
  previewUrl.value = "";
  try {
    previewUrl.value = await invoke<string>("read_image_base64", { path: a.path });
  } catch (e) {
    emit("toast", "读取原图失败：" + e);
  } finally {
    previewLoading.value = false;
  }
}

function select(a: AssetRecord) {
  selectedId.value = a.id;
  previewZoom.value = 100;
  void loadPreview(a);
}

function toggleCheck(id: string) {
  const i = checked.value.indexOf(id);
  if (i >= 0) checked.value.splice(i, 1);
  else checked.value.push(id);
}
function toggleAll() {
  if (allChecked.value) checked.value = [];
  else checked.value = list.value.map((a) => a.id);
}

async function reload(preserveSelection = true) {
  loading.value = true;
  try {
    const old = selectedId.value;
    list.value = await invoke<AssetRecord[]>("list_assets");
    checked.value = checked.value.filter((id) => list.value.some((a) => a.id === id));
    if (preserveSelection && old && list.value.some((a) => a.id === old)) {
      const a = list.value.find((x) => x.id === old)!;
      selectedId.value = a.id;
      await loadPreview(a);
    } else if (!old && list.value.length) {
      select(list.value[0]);
    } else if (old && !list.value.some((a) => a.id === old)) {
      selectedId.value = "";
      previewUrl.value = "";
      if (list.value.length) select(list.value[0]);
    }
    emit("changed");
    // 让新渲染的缩略图容器触发懒加载
    await nextTick();
  } catch (e) {
    emit("toast", "读取历史库失败：" + e);
  } finally {
    loading.value = false;
  }
}

async function deleteChecked(ids: string[]) {
  if (!ids.length) return;
  const n = ids.length;
  if (!window.confirm(`删除选中的 ${n} 张历史截图？\n会同时删除磁盘文件，不可恢复。`)) return;
  try {
    const r = await invoke<{ ok: boolean; message: string }>("delete_assets", { ids });
    emit("toast", r.message);
    for (const id of ids) delete thumbs.value[id];
    if (ids.includes(selectedId.value)) selectedId.value = "";
    await reload(false);
  } catch (e) {
    emit("toast", "删除失败：" + e);
  }
}
function deleteSelected() { void deleteChecked(checked.value.length ? [...checked.value] : (selectedId.value ? [selectedId.value] : [])); }
async function deleteOne(a: AssetRecord) { await deleteChecked([a.id]); }

async function togglePin(a: AssetRecord) {
  try {
    const r = await invoke<{ ok: boolean; message: string }>("set_asset_pinned", { id: a.id, pinned: !a.pinned });
    emit("toast", r.message);
    await reload(true);
  } catch (e) {
    emit("toast", "置顶失败：" + e);
  }
}

async function saveAs(a: AssetRecord) {
  try {
    const defaultName = fileName(a.path);
    const ext = (defaultName.split(".").pop() || "png").toLowerCase();
    const dest = await invoke<string | null>("pick_save_path", { defaultName, extension: ext });
    if (!dest) return;
    const out = await invoke<string>("save_asset_as", { id: a.id, dest });
    emit("toast", `已另存副本：${out}`);
  } catch (e) {
    emit("toast", "另存失败：" + e);
  }
}

async function importLocal() {
  try {
    const files = await invoke<string[]>("pick_image_files", { multi: true });
    if (!files || !files.length) return;
    let ok = 0;
    for (const src of files) {
      try {
        await invoke("import_asset", { src });
        ok += 1;
      } catch (e) {
        emit("toast", `导入失败（${fileName(src)}）：${e}`);
      }
    }
    if (ok) emit("toast", `已从本地导入 ${ok} 张图片并入库`);
    await reload(false);
    if (ok && list.value.length) select(list.value[0]);
  } catch (e) {
    emit("toast", "打开文件选择失败：" + e);
  }
}

async function clearAll() {
  if (!list.value.length) return;
  if (!window.confirm("确定清空全部历史截图？\n磁盘文件会一并删除，不可恢复。")) return;
  try {
    const r = await invoke<{ ok: boolean; message: string }>("clear_assets");
    emit("toast", r.message);
    thumbs.value = {};
    checked.value = [];
    selectedId.value = "";
    previewUrl.value = "";
    await reload(false);
  } catch (e) {
    emit("toast", "清空失败：" + e);
  }
}

async function openDir() {
  try {
    const dir = props.rootDir || (await invoke<{ root: string }>("get_app_paths")).root;
    const msg = await invoke<string>("open_folder", { path: dir });
    emit("toast", msg);
  } catch (e) {
    emit("toast", "打开目录失败：" + e);
  }
}

function onKeydown(e: KeyboardEvent) {
  if (!props.active) return;
  const t = e.target as HTMLElement | null;
  if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA")) return;
  if (e.key === "Delete" && (checked.value.length || selectedId.value)) {
    e.preventDefault();
    deleteSelected();
  }
}

onMounted(() => {
  window.addEventListener("keydown", onKeydown);
  void reload(false);
});
onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  observer?.disconnect();
  observer = null;
  pendingIds.clear();
});
defineExpose({ reload, selectedId });
</script>

<template>
  <div class="hist-wrap">
    <aside class="hist-list" aria-label="历史列表">
      <div class="hist-list-head">
        <label class="hist-chk"><input type="checkbox" :checked="allChecked" @change="toggleAll" /> 全选</label>
        <span class="hist-count">共 {{ list.length }} 张 · 已选 {{ checked.length }} 项</span>
      </div>
      <div v-if="loading && !list.length" class="h-empty sm">正在读取历史库…</div>
      <div v-else-if="!list.length" class="h-empty sm">暂无历史截图。截屏并点「保存并入库」后，这里会出现缩略图。</div>
      <div v-else class="hist-scroll">
        <div
          v-for="a in list"
          :key="a.id"
          class="hist-row"
          :class="{ on: selectedId === a.id, checked: checked.includes(a.id), pinned: a.pinned }"
          @click="select(a)"
          @dblclick="emit('edit', a)"
        >
          <input type="checkbox" :checked="checked.includes(a.id)" :aria-label="'勾选 ' + fileName(a.path)" @click.stop="toggleCheck(a.id)" />
          <div v-lazy="a.id" class="hist-thumb">
            <img v-if="thumbs[a.id]" :src="thumbs[a.id]" :alt="fileName(a.path)" draggable="false" />
            <span v-else class="hist-ph">…</span>
          </div>
          <div class="hist-meta">
            <div class="hist-line1">
              <span v-if="a.pinned" class="hist-star" title="已置顶">★</span>
              <span class="hist-date">{{ fmtDate(a.createdAt).slice(5, 16) }}</span>
            </div>
            <div class="hist-line2">
              <span>{{ a.width }}×{{ a.height }}</span>
              <span>{{ fmtBytes(a.bytes) }}</span>
              <em v-if="sourceLabel(a)" class="src-tag">{{ sourceLabel(a) }}</em>
            </div>
          </div>
        </div>
      </div>
    </aside>

    <section class="hist-main" aria-label="历史预览与操作">
      <template v-if="current">
        <div class="hist-preview-bar">
          <span class="hist-file" :title="current.path">{{ fileName(current.path) }}</span>
          <em v-if="sourceLabel(current)" class="src-tag">{{ sourceLabel(current) }}</em>
          <span class="spacer"></span>
          <span v-if="current.pinned" class="hist-pin-tag">★ 已置顶</span>
          <button class="btn sm" title="缩小预览" @click="previewZoom = Math.max(25, previewZoom - 25)">−</button>
          <span class="hist-zoom">{{ previewZoom }}%</span>
          <button class="btn sm" title="放大预览" @click="previewZoom = Math.min(300, previewZoom + 25)">+</button>
          <button class="btn sm" title="适合宽度" @click="previewZoom = 100">适应</button>
        </div>
        <div class="hist-preview">
          <div v-if="previewLoading" class="h-empty sm">正在加载原图…</div>
          <img v-else-if="previewUrl" :src="previewUrl" :style="{ width: previewZoom + '%' }" :alt="fileName(current.path)" draggable="false" />
          <div v-else class="h-empty sm">无法读取原图（文件可能已被移走）</div>
        </div>
        <div class="hist-info">
          <div><b>完整路径</b><span :title="current.path">{{ current.path }}</span></div>
          <div><b>尺寸 / 大小</b><span>{{ current.width }} × {{ current.height }} px · {{ fmtBytes(current.bytes) }}</span></div>
          <div><b>创建时间</b><span>{{ fmtDate(current.createdAt) }}</span></div>
          <div><b>来源</b><span>{{ sourceLabel(current) || '截屏' }}</span></div>
          <div v-for="p in metaPairs(current)" :key="p.k"><b>{{ p.k }}</b><span>{{ p.v }}</span></div>
        </div>
        <div class="hist-actions">
          <button class="btn sm" title="置顶后排在列表最前" @click="togglePin(current)">{{ current.pinned ? '取消置顶' : '置顶' }}</button>
          <button class="btn sm" title="另存副本到任意位置（不影响历史）" @click="saveAs(current)">另存</button>
          <button class="liquid sm" title="载入画布继续用标注工具编辑" @click="emit('edit', current)">重新编辑</button>
          <button class="btn sm danger" @click="deleteOne(current)">删除</button>
          <span class="spacer"></span>
          <button class="btn sm" title="把本机图片复制进 captures 并入历史库" @click="importLocal">从本地添加</button>
          <button class="btn sm" title="清空已勾选项；未勾选时清空当前项" :disabled="!checked.length && !selectedId" @click="deleteSelected">删除所选{{ checked.length ? '（' + checked.length + '）' : '' }}</button>
          <button class="btn sm" title="打开保存目录" @click="openDir">打开目录</button>
          <button class="btn sm danger" :disabled="!list.length" @click="clearAll">清空全部</button>
        </div>
      </template>
      <div v-else class="h-empty">左侧选择一项查看大图与详情；双击缩略图直接进入画布继续编辑；Delete 删除勾选项。</div>
    </section>
  </div>
</template>
