<script setup lang="ts">
// 历史库工作区：左侧列表（懒加载缩略图、置顶星标、勾选）+ 右侧大图预览与元信息 + 底部操作条
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, emit as tauriEmit } from "@tauri-apps/api/event";
import AppConfirm from "./AppConfirm.vue";

interface AssetRecord {
  id: string; path: string; thumb: string; createdAt: string; width: number; height: number; bytes: number;
  pinned: boolean; source: string; meta: string;
}

const props = defineProps<{ rootDir?: string; active?: boolean }>();
const emit = defineEmits<{
  (e: "edit", a: AssetRecord): void;
  (e: "toast", msg: string): void;
  (e: "changed"): void;
  (e: "undo", r: { ok: boolean; message: string; trashId: string | null; count: number; expiresInSec: number }): void;
  (e: "collage", paths: string[]): void;
}>();

const list = ref<AssetRecord[]>([]);
const thumbs = ref<Record<string, string>>({});
const loading = ref(false);
const selectedId = ref("");
const checked = ref<string[]>([]);
const previewUrl = ref("");
const previewZoom = ref(100);
const previewLoading = ref(false);
// 预览连播：按列表顺序自动轮播（勾选了多张时只播勾选的）
const playing = ref(false);
const playIntervalSec = ref(2);
let playTimer: ReturnType<typeof setInterval> | null = null;
// 批量合并：勾选多张后纵向/横向合并，可统一尺寸、每张统一裁边
const mergeDir = ref<"vertical" | "horizontal">("vertical");
const mergeUnify = ref(true);
const mergeCropPct = ref(0);
const mergeBusy = ref(false);
// AI 链接包：把当前历史图上传生成直链
const aiPackBusy = ref(false);
async function pinToDesktop(it: AssetRecord) {
  emit("toast", "正在贴图置顶…");
  try {
    // 预览图可能还是上一张的（加载中/已切换），贴图必须按这条记录的路径读，防贴错图
    const dataUrl = await invoke<string>("read_image_base64", { path: it.path });
    await invoke("pin_image", { dataUrl, width: it.width || 0, height: it.height || 0 });
    emit("toast", "已贴图置顶（拖动移动，滚轮缩放，双击关闭）");
  } catch (e) {
    emit("toast", "贴图失败：" + e);
  }
}
async function packCurrentForAi(a: AssetRecord) {
  if (aiPackBusy.value) return;
  aiPackBusy.value = true;
  try {
    const st = await invoke<{ configured: boolean; missing: string[] }>("ai_link_status");
    if (!st.configured) {
      emit("toast", "未配置对象存储：到设置 → AI 链接包填写后，就能把历史图生成链接发给 AI");
      return;
    }
    const res = await invoke<{ promptText: string; expireAt: string }>("upload_ai_link_pack", {
      params: { title: "历史截图", filePath: a.path, annotations: [], notes: [], ocrText: "", transcript: "" },
    });
    try { await navigator.clipboard.writeText(res.promptText); } catch { /* 剪贴板失败仍提示 */ }
    emit("toast", `AI 链接包已生成并复制提示文本（${res.expireAt} 过期）`);
  } catch (e) {
    emit("toast", "生成链接包失败：" + (e instanceof Error ? e.message : String(e)));
  } finally {
    aiPackBusy.value = false;
  }
}

// 应用内确认（替代系统 confirm 大弹窗）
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
const current = computed(() => list.value.find((a) => a.id === selectedId.value) || null);
const currentIndex = computed(() => list.value.findIndex((a) => a.id === selectedId.value));
const playList = computed(() => (checked.value.length >= 2 ? list.value.filter((a) => checked.value.includes(a.id)) : list.value));
const allChecked = computed(() => list.value.length > 0 && checked.value.length === list.value.length);

