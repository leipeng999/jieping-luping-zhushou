<script setup lang="ts">
// 图上文字层（直接贴在图片/选区上，不弹窗）：
// - select：不把提取文本铺回原图、不显示文本层；用户直接在原图上按住
//   跨行拖选（字符级，只显示极淡选区高亮），松手即复制，Ctrl+A 复制
//   全图文字，右键/Esc 退出。块先按阅读顺序（行分组）排序再选，
//   字符偏移按字宽权重算（汉字宽、英文窄），不按字符数平均摊。
// - translate：译文紧贴原文正下方（不盖原文），靠底翻上方，相邻译文避让，
//   译不出的块不显示，右键/Esc 关闭。
// 坐标按图片在容器内的实际显示矩形（object-fit: contain 的留边）换算，
// 容器比例与图片不一致时也不会错位；字号随显示矩形缩放。
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

export interface TextBlock {
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

const props = withDefaults(
  defineProps<{
    imageUrl?: string;
    imgWidth: number;
    imgHeight: number;
    blocks: TextBlock[];
    mode: "select" | "translate";
    translations?: string[];
    showImage?: boolean;
  }>(),
  { imageUrl: "", translations: () => [], showImage: true },
);
const emit = defineEmits<{
  (e: "selection", text: string): void;
  (e: "copied", text: string): void;
  (e: "copyFailed"): void;
  (e: "close"): void;
}>();

const rootRef = ref<HTMLElement | null>(null);
const rootSize = ref({ w: 0, h: 0 });
let resizeObs: ResizeObserver | null = null;

// 图片在容器内的实际显示矩形（contain 居中留边）
const view = computed(() => {
  const W = Math.max(1, props.imgWidth);
  const H = Math.max(1, props.imgHeight);
  const cw = rootSize.value.w || W;
  const ch = rootSize.value.h || H;
  const s = Math.min(cw / W, ch / H);
  const w = W * s;
  const h = H * s;
  return { left: (cw - w) / 2, top: (ch - h) / 2, w, h, s };
});

// 阅读顺序：先按行分组（纵向重叠过半算同行），行内按 x；保留原下标对齐译文
interface SortedBlock { b: TextBlock; orig: number }
const sorted = computed<SortedBlock[]>(() => {
  const items = props.blocks
    .map((b, orig) => ({ b, orig }))
    .filter(({ b }) => b.text.trim() && b.w > 0 && b.h > 0);
  const byY = [...items].sort((a, c) => a.b.y - c.b.y || a.b.x - c.b.x);
  const rows: SortedBlock[][] = [];
  for (const it of byY) {
    const row = rows[rows.length - 1];
    const ref0 = row?.[0]?.b;
    const overlap = ref0
      ? Math.min(it.b.y + it.b.h, ref0.y + ref0.h) - Math.max(it.b.y, ref0.y)
      : 0;
    if (row && overlap > Math.min(it.b.h, ref0.h) * 0.5) row.push(it);
    else rows.push([it]);
  }
  return rows.flatMap((row) => row.sort((a, c) => a.b.x - c.b.x));
});

// 字符级选区：anchor/focus 为排序后块序号 + 块内字符偏移
const anchor = ref<{ i: number; c: number } | null>(null);
const focusPos = ref<{ i: number; c: number } | null>(null);
let dragging = false;

const ordered = computed(() => {
  if (!anchor.value || !focusPos.value) return null;
  const a = anchor.value, b = focusPos.value;
  const swap = a.i > b.i || (a.i === b.i && a.c > b.c);
  return swap ? { lo: b, hi: a } : { lo: a, hi: b };
});
function blockRange(i: number): { from: number; to: number } | null {
  const o = ordered.value;
  if (!o || i < o.lo.i || i > o.hi.i) return null;
  const len = sorted.value[i].b.text.length;
  return {
    from: i === o.lo.i ? Math.min(o.lo.c, len) : 0,
    to: i === o.hi.i ? Math.min(o.hi.c, len) : len,
  };
}
const selectedCount = computed(() => {
  const o = ordered.value;
  return o ? o.hi.i - o.lo.i + 1 : 0;
});
// 选中文本组装：同行跨块按块间隙补分隔（间隙大补制表符、贴 Excel 分列；
// 间隙小补空格），换行才补换行，不再逐块成行把表格单元格拆碎
function assembleBlocks(items: { b: TextBlock; text: string }[]): string {
  let out = "";
  let prev: TextBlock | null = null;
  for (const { b, text } of items) {
    if (!text.trim()) continue;
    if (prev) {
      const overlap = Math.min(b.y + b.h, prev.y + prev.h) - Math.max(b.y, prev.y);
      if (overlap > Math.min(b.h, prev.h) * 0.5) {
        const gap = b.x - (prev.x + prev.w);
        if (!/[ \t]$/.test(out) && !/^[ \t]/.test(text)) {
          out += gap > Math.max(28, prev.h * 1.6) ? "\t" : " ";
        }
      } else {
        out += "\n";
      }
    }
    out += text;
    prev = b;
  }
  return out.trim();
}
const selectedText = computed(() =>
  assembleBlocks(sorted.value.map(({ b }, i) => {
    const r = blockRange(i);
    return { b, text: r ? b.text.slice(r.from, r.to) : "" };
  })),
);

// 字宽权重：汉字/全角 1，空格 0.32，其余 0.56（与译文估宽共用）
function charWeight(ch: string) {
  const cp = ch.codePointAt(0) || 0;
  return cp > 0x2e7f ? 1 : ch === " " ? 0.32 : 0.56;
}
function estTextWidth(text: string, fs: number) {
  let w = 0;
  for (const ch of text) w += charWeight(ch) * fs;
  return w;
}
// 块内横向比例 -> 字符偏移（按权重累计，点在哪个字上就从哪个字起）
function charAtRatio(text: string, ratio: number) {
  const total = estTextWidth(text, 1);
  if (!total) return 0;
  let acc = 0;
  const chars = [...text];
  for (let i = 0; i < chars.length; i++) {
    const w = charWeight(chars[i]);
    if (ratio * total < acc + w / 2) return i;
    acc += w;
  }
  return text.length;
}
function ratioAtChar(text: string, c: number) {
  const total = estTextWidth(text, 1);
  if (!total) return 0;
  return estTextWidth(text.slice(0, c), 1) / total;
}

function blockStyle(b: TextBlock) {
  const v = view.value;
  return {
    left: v.left + b.x * v.s + "px",
    top: v.top + b.y * v.s + "px",
    width: Math.max(6, b.w * v.s) + "px",
    height: Math.max(8, b.h * v.s) + "px",
    fontSize: Math.max(7, b.h * 0.86 * v.s) + "px",
  };
}
function hlStyle(i: number) {
  const r = blockRange(i);
  const text = sorted.value[i].b.text;
  if (!r || r.to <= r.from) return { display: "none" };
  const from = ratioAtChar(text, r.from);
  const to = ratioAtChar(text, r.to);
  return { left: from * 100 + "%", width: Math.max(0, (to - from) * 100) + "%" };
}

// ===== 译文定位：紧贴原文正下方（小间隙），不盖原文 =====
interface TrRect { i: number; left: number; top: number; width: number; height: number; fs: number; gap: number; desiredTop: number; aboveTop: number }
function trHeight(text: string, fs: number, width: number) {
  const lines = Math.max(1, Math.ceil(estTextWidth(text, fs) / Math.max(12, width - 8)));
  return lines * fs * 1.18 + 5;
}
const translatePlacements = computed<Record<number, Record<string, string>>>(() => {
  const W = Math.max(1, props.imgWidth);
  const H = Math.max(1, props.imgHeight);
  const v = view.value;
  const items: TrRect[] = [];
  // 行高基准：块高取中位数，整段大块不把译文字号撑大（真机译文巨大占满下方）
  const hs = props.blocks.filter((b) => b.h > 0).map((b) => b.h).sort((a, c) => a - c);
  const medianH = hs.length ? hs[Math.floor(hs.length / 2)] : 16;
  props.blocks.forEach((b, i) => {
    const text = (props.translations[i] || "").trim();
    if (!text || b.w <= 0 || b.h <= 0) return;
    // 译文字号跟原文行高走、只小不大：行高的 0.72，显示封顶 15px 小字
    const lineH = Math.min(b.h, medianH * 1.25);
    let fs = Math.min(Math.max(6.5, lineH * 0.72), 15 / Math.max(0.01, v.s));
    // 宽度：至少原文宽，译文长时有限向右扩（最多原文宽 2 倍+40），靠右左移钳制
    const est = estTextWidth(text, fs) + 10;
    const width = Math.max(24, Math.min(W, Math.max(b.w, Math.min(est, b.w * 2 + 40))));
    const left = Math.max(0, Math.min(b.x, W - width));
    let height = trHeight(text, fs, width);
    const maxH = Math.max(b.h * 1.7, fs * 1.35);
    const minFs = Math.min(fs, Math.max(6, lineH * 0.42));
    while (height > maxH && fs > minFs) { fs *= 0.88; height = trHeight(text, fs, width); }
    const gap = Math.max(2, Math.min(8, b.h * 0.14));
    // 上下相邻原文行（横向重叠）的间隙：译文优先塞进下方间隙，塞不下且上方间隙更大则翻上方
    let nextTop = Infinity;
    let prevBottom = -Infinity;
    for (const o of props.blocks) {
      if (o === b || o.w <= 0) continue;
      if (o.x >= b.x + b.w || o.x + o.w <= b.x) continue;
      if (o.y >= b.y + b.h - 2) nextTop = Math.min(nextTop, o.y);
      if (o.y + o.h <= b.y + 2) prevBottom = Math.max(prevBottom, o.y + o.h);
    }
    const gapBelow = nextTop - (b.y + b.h + gap);
    const gapAbove = b.y - gap - prevBottom;
    if (gapBelow > 4 && gapBelow < height && fs > minFs) {
      fs = Math.max(minFs, fs * (gapBelow / height));
      height = trHeight(text, fs, width);
    }
    const desiredTop = b.y + b.h + gap;
    const aboveTop = b.y - gap - height;
    let top = desiredTop;
    if (top + height > H || (gapBelow < height * 0.6 && gapAbove >= height && aboveTop >= 0)) {
      top = aboveTop >= 0 ? aboveTop : Math.max(0, H - height);
    }
    items.push({ i, left, top, width, height, fs, gap, desiredTop, aboveTop });
  });
  // 相邻译文避让：按位置顺序摆放，重叠时下移；到底翻上方，再不行缩字号重试
  const placed: TrRect[] = [];
  for (const it of [...items].sort((a, b) => a.top - b.top || a.left - b.left)) {
    const text = (props.translations[it.i] || "").trim();
    for (let guard = 0; guard < 16; guard++) {
      const hit = placed.find((o) =>
        Math.min(it.left + it.width, o.left + o.width) - Math.max(it.left, o.left) > 4 &&
        Math.min(it.top + it.height, o.top + o.height) - Math.max(it.top, o.top) > 1);
      if (!hit) break;
      const below = hit.top + hit.height + 2;
      if (below + it.height <= H) { it.top = below; continue; }
      if (it.aboveTop >= 0 && Math.abs(it.top - it.aboveTop) > 1) { it.top = it.aboveTop; continue; }
      if (it.fs > 6.5) {
        it.fs *= 0.85;
        it.height = trHeight(text, it.fs, it.width);
        it.top = it.desiredTop + it.height <= H ? it.desiredTop : Math.max(0, H - it.height);
        continue;
      }
      it.top = Math.max(0, Math.min(it.top, H - it.height));
      break;
    }
    placed.push(it);
  }
  const out: Record<number, Record<string, string>> = {};
  for (const it of items) {
    out[it.i] = {
      left: v.left + it.left * v.s + "px",
      top: v.top + it.top * v.s + "px",
      width: it.width * v.s + "px",
      minHeight: it.height * v.s + "px",
      fontSize: Math.min(15, Math.max(7, it.fs * v.s)) + "px",
    };
  }
  return out;
});

onMounted(() => {
  const root = rootRef.value;
  if (root) {
    rootSize.value = { w: root.clientWidth, h: root.clientHeight };
    if (typeof ResizeObserver !== "undefined") {
      resizeObs = new ResizeObserver(() => {
        if (rootRef.value) rootSize.value = { w: rootRef.value.clientWidth, h: rootRef.value.clientHeight };
      });
      resizeObs.observe(root);
    }
  }
});
onBeforeUnmount(() => { resizeObs?.disconnect(); });
watch(() => [props.blocks, props.mode], () => {
  anchor.value = null;
  focusPos.value = null;
  dragging = false;
});

// 按坐标命中：找距离最近的块；起拖时离任何块太远不启动（点空白不误选），
// 拖动中则始终跟最近块（拖过行间空白也连续）
function hitTest(e: PointerEvent, forStart: boolean): { i: number; c: number } | null {
  const root = rootRef.value;
  if (!root || !sorted.value.length) return null;
  const rect = root.getBoundingClientRect();
  const v = view.value;
  if (!rect.width || !v.s) return null;
  const px = (e.clientX - rect.left - v.left) / v.s;
  const py = (e.clientY - rect.top - v.top) / v.s;
  let best = -1;
  let bestDist = Infinity;
  sorted.value.forEach(({ b }, i) => {
    const dx = px < b.x ? b.x - px : px > b.x + b.w ? px - (b.x + b.w) : 0;
    const dy = py < b.y ? b.y - py : py > b.y + b.h ? py - (b.y + b.h) : 0;
    const d = dy * 3 + dx;
    if (d < bestDist) { bestDist = d; best = i; }
  });
  if (best < 0) return null;
  if (forStart) {
    const b = sorted.value[best].b;
    const tol = Math.max(28, b.h * 1.2);
    if (bestDist > tol * 3) return null;
  }
  const b = sorted.value[best].b;
  const ratio = b.w > 0 ? Math.max(0, Math.min(1, (px - b.x) / b.w)) : 0;
  return { i: best, c: charAtRatio(b.text, ratio) };
}
function onPointerDown(e: PointerEvent) {
  if (e.button === 2) return; // 右键走 contextmenu 取消
  if (props.mode !== "select" || e.button !== 0) return;
  const hit = hitTest(e, true);
  if (!hit) return;
  e.preventDefault();
  e.stopPropagation();
  rootRef.value?.focus?.();
  dragging = true;
  anchor.value = hit;
  focusPos.value = hit;
  rootRef.value?.setPointerCapture?.(e.pointerId);
  emit("selection", selectedText.value);
}
function onPointerMove(e: PointerEvent) {
  if (!dragging || props.mode !== "select") return;
  const hit = hitTest(e, false);
  if (!hit) return;
  focusPos.value = hit;
  emit("selection", selectedText.value);
}
function onUp() {
  if (!dragging) return;
  dragging = false;
  // 松手即复制：拖出了实际选区才复制，单纯点一下不误复制整块
  if (props.mode === "select" && selectedText.value) void copySelected();
}
function onContextMenu(e: MouseEvent) {
  e.preventDefault();
  e.stopPropagation();
  emit("close");
}
function selectAll() {
  if (!sorted.value.length) return;
  anchor.value = { i: 0, c: 0 };
  const last = sorted.value.length - 1;
  focusPos.value = { i: last, c: sorted.value[last].b.text.length };
  emit("selection", selectedText.value);
}
async function copySelected() {
  const t = selectedText.value || assembleBlocks(sorted.value.map(({ b }) => ({ b, text: b.text.trim() })));
  if (!t) return;
  let ok = false;
  try {
    await navigator.clipboard.writeText(t);
    ok = true;
  } catch {
    const ta = document.createElement("textarea");
    ta.value = t;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try { ok = document.execCommand("copy"); } catch { ok = false; }
    document.body.removeChild(ta);
  }
  if (ok) emit("copied", t);
  else emit("copyFailed");
}
function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    emit("close");
    return;
  }
  if (props.mode !== "select") return;
  const k = e.key.toLowerCase();
  if ((e.ctrlKey || e.metaKey) && k === "a") {
    e.preventDefault();
    e.stopPropagation();
    selectAll();
    void copySelected(); // Ctrl+A 直接复制全图文字，不再等 Ctrl+C
  } else if ((e.ctrlKey || e.metaKey) && k === "c") {
    e.preventDefault();
    e.stopPropagation();
    void copySelected();
  }
}
function focusLayer() { rootRef.value?.focus?.(); }
defineExpose({ selectAll, copySelected, selectedText, focusLayer });
</script>

