import { useLayoutEffect, useRef } from "react";
import { animate } from "framer-motion";
import { useReducedMotionPreference } from "@/hooks/use-reduced-motion";
import type { RequestLog } from "@/lib/request-log-types";
import { formatTokenCount } from "./utils";

const SHORTEST_ROLL = 0.5;
const LONGEST_ROLL = 4;

/**
 * Rolls a token count up to each new value. The element of the ref renders the value itself, and the
 * steps in between go straight to the DOM, so that the row does not render again.
 */
export function useRollingCount(
  value: number | null,
  status: RequestLog["status"],
) {
  const node = useRef<HTMLSpanElement>(null);
  const shown = useRef(value);
  const changedAt = useRef(0);
  const reduceMotion = useReducedMotionPreference();

  useLayoutEffect(() => {
    const now = performance.now();
    const waited = (now - changedAt.current) / 1000;
    changedAt.current = now;
    const show = (count: number | null) => {
      shown.current = count;
      if (node.current) node.current.textContent = formatTokenCount(count);
    };
    const from = shown.current ?? 0;
    if (value == null || value <= from || reduceMotion) {
      show(value);
      return;
    }
    show(from);
    // The next report takes about as long as this one did. The count slows down until then, and
    // does not stand still when that report is late.
    const duration = status === "pending" ? waited * 1.5 : SHORTEST_ROLL;
    const roll = animate(from, value, {
      duration: Math.min(Math.max(duration, SHORTEST_ROLL), LONGEST_ROLL),
      ease: "easeOut",
      onUpdate: (count) => show(Math.round(count)),
    });
    return () => roll.stop();
  }, [value, status, reduceMotion]);

  return node;
}
