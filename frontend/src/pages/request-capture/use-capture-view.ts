import { createContext, useCallback, useContext } from "react";
import { useLocation, useSearchParams } from "react-router-dom";
import type {
  CaptureAttempt,
  CaptureCall,
  CaptureDetail,
  CaptureLane,
  CaptureTarget,
} from "@/lib/request-capture-types";

/** Router state of a visit that started in the log list, so that "back" can restore its filters. */
export const FROM_LOG_LIST = { fromLogList: true } as const;

export const CaptureTargetContext = createContext<CaptureTarget | null>(null);

export function useCaptureTarget(): CaptureTarget {
  const target = useContext(CaptureTargetContext);
  if (!target) throw new Error("CaptureTargetContext is missing");
  return target;
}

export const CAPTURE_TABS = ["request", "response", "raw"] as const;
export type CaptureTab = (typeof CAPTURE_TABS)[number];

type ViewKey = "tab" | "attempt" | "call" | "part";

/** The part of the capture on screen. The URL holds it, so a link shows the same place. */
export function useCaptureView(detail: CaptureDetail) {
  const [params, setParams] = useSearchParams();
  const { state } = useLocation();
  const change = useCallback(
    (patch: Partial<Record<ViewKey, string | null>>) => {
      setParams(
        (current) => {
          const next = new URLSearchParams(current);
          for (const [key, value] of Object.entries(patch)) {
            if (value === null) next.delete(key);
            else next.set(key, value);
          }
          return next;
        },
        { replace: true, state },
      );
    },
    [setParams, state],
  );

  const tab =
    CAPTURE_TABS.find((value) => value === params.get("tab")) ?? "request";
  const attempt: CaptureAttempt | null =
    detail.attempts.find(
      ({ number }) => String(number) === params.get("attempt"),
    ) ??
    detail.attempts.at(-1) ??
    null;
  const call: CaptureCall | null =
    attempt?.calls.find(
      ({ number }) => String(number) === params.get("call"),
    ) ??
    attempt?.calls.at(-1) ??
    null;
  const lanes: CaptureLane[] =
    detail.has_upstream && attempt
      ? [
          "client_request",
          "upstream_request",
          "upstream_response",
          "client_response",
        ]
      : ["client_request", "client_response"];
  const lane =
    lanes.find((value) => value === params.get("part")) ?? "client_request";

  return {
    tab,
    attempt,
    call,
    lanes,
    lane,
    setTab: (value: string) =>
      change({ tab: value === "request" ? null : value }),
    setAttempt: (number: string) => change({ attempt: number, call: null }),
    setCall: (number: string) => change({ call: number }),
    setLane: (value: CaptureLane) => change({ part: value }),
  };
}
