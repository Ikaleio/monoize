import {
  clipOf,
  type CaptureCall,
  type CaptureDetail,
  type CaptureFrame,
  type CaptureGap,
  type CaptureLane,
  type ClipInfo,
  type Json,
} from "@/lib/request-capture-types";
import { gapsOf } from "./timeline";

export interface JsonLine {
  kind: "line";
  indent: number;
  name: string | null;
  /** A bracket on its own line, or a value without children. */
  value: { bracket: "{" | "}" | "[" | "]" } | { leaf: Json };
  comma: boolean;
}

export type RawRow =
  | JsonLine
  | { kind: "frame"; frame: CaptureFrame }
  | { kind: "head"; frame: CaptureFrame }
  | { kind: "gap"; gap: CaptureGap }
  | { kind: "omitted"; count: number }
  | { kind: "end"; t: number };

/** A frame above this size is spread over indented lines. */
const COMPACT_FRAME_CHARS = 2000;

function pushLines(
  rows: RawRow[],
  value: Json,
  at: { indent: number; name: string | null; comma: boolean },
) {
  const isLeaf =
    value === null || typeof value !== "object" || clipOf(value) !== null;
  const entries: Array<[string | null, Json]> = isLeaf
    ? []
    : Array.isArray(value)
      ? value.map((item) => [null, item])
      : Object.entries(value as { [key: string]: Json });
  if (entries.length === 0) {
    rows.push({ kind: "line", ...at, value: { leaf: value } });
    return;
  }
  const array = Array.isArray(value);
  rows.push({
    kind: "line",
    ...at,
    comma: false,
    value: { bracket: array ? "[" : "{" },
  });
  entries.forEach(([name, child], index) => {
    pushLines(rows, child, {
      indent: at.indent + 1,
      name,
      comma: index < entries.length - 1,
    });
  });
  rows.push({
    kind: "line",
    ...at,
    name: null,
    value: { bracket: array ? "]" : "}" },
  });
}

/** What one lane holds: a request body, or the frames of a response. */
export type LaneContent =
  { body: Json } | { frames: CaptureFrame[]; omitted: number } | null;

export function laneContent(
  detail: CaptureDetail,
  lane: CaptureLane,
  call: CaptureCall | null,
): LaneContent {
  switch (lane) {
    case "client_request":
      return detail.client_request && { body: detail.client_request.body };
    case "upstream_request":
      return call && { body: call.body };
    case "upstream_response":
      return (
        call && {
          frames: call.response.frames,
          omitted: call.response.omitted_frames,
        }
      );
    case "client_response": {
      const { frames, omitted_frames } = detail.client_response;
      return { frames, omitted: omitted_frames };
    }
  }
}

/** Frames and gaps in the order of time, gaps first at the same moment. */
function inOrder(
  frames: CaptureFrame[],
  gaps: CaptureGap[],
): Array<CaptureFrame | CaptureGap> {
  const items: Array<CaptureFrame | CaptureGap> = [...gaps, ...frames];
  return items.sort((a, b) => a.t - b.t);
}

const isGap = (item: CaptureFrame | CaptureGap): item is CaptureGap =>
  "lane" in item;

export function rawRows(
  detail: CaptureDetail,
  lane: CaptureLane,
  call: CaptureCall | null,
): RawRow[] {
  const content = laneContent(detail, lane, call);
  const gaps = gapsOf(detail, lane, call);
  const rows: RawRow[] = [];
  if (!content || "body" in content) {
    for (const gap of gaps) rows.push({ kind: "gap", gap });
    if (content)
      pushLines(rows, content.body, { indent: 0, name: null, comma: false });
    return rows;
  }
  for (const item of inOrder(content.frames, gaps)) {
    if (isGap(item)) {
      rows.push({ kind: "gap", gap: item });
    } else if (JSON.stringify(item.data).length <= COMPACT_FRAME_CHARS) {
      rows.push({ kind: "frame", frame: item });
    } else {
      rows.push({ kind: "head", frame: item });
      pushLines(rows, item.data, { indent: 0, name: null, comma: false });
    }
  }
  if (content.omitted > 0)
    rows.push({ kind: "omitted", count: content.omitted });
  if (!detail.is_complete) rows.push({ kind: "end", t: detail.duration_ms });
  return rows;
}

