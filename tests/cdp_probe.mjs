// CDP 探针：带远程调试端口启动 exe，连上 WebView2，执行一段 JS 并打印结果后退出。
// 用法: node tests/cdp_probe.mjs "<exe路径>" "<JS表达式>"
import { spawn } from "node:child_process";
import path from "node:path";

const exe = process.argv[2];
const expr = process.argv[3] || "1+1";
const PORT = 9333;
const child = spawn(exe, [], {
  cwd: path.dirname(exe),
  env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` },
  stdio: "ignore",
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function getTarget() {
  for (let i = 0; i < 40; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/list`);
      const list = await res.json();
      const page = list.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
      if (page) return page;
    } catch {}
    await sleep(500);
  }
  throw new Error("未找到 CDP 页面");
}

try {
  const page = await getTarget();
  await sleep(1500);
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  let id = 1;
  const pending = new Map();
  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
  };
  const send = (method, params = {}) => new Promise((resolve) => {
    const mid = id++;
    pending.set(mid, resolve);
    ws.send(JSON.stringify({ id: mid, method, params }));
  });
  const r = await send("Runtime.evaluate", {
    expression: `(async () => { ${expr} })()`,
    awaitPromise: true,
    returnByValue: true,
  });
  if (r.result?.exceptionDetails) {
    console.log("EXCEPTION:", JSON.stringify(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails));
    process.exitCode = 2;
  } else {
    console.log(JSON.stringify(r.result?.result?.value ?? r.result, null, 2));
  }
  ws.close();
} catch (e) {
  console.log("ERROR:", e.message);
  process.exitCode = 1;
} finally {
  try { child.kill(); } catch {}
  await sleep(300);
  process.exit(process.exitCode || 0);
}
