// 数据结构定义：字段照抄 N1 清单第五节，不许改字段
// 全部标注「接口为推定，需与原始清单核对」

export type AnnotationType =
  | "line" | "rect" | "ellipse" | "arrow" | "text"
  | "pen" | "mosaic" | "sticker" | "crop";

/** 批注图元（字段不许改） */
export interface Annotation {
  id: string;
  type: AnnotationType;
  x: number;
  y: number;
  x2: number;
  y2: number;
  color: string;
  width: number;
  text?: string;
  mosaicStyle?: number;
  createdAt: string;
}

/** 历史资产（字段不许改） */
export interface Asset {
  id: string;
  path: string;
  thumb: string;
  createdAt: string;
  width: number;
  height: number;
  bytes: number;
}

/** 标记-讲解笔记（第3期启用 transcript / timeRange） */
export interface Note {
  id: string;
  assetId: string;
  index: number;
  text: string;
  transcript: string;
  timeRange: { start: number; end: number };
}

/** 8 色（照抄约定） */
export const PALETTE = [
  "#ff3b3b", "#ff8a3d", "#ffd93d", "#00d4aa",
  "#4a9eff", "#a97bff", "#ffffff", "#1c2230",
];

/** 马赛克 6 样式 */
export const MOSAIC_STYLES = 6;
