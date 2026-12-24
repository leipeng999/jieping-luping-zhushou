// 纯绘制/命中/缩放函数（不依赖 Vue，便于复用与回归）
import { EditorObj, TextStyle, Pt, bboxOf, contrastTextColor } from "./types";

const imgCache = new Map<string, HTMLImageElement>();
const imgLoading = new Map<string, boolean>();

export function getCachedImage(src: string): HTMLImageElement | null {
  const im = imgCache.get(src);
  return im && im.complete && im.naturalWidth > 0 ? im : null;
}

export function ensureImage(src: string, onload?: () => void): HTMLImageElement | null {
  const hit = getCachedImage(src);
  if (hit) return hit;
  if (!imgLoading.get(src)) {
    imgLoading.set(src, true);
    const im = new Image();
    im.onload = () => {
      imgCache.set(src, im);
      imgLoading.set(src, false);
      onload?.();
    };
    im.onerror = () => {
      imgLoading.set(src, false);
    };
    im.src = src;
  }
  return null;
}

export function fontOf(style: Pick<TextStyle, "fontSize" | "bold">): string {
  return `${style.bold ? "bold " : ""}${style.fontSize}px "Microsoft YaHei","Segoe UI",sans-serif`;
}

/** 按最大宽度把文字逐字折行（中文无空格也折；保留手动换行）。maxWidth 为文字本身可用宽度（不含 pad）。 */
export function wrapTextLines(ctx: CanvasRenderingContext2D, text: string, style: TextStyle, maxWidth: number): string[] {
  ctx.font = fontOf(style);
  const limit = Math.max(style.fontSize, maxWidth);
  const out: string[] = [];
  for (const raw of text.split("\n")) {
    if (!raw) { out.push(""); continue; }
    let line = "";
    for (const ch of raw) {
      if (line && ctx.measureText(line + ch).width > limit) {
        out.push(line);
        line = ch === " " ? "" : ch;
      } else {
        line += ch;
      }
    }
    out.push(line);
  }
  return out.length ? out : [""];
}

export function measureText(text: string, style: TextStyle, maxWidth?: number): { w: number; h: number } {
  const cv = document.createElement("canvas");
  const ctx = cv.getContext("2d")!;
  ctx.font = fontOf(style);
  const pad = Math.max(2, style.strokeWidth);
  const lines = maxWidth && maxWidth > 0
    ? wrapTextLines(ctx, text, style, Math.max(style.fontSize, maxWidth - pad * 2 - 2))
    : text.split("\n");
  let w = 0;
  for (const ln of lines) w = Math.max(w, ctx.measureText(ln || " ").width);
  return {
    w: Math.ceil(w + pad * 2 + 2),
    h: Math.ceil(lines.length * style.fontSize * 1.28 + pad * 2),
  };
}

function arrowHead(ctx: CanvasRenderingContext2D, x1: number, y1: number, x2: number, y2: number, color: string, lw: number) {
  const ang = Math.atan2(y2 - y1, x2 - x1);
  const len = Math.max(12, lw * 4);
  ctx.beginPath();
  ctx.moveTo(x2, y2);
  ctx.lineTo(x2 - len * Math.cos(ang - 0.5), y2 - len * Math.sin(ang - 0.5));
  ctx.lineTo(x2 - len * Math.cos(ang + 0.5), y2 - len * Math.sin(ang + 0.5));
  ctx.closePath();
  ctx.fillStyle = color;
  ctx.fill();
}

export function drawTextLines(ctx: CanvasRenderingContext2D, o: EditorObj) {
  const st = o.style!;
  const text = o.text || "";
  const lh = st.fontSize * 1.28;
  const pad = Math.max(2, st.strokeWidth);
  // 文字框可超出原图范围（小图长文字往外延伸）：画布已按并集外扩，
  // 这里按对象自身坐标/框宽原样画，绝不钳回原图内、绝不向右边缘靠齐。
  const drawX = o.x;
  const drawY = o.y;
  const wrapW = o.w > 0 ? o.w : 0;
  const lines = wrapW > 0
    ? wrapTextLines(ctx, text, st, Math.max(st.fontSize, wrapW - pad * 2 - 2))
    : text.split("\n");
  ctx.save();
  ctx.font = fontOf(st);
  ctx.textBaseline = "top";
  ctx.textAlign = "left";
  ctx.lineJoin = "round";
  if (st.shadowEnabled) {
    ctx.save();
    ctx.shadowColor = st.shadowColor || "rgba(0,0,0,0.55)";
    ctx.shadowBlur = st.shadowBlur;
    ctx.shadowOffsetX = st.shadowX;
    ctx.shadowOffsetY = st.shadowY;
    ctx.fillStyle = st.color;
    for (let i = 0; i < lines.length; i++) ctx.fillText(lines[i], drawX + pad, drawY + pad + i * lh);
    ctx.restore();
  }
  for (let i = 0; i < lines.length; i++) {
    const tx = drawX + pad;
    const ty = drawY + pad + i * lh;
    if (st.strokeEnabled && st.strokeWidth > 0) {
      ctx.save();
      ctx.strokeStyle = st.strokeColor;
      ctx.lineWidth = st.strokeWidth;
      ctx.strokeText(lines[i], tx, ty);
      ctx.restore();
    }
    ctx.fillStyle = st.color || o.color;
    ctx.fillText(lines[i], tx, ty);
  }
  ctx.restore();
}

