import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import "./index.css";
// midou-ui 完整设计系统：语义 token、组件样式与亮/暗/强调色主题切换。
// 引入顺序：index.css（Tailwind utility + token 桥接）在前，midou-ui 在后，
// 让库的主题变量（--default-font-family 等）在级联中胜出。
import "midou-ui/style.css";
import "./i18n";

// Surface renderer errors in the app's own log instead of only DevTools.
const report = (message: string) => {
  void invoke("log_js", { message }).catch(() => undefined);
};
window.addEventListener("error", (event) => {
  report(`${event.message} @ ${event.filename}:${event.lineno}:${event.colno}`);
});
window.addEventListener("unhandledrejection", (event) => {
  const reason = event.reason;
  report(`unhandled rejection: ${reason instanceof Error ? reason.stack ?? reason.message : String(reason)}`);
});

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
