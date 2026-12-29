import "./theme-init";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { RouterProvider } from "react-router-dom";
import "./index.css";
import * as features from "@/features";
import { router } from "./App.tsx";
import { preloadHome } from "./lib/swr";

if (features.usage && (location.pathname === "/dashboard" || location.pathname === "/dashboard/")) preloadHome();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <RouterProvider router={router} />
  </StrictMode>,
);
