import React from "react";
import ReactDOM from "react-dom/client";
import "./lib/i18n";
import App from "./App.tsx";
import { receiveHandover } from "./lib/handover";
import "./index.css";

// Before anything connects, so that what was done in the native client is there from the start.
void receiveHandover().finally(() =>
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>
  )
);
