import {
  both,
  live,
  signal,
  type Headers,
  type Obj,
  type Observation,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  nativeGeneration,
  route,
  variants,
} from "../examples";
import {
  type Block,
  type MessageOptions,
  basicClaude,
  currentVersion,
  legacyVersion,
  messageInput,
  messages,
  messagesAPI,
  textBlock,
} from "../fixtures/messages";
import { rejected } from "../fixtures/failure";

export const sonnet = basicClaude;
export const opus = "claude-opus-4-8";
export const lastOpus = "claude-opus-5-5";
export const lastSonnet = "claude-sonnet-5-5";
export const oldSonnet = "claude-sonnet-4-5-20250929";
export const current = messagesAPI(currentVersion);
export const legacy = messagesAPI(legacyVersion);
export const beta = (name: string, options: Partial<Interface> = {}) =>
  messagesAPI(currentVersion, name, options);
export const user = {
  role: "user",
  content: "What time does the next ferry leave?",
};
export const priorAnswer = { role: "assistant", content: "At 09:35." };
export const next = { role: "user", content: "What about the return trip?" };
export const system = "Keep the time in local hours.";
export const words = ["The next ferry", " sails at 09:35."];
export const phrase = live("next ferry", "09:35");
export const rawSignature = "EosnCkYICxIMRml4dHVyZS1waWVyLXNpZ25hdHVyZQ==";
export const redacted = {
  type: "redacted_thinking",
  data: "EjQCIgFmaXh0dXJlLXJlZGFjdGVkLXBsYW4=",
};
export const thought = {
  type: "thinking",
  thinking: "Check the timetable.",
  signature: rawSignature,
};
export const params = {
  type: "object",
  properties: { port: { type: "string" } },
  required: ["port"],
  additionalProperties: false,
};
export const tool = {
  name: "sail",
  description: "Check the timetable for a port.",
  input_schema: params,
};
export const call = {
  type: "tool_use",
  id: "toolu_01north",
  name: tool.name,
  input: { port: "north" },
};
export const result = {
  type: "tool_result",
  tool_use_id: call.id,
  content: '{"time":"09:35"}',
};
export const toolResult = (content: Obj[] = [result]) => ({
  role: "user",
  content,
});
export const assistantTurn = (content: Obj[]) => ({
  role: "assistant",
  content,
});
export const toolHistory = [user, assistantTurn([call]), toolResult()];
export const signedHistory = [
  user,
  assistantTurn([thought, call]),
  toolResult(),
];
export const toolGate = live(
  signal("nor", "arguments"),
  signal("th", "arguments"),
);
export const toolInput = ['{"port":"nor', 'th"}'];
export const format = {
  type: "json_schema",
  schema: {
    type: "object",
    properties: {
      time: { type: "string" },
      offset: { anyOf: [{ type: "integer" }, { type: "null" }] },
    },
    required: ["time", "offset"],
    additionalProperties: false,
  },
};

export function body(extra: Obj = {}, model = sonnet): Obj {
  return messageInput(user.content, { max_tokens: 4096, ...extra }, model);
}

export function bill(input_tokens = 47, output_tokens = 18, extra: Obj = {}) {
  return {
    input_tokens,
    cache_creation_input_tokens: 0,
    cache_read_input_tokens: 0,
    output_tokens,
    service_tier: "standard",
    ...extra,
  };
}

export function content(
  input: Obj,
  blocks: Block[],
  gate: Observation,
  options: MessageOptions = {},
): Generation {
  const usage = options.usage ?? bill();
  const common = {
    container: null,
    diagnostics: null,
    stop_details: null,
    ...options.common,
  };
  const startUsage = options.startUsage ?? {
    input_tokens: usage.input_tokens,
    cache_creation_input_tokens: usage.cache_creation_input_tokens,
    cache_read_input_tokens: usage.cache_read_input_tokens,
    output_tokens: 1,
    service_tier: usage.service_tier,
    ...("speed" in usage ? { speed: usage.speed } : {}),
    ...("inference_geo" in usage ? { inference_geo: usage.inference_geo } : {}),
  };
  return messages(input, blocks, gate, {
    ...options,
    common,
    usage,
    startUsage,
    delta: { stop_details: null, ...options.delta },
    deltaUsage: options.deltaUsage ?? { output_tokens: usage.output_tokens },
  });
}

export function plain(
  input: Obj,
  options: MessageOptions = {},
  pieces = words,
) {
  return content(
    input,
    [textBlock(pieces)],
    live(pieces[0], pieces[1]),
    options,
  );
}

export function cases(
  id: string,
  covers: string,
  wire: Generation,
  api = current,
  note?: string,
) {
  return variants(
    "messages/" + id,
    covers,
    both,
    route("messages", String(wire.body.model)),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}

export function errorDetails(
  error_code: string,
  paths = ["messages.0.content.0"],
) {
  if (error_code === "image_dimensions_too_large")
    return { error_code, paths, max_side_length_pixels: 8000 };
  if (
    error_code === "media_processing_failed" ||
    error_code === "media_download_failed"
  )
    return { error_code, paths };
  if (error_code === "organization_on_hold")
    return { error_code, appeal_url: "https://example.invalid/review" };
  return { error_code };
}

export function failure(
  id: string,
  covers: string,
  input: Obj,
  message: string,
  api = current,
  code?: string,
) {
  return rejected("messages/" + id, covers, api, input, {
    message,
    ...(code ? { extra: { details: errorDetails(code) } } : {}),
  });
}

export function* sse(
  id: string,
  covers: string,
  wire: Generation,
  api = current,
  note?: string,
): Plan {
  // Shared SSE framing checked 2026-12-18. Each caller cites its own event contract.
  // https://platform.claude.com/docs/en/api/messages-streaming
  yield* variants(
    "messages/" + id,
    covers,
    ["sse"] as const,
    route("messages", String(wire.body.model)),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}

export const rateHeaders: Headers = {
  "request-id": "req_018messages",
  "anthropic-organization-id": "org_01fixture",
  "anthropic-ratelimit-requests-limit": "50",
  "anthropic-ratelimit-requests-remaining": "48",
  "anthropic-ratelimit-requests-reset": "2026-12-18T03:00:00Z",
  "anthropic-ratelimit-input-tokens-limit": "120000",
  "anthropic-ratelimit-input-tokens-remaining": "103000",
  "anthropic-ratelimit-output-tokens-limit": "50000",
  "anthropic-ratelimit-output-tokens-remaining": "45000",
};
