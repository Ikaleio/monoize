/** The recording of one request, as `GET /request-captures/{request_id}` returns it. */

export type Json =
  null | boolean | number | string | Json[] | { [key: string]: Json };

export interface ClipInfo {
  /** Fingerprint of the whole text. Within one capture, equal refs mean equal texts. */
  ref: string;
  /** Length of the whole text. Bytes when it was omitted. */
  chars: number;
  head: string;
  /** Set when the text is a base64 image or a data URL. */
  media: string | null;
  /** Too large to be recorded, only its size is known. */
  omitted: boolean;
}

/** Stands in the place of a long string. */
export type Clip = { $clip: ClipInfo };

export type CaptureHeader = [name: string, value: string | null];

export type CaptureLane =
  | "client_request"
  | "upstream_request"
  | "upstream_response"
  | "client_response";

export type CaptureReason = "error" | "retried" | "no_usage" | "client_left";

export interface CaptureFrame {
  t: number;
  event: string | null;
  data: Json;
}

export interface CaptureAnswer {
  text: string | Clip;
  reasoning: string | Clip | null;
  tool_calls: Array<{ name: string; arguments: string | Clip }>;
  finish_reason: string | null;
}

export interface CaptureFlow {
  status: number | null;
  headers: CaptureHeader[];
  frames: CaptureFrame[];
  omitted_frames: number;
  answer: CaptureAnswer | null;
}

export interface CaptureCall {
  /** Unique in the whole capture. `CaptureGap.call` refers to it. */
  number: number;
  via: "http" | "websocket";
  path: string | null;
  headers: CaptureHeader[];
  body: Json;
  response: CaptureFlow;
  compare: { form: "native" | "urp"; client: Json; upstream: Json } | null;
}

export interface CaptureTransform {
  scope: string;
  transform: string;
  phase: "request" | "response";
}

export interface CaptureAttempt {
  number: number;
  provider_id: string;
  channel_id: string;
  provider_type: string;
  upstream_model: string;
  transforms: CaptureTransform[];
  error: { code: string | null; message: string; status: number | null } | null;
  started_ms: number;
  calls: CaptureCall[];
}

export interface CaptureGap {
  t: number;
  lane: CaptureLane;
  call: number | null;
  segments: number;
  bytes: number;
  reason: "busy" | "limit";
}

export interface CaptureDetail {
  id: string;
  request_id: string;
  created_at: string;
  owner: { id: string; username: string | null };
  size_bytes: number;
  expires_at: string | null;
  pinned: boolean;
  can_pin: boolean;
  is_complete: boolean;
  protocol: string;
  stream: boolean;
  duration_ms: number;
  abnormal: boolean;
  reasons: CaptureReason[];
  has_upstream: boolean;
  client_request: { headers: CaptureHeader[]; body: Json } | null;
  client_response: CaptureFlow;
  attempts: CaptureAttempt[];
  gaps: CaptureGap[];
}

export interface CapturePin {
  pinned: boolean;
  expires_at: string | null;
}

/** Names one recording. A request ID alone is not unique across users. */
export interface CaptureTarget {
  requestId: string;
  id: string;
  userId: string;
}

export function clipOf(value: unknown): ClipInfo | null {
  if (value === null || typeof value !== "object") return null;
  return (value as Partial<Clip>).$clip ?? null;
}
