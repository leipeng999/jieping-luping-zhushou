<script setup lang="ts">
// 贴图置顶小窗（简化版，恢复第一次能跑通的简单链路）：
// 挂载取图 -> 显示；拖动移动、滚轮缩放、悬停工具条（保存/透明度/锁定/关闭）、
// 双击或 Esc 关闭。窗口尺寸后端已按图片比例适配，图片 contain 填满无白边。
// 拖边缩放走自绘 8 向拖拽柄（后端已关原生 resizable）：无边框透明窗的
// Windows 原生拖边重绘不跟手、拉很久才变换；自绘柄在 pointermove 时先
// 立即改图片像素尺寸（视觉逐帧跟手），再 rAF 合并 setSize/setPosition 落窗。
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, currentMonitor, LogicalPosition, LogicalSize } from "@tauri-apps/api/window";
import { feedbackKind, feedbackIcon, feedbackDuration, type FeedbackKind } from "../feedback";

const win = getCurrentWindow();
const label = win.label;
const src = ref("");
const loadError = ref("");
const opacity = ref(1);
const showBar = ref(false);
const locked = ref(false);
let unlistenUnlock: (() => void) | null = null;
const barMsg = ref("");
const barMsgKind = ref<FeedbackKind>("info");
const imgEl = ref<HTMLImageElement | null>(null);
let imgW = 0;
let imgH = 0;
// 长图模式（高/宽>2.2）：按窗口宽度可读显示、纵向滚动看局部，
// 不再整张塞进窗口高度（字全糊根源）。zoom=1 为贴合窗宽，
// Ctrl+滚轮在 0.4..3 间缩放图片宽度，普通滚轮滚动。
const longMode = ref(false);
const longZoom = ref(1);
let msgTimer: ReturnType<typeof setTimeout> | null = null;
// 窗口位置/缩放缓存（逻辑像素）：拖西/北边和滚轮锚点要用，避免每次 IPC 查询拖慢跟手
let posX = 0;
let posY = 0;
let posKnown = false;