<template>
  <div
    ref="rootRef"
    class="ito"
    tabindex="0"
    role="group"
    :aria-label="mode === 'select' ? '在图上拖选文字，松手即复制，Ctrl+A 复制全图，右键或 Esc 退出' : '译文在原文下方对照，右键或 Esc 关闭'"
    @keydown="onKeydown"
    @pointerdown="onPointerDown"
    @pointermove="onPointerMove"
    @pointerup="onUp"
    @pointercancel="onUp"
    @lostpointercapture="onUp"
    @contextmenu="onContextMenu"
  >
    <img v-if="showImage && imageUrl" :src="imageUrl" class="ito-img" draggable="false" alt="识别图片" />
    <template v-if="mode === 'select'">
      <div
        v-for="({ b }, i) in sorted"
        :key="'s' + i"
        class="ito-block"
        :style="blockStyle(b)"
      >
        <span class="ito-hl" :style="hlStyle(i)"></span>
      </div>
    </template>
    <template v-else>
      <div
        v-for="(b, i) in blocks"
        :key="'t' + i"
        v-show="translations[i] && translatePlacements[i]"
        class="ito-tr"
        :style="translatePlacements[i]"
        :title="b.text + ' → ' + (translations[i] || '')"
      >{{ translations[i] }}</div>
    </template>
    <div v-if="mode === 'select' && sorted.length" class="ito-hint">
      在图上按住拖选，松手即复制 · Ctrl+A 复制全图 · 右键/Esc 退出{{ selectedCount ? ` · 已选 ${selectedCount} 行` : "" }}
    </div>
    <div v-else-if="mode === 'translate' && blocks.length" class="ito-hint">
      译文在原文下方对照（需联网）· 右键/Esc 关闭
    </div>
  </div>