export function drawObject(ctx: CanvasRenderingContext2D, o: EditorObj) {
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  switch (o.kind) {
    case "rect": {
      ctx.strokeStyle = o.color;
      ctx.lineWidth = o.width;
      ctx.strokeRect(o.x, o.y, o.w, o.h);
      break;
    }
    case "ellipse": {
      ctx.strokeStyle = o.color;
      ctx.lineWidth = o.width;
      ctx.beginPath();
      ctx.ellipse(o.x + o.w / 2, o.y + o.h / 2, Math.abs(o.w) / 2, Math.abs(o.h) / 2, 0, 0, Math.PI * 2);
      ctx.stroke();
      break;
    }
    case "line": {
      ctx.strokeStyle = o.color;
      ctx.lineWidth = o.width;
      ctx.beginPath();
      ctx.moveTo(o.x, o.y);
      ctx.lineTo(o.x + o.w, o.y + o.h);
      ctx.stroke();
      break;
    }
    case "arrow": {
      const x2 = o.x + o.w, y2 = o.y + o.h;
      ctx.strokeStyle = o.color;
      ctx.fillStyle = o.color;
      ctx.lineWidth = o.width;
      ctx.beginPath();
      ctx.moveTo(o.x, o.y);
      ctx.lineTo(x2, y2);
      ctx.stroke();
      arrowHead(ctx, o.x, o.y, x2, y2, o.color, o.width);
      break;
    }
    case "pen": {
      const pts = o.points || [];
      if (pts.length > 0) {
        ctx.strokeStyle = o.color;
        ctx.lineWidth = o.width;
        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        if (pts.length === 1) ctx.lineTo(pts[0].x + 0.1, pts[0].y);
        for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i].x, pts[i].y);
        ctx.stroke();
      }
      break;
    }
    case "text": {
      if (o.style) drawTextLines(ctx, o);
      break;
    }
    case "seq": {
      const b = bboxOf(o);
      const r = Math.min(b.w, b.h) / 2;
      const cx = b.x + r, cy = b.y + r;
      ctx.beginPath();
      ctx.arc(cx, cy, r, 0, Math.PI * 2);
      ctx.fillStyle = o.color;
      ctx.fill();
      ctx.strokeStyle = "rgba(255,255,255,0.92)";
      ctx.lineWidth = Math.max(2, r * 0.12);
      ctx.stroke();
      ctx.fillStyle = contrastTextColor(o.color);
      ctx.font = `bold ${Math.round(r * 1.18)}px "Segoe UI","Microsoft YaHei",sans-serif`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(String(o.number ?? 1), cx, cy + 0.5);
      break;
    }
    case "sticker": {
      const b = bboxOf(o);
      if (o.emoji) {
        ctx.font = `${Math.min(b.w, b.h) * 0.94}px "Segoe UI Emoji","Apple Color Emoji","Microsoft YaHei",sans-serif`;
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillStyle = o.color || "#000";
        ctx.fillText(o.emoji, b.x + b.w / 2, b.y + b.h / 2 + b.h * 0.03);
      } else if (o.src) {
        const im = ensureImage(o.src);
        if (im) {
          ctx.imageSmoothingEnabled = true;
          ctx.imageSmoothingQuality = "high";
          ctx.drawImage(im, b.x, b.y, b.w, b.h);
        } else {
          ctx.strokeStyle = "rgba(74,158,255,0.6)";
          ctx.setLineDash([4, 3]);
          ctx.strokeRect(b.x, b.y, b.w, b.h);
        }
      }
      break;
    }
  }
  ctx.restore();
}