function say(msg: string, kind?: FeedbackKind) {
  barMsg.value = msg;
  barMsgKind.value = kind ?? feedbackKind(msg);
  if (msgTimer) clearTimeout(msgTimer);
  msgTimer = setTimeout(() => { barMsg.value = ""; }, feedbackDuration(msg, barMsgKind.value));
}
function dismissBarMsg() {
  barMsg.value = "";
  if (msgTimer) { clearTimeout(msgTimer); msgTimer = null; }
}
async function closePin() {
  try {
    await invoke("close_pin", { label });
  } catch {
    await win.close().catch(() => { /* ignore */ });
  }
}
// 锁定：后端把贴图窗设为鼠标穿透，并在贴图正中间放独立小锁窗（整窗穿透时
// 小锁若在贴图窗内也点不到，必须独立）。锁定后悬停不出工具条、不能拖/缩/关，
// 点小锁解锁，后端发 pin-unlocked 事件恢复。
async function lockPin() {
  if (!src.value || locked.value) return;
  try {
    await invoke("lock_pin", { label });
    locked.value = true;
    showBar.value = false;
    say("已锁定贴图，点正中间小锁解锁");
  } catch (e) { say("锁定失败：" + e); }
}
async function savePin() {
  if (!src.value) return;
  try {
    const path = await invoke<string>("save_canvas_png", { dataUrl: src.value });
    await invoke("save_asset", {
      path, thumb: path, width: imgW, height: imgH,
      source: "pin", meta: JSON.stringify({ original: false }),
    }).catch(() => { /* 入库失败文件已落盘，仍算保存成功 */ });
    say("已保存到截图目录");
  } catch (e) { say("保存失败：" + e); }
}
async function refreshPos() {
  try {
    const [pos, sf] = await Promise.all([
      win.outerPosition(),
      win.scaleFactor().catch(() => 1),
    ]);
    posX = pos.x / sf;
    posY = pos.y / sf;
    posKnown = true;
  } catch { /* 拿不到位置时拖西/北边退化为只改尺寸 */ }
}
// 所在显示器工作区（逻辑像素）：拖动/缩放都钳制在里面，整个贴图不能出桌面。
// 以贴图当前所在屏为准（currentMonitor），不拽回主屏；拿不到时退化为不钳制。
let bounds: { x: number; y: number; w: number; h: number } | null = null;
async function refreshBounds() {
  try {
    const mon = await currentMonitor();
    if (!mon) return;
    const sf = mon.scaleFactor || 1;
    bounds = {
      x: mon.workArea.position.x / sf,
      y: mon.workArea.position.y / sf,
      w: mon.workArea.size.width / sf,
      h: mon.workArea.size.height / sf,
    };
  } catch { /* 拿不到工作区时不钳制，不挡正常拖动 */ }
}
function clampPos(x: number, y: number, w: number, h: number): [number, number] {
  if (!bounds) return [x, y];
  const cx = w >= bounds.w ? bounds.x : Math.min(Math.max(x, bounds.x), bounds.x + bounds.w - w);
  const cy = h >= bounds.h ? bounds.y : Math.min(Math.max(y, bounds.y), bounds.y + bounds.h - h);
  return [cx, cy];
}
// 按图片比例钳制目标宽高，返回 [w, h]
function clampSize(w: number): [number, number] {
  const maxW = bounds ? bounds.w : Math.max(320, (window.screen?.availWidth || 1920) - 16);
  const maxH = bounds ? bounds.h : Math.max(240, (window.screen?.availHeight || 1080) - 16);
  let cw = Math.min(maxW, Math.max(80, w));
  let ch = cw * imgH / imgW;
  if (ch > maxH) { ch = maxH; cw = ch * imgW / imgH; }
  if (ch < 40) { ch = 40; cw = Math.min(maxW, ch * imgW / imgH); }
  return [cw, ch];
}
// 落窗：同一时刻只发一组 setSize/setPosition，期间的新目标合并到下一帧，
// 避免 IPC 排队越积越慢（滚轮连滚、拖边快拉都走这里）
let applyBusy = false;
let applyPending: { w: number; h: number; x: number | null; y: number | null } | null = null;
function applyWindow(w: number, h: number, x: number | null, y: number | null) {
  // 没给位置但知道当前位置时也钳制：缩放变大不能把右边/下边推出桌面
  if ((x === null || y === null) && posKnown) { x = posX; y = posY; }
  if (x !== null && y !== null) [x, y] = clampPos(x, y, w, h);
  // 位置缓存同步更新到目标值，连滚/快拉时锚点计算不漂移
  if (x !== null && y !== null) {
    posX = x;
    posY = y;
    posKnown = true;
  }
  applyPending = { w, h, x, y };
  if (applyBusy) return;
  applyBusy = true;
  const step = () => {
    const t = applyPending;
    applyPending = null;
    if (!t) { applyBusy = false; return; }
    const jobs: Promise<unknown>[] = [
      win.setSize(new LogicalSize(Math.round(t.w), Math.round(t.h))).catch(() => { /* ignore */ }),
    ];
    if (t.x !== null && t.y !== null) {
      jobs.push(
        win.setPosition(new LogicalPosition(Math.round(t.x), Math.round(t.y))).catch(() => { /* ignore */ }),
      );
    }
    void Promise.all(jobs).then(() => requestAnimationFrame(step));
  };
  requestAnimationFrame(step);
}
// 滚轮缩放：以窗口中心为锚，按图片比例改尺寸。目标尺寸本地累积，
// 不等 IPC 回来，连滚也跟手；尺寸直接读 innerWidth 不查后端。
let wheelW = 0;
let wheelTimer: ReturnType<typeof setTimeout> | null = null;
function onWheel(e: WheelEvent) {
  if (locked.value) return;
  if (longMode.value) {
    if (!e.ctrlKey) return; // 普通滚轮：原生纵向滚动看长图局部
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
    longZoom.value = Math.min(3, Math.max(0.4, longZoom.value * factor));
    return;
  }
  e.preventDefault();
  if (!imgW || !imgH) return;
  const curW = wheelW || window.innerWidth;
  const curH = curW * imgH / imgW;
  const factor = e.deltaY < 0 ? 1.1 : 1 / 1.1;
  const [w, h] = clampSize(curW * factor);
  wheelW = w;
  if (wheelTimer) clearTimeout(wheelTimer);
  wheelTimer = setTimeout(() => { wheelW = 0; void refreshPos(); }, 400);
  if (posKnown) {
    applyWindow(w, h, posX + (curW - w) / 2, posY + (curH - h) / 2);
  } else {
    applyWindow(w, h, null, null);
    void refreshPos();
  }
}
// 自绘拖边：8 个方向，拖角/拖边都保持图片比例，另一边联动
type Dir = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
const DIRS: Dir[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];
interface DragState {
  dir: Dir;
  startScreenX: number;
  startScreenY: number;
  startW: number;
  startH: number;
  startPosX: number;
  startPosY: number;
}
let drag: DragState | null = null;
function onHandleDown(dir: Dir, e: PointerEvent) {
  if (locked.value) return;
  if (e.button !== 0 || !imgW || !imgH) return;
  e.preventDefault();
  e.stopPropagation();
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  void win.setFocus().catch(() => { /* ignore */ });
  if (!posKnown) void refreshPos();
  drag = {
    dir,
    startScreenX: e.screenX,
    startScreenY: e.screenY,
    startW: window.innerWidth,
    startH: window.innerHeight,
    startPosX: posX,
    startPosY: posY,
  };
}
function onHandleMove(e: PointerEvent) {
  if (!drag) return;
  const dx = e.screenX - drag.startScreenX;
  const dy = e.screenY - drag.startScreenY;
  if (longMode.value) {
    // 长图拖边：宽高独立改（宽决定字大小、高决定看多少），图片按
    // 新窗宽重排、始终从原图重采样，拉大不糊、拉小可滚动
    const maxW = bounds ? bounds.w : 1600;
    const maxH = bounds ? bounds.h : 1200;
    let w = drag.startW;
    let h = drag.startH;
    if (drag.dir.includes("e")) w = drag.startW + dx;
    if (drag.dir.includes("w")) w = drag.startW - dx;
    if (drag.dir.includes("s")) h = drag.startH + dy;
    if (drag.dir.includes("n")) h = drag.startH - dy;
    w = Math.min(maxW, Math.max(240, w));
    h = Math.min(maxH, Math.max(200, h));
    const x = drag.dir.includes("w") ? drag.startPosX + (drag.startW - w) : null;
    const y = drag.dir.includes("n") ? drag.startPosY + (drag.startH - h) : null;
    applyWindow(w, h, x ?? (y !== null ? drag.startPosX : null), y ?? (x !== null ? drag.startPosY : null));
    return;
  }
  const hasX = drag.dir.includes("e") || drag.dir.includes("w");
  const hasY = drag.dir.includes("n") || drag.dir.includes("s");
  // 先算候选宽：横向拖动按 dx，纯纵向按 dy 换算，拖角取变化大的一边
  let candW = drag.startW;
  if (hasX) candW = drag.startW + (drag.dir.includes("e") ? dx : -dx);
  if (hasY) {
    const candH = drag.startH + (drag.dir.includes("s") ? dy : -dy);
    const candWFromH = candH * imgW / imgH;
    if (!hasX || Math.abs(candWFromH - drag.startW) > Math.abs(candW - drag.startW)) {
      candW = candWFromH;
    }
  }
  let [w, h] = clampSize(candW);
  if (bounds) {
    // 拖边放大不能出界：按拖的方向算还能长多宽，超了就停在边上（不滑动窗口）
    let maxW = Infinity;
    if (drag.dir.includes("e")) maxW = Math.min(maxW, bounds.x + bounds.w - drag.startPosX);
    if (drag.dir.includes("w")) maxW = Math.min(maxW, drag.startPosX + drag.startW - bounds.x);
    if (drag.dir.includes("s")) maxW = Math.min(maxW, (bounds.y + bounds.h - drag.startPosY) * imgW / imgH);
    if (drag.dir.includes("n")) maxW = Math.min(maxW, (drag.startPosY + drag.startH - bounds.y) * imgW / imgH);
    if (w > maxW) [w, h] = clampSize(Math.max(80, maxW));
  }
  // 图片先行：直接改像素尺寸逐帧跟手，不等窗口 resize 重绘；
  // 拖西/北边时图片在窗内反向偏移，对边保持不动
  const img = imgEl.value;
  if (img) {
    img.style.width = `${w}px`;
    img.style.height = `${h}px`;
    const offX = drag.dir.includes("w") ? drag.startW - w : 0;
    const offY = drag.dir.includes("n") ? drag.startH - h : 0;
    img.style.transform = offX || offY ? `translate(${offX}px, ${offY}px)` : "";
  }
  const x = drag.dir.includes("w") ? drag.startPosX + (drag.startW - w) : null;
  const y = drag.dir.includes("n") ? drag.startPosY + (drag.startH - h) : null;
  applyWindow(w, h, x ?? (y !== null ? drag.startPosX : null), y ?? (x !== null ? drag.startPosY : null));
}
function onHandleUp(e: PointerEvent) {
  if (!drag) return;
  onHandleMove(e); // 松手定格在最后位置
  drag = null;
  const img = imgEl.value;
  if (img) {
    img.style.width = "";
    img.style.height = "";
    img.style.transform = "";
  }
  void refreshPos();
}
// 手动拖动（不用原生 startDragging：原生拖动钳制不了，贴图能被拖出桌面）。
// pointermove 里先钳制到工作区再 setPosition，拖到边上就停住、整个留在桌面内。
interface MoveDrag { startScreenX: number; startScreenY: number; startPosX: number; startPosY: number; ready: boolean }
let moveDrag: MoveDrag | null = null;
let movePending: { x: number; y: number } | null = null;
let moveBusy = false;
function applyMove(x: number, y: number) {
  posX = x; posY = y; posKnown = true;
  movePending = { x, y };
  if (moveBusy) return;
  moveBusy = true;
  const step = () => {
    const t = movePending;
    movePending = null;
    if (!t) { moveBusy = false; return; }
    void win.setPosition(new LogicalPosition(Math.round(t.x), Math.round(t.y)))
      .catch(() => { /* ignore */ })
      .then(() => requestAnimationFrame(step));
  };
  requestAnimationFrame(step);
}
function onDown(e: PointerEvent) {
  if (locked.value) return;
  if ((e.target as HTMLElement).closest(".pin-bar, .pin-handle")) return;
  // 长图滚动条区域不抢拖动，让原生滚动条能拖
  if (longMode.value && e.clientX > window.innerWidth - 16) return;
  if (e.button !== 0) return;
  e.preventDefault();
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  void win.setFocus().catch(() => { /* ignore */ });
  moveDrag = {
    startScreenX: e.screenX, startScreenY: e.screenY,
    startPosX: posX, startPosY: posY, ready: posKnown,
  };
  if (!posKnown || !bounds) {
    const md = moveDrag;
    void Promise.all([refreshPos(), refreshBounds()]).then(() => {
      if (moveDrag === md) { md.startPosX = posX; md.startPosY = posY; md.ready = true; }
    });
  }
}
function onMove(e: PointerEvent) {
  if (!moveDrag || !moveDrag.ready) return;
  const [x, y] = clampPos(
    moveDrag.startPosX + (e.screenX - moveDrag.startScreenX),
    moveDrag.startPosY + (e.screenY - moveDrag.startScreenY),
    window.innerWidth, window.innerHeight,
  );
  applyMove(x, y);
}
function onUp() {
  moveDrag = null;
  // 拖动移动后位置变了，刷新缓存供拖边/滚轮锚点用（也更新所在屏工作区）
  void refreshPos();
  void refreshBounds();
}
function onDblClick(e: MouseEvent) {
  if (locked.value) return;
  if ((e.target as HTMLElement).closest(".pin-bar, .pin-handle")) return;
  void closePin();
}
function onKeydown(e: KeyboardEvent) {
  if (locked.value) return;
  if (e.key === "Escape") {
    e.preventDefault();
    void closePin();
  }
}
function onImgLoad(e: Event) {
  const img = e.target as HTMLImageElement;
  imgW = img.naturalWidth || 0;
  imgH = img.naturalHeight || 0;
  longMode.value = imgW > 0 && imgH / imgW > 2.2;
  if (longMode.value) say("长图贴图：滚轮滚动看，Ctrl+滚轮缩放，拖边改大小");
}
onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  try {
    unlistenUnlock = await listen("pin-unlocked", () => {
      locked.value = false;
      void refreshPos();
      void refreshBounds();
      say("已解锁贴图，可移动缩放");
    });
  } catch { /* ignore */ }
  void win.setFocus().catch(() => { /* ignore */ });
  void refreshPos();
  void refreshBounds();
  // 取图：状态在建窗前已写入，正常一次拿到；拿不到重试几次后明确报错可关
  for (let attempt = 0; attempt < 5 && !src.value; attempt++) {
    try {
      const data = await invoke<string | null>("pin_payload", { label });
      if (data) { src.value = data; break; }
    } catch { /* 重试 */ }
    await new Promise((r) => setTimeout(r, 200));
  }
  if (!src.value) loadError.value = "贴图图片没加载出来，点 × 关闭后重新贴一次";
});
onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
  if (unlistenUnlock) { try { unlistenUnlock(); } catch { /* ignore */ } }
  if (msgTimer) clearTimeout(msgTimer);
  if (wheelTimer) clearTimeout(wheelTimer);
});
</script>