const SRC_LABELS: Record<string, string> = {
  shot: "截屏", delay: "延时", long: "长图", region: "固定区域", gif: "GIF", import: "本地导入", ocr: "取字", translate: "翻译", merge: "合并",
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
/** 悬停提示：只显示几月几号几时几分 + 图片名称；时间解析不到只显示名称，不显示假时间 */
function hoverTitle(a: AssetRecord): string {
  const name = fileName(a.path || "");
  let d = new Date(a.createdAt || "");
  if (isNaN(d.getTime())) {
    const m = name.match(/(20\d{2})[-_]?(\d{2})[-_]?(\d{2})[-_ T]?(\d{2})[:_-]?(\d{2})(?:[:_-]?(\d{2}))?/);
    if (m) d = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0));
  }
  if (isNaN(d.getTime())) return name;
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getMonth() + 1}月${d.getDate()}日 ${p(d.getHours())}:${p(d.getMinutes())} · ${name}`;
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

const previewCache = new Map<string, string>();
async function loadPreview(a: AssetRecord) {
  const cached = previewCache.get(a.id);
  if (cached) { previewUrl.value = cached; previewLoading.value = false; return; }
  previewLoading.value = true;
  // 不先清空旧图（防闪），新图读好再换
  try {
    const url = await invoke<string>("read_image_base64", { path: a.path });
    previewCache.set(a.id, url);
    if (selectedId.value === a.id) previewUrl.value = url;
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

function stepPreview(delta: number) {
  const arr = playList.value;
  if (!arr.length) return;
  const cur = arr.findIndex((a) => a.id === selectedId.value);
  const next = arr[((cur < 0 ? 0 : cur) + delta + arr.length) % arr.length];
  select(next);
}
function stopPlay() {
  playing.value = false;
  if (playTimer) { clearInterval(playTimer); playTimer = null; }
}
function startPlay() {
  if (playList.value.length < 2) { emit("toast", "至少要有 2 张图才能连播（勾选多张则只播勾选的）"); return; }
  stopPlay();
  playing.value = true;
  playTimer = setInterval(() => stepPreview(1), Math.max(1, playIntervalSec.value) * 1000);
}
function togglePlay() { if (playing.value) stopPlay(); else startPlay(); }
watch(playIntervalSec, () => { if (playing.value) startPlay(); });
watch(() => props.active, (v) => { if (!v) stopPlay(); });

function loadImg(dataUrl: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("图片解码失败"));
    img.src = dataUrl;
  });
}
async function mergeChecked() {
  const arr = list.value.filter((a) => checked.value.includes(a.id));
  if (arr.length < 2) { emit("toast", "先勾选至少 2 张图再合并"); return; }
  if (mergeBusy.value) return;
  mergeBusy.value = true;
  stopPlay();
  try {
    const crop = Math.min(40, Math.max(0, mergeCropPct.value || 0)) / 100;
    const imgs: { img: HTMLImageElement; sx: number; sy: number; sw: number; sh: number }[] = [];
    for (const a of arr) {
      const url = await invoke<string>("read_image_base64", { path: a.path });
      const img = await loadImg(url);
      const sx = Math.round(img.naturalWidth * crop), sy = Math.round(img.naturalHeight * crop);
      const sw = Math.max(1, img.naturalWidth - sx * 2), sh = Math.max(1, img.naturalHeight - sy * 2);
      imgs.push({ img, sx, sy, sw, sh });
    }
    const vertical = mergeDir.value === "vertical";
    const targetW = vertical ? Math.max(...imgs.map((i) => i.sw)) : 0;
    const targetH = vertical ? 0 : Math.max(...imgs.map((i) => i.sh));
    const sizes = imgs.map((i) => {
      if (!mergeUnify.value) return { w: i.sw, h: i.sh };
      if (vertical) return { w: targetW, h: Math.max(1, Math.round((i.sh * targetW) / i.sw)) };
      return { w: Math.max(1, Math.round((i.sw * targetH) / i.sh)), h: targetH };
    });
    const W = vertical ? Math.max(...sizes.map((x) => x.w)) : sizes.reduce((n, x) => n + x.w, 0);
    const H = vertical ? sizes.reduce((n, x) => n + x.h, 0) : Math.max(...sizes.map((x) => x.h));
    if (W > 30000 || H > 30000 || W * H > 120_000_000) {
      emit("toast", `合并后 ${W}×${H} 太大了，请减少张数或先裁边`);
      return;
    }
    const canvas = document.createElement("canvas");
    canvas.width = W; canvas.height = H;
    const ctx = canvas.getContext("2d")!;
    ctx.fillStyle = "#ffffff"; ctx.fillRect(0, 0, W, H);
    let x = 0, y = 0;
    imgs.forEach((it, idx) => {
      ctx.drawImage(it.img, it.sx, it.sy, it.sw, it.sh, x, y, sizes[idx].w, sizes[idx].h);
      if (vertical) y += sizes[idx].h; else x += sizes[idx].w;
    });
    const dataUrl = canvas.toDataURL("image/png");
    const path = await invoke<string>("save_canvas_png", { dataUrl });
    await invoke("save_asset", {
      path, thumb: path, width: W, height: H, source: "merge",
      meta: JSON.stringify({ count: arr.length, direction: mergeDir.value, cropPct: mergeCropPct.value || 0 }),
    });
    emit("toast", `已合并 ${arr.length} 张为 ${W}×${H} 并入库：${path}`);
    checked.value = [];
    await reload(false);
    const merged = list.value.find((a) => a.path === path);
    if (merged) select(merged);
  } catch (e) {
    emit("toast", "合并失败：" + e);
  } finally {
    mergeBusy.value = false;
  }
}

function toggleCheck(id: string) {
  const i = checked.value.indexOf(id);
  if (i >= 0) checked.value.splice(i, 1);
  else checked.value.push(id);
}
// 勾选框按住下拉扫选 + 边缘自动滚动（同主窗右侧/小窗）：
// 只选指针真正扫过的行，拖到列表上下边缘自动滚动、新露出项继续勾/取消，松开即停。
let histDragSel: { value: boolean; visited: Set<string>; x: number; y: number; raf: number } | null = null;
const histScrollEl = ref<HTMLElement | null>(null);
function applyHistDragSel(id: string) {
  if (!histDragSel || histDragSel.visited.has(id)) return;
  histDragSel.visited.add(id);
  const has = checked.value.includes(id);
  if (histDragSel.value && !has) checked.value = [...checked.value, id];
  if (!histDragSel.value && has) checked.value = checked.value.filter((x) => x !== id);
}
function histSweepHit() {
  if (!histDragSel) return;
  const el = document.elementFromPoint(histDragSel.x, histDragSel.y)?.closest<HTMLElement>("[data-hist-id]");
  if (el?.dataset.histId) applyHistDragSel(el.dataset.histId);
}
function histSweepAutoScroll() {
  if (!histDragSel) return;
  const box = histScrollEl.value;
  if (box) {
    const r = box.getBoundingClientRect(), edge = 40;
    let dy = 0;
    if (histDragSel.y > r.bottom - edge) dy = Math.min(16, (histDragSel.y - (r.bottom - edge)) / 2 + 3);
    else if (histDragSel.y < r.top + edge) dy = -Math.min(16, (r.top + edge - histDragSel.y) / 2 + 3);
    if (dy) { box.scrollTop += dy; histSweepHit(); }
  }
  histDragSel.raf = requestAnimationFrame(histSweepAutoScroll);
}
function onHistCheckPointerDown(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  histDragSel = { value: !checked.value.includes(id), visited: new Set(), x: e.clientX, y: e.clientY, raf: 0 };
  applyHistDragSel(id);
  histDragSel.raf = requestAnimationFrame(histSweepAutoScroll);
  const move = (ev: PointerEvent) => {
    if (!histDragSel) return;
    if (!(ev.buttons & 1)) { up(); return; }
    histDragSel.x = ev.clientX; histDragSel.y = ev.clientY;
    histSweepHit();
  };
  const up = () => {
    if (histDragSel) cancelAnimationFrame(histDragSel.raf);
    histDragSel = null;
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
// 历史库拖出：勾选多张后按住任一已勾选行拖动，一次拖出全部勾选原文件；没勾选只拖该张
const histDragBusy = ref(false);
let histPress: { x: number; y: number; asset: AssetRecord; moved: boolean } | null = null;
let histSuppressClickUntil = 0;
async function dragOutHistPaths(paths: string[]) {
  if (histDragBusy.value || !paths.length) return;
  histDragBusy.value = true;
  emit("toast", `拖出 ${paths.length} 个文件：拖到桌面或聊天窗口后松手（Esc 取消）`);
  try {
    emit("toast", await invoke<string>("drag_out_paths", { paths }));
  } catch (e) { emit("toast", "拖出失败：" + e); }
  finally { histDragBusy.value = false; }
}
function onHistRowPointerDown(e: PointerEvent, a: AssetRecord) {
  if (e.button !== 0) return;
  if ((e.target as HTMLElement).closest("input")) return;
  histPress = { x: e.clientX, y: e.clientY, asset: a, moved: false };
  const move = (ev: PointerEvent) => {
    if (!histPress || histPress.moved) return;
    if (Math.hypot(ev.clientX - histPress.x, ev.clientY - histPress.y) > 6) {
      histPress.moved = true;
      histSuppressClickUntil = Date.now() + 800;
      const a0 = histPress.asset;
      const paths = checked.value.includes(a0.id) && checked.value.length > 1
        ? list.value.filter((x) => checked.value.includes(x.id)).map((x) => x.path)
        : [a0.path];
      cleanup();
      void dragOutHistPaths(paths);
    }
  };
  const up = () => cleanup();
  const cleanup = () => {
    histPress = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
}
function onHistRowClick(a: AssetRecord) {
  if (Date.now() < histSuppressClickUntil) return;
  select(a);
}
function toggleAll() {
  if (allChecked.value) checked.value = [];
  else checked.value = list.value.map((a) => a.id);
}

let listFingerprint = "";
async function reload(preserveSelection = true) {
  try {
    const old = selectedId.value;
    const fresh = await invoke<AssetRecord[]>("list_assets");
    // 防闪：指纹没变（轮询/自发事件）就不换列表、不重读预览
    const fp = fresh.map((a) => a.id + "|" + a.path).join("\n");
    if (preserveSelection && fp === listFingerprint && list.value.length) return;
    listFingerprint = fp;
    loading.value = true;
    list.value = fresh;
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
  if (!(await askConfirm(`删除选中的 ${n} 张历史截图原文件？\n60 秒内可撤销，超时真删。`))) return;
  try {
    const r = await invoke<{ ok: boolean; message: string; trashId: string | null; count: number; expiresInSec: number }>("delete_assets", { ids });
    if (!r.trashId) emit("toast", r.message);
    emit("undo", r);
    for (const id of ids) delete thumbs.value[id];
    if (ids.includes(selectedId.value)) selectedId.value = "";
    await reload(false);
    void tauriEmit("assets-changed").catch(() => {});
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
  if (!(await askConfirm("确定清空全部历史截图？\n磁盘文件会一并删除，不可恢复。"))) return;
  try {
    const r = await invoke<{ ok: boolean; message: string }>("clear_assets");
    emit("toast", r.message);
    thumbs.value = {};
    checked.value = [];
    selectedId.value = "";
    previewUrl.value = "";
    await reload(false);
    void tauriEmit("assets-changed").catch(() => {});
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
async function locateCurrent() {
  if (!current.value) return;
  try {
    const msg = await invoke<string>("open_folder", { path: current.value.path });
    emit("toast", msg);
  } catch (e) {
    emit("toast", "定位文件失败：" + e);
  }
}

function onKeydown(e: KeyboardEvent) {
  if (!props.active) return;
  const t = e.target as HTMLElement | null;
  if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA")) return;
  if (e.key === "ArrowLeft") { e.preventDefault(); stepPreview(-1); return; }
  if (e.key === "ArrowRight") { e.preventDefault(); stepPreview(1); return; }
  if (e.key === "Delete" && (checked.value.length || selectedId.value)) {
    e.preventDefault();
    deleteSelected();
  }
}

let unlistenSync: (() => void)[] = [];
let syncTimer: ReturnType<typeof setInterval> | null = null;
onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  void reload(false);
  // 三处同步：截屏/录屏/删除/撤销后小窗与右侧预览刷新时，历史库跟着刷新
  try {
    unlistenSync.push(await listen("batch-changed", () => { void reload(true); }));
    unlistenSync.push(await listen("assets-changed", () => { void reload(true); }));
  } catch { /* ignore */ }
  // 兜底轮询：事件漏收时 3 秒内同步（只在条数变化时重载，避免打断预览/连播）
  syncTimer = setInterval(async () => {
    try {
      const l = await invoke<AssetRecord[]>("list_assets");
      if (l.length !== list.value.length || (l[0]?.id || "") !== (list.value[0]?.id || "")) void reload(true);
    } catch { /* ignore */ }
  }, 3000);
});
onUnmounted(() => {
  stopPlay();
  unlistenSync.forEach((u) => { try { u(); } catch { /* ignore */ } });
  if (syncTimer) clearInterval(syncTimer);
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
        <button v-if="checked.length" class="btn sm" title="一键取消全部勾选" @click="checked = []">取消勾选({{ checked.length }})</button>
      </div>
      <div v-if="loading && !list.length" class="h-empty sm">正在读取历史库…</div>
      <div v-else-if="!list.length" class="h-empty sm">还没有历史截图。截屏保存入库后会出现在这里。</div>
      <div v-else ref="histScrollEl" class="hist-scroll">
        <div
          v-for="a in list"
          :key="a.id"
          class="hist-row"
          :class="{ on: selectedId === a.id, checked: checked.includes(a.id), pinned: a.pinned }"
          :title="hoverTitle(a)"
          :data-hist-id="a.id"
          @pointerdown="onHistRowPointerDown($event, a)"
          @click="onHistRowClick(a)"
          @dblclick="emit('edit', a)"
        >
          <input type="checkbox" :checked="checked.includes(a.id)" :aria-label="'勾选 ' + fileName(a.path)" title="按住下拉扫选，拖到边缘自动滚动" @pointerdown="onHistCheckPointerDown($event, a.id)" @click.stop.prevent />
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
          <button class="btn sm" title="上一张（←）" @click="stepPreview(-1)">‹</button>
          <span class="hist-zoom">{{ currentIndex + 1 }} / {{ list.length }}</span>
          <button class="btn sm" title="下一张（→）" @click="stepPreview(1)">›</button>
          <button class="btn sm" :class="{ on: playing }" :title="checked.length >= 2 ? '连播勾选的图' : '连播全部历史图'" @click="togglePlay">{{ playing ? '暂停连播' : '连播' }}</button>
          <select v-model.number="playIntervalSec" class="hist-interval" title="连播间隔" aria-label="连播间隔">
            <option :value="1">1 秒</option>
            <option :value="2">2 秒</option>
            <option :value="3">3 秒</option>
            <option :value="5">5 秒</option>
          </select>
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
          <button class="btn sm" title="把这张图贴到桌面置顶，边看边对照" @click="pinToDesktop(current)">贴图桌面</button>
          <button class="btn sm" :disabled="aiPackBusy" title="把这张图上传生成直链，复制提示文本发给 AI" @click="packCurrentForAi(current)">{{ aiPackBusy ? '上传中…' : 'AI 链接包' }}</button>
          <button class="btn sm danger" @click="deleteOne(current)">删除</button>
          <span class="spacer"></span>
          <button class="btn sm" title="把本机图片复制进 captures 并入历史库" @click="importLocal">从本地添加</button>
          <button class="btn sm danger" title="清空已勾选项；未勾选时清空当前项" :disabled="!checked.length && !selectedId" @click="deleteSelected">删除所选{{ checked.length ? '（' + checked.length + '）' : '' }}</button>
          <button class="btn sm" title="在资源管理器中定位当前文件" @click="locateCurrent">定位文件</button>
          <button class="btn sm" title="打开保存目录" @click="openDir">打开目录</button>
          <button class="btn sm danger" :disabled="!list.length" @click="clearAll">清空全部</button>
        </div>
      </template>
      <div v-else class="h-empty" title="双击缩略图进入画布编辑；Delete 删除勾选项">{{ list.length ? '点左侧任意一张看大图，双击进画布继续编辑。' : '左侧还没有图可选。先截一张保存入库，再回来点图看大图。' }}</div>
      <div class="hist-merge" aria-label="合并">
        <b>合并</b>
        <span>已勾选 {{ checked.length }} 张（至少 2 张）</span>
        <div class="seg seg-inline" role="group" aria-label="合并方向">
          <button class="seg-btn" :class="{ on: mergeDir === 'vertical' }" @click="mergeDir = 'vertical'">纵向 ↓</button>
          <button class="seg-btn" :class="{ on: mergeDir === 'horizontal' }" @click="mergeDir = 'horizontal'">横向 →</button>
        </div>
        <label class="hist-chk"><input type="checkbox" v-model="mergeUnify" /> {{ mergeDir === 'vertical' ? '统一宽度' : '统一高度' }}</label>
        <label class="hist-crop">每张裁边
          <input type="number" min="0" max="40" step="1" v-model.number="mergeCropPct" /> %
        </label>
        <button class="liquid sm" :disabled="checked.length < 2 || mergeBusy" @click="mergeChecked">{{ mergeBusy ? '合并中…' : '合并勾选图' }}</button>
        <button class="btn sm" :disabled="checked.length < 2" title="打开画布自由拖动、缩放、调层级拼接" @click="emit('collage', list.filter((a) => checked.includes(a.id)).map((a) => a.path))">自由拼接</button>
        <span class="hist-merge-tip" title="纵/横合并是快速选项；「自由拼接」可任意拖动摆放">合并后自动入库。</span>
      </div>
    </section>
    <AppConfirm v-if="confirmMsg" :message="confirmMsg" @confirm="settleConfirm(true)" @cancel="settleConfirm(false)" />
  </div>
</template>