export type Handle = "nw" | "ne" | "se" | "sw" | "n" | "s" | "e" | "w";

const HANDLE_TOL = 9;
const HIT_PAD = 8;

export function handlePoints(o: EditorObj): Record<"nw" | "ne" | "se" | "sw", Pt> {
  const b = bboxOf(o);
  return {
    nw: { x: b.x, y: b.y },
    ne: { x: b.x + b.w, y: b.y },
    se: { x: b.x + b.w, y: b.y + b.h },
    sw: { x: b.x, y: b.y + b.h },
  };
}

/** 命中选中对象的缩放手柄。文字框另有上下左右边：拖上下边拉字号、拖左右边调框宽 */
export function hitHandle(o: EditorObj, px: number, py: number): Handle | null {
  const hs = handlePoints(o);
  for (const k of ["nw", "ne", "se", "sw"] as const) {
    const p = hs[k];
    if (Math.abs(px - p.x) <= HANDLE_TOL && Math.abs(py - p.y) <= HANDLE_TOL) return k;
  }
  if (o.kind === "text") {
    const b = bboxOf(o);
    const tol = HANDLE_TOL + 2;
    if (px > b.x + HANDLE_TOL && px < b.x + b.w - HANDLE_TOL) {
      if (Math.abs(py - b.y) <= tol) return "n";
      if (Math.abs(py - (b.y + b.h)) <= tol) return "s";
    }
    if (py > b.y + HANDLE_TOL && py < b.y + b.h - HANDLE_TOL) {
      if (Math.abs(px - b.x) <= tol) return "w";
      if (Math.abs(px - (b.x + b.w)) <= tol) return "e";
    }
  }
  return null;
}

function segDist(px: number, py: number, x1: number, y1: number, x2: number, y2: number): number {
  const dx = x2 - x1, dy = y2 - y1;
  const l2 = dx * dx + dy * dy;
  if (l2 < 1e-6) return Math.hypot(px - x1, py - y1);
  let t = ((px - x1) * dx + (py - y1) * dy) / l2;
  t = Math.max(0, Math.min(1, t));
  return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy));
}

/**
 * 命中对象本体（从上层对象往下找时调用）。
 * 框类（矩形/椭圆）只认边线：点框内空白不命中、穿透到下层；重叠时点哪条边选中哪个。
 * tol 为调用方按显示缩放换算的容差（原图坐标，约等于屏幕 6px），线宽粗时再放宽半线宽。
 */
export function hitObject(o: EditorObj, px: number, py: number, tol = 6): boolean {
  const b = bboxOf(o);
  const edgeTol = Math.max(tol, o.width / 2 + 3);
  const nearSeg = (x1: number, y1: number, x2: number, y2: number) =>
    segDist(px, py, x1, y1, x2, y2) <= edgeTol;
  if (o.kind === "line" || o.kind === "arrow") return nearSeg(o.x, o.y, o.x + o.w, o.y + o.h);
  if (o.kind === "pen") {
    const pts = o.points || [];
    for (let i = 1; i < pts.length; i++) {
      if (nearSeg(pts[i - 1].x, pts[i - 1].y, pts[i].x, pts[i].y)) return true;
    }
    return false;
  }
  if (o.kind === "rect") {
    return (
      nearSeg(b.x, b.y, b.x + b.w, b.y) ||
      nearSeg(b.x + b.w, b.y, b.x + b.w, b.y + b.h) ||
      nearSeg(b.x + b.w, b.y + b.h, b.x, b.y + b.h) ||
      nearSeg(b.x, b.y + b.h, b.x, b.y)
    );
  }
  if (o.kind === "ellipse") {
    const rx = Math.max(1, b.w / 2), ry = Math.max(1, b.h / 2);
    const dx = px - (b.x + rx), dy = py - (b.y + ry);
    const nx = dx / rx, ny = dy / ry;
    const f = nx * nx + ny * ny - 1;
    // 点到椭圆曲线的近似距离 |f|/|∇f|，只认边线一圈，圈内空白不命中
    const grad = 2 * Math.hypot(dx / (rx * rx), dy / (ry * ry));
    if (grad < 1e-9) return false;
    return Math.abs(f) / grad <= edgeTol;
  }
  if (o.kind === "seq") {
    const rx = Math.max(1, b.w / 2), ry = Math.max(1, b.h / 2);
    const nx = (px - (b.x + rx)) / rx, ny = (py - (b.y + ry)) / ry;
    return nx * nx + ny * ny <= 1.1;
  }
  // 文字/贴纸：点本体（包围盒）命中，留小边距方便点选
  return px >= b.x - HIT_PAD && px <= b.x + b.w + HIT_PAD && py >= b.y - HIT_PAD && py <= b.y + b.h + HIT_PAD;
}

