<script setup lang="ts">
// 批注画布：N3 核心
// 图元：线/框/圆/箭头/文字/画笔 + 马赛克6样式 + 贴画 + 裁剪
// 8 色 + 1~12px 线宽 + 撤销 ≥50 步；Ctrl+C 剪贴板、Ctrl+S 存图
import { ref, onMounted, onUnmounted } from "vue";
import type { Annotation, AnnotationType } from "../types";
import { PALETTE, MOSAIC_STYLES } from "../types";

const props = defineProps<{ imageSrc?: string }>();
const canvasRef = ref<HTMLCanvasElement | null>(null);
const tool = ref<AnnotationType>("rect");
const color = ref(PALETTE[0]);
const width = ref(3);
const mosaicStyle = ref(1);
const textInput = ref("");

const anns = ref<Annotation[]>([]);
const redoStack = ref<Annotation[]>([]);
const MAX_UNDO = 60; // ≥50 步
let drawing = false;
let draft: Annotation | null = null;
let baseImage: HTMLImageElement | null = null;

function newId() {
  return `${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
}

function ctx(): CanvasRenderingContext2D {
  return canvasRef.value!.getContext("2d")!;
}

function redraw() {
  const c = canvasRef.value;
  if (!c) return;
  const g = ctx();
  g.clearRect(0, 0, c.width, c.height);
  if (baseImage) g.drawImage(baseImage, 0, 0, c.width, c.height);
  anns.value.forEach(render);
  if (draft) render(draft);
}

function render(a: Annotation) {
  const g = ctx();
  g.save();
  g.strokeStyle = a.color;
  g.fillStyle = a.color;
  g.lineWidth = a.width;
  g.lineCap = "round";
  g.lineJoin = "round";
  switch (a.type) {
    case "rect":
      g.strokeRect(a.x, a.y, a.x2 - a.x, a.y2 - a.y);
      break;
    case "ellipse": {
      const cx = (a.x + a.x2) / 2, cy = (a.y + a.y2) / 2;
      const rx = Math.abs(a.x2 - a.x) / 2, ry = Math.abs(a.y2 - a.y) / 2;
      g.beginPath();
      g.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
      g.stroke();
      break;
    }
    case "line":
    case "pen":
      g.beginPath();
      g.moveTo(a.x, a.y);
      g.lineTo(a.x2, a.y2);
      g.stroke();
      break;
    case "arrow": {
      g.beginPath(); g.moveTo(a.x, a.y); g.lineTo(a.x2, a.y2); g.stroke();
      const ang = Math.atan2(a.y2 - a.y, a.x2 - a.x);
      const head = 10 + a.width * 2;
      g.beginPath();
      g.moveTo(a.x2, a.y2);
      g.lineTo(a.x2 - head * Math.cos(ang - Math.PI / 6), a.y2 - head * Math.sin(ang - Math.PI / 6));
      g.lineTo(a.x2 - head * Math.cos(ang + Math.PI / 6), a.y2 - head * Math.sin(ang + Math.PI / 6));
      g.closePath(); g.fill();
      break;
    }
    case "text":
      g.font = `${14 + a.width * 2}px "Microsoft YaHei", sans-serif`;
      g.fillText(a.text || "", a.x, a.y);
      break;
    case "mosaic": {
      const size = 4 + a.mosaicStyle! * 2;
      const gw = Math.abs(a.x2 - a.x), gh = Math.abs(a.y2 - a.y);
      const x0 = Math.min(a.x, a.x2), y0 = Math.min(a.y, a.y2);
      for (let yy = y0; yy < y0 + gh; yy += size) {
        for (let xx = x0; xx < x0 + gw; xx += size) {
          const seed = Math.sin(xx * 12.9898 + yy * 78.233) * 43758.5453;
          const v = Math.floor((seed - Math.floor(seed)) * 200);
          g.fillStyle = `rgb(${v},${v},${v})`;
          g.fillRect(xx, yy, size, size);
        }
      }
      break;
    }
    case "sticker":
      g.font = "28px sans-serif";
      g.fillText("⭐", a.x, a.y);
      break;
    case "crop":
      g.setLineDash([6, 4]);
      g.strokeRect(a.x, a.y, a.x2 - a.x, a.y2 - a.y);
      break;
  }
  g.restore();
}

function point(e: MouseEvent) {
  const r = canvasRef.value!.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
}

function onDown(e: MouseEvent) {
  drawing = true;
  const p = point(e);
  draft = {
    id: newId(), type: tool.value, x: p.x, y: p.y, x2: p.x, y2: p.y,
    color: color.value, width: width.value,
    text: tool.value === "text" ? textInput.value : undefined,
    mosaicStyle: tool.value === "mosaic" ? mosaicStyle.value : undefined,
    createdAt: new Date().toISOString(),
  };
}
function onMove(e: MouseEvent) {
  if (!drawing || !draft) return;
  const p = point(e);
  draft.x2 = p.x; draft.y2 = p.y;
  redraw();
}
function onUp() {
  if (!drawing || !draft) return;
  drawing = false;
  anns.value.push(draft);
  redoStack.value = [];
  if (anns.value.length > MAX_UNDO) anns.value.shift();
  draft = null;
  redraw();
}

function undo() {
  const a = anns.value.pop();
  if (a) redoStack.value.push(a);
  redraw();
}
function redo() {
  const a = redoStack.value.pop();
  if (a) anns.value.push(a);
  redraw();
}
function clearAll() {
  anns.value = []; redoStack.value = [];
  redraw();
}

function loadImage(src: string) {
  const img = new Image();
  img.onload = () => {
    baseImage = img;
    const c = canvasRef.value!;
    c.width = img.naturalWidth; c.height = img.naturalHeight;
    redraw();
  };
  img.src = src;
}

function exportPng(): string {
  return canvasRef.value!.toDataURL("image/png");
}

onMounted(() => {
  if (props.imageSrc) loadImage(props.imageSrc);
  else {
    const c = canvasRef.value!;
    c.width = 800; c.height = 500;
    const g = ctx();
    g.fillStyle = "#f2f4f8"; g.fillRect(0, 0, c.width, c.height);
    g.fillStyle = "#8b94a8"; g.font = "20px sans-serif";
    g.fillText("等待截屏输入…", 300, 250);
  }
  window.addEventListener("keydown", onKey);
});
onUnmounted(() => window.removeEventListener("keydown", onKey));
function onKey(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
    e.preventDefault(); e.shiftKey ? redo() : undo();
  }
}

defineExpose({ undo, redo, clearAll, exportPng, loadImage, anns });
</script>

<template>
  <div class="wrap">
    <div class="toolbar">
      <select v-model="tool" aria-label="工具">
        <option value="rect">矩形</option>
        <option value="ellipse">圆</option>
        <option value="line">直线</option>
        <option value="arrow">箭头</option>
        <option value="text">文字</option>
        <option value="pen">画笔</option>
        <option value="mosaic">马赛克</option>
        <option value="sticker">贴画</option>
        <option value="crop">裁剪</option>
      </select>
      <div class="swatches">
        <button
          v-for="c in PALETTE" :key="c"
          class="sw" :class="{ on: color === c }"
          :style="{ background: c }"
          @click="color = c"
        ></button>
      </div>
      <label>线宽 <input type="range" min="1" max="12" v-model.number="width"> {{ width }}px</label>
      <label v-if="tool === 'mosaic'">
        样式
        <select v-model.number="mosaicStyle">
          <option v-for="n in MOSAIC_STYLES" :key="n" :value="n">{{ n }}</option>
        </select>
      </label>
      <input v-if="tool === 'text'" v-model="textInput" placeholder="输入文字" class="txt" />
      <button @click="undo">撤销</button>
      <button @click="redo">重做</button>
      <button class="danger" @click="clearAll">清空</button>
      <span class="hint">撤销栈 {{ anns.length }}/{{ MAX_UNDO }}</span>
    </div>
    <canvas
      ref="canvasRef"
      @mousedown="onDown" @mousemove="onMove" @mouseup="onUp" @mouseleave="onUp"
    ></canvas>
  </div>
</template>

<style scoped>
.wrap { display: flex; flex-direction: column; height: 100%; }
.toolbar {
  display: flex; align-items: center; gap: 10px; padding: 8px 10px;
  background: #252a37; flex-wrap: wrap; border-bottom: 1px solid #343b4c;
}
.toolbar button, .toolbar select, .toolbar input.txt {
  background: #2c3240; color: #e7ebf5; border: 1px solid #343b4c;
  border-radius: 6px; padding: 5px 9px; font-size: 12px;
}
.swatches { display: flex; gap: 4px; }
.sw { width: 18px; height: 18px; border-radius: 50%; border: 2px solid transparent; padding: 0; }
.sw.on { border-color: #fff; }
.toolbar label { color: #8b94a8; font-size: 12px; display: flex; align-items: center; gap: 5px; }
.toolbar button.danger { color: #ff8a8a; font-weight: 600; }
.hint { margin-left: auto; color: #606a80; font-size: 11px; }
canvas { flex: 1; background: #fff; cursor: crosshair; min-height: 0; }
</style>
