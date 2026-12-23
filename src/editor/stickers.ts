// 内置贴纸库（随前端打包，不经过后端）；自定义贴纸由 stickers.rs 管理
// 默认贴纸全部是内联 SVG 矢量图（data URI），不使用 emoji 表情、不外链图片
import { StickerChoice } from "./types";

export interface StickerCategory {
  name: string;
  items: StickerChoice[];
}

function svgSticker(name: string, inner: string, viewBox = "0 0 120 120"): StickerChoice {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}" width="120" height="120">${inner}</svg>`;
  return {
    kind: "image",
    name,
    src: "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg),
    naturalW: 120,
    naturalH: 120,
  };
}

// 圆形徽章：彩色底 + 白色描边环 + 内部白色图形
const badge = (name: string, bg: string, inner: string) =>
  svgSticker(
    name,
    `<circle cx="60" cy="60" r="52" fill="${bg}"/><circle cx="60" cy="60" r="52" fill="none" stroke="#ffffff" stroke-width="5"/>${inner}`,
  );

const strokeGlyph = (d: string, color = "#ffffff", width = 13) =>
  `<path d="${d}" fill="none" stroke="${color}" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round"/>`;

const numberBadge = (n: number, bg: string) =>
  badge(
    `数字${n}`,
    bg,
    `<text x="60" y="80" font-size="62" font-weight="700" text-anchor="middle" fill="#ffffff" font-family="Segoe UI,Arial,sans-serif">${n}</text>`,
  );

const arrow = (rot: number, color: string, name: string) =>
  svgSticker(
    name,
    `<g transform="rotate(${rot} 60 60)"><path d="M14 60h74" stroke="${color}" stroke-width="14" stroke-linecap="round"/><path d="M68 28l34 32-34 32" fill="none" stroke="${color}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round"/></g>`,
  );

const bubble = (fill: string, name: string) =>
  svgSticker(
    name,
    `<path d="M16 22h88a8 8 0 0 1 8 8v50a8 8 0 0 1-8 8H54l-18 16v-16H16a8 8 0 0 1-8-8V30a8 8 0 0 1 8-8z" fill="${fill}" stroke="#1c2230" stroke-width="4"/><circle cx="38" cy="55" r="6" fill="#1c2230"/><circle cx="60" cy="55" r="6" fill="#1c2230"/><circle cx="82" cy="55" r="6" fill="#1c2230"/>`,
  );