export function topObjectAt(list: EditorObj[], px: number, py: number, tol = 6): EditorObj | null {
  for (let i = list.length - 1; i >= 0; i--) {
    if (hitObject(list[i], px, py, tol)) return list[i];
  }
  return null;
}

export function moveObject(o: EditorObj, orig: EditorObj, dx: number, dy: number) {
  o.x = orig.x + dx;
  o.y = orig.y + dy;
  if (o.points && orig.points) {
    o.points = orig.points.map((p) => ({ x: p.x + dx, y: p.y + dy }));
  }
}

/** 拖角缩放：orig 为按下前的对象快照，handle 为拖动的角，px/py 为当前指针位置 */
export function resizeObject(o: EditorObj, orig: EditorObj, handle: Handle, px: number, py: number, keepRatio = false) {
  const ob = bboxOf(orig);
  if (orig.kind === "text" && orig.style && (handle === "n" || handle === "s" || handle === "e" || handle === "w")) {
    if (handle === "e" || handle === "w") {
      // 左右边：调框宽、换行跟随，对边不动，字号不变
      const MIN_W = 80;
      if (handle === "w") {
        const right = ob.x + ob.w;
        o.w = Math.max(MIN_W, right - px);
        o.x = right - o.w;
      } else {
        o.x = ob.x;
        o.w = Math.max(MIN_W, px - ob.x);
      }
      o.y = ob.y;
      o.style = { ...orig.style };
      o.h = measureText(o.text || orig.text || "", orig.style, o.w).h;
      return;
    }
    // 上下边：往外拉字变大、往里推字变小，对边锚定不漂移；框宽同比例缩放保持排版
    const targetH = handle === "n" ? (ob.y + ob.h) - py : py - ob.y;
    const factor = Math.max(0.05, targetH / Math.max(1, ob.h));
    const fs = Math.max(10, Math.min(200, Math.round(orig.style.fontSize * factor)));
    const ratio = fs / Math.max(1, orig.style.fontSize);
    o.style = { ...orig.style, fontSize: fs };
    o.w = Math.max(80, orig.w * ratio);
    o.x = ob.x;
    o.h = measureText(o.text || orig.text || "", o.style, o.w).h;
    o.y = handle === "n" ? ob.y + ob.h - o.h : ob.y;
    return;
  }
  let x1 = ob.x, y1 = ob.y, x2 = ob.x + ob.w, y2 = ob.y + ob.h;
  if (handle === "nw" || handle === "sw") x1 = px;
  if (handle === "ne" || handle === "se") x2 = px;
  if (handle === "nw" || handle === "ne") y1 = py;
  if (handle === "sw" || handle === "se") y2 = py;
  let nw = x2 - x1, nh = y2 - y1;
  const MIN = 12;
  if (nw < 0) { [x1, x2] = [x2, x1]; nw = -nw; }
  if (nh < 0) { [y1, y2] = [y2, y1]; nh = -nh; }
  if (orig.kind === "seq") {
    // 序号气泡保持正方形与中心锚定
    const side = Math.max(MIN, Math.max(nw, nh));
    const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2;
    const bx = Math.min(x1, x2), by = Math.min(y1, y2);
    if (handle === "nw") { o.x = bx + (nw - side); o.y = by + (nh - side); }
    else if (handle === "ne") { o.x = bx; o.y = by + (nh - side); }
    else if (handle === "sw") { o.x = bx + (nw - side); o.y = by; }
    else { o.x = bx; o.y = by; }
    o.x = Math.min(o.x, cx - side / 2); // 稳定锚点
    o.y = Math.min(o.y, cy - side / 2);
    o.x = cx - side / 2; o.y = cy - side / 2;
    o.w = side; o.h = side;
    return;
  }
  if (orig.kind === "sticker" || keepRatio) {
    const aspect = ob.w / Math.max(1, ob.h);
    if (nw / Math.max(1, nh) > aspect) nw = nh * aspect;
    else nh = nw / aspect;
    nw = Math.max(MIN, nw); nh = Math.max(MIN, nh);
    // 固定对角
    if (handle === "nw") { o.x = ob.x + ob.w - nw; o.y = ob.y + ob.h - nh; }
    else if (handle === "ne") { o.x = ob.x; o.y = ob.y + ob.h - nh; }
    else if (handle === "sw") { o.x = ob.x + ob.w - nw; o.y = ob.y; }
    else { o.x = ob.x; o.y = ob.y; }
    o.w = nw; o.h = nh;
    return;
  }
  if (orig.kind === "text" && orig.style) {
    if (!keepRatio) {
      // 普通拖角：调文字框宽度，自动换行跟随；对边不动，字号不变
      const MIN_W = 80;
      if (handle === "nw" || handle === "sw") {
        const right = ob.x + ob.w;
        o.w = Math.max(MIN_W, right - px);
        o.x = right - o.w;
      } else {
        o.x = ob.x;
        o.w = Math.max(MIN_W, px - ob.x);
      }
      o.y = ob.y;
      o.h = measureText(o.text || orig.text || "", orig.style, o.w).h;
      return;
    }
    // Shift+拖角：按高度比例改字号，框宽同比例
    const MIN_H = 10;
    nh = Math.max(MIN_H, nh);
    const factor = nh / Math.max(1, ob.h);
    const fs = Math.max(10, Math.min(200, Math.round(orig.style.fontSize * factor)));
    o.style = { ...orig.style, fontSize: fs };
    o.x = Math.min(x1, x2);
    o.y = Math.min(y1, y2);
    o.w = Math.max(80, orig.w * (fs / Math.max(1, orig.style.fontSize)));
    o.h = measureText(o.text || orig.text || "", o.style, o.w).h;
    return;
  }
  if (orig.kind === "pen" && orig.points) {
    const sx = nw / Math.max(1, ob.w), sy = nh / Math.max(1, ob.h);
    const ox = Math.min(x1, x2), oy = Math.min(y1, y2);
    o.x = ox; o.y = oy; o.w = Math.max(MIN, nw); o.h = Math.max(MIN, nh);
    o.points = orig.points.map((p) => ({ x: ox + (p.x - ob.x) * sx, y: oy + (p.y - ob.y) * sy }));
    return;
  }
  o.x = Math.min(x1, x2);
  o.y = Math.min(y1, y2);
  o.w = Math.max(MIN, nw);
  o.h = Math.max(MIN, nh);
  if (orig.kind === "line" || orig.kind === "arrow") {
    // 保留方向：w/h 符号与原对象一致
    o.w = Math.abs(o.w) * (orig.w < 0 ? -1 : 1);
    o.h = Math.abs(o.h) * (orig.h < 0 ? -1 : 1);
  }
}

