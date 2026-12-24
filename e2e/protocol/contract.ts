/** Transport, fixture and ordering primitives. Nothing here imports the system under test. */
export type Mode = "json" | "sse" | "array" | "ws";
export type Streaming = Exclude<Mode, "json">;
export type Headers = Record<string, string>;
export type Obj = Record<string, unknown>;
export type Auth =
  | "bearer"
  | "api-key"
  | "x-api-key"
  | "x-goog-api-key"
  | "key"
  | "access_token"
  | "auth_token"
  | "none";

export type Provider =
  | "chat_completion"
  | "responses"
  | "messages"
  | "gemini"
  | "openai_image"
  | "openrouter_image"
  | "replicate"
  | "system_one"
  | "openai_decisions";

export interface Target {
  provider: Provider;
  model: string;
  /** Additional client-side model names, optionally mapped to a different provider model. */
  models?: Record<string, string>;
  base?: string;
  headers?: Headers;
  dialect?: "openai" | "openrouter" | "deepseek" | "vercel" | "generic";
  responses?: {
    dialect: "standard" | "codex";
    transport: "http" | "prefer_ws" | "follow";
    multiplex?: boolean;
    continuation?: boolean;
    fork?: boolean;
    auto_prefix?: boolean;
  };
}

export type Upload = {
  name: string;
  value: string;
  filename?: string;
  mime?: string;
  /** File contents are Base64 in a portable transcript. */
  binary?: true;
};

export interface Request {
  path: string;
  method?: "GET" | "POST" | "DELETE" | "PUT" | "PATCH";
  auth?: Auth;
  headers?: Headers;
  absentHeaders?: string[];
  body?: unknown;
  multipart?: Upload[];
  raw?: string;
  /** Retain exact decimal values when the authored JSON text exceeds JS precision or exponent range. */
  numericJSON?: true;
  /** Base64 wire payload for non-JSON request formats. */
  bytes?: string;
  encoding?: "gzip" | "x-gzip" | "zstd";
  /** A socket name reuses the same upgrade. The body is one logical message. */
  socket?: string;
  /** Read this lane for a control request whose body does not carry a lane. */
  lane?: string;
  /** Byte offsets of WebSocket continuation frames. */
  fragments?: number[];
  minMessageBytes?: number;
  /** Inclusive UTF-8 message size after WebSocket defragmentation and decompression. */
  maxMessageBytes?: number;
  /** Use a second disposable downstream credential. */
  clientKey?: 0 | 1;
}

export interface Frame {
  data: unknown;
  /** Binary WebSocket payloads use Base64, including Google Live JSON with a binary opcode. */
  binary?: true;
  event?: string;
  id?: string;
  comment?: string;
}

export interface Feed {
  mode: Streaming;
  frames: Frame[];
  /** Split network writes inside a line, a multibyte character and an event boundary. */
  fragment?: boolean;
  /** End mid-message without the protocol's normal terminator. */
  disconnect?: boolean;
}

export interface Reply {
  status?: number;
  headers?: Headers;
  absentHeaders?: string[];
  body?: unknown;
  /** Allow different boundaries only for neighboring translated string deltas. */
  rechunk?: boolean;
  /** The source supplied an argument object, so it has no JSON spelling to retain. */
  argumentObjects?: true;
  maxMessageBytes?: number;
  feed?: Feed;
  raw?: string;
  bytes?: string;
}

export type OutputKind =
  | "text"
  | "arguments"
  | "reasoning"
  | "refusal"
  | "media"
  | "audio"
  | "code"
  | "result"
  | "transcript";
export interface Signal {
  kind: OutputKind;
  value: string;
  index?: number;
  commandIndex?: number;
  audioStream?: string;
  agent?: string;
  item?: string;
  callId?: string;
  jsonPath?: string;
}

export interface Gate {
  /** An output unit present before the hold. */
  first: Signal;
  /** A distinct output unit withheld by the provider until the client receives first. */
  later: Signal;
  /** Use this representation when the downstream protocol changes the wire syntax. */
  visible?: Signal;
  visibleLater?: Signal;
  /** Require a specific in-order prefix before releasing more output, including any checkpoint fields. */
  prefix?: Frame[];
}

export type Control =
  "no-output" | "terminal-only" | "rejected" | "interrupted" | "collect";
export type Observation = Gate | { control: Control };

export interface Pair {
  client: Request;
  upstream: Request;
  offered: Reply;
  expected: Reply;
  observation?: Observation;
}

