import "./styles.css";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { loadTheme } from "./lib/theme";

document.documentElement.dataset.theme = loadTheme();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