/** JSON as it was, with only the start of a clipped text. */
function searchable(value: Json): string {
  return JSON.stringify(
    value,
    (_key, item: Json) => clipOf(item)?.head ?? item,
  );
}

export function rowText(row: RawRow): string {
  switch (row.kind) {
    case "line": {
      const name = row.name === null ? "" : `${JSON.stringify(row.name)}: `;
      return (
        name +
        ("bracket" in row.value
          ? row.value.bracket
          : searchable(row.value.leaf))
      );
    }
    case "frame":
      return `${row.frame.event ?? ""} ${typeof row.frame.data === "string" ? row.frame.data : searchable(row.frame.data)}`;
    case "head":
      return row.frame.event ?? "";
    default:
      return "";
  }
}

export function hasClip(value: Json): boolean {
  if (value === null || typeof value !== "object") return false;
  if (clipOf(value)) return true;
  return Object.values(value).some(hasClip);
}

export interface CopyLabels {
  notRecorded: (clip: ClipInfo) => string;
  gap: (gap: CaptureGap) => string;
  omitted: (count: number) => string;
  end: string;
}

const LOAD_AT_ONCE = 6;

/** Replaces every clip by its whole text. */
async function withWholeTexts(
  values: Json[],
  load: (ref: string) => Promise<string>,
  labels: CopyLabels,
): Promise<Json[]> {
  const texts = new Map<string, string>();
  const collect = (value: Json) => {
    if (value === null || typeof value !== "object") return;
    const clip = clipOf(value);
    if (clip) texts.set(clip.ref, clip.omitted ? labels.notRecorded(clip) : "");
    else Object.values(value).forEach(collect);
  };
  values.forEach(collect);
  const waiting = [...texts]
    .filter(([, text]) => text === "")
    .map(([ref]) => ref);
  const work = async () => {
    for (let ref = waiting.pop(); ref !== undefined; ref = waiting.pop()) {
      texts.set(ref, await load(ref));
    }
  };
  await Promise.all(Array.from({ length: LOAD_AT_ONCE }, work));
  const replace = (value: Json): Json => {
    if (value === null || typeof value !== "object") return value;
    const clip = clipOf(value);
    if (clip) return texts.get(clip.ref) ?? clip.head;
    if (Array.isArray(value)) return value.map(replace);
    return Object.fromEntries(
      Object.entries(value).map(([key, item]) => [key, replace(item)]),
    );
  };
  return values.map(replace);
}

function frameText(
  event: string | null,
  data: Json,
  format: "sse" | "plain",
): string {
  if (format === "plain")
    return typeof data === "string" ? data : JSON.stringify(data);
  const text = typeof data === "string" ? data : JSON.stringify(data);
  const lines = text.split("\n").map((line) => `data: ${line}\n`);
  return `${event === null ? "" : `event: ${event}\n`}${lines.join("")}`;
}

/** The whole lane as text. Missing parts leave a note, so that nobody takes the copy as complete. */
export async function laneText(
  detail: CaptureDetail,
  lane: CaptureLane,
  call: CaptureCall | null,
  load: (ref: string) => Promise<string>,
  labels: CopyLabels,
): Promise<string> {
  const content = laneContent(detail, lane, call);
  const gaps = gapsOf(detail, lane, call);
  const pretty = (value: Json) =>
    typeof value === "string" ? value : JSON.stringify(value, null, 2);
  if (!content || "body" in content) {
    const notes = gaps.map((gap) => `${labels.gap(gap)}\n`).join("");
    if (!content) return notes;
    const [body] = await withWholeTexts([content.body], load, labels);
    return notes + pretty(body);
  }
  const { frames, omitted } = content;
  const data = await withWholeTexts(
    frames.map((frame) => frame.data),
    load,
    labels,
  );
  const whole = new Map(frames.map((frame, index) => [frame, data[index]]));
  const single = frames.length === 1 && frames[0].event === null;
  const socket = lane === "upstream_response" && call?.via === "websocket";
  const parts = inOrder(frames, gaps).map((item) => {
    if (isGap(item)) return `: ${labels.gap(item)}\n`;
    const value = whole.get(item) ?? null;
    return single
      ? `${pretty(value)}\n`
      : frameText(item.event, value, socket ? "plain" : "sse");
  });
  if (omitted > 0) parts.push(`: ${labels.omitted(omitted)}\n`);
  if (!detail.is_complete) parts.push(`: ${labels.end}\n`);
  return parts.join("\n");
}
