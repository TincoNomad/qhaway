/**
 * # Entry point
 *
 * Finds the `<div id="root">` from index.html and renders `<App />` inside
 * it. `React.StrictMode` is a development-only wrapper that runs checks
 * (and double-invokes render functions and effects) to catch mistakes early;
 * it does nothing in the production build.
 */

import React from "react";
import ReactDOM from "react-dom/client";

import App from "./App";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
