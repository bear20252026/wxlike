import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
// 第八轮 W1：组合根启动即汇总登记各域 action id（shell/actions-registry.ts）。
import "./shell/actions-registry";
import "./styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("#root missing");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
