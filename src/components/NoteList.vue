<script setup lang="ts">
// N9 标记-讲解清单：缩略图 + 编号 + 时间 + 文字，可编辑/合并/删除
// 合并两条笔记后编号重排
import { ref, watch } from "vue";
import type { Note } from "../types";

const props = defineProps<{ modelValue: Note[] }>();
const emit = defineEmits<{ "update:modelValue": [notes: Note[]] }>();

const notes = ref<Note[]>([...props.modelValue]);
watch(() => props.modelValue, (v) => { notes.value = [...v]; });

function commit() {
  emit("update:modelValue", notes.value.map((n, i) => ({ ...n, index: i + 1 })));
}
function renumber() {
  notes.value.forEach((n, i) => (n.index = i + 1));
}
function edit(index: number) {
  const text = window.prompt("讲解文字", notes.value[index].text);
  if (text !== null) { notes.value[index].text = text; commit(); }
}
function remove(index: number) {
  notes.value.splice(index, 1);
  renumber();
  commit();
}
function merge(index: number) {
  if (index >= notes.value.length - 1) return;
  const a = notes.value[index], b = notes.value[index + 1];
  a.text = `${a.text} + ${b.text}`;
  // 时间范围取并集
  a.timeRange.start = Math.min(a.timeRange.start, b.timeRange.start);
  a.timeRange.end = Math.max(a.timeRange.end, b.timeRange.end);
  notes.value.splice(index + 1, 1);
  renumber();
  commit();
}
function add() {
  notes.value.push({
    id: `n_${Date.now()}`,
    assetId: "",
    index: notes.value.length + 1,
    text: "新讲解",
    transcript: "",
    timeRange: { start: 0, end: 0 },
  });
  commit();
}
</script>

<template>
  <div class="note-list">
    <div class="head">
      <span>标记-讲解清单（{{ notes.length }} 条）</span>
      <button @click="add">+ 添加</button>
    </div>
    <div v-for="(n, i) in notes" :key="n.id" class="note">
      <div class="row">
        <span class="num">{{ n.index }}</span>
        <div class="thumb">图</div>
        <span class="time">{{ n.timeRange.start.toFixed(1) }}s – {{ n.timeRange.end.toFixed(1) }}s</span>
      </div>
      <div class="text">{{ n.text }}</div>
      <div class="ops">
        <button @click="edit(i)">编辑</button>
        <button @click="merge(i)" :disabled="i >= notes.length - 1">合并</button>
        <button @click="remove(i)" class="del">删除</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.note-list { display: flex; flex-direction: column; height: 100%; background: #1e222d; }
.head { display: flex; align-items: center; padding: 12px; border-bottom: 1px solid #343b4c; font-weight: 700; }
.head button { margin-left: auto; }
button { background: #2c3240; color: #e7ebf5; border: 1px solid #343b4c; border-radius: 5px; padding: 4px 10px; font-size: 11px; }
button:hover:not(:disabled) { border-color: #4a9eff; }
button:disabled { opacity: .4; }
button.del { color: #ff8a8a; }
button.del:hover { border-color: #ff5b5b; color: #ff5b5b; }
.note { margin: 8px; padding: 10px; background: #252a37; border: 1px solid #343b4c; border-radius: 8px; }
.row { display: flex; align-items: center; gap: 8px; }
.num { width: 20px; height: 20px; border-radius: 50%; background: #4a9eff; color: #fff; display: flex; align-items: center; justify-content: center; font-size: 11px; }
.thumb { width: 44px; height: 32px; background: #3a4a6b; border-radius: 4px; display: flex; align-items: center; justify-content: center; font-size: 11px; color: #aaa; }
.time { color: #00d4aa; font-size: 11px; }
.text { margin: 8px 0; font-size: 12px; line-height: 1.5; }
.ops { display: flex; gap: 6px; }
.ops button { flex: 1; }
</style>