export type Step =
  | { op: "send"; key: string; client: Request }
  | { op: "listen"; key: string; socket: string; lane: string }
  | { op: "push"; key: string; socket: string; lane: string }
  | { op: "prefix"; key: string; frames: Frame[]; pauseMs?: number }
  | { op: "inspect"; key: string; upstream: Request; afterRelease?: string }
  | { op: "offer"; key: string; reply: Reply; portion?: "head" | "tail" }
  | { op: "discard"; key: string; withheld: Reply }
  | { op: "observe"; key: string; gate: Gate; source: string }
  | {
      op: "check";
      key: string;
      expected: Reply;
      control?: Control;
      source?: string;
    }
  | {
      op: "quiet";
      ms: number;
      side: "provider" | "client";
      socket?: string;
      lane?: string;
    }
  | {
      op: "close";
      side: "provider" | "client";
      socket: string;
      code: number;
      reason: string;
    }
  | {
      op: "closed";
      side: "provider" | "client";
      socket: string;
      code?: number;
      reason?: string;
    }
  | { op: "ping"; side: "provider" | "client"; socket: string }
  | { op: "reject-upgrade"; key: string; request: Request; reply: Reply };

export interface Specimen {
  id: string;
  covers: string[];
  mode: Mode;
  target: Target;
  steps: Step[];
  matrix?: {
    downstream: string;
    upstream: string;
    input: Mode;
    output: Mode;
    scenario: string;
  };
  /** A declared information loss or a vendor-documented exception. */
  note?: string;
  /**
   * Why the gateway leaves this feature out on purpose. The steps then check its refusal and not the
   * protocol, so the case proves no conformance and is counted apart.
   */
  unimplemented?: string;
}

export const modes = ["json", "sse", "array", "ws"] as const;
export const both = ["json", "sse"] as const;
export const googleModes = ["json", "sse", "array"] as const;
export const responseModes = ["json", "sse", "ws"] as const;

export function specimen(
  id: string,
  covers: string,
  mode: Mode,
  target: Target,
  steps: Step[],
  note?: string,
): Specimen {
  return {
    id,
    covers: covers.split(/\s+/).filter(Boolean),
    mode,
    target,
    steps,
    note,
  };
}

export function request(
  path: string,
  body?: unknown,
  options: Partial<Request> = {},
): Request {
  return { path, body, ...options };
}

export function json(body: unknown, status = 200, headers?: Headers): Reply {
  return { body, status, headers };
}

export function data(value: unknown, event?: string, id?: string): Frame {
  return { data: value, ...(event ? { event } : {}), ...(id ? { id } : {}) };
}

export function named(value: Obj): Frame {
  if (typeof value.type !== "string") throw new Error("Expected an event type");
  return data(value, value.type);
}

export const done = data("[DONE]");
export const comment = (value = "keepalive"): Frame => ({
  data: null,
  comment: value,
});

export function stream(
  mode: Streaming,
  frames: Frame[],
  options?: Omit<Feed, "mode" | "frames">,
  headers?: Headers,
): Reply {
  return { feed: { mode, frames, ...options }, headers };
}

export const ws = (...values: unknown[]) =>
  stream(
    "ws",
    values.map((v) => data(v)),
  );
export const signal = (
  value: string,
  kind: OutputKind = "text",
  index?: number,
): Signal => ({
  value,
  kind,
  index,
});
export function live(
  first: string | Signal,
  later: string | Signal,
  visible?: Signal,
  visibleLater?: Signal,
): Gate {
  return {
    first: typeof first === "string" ? signal(first) : first,
    later: typeof later === "string" ? signal(later) : later,
    visible,
    visibleLater,
  };
}

export const send = (key: string, client: Request): Step => ({
  op: "send",
  key,
  client,
});
/** Observe an unsolicited lane event without sending a synthetic client message. */
export const listenFor = (key: string, socket: string, lane = ""): Step => ({
  op: "listen",
  key,
  socket,
  lane,
});
export const push = (key: string, socket: string, lane = ""): Step => ({
  op: "push",
  key,
  socket,
  lane,
});
export const prefix = (
  key: string,
  frames: Frame[],
  pauseMs?: number,
): Step => ({
  op: "prefix",
  key,
  frames,
  pauseMs,
});
export const inspect = (
  key: string,
  upstream: Request,
  afterRelease?: string,
): Step => ({
  op: "inspect",
  key,
  upstream,
  afterRelease,
});
export const offer = (
  key: string,
  reply: Reply,
  portion?: "head" | "tail",
): Step => ({
  op: "offer",
  key,
  reply,
  portion,
});
export const observe = (key: string, gate: Gate, source = key): Step => ({
  op: "observe",
  key,
  gate,
  source,
});
export const check = (
  key: string,
  expected: Reply,
  control?: Control,
  source?: string,
): Step => ({
  op: "check",
  key,
  expected,
  control,
  source,
});
export const quiet = (
  side: "provider" | "client",
  socket?: string,
  lane?: string,
  ms = 120,
): Step => ({
  op: "quiet",
  side,
  socket,
  lane,
  ms,
});
export const close = (
  side: "provider" | "client",
  socket: string,
  code = 1000,
  reason = "",
): Step => ({
  op: "close",
  side,
  socket,
  code,
  reason,
});
export const closed = (
  side: "provider" | "client",
  socket: string,
  code?: number,
  reason?: string,
): Step => ({
  op: "closed",
  side,
  socket,
  code,
  reason,
});
export const ping = (side: "provider" | "client", socket: string): Step => ({
  op: "ping",
  side,
  socket,
});
