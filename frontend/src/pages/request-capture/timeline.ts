import {
  clipOf,
  type CaptureAttempt,
  type CaptureCall,
  type CaptureDetail,
  type CaptureFrame,
  type CaptureGap,
  type CaptureLane,
  type Clip,
  type Json,
} from "@/lib/request-capture-types";

export type Side = "upstream" | "client";

export type TimelineRow =
  | { kind: "attempt"; t: number; number: number }
  | { kind: "gap"; t: number; side: Side; gap: CaptureGap }
  | { kind: "pause"; t: number; until: number; hasGap: boolean }
  | { kind: "frame"; t: number; side: Side; id: string; frame: CaptureFrame }
  | { kind: "omitted"; t: number; side: Side; count: number }
  | { kind: "end"; t: number };

const PAUSE_MS = 2000;

/** Decides between rows of the same moment. A gap stands in front of the piece that follows it. */
const ORDER: Record<TimelineRow["kind"], number> = {
  attempt: 0,
  gap: 1,
  frame: 2,
  pause: 3,
  omitted: 4,
  end: 5,
};

export function laneSide(lane: CaptureLane): Side {
  return lane === "client_request" || lane === "client_response"
    ? "client"
    : "upstream";
}

/**
 * Whether a gap concerns what the page shows for `call`. A gap of a call that was lost itself
 * concerns every call, otherwise nobody would ever see it.
 */
export function gapConcerns(
  gap: CaptureGap,
  call: CaptureCall | null,
  attempts: CaptureAttempt[],
) {
  if (gap.call === null || gap.call === call?.number) return true;
  return !attempts.some((attempt) =>
    attempt.calls.some(({ number }) => number === gap.call),
  );
}

export function gapsOf(
  detail: CaptureDetail,
  lane: CaptureLane,
  call: CaptureCall | null,
) {
  return detail.gaps.filter(
    (gap) => gap.lane === lane && gapConcerns(gap, call, detail.attempts),
  );
}

function sideRows(
  side: Side,
  frames: CaptureFrame[],
  omitted: number,
  end: number,
) {
  const rows: TimelineRow[] = frames.map((frame, index) => ({
    kind: "frame",
    t: frame.t,
    side,
    id: `${side}${index}`,
    frame,
  }));
  if (omitted > 0) {
    rows.push({
      kind: "omitted",
      t: frames.at(-1)?.t ?? end,
      side,
      count: omitted,
    });
  }
  return rows;
}

/** Long waits between two frames. A gap in between means that the upstream was not silent. */
function pauses(frames: CaptureFrame[], gaps: CaptureGap[]): TimelineRow[] {
  const rows: TimelineRow[] = [];
  for (let index = 1; index < frames.length; index += 1) {
    const { t } = frames[index - 1];
    const until = frames[index].t;
    if (until - t < PAUSE_MS) continue;
    const hasGap = gaps.some((gap) => gap.t >= t && gap.t <= until);
    rows.push({ kind: "pause", t, until, hasGap });
  }
  return rows;
}

export function buildTimeline(
  detail: CaptureDetail,
  call: CaptureCall | null,
): TimelineRow[] {
  const rows: TimelineRow[] = [];
  if (detail.attempts.length > 1) {
    for (const { number, started_ms } of detail.attempts) {
      rows.push({ kind: "attempt", t: started_ms, number });
    }
  }
  for (const gap of detail.gaps) {
    if (gapConcerns(gap, call, detail.attempts)) {
      rows.push({ kind: "gap", t: gap.t, side: laneSide(gap.lane), gap });
    }
  }
  if (call) {
    const { frames, omitted_frames } = call.response;
    rows.push(...pauses(frames, gapsOf(detail, "upstream_response", call)));
    for (const row of sideRows(
      "upstream",
      frames,
      omitted_frames,
      detail.duration_ms,
    ))
      rows.push(row);
  }
  const { frames, omitted_frames } = detail.client_response;
  for (const row of sideRows(
    "client",
    frames,
    omitted_frames,
    detail.duration_ms,
  ))
    rows.push(row);
  rows.sort((a, b) => a.t - b.t || ORDER[a.kind] - ORDER[b.kind]);
  if (!detail.is_complete) rows.push({ kind: "end", t: detail.duration_ms });
  return rows;
}

/** Keys that carry the visible part of a frame in the known protocols. */
const TEXT_KEYS = [
  "delta",
  "content",
  "text",
  "thinking",
  "reasoning_content",
  "reasoning",
  "partial_json",
  "arguments",
  "refusal",
  "message",
];
const CONTAINER_KEYS = [
  "choices",
  "candidates",
  "parts",
  "function",
  "tool_calls",
  "error",
];

function findText(value: Json | undefined, depth: number): string {
  if (typeof value === "string") return value;
  if (value === null || typeof value !== "object" || depth > 8) return "";
  const clip = clipOf(value);
  if (clip) return clip.head;
  if (Array.isArray(value)) {
    for (const item of value.slice(0, 4)) {
      const text = typeof item === "string" ? "" : findText(item, depth + 1);
      if (text) return text;
    }
    return "";
  }
  const object = value as { [key: string]: Json };
  for (const key of TEXT_KEYS) {
    const text = findText(object[key], depth + 1);
    if (text) return text;
  }
  for (const key of CONTAINER_KEYS) {
    const child = object[key];
    const text = typeof child === "string" ? "" : findText(child, depth + 1);
    if (text) return text;
  }
  return "";
}

/** Whether a text is JSON, as far as its start can tell. The rest may be missing. */
export function startsAsJson(value: string | Clip): boolean {
  const text = typeof value === "string" ? value : value.$clip.head;
  return /^\s*(?:\{\s*["}]|\[\s*[{"])/.test(text);
}

export interface FramePreview {
  label: string | null;
  text: string;
  /** The text is an excerpt of the content, not of the JSON around it. */
  content: boolean;
  json: boolean;
}

const PREVIEW_CHARS = 160;

export function framePreview({ event, data }: CaptureFrame): FramePreview {
  if (data === null || typeof data !== "object" || clipOf(data)) {
    return {
      label: event,
      text: findText(data, 0).slice(0, PREVIEW_CHARS),
      content: false,
      json: false,
    };
  }
  const type = Array.isArray(data)
    ? undefined
    : (data as { [key: string]: Json }).type;
  const label = event ?? (typeof type === "string" ? type : null);
  const text = findText(data, 0);
  if (text) {
    const json = startsAsJson(text);
    return { label, text: text.slice(0, PREVIEW_CHARS), content: true, json };
  }
  return {
    label,
    text: JSON.stringify(data).slice(0, PREVIEW_CHARS),
    content: false,
    json: true,
  };
}
