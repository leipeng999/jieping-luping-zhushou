// 外观主题：浅色 / 深色 / 跟随系统（默认浅色，2026-12-24 改；已存选择不强改）
// - 选择存 localStorage（annot.themeMode），各窗口启动时读同一 key
// - 切换时广播 Tauri 事件 annot-theme-changed + storage 事件双路同步已开窗口
// - 跟随系统时监听 prefers-color-scheme，系统切换即时跟随
// - 实际深浅写到 html[data-theme="dark"|"light"]，样式见 styles.css 深色段
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

export type ThemeMode = "light" | "dark" | "system";
export const THEME_KEY = "annot.themeMode";
const THEME_EVENT = "annot-theme-changed";

export function getThemeMode(): ThemeMode {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "light" || v === "dark" || v === "system") return v;
  } catch { /* ignore */ }
  return "light";
}

function systemDark(): boolean {
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return false;
  }
}

export function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "dark") return "dark";
  if (mode === "light") return "light";
  return systemDark() ? "dark" : "light";
}

function applyMode(mode: ThemeMode) {
  const resolved = resolveTheme(mode);
  const el = document.documentElement;
  el.dataset.theme = resolved;
  el.dataset.themeMode = mode;
  el.style.colorScheme = resolved;
  // 原生标题栏跟随应用深浅：系统深色时主窗标题栏曾是黑的、与浅色内容不搭。
  // setTheme 让 Windows 标题栏/边框与内容同为浅色或深色，融为一体；
  // 无边框辅助窗调用无副作用。失败忽略（非 Tauri 环境）。
  try { getCurrentWindow().setTheme(resolved).catch(() => { /* ignore */ }); } catch { /* ignore */ }
}

/** 用户在设置里切换：本窗立即生效 + 存盘 + 广播其它已开窗口 */
export function setThemeMode(mode: ThemeMode) {
  applyMode(mode);
  try { localStorage.setItem(THEME_KEY, mode); } catch { /* ignore */ }
  // Tauri 广播（storage 事件在多 webview 间不一定送达，双路兜底）
  emit(THEME_EVENT, mode).catch(() => { /* 非 Tauri 环境忽略 */ });
}

let inited = false;
/** 每个窗口启动时调用一次（main.ts 挂载前）：先按存的选择上色，再监听同步 */
export function initTheme() {
  applyMode(getThemeMode());
  if (inited) return;
  inited = true;
  // 系统深浅变化：仅「跟随系统」时跟随
  try {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onSys = () => { if (getThemeMode() === "system") applyMode("system"); };
    if (typeof mq.addEventListener === "function") mq.addEventListener("change", onSys);
    else if (typeof (mq as MediaQueryList).addListener === "function") (mq as MediaQueryList).addListener(onSys);
  } catch { /* ignore */ }
  // 其它窗口改 localStorage 时同步（同源 storage 事件）
  window.addEventListener("storage", (e) => {
    if (e.key === THEME_KEY) applyMode(getThemeMode());
  });
  // Tauri 广播同步（主窗切换时小窗/贴图/录屏条等已开窗口立即跟随）
  listen<ThemeMode>(THEME_EVENT, (ev) => {
    const m = ev.payload;
    if (m === "light" || m === "dark" || m === "system") applyMode(m);
  }).catch(() => { /* 非 Tauri 环境忽略 */ });
}
