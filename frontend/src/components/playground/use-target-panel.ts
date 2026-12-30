import { useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { playgroundMessageId } from "./message-operations";

export interface TargetPanel {
  depth: 0 | 1 | 2;
  startAtImages: boolean;
  open: (images?: boolean) => void;
  sources: () => void;
  back: () => void;
  close: () => void;
}

// Only the level lives in history. Browser Back and Android's back gesture
// work like Escape, and a fresh page ignores the previous panel's entries.
export function useTargetPanel(): TargetPanel {
  const navigate = useNavigate();
  const { state } = useLocation();
  const [id] = useState(playgroundMessageId);
  const depth: 0 | 1 | 2 = state?.playgroundPanel === id ? state.depth : 0;
  const startAtImages = Boolean(depth && state?.images);
  function push(level: 1 | 2, images = false, replace = false) {
    void navigate(".", {
      state: { playgroundPanel: id, depth: level, images },
      preventScrollReset: true,
      replace,
    });
  }
  return {
    depth,
    startAtImages,
    open: (images = false) => {
      if (depth === 0) push(1, images);
      else if (depth === 1 && startAtImages !== images) push(1, images, true);
    },
    sources: () => {
      if (depth === 1) push(2);
    },
    back: () => {
      if (depth > 0) void navigate(-1);
    },
    close: () => {
      if (depth > 0) void navigate(-depth);
    },
  };
}