/** 在画布上画选中框与控制点（仅屏幕显示，不参与导出） */
export function drawSelectionUi(ctx: CanvasRenderingContext2D, o: EditorObj, scale = 1) {
  const b = bboxOf(o);
  const lw = Math.max(1, 1.5 / scale);
  ctx.save();
  ctx.strokeStyle = "#2e7cf6";
  ctx.lineWidth = lw;
  ctx.setLineDash([5 * Math.max(1, 1 / scale), 4 * Math.max(1, 1 / scale)]);
  ctx.strokeRect(b.x - 3, b.y - 3, b.w + 6, b.h + 6);
  ctx.setLineDash([]);
  const hs = handlePoints(o);
  const s = 4.2 / scale;
  if (o.kind === "text") {
    // 上下左右边中点小把手：上下拖拉字号、左右拖调框宽
    const mids = [
      { x: b.x + b.w / 2, y: b.y }, { x: b.x + b.w / 2, y: b.y + b.h },
      { x: b.x, y: b.y + b.h / 2 }, { x: b.x + b.w, y: b.y + b.h / 2 },
    ];
    for (const p of mids) {
      ctx.fillStyle = "#2e7cf6";
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = lw;
      ctx.beginPath();
      ctx.arc(p.x, p.y, s * 1.15, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
  }
  for (const k of ["nw", "ne", "se", "sw"] as const) {
    const p = hs[k];
    ctx.fillStyle = "#ffffff";
    ctx.strokeStyle = "#2e7cf6";
    ctx.lineWidth = lw;
    ctx.beginPath();
    ctx.rect(p.x - s, p.y - s, s * 2, s * 2);
    ctx.fill();
    ctx.stroke();
  }
  ctx.restore();
}
