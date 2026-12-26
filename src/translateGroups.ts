// 翻译前把 OCR 词级块合并成整句/整段再送翻译：
// 逐词翻译会按英文语序硬拼中文（「这 行动 可以 不 是 已完成…」），念着不顺；
// 整句一次翻译，译文整条贴在整句包围盒下方。
// 分组判据（覆盖层与画布共用同一逻辑）：
// - 同行（纵向重叠过半）且词间隙小（不超过 max(16px, 行高*0.9)）的相邻块并成一句；
// - 间隙大视为分列/分按钮（如表格相邻单元格、并排按钮）不并，短词列（Cash/Bank）
//   每行一个词、行间不并，保持单独贴；
// - 跨行只并「上一行是没说完的长句」：上一段词数>=4 或字数>=20、未以句末标点结尾、
//   下一段词数>=2、行距小、左边缘对齐、上一段够宽（像段落折行），短标签列表不乱并。
import type { TextBlock } from "./components/ImageTextOverlay.vue";

interface Seg {
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
  words: number;
  lines: number;
}

const CJK = /[\u2e80-\u9fff\uf900-\ufaff\u3040-\u30ff\uac00-\ud7af]/;
const SENTENCE_END = /[.!?。！？…]["'”’）)]*$/;
const NO_SPACE_BEFORE = /^[,.!?;:%)\]}，。！？；：、%）】]/;
const NO_SPACE_AFTER = /[(\[{（【]$/;

function wordCount(text: string): number {
  const latin = text.split(/\s+/).filter((s) => /[A-Za-z0-9]/.test(s)).length;
  const cjk = (text.match(/[\u4e00-\u9fff]/g) || []).length;
  return latin + Math.ceil(cjk / 6);
}

// 两段文本拼接：英文词间补空格，汉字/标点相邻不补；跨行连字符断词去掉连字符直接连
function joinText(a: string, b: string, crossLine: boolean): string {
  const left = a.trimEnd();
  const right = b.trimStart();
  if (!left) return right;
  if (!right) return left;
  if (crossLine && /[A-Za-z]-$/.test(left) && /^[a-z]/.test(right)) {
    return left.slice(0, -1) + right;
  }
  if (NO_SPACE_BEFORE.test(right) || NO_SPACE_AFTER.test(left)) return left + right;
  if (CJK.test(left.slice(-1)) || CJK.test(right.slice(0, 1))) return left + right;
  return left + " " + right;
}

function union(a: Seg, b: Seg, crossLine: boolean): Seg {
  const x = Math.min(a.x, b.x);
  const y = Math.min(a.y, b.y);
  const x2 = Math.max(a.x + a.w, b.x + b.w);
  const y2 = Math.max(a.y + a.h, b.y + b.h);
  return {
    text: joinText(a.text, b.text, crossLine),
    x, y, w: x2 - x, h: y2 - y,
    words: a.words + b.words,
    lines: a.lines + (crossLine ? b.lines : 0),
  };
}

export function groupBlocksForTranslate(blocks: TextBlock[]): TextBlock[] {
  const items = blocks
    .filter((b) => b.text.trim() && b.w > 0 && b.h > 0)
    .map((b) => ({ ...b, text: b.text.trim() }));
  if (items.length <= 1) return items;

  // 阅读顺序行分组：纵向重叠过半算同行，行内按 x
  const byY = [...items].sort((a, b) => a.y - b.y || a.x - b.x);
  const rows: TextBlock[][] = [];
  for (const it of byY) {
    const row = rows[rows.length - 1];
    const ref = row?.[0];
    const overlap = ref
      ? Math.min(it.y + it.h, ref.y + ref.h) - Math.max(it.y, ref.y)
      : 0;
    if (row && overlap > Math.min(it.h, ref.h) * 0.5) row.push(it);
    else rows.push([it]);
  }

  // 行内按间隙切段：间隙大 = 分列/分按钮，不并
  const segs: Seg[] = [];
  for (const row of rows) {
    row.sort((a, b) => a.x - b.x);
    let cur: Seg | null = null;
    for (const b of row) {
      const seg: Seg = {
        text: b.text, x: b.x, y: b.y, w: b.w, h: b.h,
        words: wordCount(b.text), lines: 1,
      };
      if (!cur) { cur = seg; continue; }
      const gap = b.x - (cur.x + cur.w);
      const lineH = Math.max(cur.h / cur.lines, b.h);
      if (gap <= Math.max(16, lineH * 0.9)) {
        cur = union(cur, seg, false);
      } else {
        segs.push(cur);
        cur = seg;
      }
    }
    if (cur) segs.push(cur);
  }

  // 跨行合并：只并没说完的长句（段落折行），短标签/短词列不并
  const maxSegW = Math.max(...segs.map((s) => s.w));
  const out: Seg[] = [];
  for (const seg of segs) {
    const prev = out[out.length - 1];
    if (prev) {
      const prevLineH = prev.h / prev.lines;
      const lineGap = seg.y - (prev.y + prev.h);
      const prevLong = prev.words >= 4 || prev.text.length >= 20;
      const wrapped =
        prevLong &&
        !SENTENCE_END.test(prev.text.trim()) &&
        seg.words >= 2 &&
        lineGap > -prevLineH * 0.5 &&
        lineGap < prevLineH * 0.9 &&
        Math.abs(seg.x - prev.x) <= Math.max(24, prevLineH * 1.5) &&
        prev.w >= maxSegW * 0.55;
      if (wrapped) {
        out[out.length - 1] = union(prev, seg, true);
        continue;
      }
    }
    out.push(seg);
  }

  return out.map((s) => ({ text: s.text, x: s.x, y: s.y, w: s.w, h: s.h }));
}
