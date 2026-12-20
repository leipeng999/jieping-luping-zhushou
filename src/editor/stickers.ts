// 内置贴纸库（随前端打包，不经过后端）；自定义贴纸由 stickers.rs 管理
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

function emoji(name: string, ch: string): StickerChoice {
  return { kind: "emoji", emoji: ch, name, naturalW: 128, naturalH: 128 };
}

const badge = (bg: string, glyph: string, color = "#ffffff") =>
  svgSticker(
    glyph,
    `<circle cx="60" cy="60" r="52" fill="${bg}"/><text x="60" y="78" font-size="64" font-weight="700" text-anchor="middle" fill="${color}" font-family="Segoe UI,Arial,sans-serif">${glyph}</text>`,
  );

const arrow = (rot: number, color: string, name: string) =>
  svgSticker(
    name,
    `<g transform="rotate(${rot} 60 60)"><path d="M14 60h74" stroke="${color}" stroke-width="14" stroke-linecap="round"/><path d="M68 28l34 32-34 32" fill="none" stroke="${color}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round"/></g>`,
  );

const bubble = (fill: string, name: string) =>
  svgSticker(
    name,
    `<path d="M16 22h88a8 8 0 0 1 8 8v50a8 8 0 0 1-8 8H54l-18 16v-16H16a8 8 0 0 1-8-8V30a8 8 0 0 1 8-8z" fill="${fill}" stroke="#1c2230" stroke-width="4"/><circle cx="38" cy="55" r="6" fill="#fff"/><circle cx="60" cy="55" r="6" fill="#fff"/><circle cx="82" cy="55" r="6" fill="#fff"/>`,
  );

export const BUILTIN_STICKERS: StickerCategory[] = [
  {
    name: "标记",
    items: [
      badge("#22b573", "✓"),
      badge("#ff3b3b", "✕"),
      badge("#ff8a3d", "!"),
      badge("#2e7cf6", "?"),
      badge("#ffd93d", "★", "#1c2230"),
      badge("#a97bff", "♥"),
      emoji("对勾", "✅"),
      emoji("叉号", "❌"),
      emoji("感叹", "❗"),
      emoji("警告", "⚠️"),
    ],
  },
  {
    name: "表情",
    items: [
      emoji("开心", "😀"),
      emoji("大笑", "😂"),
      emoji("喜欢", "😍"),
      emoji("思考", "🤔"),
      emoji("惊讶", "😮"),
      emoji("生气", "😡"),
      emoji("流泪", "😭"),
      emoji("点赞", "👍"),
      emoji("点踩", "👎"),
      emoji("庆祝", "🎉"),
      emoji("爱心", "❤️"),
      emoji("灯泡", "💡"),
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
      emoji("指向右", "➡️"),
      emoji("指向左", "⬅️"),
      emoji("指向上", "⬆️"),
      emoji("指向下", "⬇️"),
      emoji("火", "🔥"),
    ],
  },
  {
    name: "气泡",
    items: [
      bubble("#ffffff", "白色气泡"),
      bubble("#ffd93d", "黄色气泡"),
      bubble("#4a9eff", "蓝色气泡"),
      svgSticker(
        "强调气泡",
        `<path d="M10 20h100l-16 26 16 26H10z" fill="#ff3b3b" stroke="#1c2230" stroke-width="4" stroke-linejoin="round"/>`,
      ),
      emoji("对话", "💬"),
      emoji("想法", "💭"),
    ],
  },
];