</template>

<style scoped>
.ito {
  position: relative;
  width: 100%;
  height: 100%;
  outline: none;
  user-select: none;
  overflow: hidden;
}
.ito:focus-visible { box-shadow: inset 0 0 0 2px rgba(46, 124, 246, .65); }
.ito-img { display: block; width: 100%; height: 100%; object-fit: contain; pointer-events: none; }
.ito-block {
  position: absolute;
  border-radius: 2px;
  cursor: text;
  background: transparent;
  overflow: hidden;
  pointer-events: none;
}
.ito-hl {
  position: absolute;
  top: 0;
  bottom: 0;
  background: rgba(46, 124, 246, .32);
  pointer-events: none;
}
.ito-tr {
  position: absolute;
  display: flex;
  align-items: center;
  padding: 1px 4px;
  box-sizing: border-box;
  /* 译文在原文正下方：近实白底保清晰，左蓝边与原文区分，便于上下对照 */
  background: #ffffff;
  border-left: 2px solid #2f7cf6;
  color: #0d2c5c;
  z-index: 3;
  font-weight: 600;
  border-radius: 2px;
  box-shadow: inset 0 0 0 1px rgba(20, 32, 47, .28), 0 1px 3px rgba(20, 32, 47, .18);
  line-height: 1.15;
  overflow: hidden;
  word-break: break-all;
}
.ito-hint {
  position: absolute;
  right: 6px;
  bottom: 6px;
  max-width: calc(100% - 12px);
  padding: 3px 10px;
  border-radius: 999px;
  background: #0d1522;
  color: #e8eef8;
  font-size: 11px;
  line-height: 1.4;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  pointer-events: none;
  z-index: 4;
}
</style>