<template>
  <div
    class="pin"
    :class="{ long: longMode }"
    @pointerdown="onDown"
    @pointermove="onMove"
    @pointerup="onUp"
    @pointercancel="onUp"
    @wheel="onWheel"
    @mouseenter="showBar = !locked"
    @mouseleave="showBar = false"
    @dblclick="onDblClick"
    :title="locked ? '已锁定：鼠标穿透，点正中间小锁解锁' : longMode ? '长图：滚轮滚动 · Ctrl+滚轮缩放 · 拖动移动 · 拖边改大小 · 双击或 Esc 关闭' : '拖动移动 · 拖边/滚轮缩放（保持比例） · 双击或 Esc 关闭'"
  >
    <img
      v-if="src"
      ref="imgEl"
      :src="src"
      class="pin-img"
      :style="longMode ? { opacity, width: `${longZoom * 100}%` } : { opacity }"
      draggable="false"
      alt="贴图"
      @load="onImgLoad"
    />
    <div v-else class="pin-empty">{{ loadError || "贴图加载中…" }}</div>
    <template v-if="src && !locked">
      <div
        v-for="d in DIRS"
        :key="d"
        class="pin-handle"
        :class="[`pin-handle-${d}`, { 'pin-handle-show': showBar }]"
        @pointerdown="onHandleDown(d, $event)"
        @pointermove="onHandleMove"
        @pointerup="onHandleUp"
        @pointercancel="onHandleUp"
        @dblclick.stop
      />
    </template>
    <div v-show="(showBar || loadError) && !locked" class="pin-bar" @pointerdown.stop @dblclick.stop>
      <template v-if="src">
        <button type="button" title="保存到截图目录并入库" @click="savePin">保存</button>
        <span class="pin-label">透明度</span>
        <input
          v-model.number="opacity"
          type="range"
          min="0.05"
          max="1"
          step="0.01"
          title="最低 5%，几乎看不见；鼠标悬停贴图可调回"
          aria-label="贴图透明度"
        />
        <button type="button" class="pin-lock" title="锁定贴图：贴死桌面、鼠标穿透，点正中间小锁解锁" @click="lockPin">
          <svg viewBox="0 0 24 24" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><rect x="5" y="11" width="14" height="9" rx="2" fill="currentColor" stroke="none"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>
          锁定
        </button>
      </template>
      <button type="button" class="pin-close" title="关闭贴图（Esc）" aria-label="关闭贴图" @click="closePin">×</button>
    </div>
    <div v-if="barMsg" class="feedback-stack pin-feedback">
      <div class="feedback-toast" :class="barMsgKind" :role="barMsgKind === 'err' ? 'alert' : 'status'" aria-live="polite" @pointerdown.stop @dblclick.stop>
        <span class="feedback-icon" aria-hidden="true">{{ feedbackIcon(barMsgKind) }}</span>
        <span class="feedback-text">{{ barMsg }}</span>
        <button class="feedback-close" title="关闭提示" @click="dismissBarMsg">×</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.pin {
  position: fixed;
  inset: 0;
  overflow: hidden;
  background: transparent;
  cursor: move;
  user-select: none;
  font-family: var(--font, "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif);
}
/* 长图：容器纵向滚动，图片按窗宽（或 Ctrl+滚轮缩放宽）显示、高度自适应，
   文字保持可读尺寸，不整张压进窗口高度 */
.pin.long {
  overflow-y: auto;
  overflow-x: auto;
  scrollbar-width: thin;
}
.pin.long .pin-img {
  position: relative;
  width: 100%;
  height: auto;
  object-fit: unset;
}
.pin-img {
  position: absolute;
  top: 0;
  left: 0;
  display: block;
  width: 100%;
  height: 100%;
  /* 窗口已按图片比例适配；contain 兜底极端比例不变形，透明底无白边 */
  object-fit: contain;
  pointer-events: none;
}
/* 长图滚动时工具条/拖边柄固定在窗口上，不随内容滚走 */
.pin.long .pin-bar,
.pin.long .pin-feedback,
.pin.long .pin-handle { position: fixed; }
/* 自绘拖边柄：边 8px、角 16px，悬停时角上露淡淡标记提示可拉 */
.pin-handle {
  position: absolute;
  z-index: 2;
  touch-action: none;
}
.pin-handle-n { top: 0; left: 16px; right: 16px; height: 8px; cursor: ns-resize; }
.pin-handle-s { bottom: 0; left: 16px; right: 16px; height: 8px; cursor: ns-resize; }
.pin-handle-e { right: 0; top: 16px; bottom: 16px; width: 8px; cursor: ew-resize; }
.pin-handle-w { left: 0; top: 16px; bottom: 16px; width: 8px; cursor: ew-resize; }
.pin-handle-ne { top: 0; right: 0; width: 16px; height: 16px; cursor: nesw-resize; }
.pin-handle-nw { top: 0; left: 0; width: 16px; height: 16px; cursor: nwse-resize; }
.pin-handle-se { bottom: 0; right: 0; width: 16px; height: 16px; cursor: nwse-resize; }
.pin-handle-sw { bottom: 0; left: 0; width: 16px; height: 16px; cursor: nesw-resize; }
.pin-handle-ne.pin-handle-show,
.pin-handle-nw.pin-handle-show,
.pin-handle-se.pin-handle-show,
.pin-handle-sw.pin-handle-show {
  background:
    linear-gradient(to right, rgba(46, 124, 246, .9), rgba(46, 124, 246, .9)) top left / 10px 2px no-repeat,
    linear-gradient(to bottom, rgba(46, 124, 246, .9), rgba(46, 124, 246, .9)) top left / 2px 10px no-repeat;
}
.pin-handle-ne.pin-handle-show { transform: scaleX(-1); }
.pin-handle-sw.pin-handle-show { transform: scaleY(-1); }
.pin-handle-se.pin-handle-show { transform: scale(-1, -1); }
.pin-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  padding: 12px;
  box-sizing: border-box;
  text-align: center;
  color: #e8eef8;
  background: #0d1522;
  font-size: 13px;
}
.pin-bar {
  position: absolute;
  z-index: 3;
  top: 6px;
  right: 6px;
  display: flex;
  align-items: center;
  gap: 6px;
  max-width: calc(100% - 12px);
  padding: 4px 8px;
  border-radius: 999px;
  background: #0d1522;
  color: #e8eef8;
  font-size: 11px;
  cursor: default;
}
.pin-bar button {
  border: 0;
  border-radius: 999px;
  background: rgba(255, 255, 255, .14);
  color: #fff;
  cursor: pointer;
  font-size: 11px;
  line-height: 1;
  padding: 4px 8px;
  white-space: nowrap;
}
.pin-bar button:hover { background: #2e7cf6; }
.pin-bar input[type="range"] { width: 64px; accent-color: #2e7cf6; }
.pin-lock { display: inline-flex; align-items: center; gap: 3px; }
.pin-feedback { bottom: 6px; max-width: calc(100% - 12px); }
.pin-feedback .feedback-toast { font-size: 11px; padding: 6px 8px 6px 10px; }
.pin-close {
  width: 20px;
  height: 20px;
  padding: 0 !important;
  border-radius: 50% !important;
}
.pin-close:hover { background: #d45c5c !important; }
</style>
