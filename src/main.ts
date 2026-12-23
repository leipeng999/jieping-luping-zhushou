import { createApp } from "vue";
import App from "./App.vue";
import "./styles.css";
import { initTheme } from "./theme";
import { invoke } from "@tauri-apps/api/core";

// 前端错误记运行日志（设置→日志可看），脱敏在后端；不记密钥
function logFrontendError(msg: string) {
  void invoke("write_app_log", { level: "错误", module: "界面", message: msg.slice(0, 400) }).catch(() => {});
}
window.addEventListener("error", (e) => logFrontendError(e.message || "未知界面错误"));
window.addEventListener("unhandledrejection", (e) => logFrontendError(String(e.reason ?? "未知异步错误")));

// 挂载前先按主题上色，避免深色下闪一下浅色；各独立窗口共用同一入口
initTheme();

createApp(App).mount("#app");
