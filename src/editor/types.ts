// 编辑器对象模型（主画布「位图底 + 可编辑对象层」）
// 序号 / 贴纸 / 文字描边阴影 / 翻译叠加 都建立在对象层上
export type ObjKind = "rect" | "ellipse" | "line" | "arrow" | "pen" | "text" | "seq" | "sticker";

export interface TextStyle {
  fontSize: number;
  color: string;
  bold: boolean;
  strokeEnabled: boolean;
  strokeWidth: number;
  strokeColor: string;
  shadowEnabled: boolean;
  shadowBlur: number;
  shadowX: number;
  shadowY: number;
  shadowColor: string;
}

export interface Pt {
  x: number;
  y: number;
}

export interface EditorObj {
  id: string;
  kind: ObjKind;
  color: string;
  width: number;
  x: number;
  y: number;
  w: number;
  h: number;
  points?: Pt[];
  text?: string;
  style?: TextStyle;
  number?: number;
  emoji?: string;
  src?: string;
  naturalW?: number;
  naturalH?: number;
  name?: string;
}

export interface StickerChoice {
  kind: "emoji" | "image";
  emoji?: string;
  src?: string;
  name: string;
  naturalW: number;
  naturalH: number;
}

export const DEFAULT_TEXT_STYLE: TextStyle = {
  fontSize: 28,
  color: "#ff3b3b",
  bold: true,
  strokeEnabled: true,
  strokeWidth: 3,
  strokeColor: "#000000",
  shadowEnabled: false,
  shadowBlur: 4,
  shadowX: 2,
  shadowY: 2,
  shadowColor: "rgba(0,0,0,0.55)",
};

let idSeq = 0;
export function newObjId(): string {
  idSeq += 1;
  return `o_${Date.now().toString(36)}_${idSeq}`;
}

export function cloneObjs(list: EditorObj[]): EditorObj[] {
  return JSON.parse(JSON.stringify(list)) as EditorObj[];
}

export function cloneObj(o: EditorObj): EditorObj {
  return JSON.parse(JSON.stringify(o)) as EditorObj;
}

export function bboxOf(o: EditorObj) {
  return {
    x: Math.min(o.x, o.x + o.w),
    y: Math.min(o.y, o.y + o.h),
    w: Math.abs(o.w),
    h: Math.abs(o.h),
  };
}

/** 相对亮度决定序号文字用深色还是白色 */
export function contrastTextColor(fill: string): string {
  const c = fill.replace("#", "");
  let r = 0, g = 0, b = 0;
  if (c.length === 3) {
    r = parseInt(c[0] + c[0], 16);
    g = parseInt(c[1] + c[1], 16);
    b = parseInt(c[2] + c[2], 16);
  } else if (c.length >= 6) {
    r = parseInt(c.slice(0, 2), 16);
    g = parseInt(c.slice(2, 4), 16);
    b = parseInt(c.slice(4, 6), 16);
  } else {
    return "#ffffff";
  }
  const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return lum > 0.62 ? "#1c2230" : "#ffffff";
}