export const BUILTIN_STICKERS: StickerCategory[] = [
  {
    name: "标记",
    items: [
      badge("对勾", "#22b573", strokeGlyph("M38 62l15 15 29-34")),
      badge("叉号", "#ff3b3b", strokeGlyph("M43 43l34 34M77 43L43 77")),
      badge(
        "感叹号",
        "#ff8a3d",
        `${strokeGlyph("M60 34v32")}<circle cx="60" cy="84" r="7.5" fill="#ffffff"/>`,
      ),
      badge(
        "问号",
        "#2e7cf6",
        `${strokeGlyph("M46 47a15 15 0 1 1 21 13c-5 3-7 6-7 12")}<circle cx="60" cy="87" r="7.5" fill="#ffffff"/>`,
      ),
      badge(
        "星星",
        "#ffb020",
        `<polygon points="60,30 69,51 92,53 75,68 80,90 60,78 40,90 45,68 28,53 51,51" fill="#ffffff"/>`,
      ),
      svgSticker(
        "爱心",
        `<path d="M60 100C32 78 20 60 20 43a20 20 0 0 1 40-7 20 20 0 0 1 40 7c0 17-12 35-40 57z" fill="#ff4d6d" stroke="#ffffff" stroke-width="5" stroke-linejoin="round"/>`,
      ),
      svgSticker(
        "警告",
        `<polygon points="60,20 106,98 14,98" fill="#ffb020" stroke="#1c2230" stroke-width="5" stroke-linejoin="round"/><path d="M60 48v24" stroke="#1c2230" stroke-width="10" stroke-linecap="round"/><circle cx="60" cy="86" r="6" fill="#1c2230"/>`,
      ),
      svgSticker(
        "圆圈标记",
        `<circle cx="60" cy="60" r="42" fill="none" stroke="#ff3b3b" stroke-width="12"/><circle cx="60" cy="60" r="9" fill="#ff3b3b"/>`,
      ),
      svgSticker(
        "方框标记",
        `<rect x="18" y="18" width="84" height="84" rx="10" fill="none" stroke="#2e7cf6" stroke-width="10" stroke-dasharray="18 10" stroke-linecap="round"/>`,
      ),
      svgSticker(
        "定位针",
        `<path d="M60 108S26 74 26 46a34 34 0 0 1 68 0c0 28-34 62-34 62z" fill="#ff3b3b" stroke="#ffffff" stroke-width="5" stroke-linejoin="round"/><circle cx="60" cy="46" r="14" fill="#ffffff"/>`,
      ),
      badge("加号", "#2e7cf6", strokeGlyph("M60 38v44M38 60h44")),
      badge("减号", "#8a94a6", strokeGlyph("M38 60h44")),
    ],
  },
  {
    name: "数字",
    items: [
      numberBadge(1, "#ff3b3b"),
      numberBadge(2, "#ff8a3d"),
      numberBadge(3, "#22b573"),
      numberBadge(4, "#2e7cf6"),
      numberBadge(5, "#a97bff"),
    ],
  },
  {
    name: "箭头",
    items: [
      arrow(0, "#ff3b3b", "右箭头"),
      arrow(180, "#ff3b3b", "左箭头"),
      arrow(-90, "#2e7cf6", "上箭头"),
      arrow(90, "#2e7cf6", "下箭头"),
      arrow(45, "#22b573", "右下箭头"),
      arrow(-45, "#22b573", "右上箭头"),
      svgSticker(
        "弯箭头",
        `<path d="M28 96a44 44 0 0 1 58-58" fill="none" stroke="#ff8a3d" stroke-width="13" stroke-linecap="round"/><path d="M62 22l26 14-28 8" fill="none" stroke="#ff8a3d" stroke-width="13" stroke-linecap="round" stroke-linejoin="round"/>`,
      ),
      svgSticker(
        "双向箭头",
        `<path d="M22 60h76" stroke="#a97bff" stroke-width="13" stroke-linecap="round"/><path d="M40 36L18 60l22 24M80 36l22 24-22 24" fill="none" stroke="#a97bff" stroke-width="13" stroke-linecap="round" stroke-linejoin="round"/>`,
      ),
    ],
  },
  {
    name: "提示",
    items: [
      svgSticker(
        "放大镜",
        `<circle cx="52" cy="52" r="34" fill="rgba(74,158,255,0.18)" stroke="#1c2230" stroke-width="10"/><path d="M78 78l28 28" stroke="#1c2230" stroke-width="14" stroke-linecap="round"/>`,
      ),
      svgSticker(
        "灯泡",
        `<path d="M60 14a34 34 0 0 1 20 61c-4 3-6 7-6 12H46c0-5-2-9-6-12a34 34 0 0 1 20-61z" fill="#ffd93d" stroke="#1c2230" stroke-width="5" stroke-linejoin="round"/><path d="M48 98h24M52 108h16" stroke="#1c2230" stroke-width="7" stroke-linecap="round"/>`,
      ),
      svgSticker(
        "旗帜",
        `<path d="M34 108V14" stroke="#1c2230" stroke-width="9" stroke-linecap="round"/><path d="M38 18h58l-14 18 14 18H38z" fill="#ff3b3b" stroke="#ffffff" stroke-width="4" stroke-linejoin="round"/>`,
      ),
      svgSticker(
        "眼睛",
        `<path d="M8 60s20-32 52-32 52 32 52 32-20 32-52 32S8 60 8 60z" fill="#ffffff" stroke="#1c2230" stroke-width="6" stroke-linejoin="round"/><circle cx="60" cy="60" r="17" fill="#2e7cf6"/><circle cx="60" cy="60" r="8" fill="#1c2230"/>`,
      ),
      svgSticker(
        "锁",
        `<path d="M38 54V40a22 22 0 0 1 44 0v14" fill="none" stroke="#1c2230" stroke-width="10"/><rect x="26" y="54" width="68" height="50" rx="10" fill="#ffb020" stroke="#1c2230" stroke-width="5"/><circle cx="60" cy="74" r="8" fill="#1c2230"/><path d="M60 78v12" stroke="#1c2230" stroke-width="8" stroke-linecap="round"/>`,
      ),
      bubble("#ffffff", "白色气泡"),
      bubble("#ffd93d", "黄色气泡"),
      bubble("#4a9eff", "蓝色气泡"),
      svgSticker(
        "强调气泡",
        `<path d="M10 20h100l-16 26 16 26H10z" fill="#ff3b3b" stroke="#1c2230" stroke-width="4" stroke-linejoin="round"/>`,
      ),
    ],
  },
];
