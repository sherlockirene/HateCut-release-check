import "./platform/entry";
import { moduleStarted } from "./platform/startup";
import React from "react";
import ReactDOM from "react-dom/client";
import { AppearanceProvider } from "./shared/theme/AppearanceControl";
import "./shared/theme/theme.css";
import AppShell from "./app/AppShell";

moduleStarted();
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode><AppearanceProvider><AppShell /></AppearanceProvider></React.StrictMode>,
);
