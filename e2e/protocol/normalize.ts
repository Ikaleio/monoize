import type { Frame } from "./contract";
import { isRule } from "./match";

type Dict = Record<string, unknown>;

function isPlain(value: unknown): value is Dict {
  return (
    !!value &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    !isRule(value)
  );
}

const envelopes = Bun.argv.includes("--envelopes");

// Validate the wire independently before comparing with the fixture's original vendor bytes.
// Do not unwrap a second layer: the upstream can be a gateway, too.
function statePayload(value: string): string {
  const wire = Buffer.from(value, "base64");
  if (wire.toString("base64") !== value || !value.startsWith("mz3Monoize00"))
    throw new Error("Expected a canonical reasoning envelope");
  const size = wire.readUIntBE(9, 3);
  const header = JSON.parse(wire.toString("utf8", 12, 12 + size));
  const start = 16 + (size / 3) * 4;
  const flags = wire.at(-9)!;
  const length = Number(wire.readBigUInt64BE(wire.length - 8));
  const pad = flags & 3;
  if (
    size % 3 ||
    header.v !== 3 ||
    header.k !== "state" ||
    !header.p ||
    !header.m ||
    !["text", "base64"].includes(header.e) ||
    flags > 6 ||
    pad > 2 ||
    length <= pad ||
    value.length !== start + Math.ceil(length / 4) * 4 + 12
  )
    throw new Error("Incomplete or invalid reasoning envelope");
  const body = value.slice(start, start + length - pad) + "=".repeat(pad);
  if (header.e === "text") return Buffer.from(body, "base64").toString();
  return flags & 4 ? body.replaceAll("+", "-").replaceAll("/", "_") : body;
}

function stateFields(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(stateFields);
  if (!isPlain(value)) return value;
  const out: Dict = {};
  for (const [key, item] of Object.entries(value)) {
    const signature =
      key === "thoughtSignature" ||
      key === "thought_signature" ||
      (key === "signature" &&
        ["thinking", "signature_delta", "reasoning.text"].includes(
          String(value.type),
        )) ||
      (key === "data" &&
        ["redacted_thinking", "reasoning.encrypted"].includes(
          String(value.type),
        )) ||
      (key === "encrypted_content" && value.type === "reasoning");
    out[key] =
      typeof item === "string" &&
      item &&
      (signature || item.startsWith("mz3Monoize00"))
        ? statePayload(item)
        : stateFields(item);
  }
  return out;
}

function singleTextBlock(
  value: unknown,
  blockType: "text" | "input_text",
): string | undefined {
  if (!Array.isArray(value) || value.length !== 1) return undefined;
  const item = value[0];
  if (!isPlain(item)) return undefined;
  const keys = Object.keys(item);
  if (
    keys.length !== 2 ||
    item.type !== blockType ||
    typeof item.text !== "string"
  )
    return undefined;
  return item.text;
}

function normalizeMessage(expected: unknown, actual: unknown): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  if (typeof expected.content === "string") {
    const text = singleTextBlock(out.content, "text");
    if (text !== undefined) out.content = text;
  } else if (Array.isArray(expected.content) && Array.isArray(out.content)) {
    out.content = out.content.map((part, i) => {
      const expPart =
        expected.content && Array.isArray(expected.content)
          ? expected.content[i]
          : undefined;
      if (!isPlain(expPart) || !isPlain(part)) return part;
      const next: Dict = { ...part };
      if (expPart.type === "tool_result" && next.type === "tool_result") {
        if (typeof expPart.content === "string") {
          const text = singleTextBlock(next.content, "text");
          if (text !== undefined) next.content = text;
        }
        if (!("is_error" in expPart) && next.is_error === false)
          delete next.is_error;
      }
      return next;
    });
  }
  return out;
}

function normalizeResponseInputItem(
  expected: unknown,
  actual: unknown,
): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  if (
    !("type" in expected) &&
    out.type === "message" &&
    typeof expected.role === "string"
  ) {
    delete out.type;
  }
  if (typeof expected.content === "string") {
    const text =
      singleTextBlock(out.content, "input_text") ??
      singleTextBlock(out.content, "text");
    if (text !== undefined) out.content = text;
  }
  return out;
}

function singleUserInputText(value: unknown): string | undefined {
  if (!Array.isArray(value) || value.length !== 1) return undefined;
  const item = value[0];
  if (!isPlain(item)) return undefined;
  if (item.role !== "user") return undefined;
  for (const key of Object.keys(item)) {
    if (key !== "role" && key !== "content" && key !== "type") return undefined;
  }
  if ("type" in item && item.type !== "message") return undefined;
  if (typeof item.content === "string") return item.content;
  return (
    singleTextBlock(item.content, "input_text") ??
    singleTextBlock(item.content, "text")
  );
}

/**
 * Canonicalize protocol-equivalent request shapes (e.g. string vs single text block,
 * Responses top-level string input vs single user message, explicit stream:false vs omitted,
 * stateless Responses gateway defaults) without
 * masking fields explicitly asserted by expected.
 */
export function normalizeRequestBody(
  expected: unknown,
  actual: unknown,
): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  if (!("stream" in expected) && out.stream === false) delete out.stream;
  if (!("store" in expected) && out.store === false) delete out.store;
  if (
    !("include" in expected) &&
    Array.isArray(out.include) &&
    out.include.length === 1 &&
    out.include[0] === "reasoning.encrypted_content"
  ) {
    delete out.include;
  }
  if (typeof expected.system === "string") {
    const text = singleTextBlock(out.system, "text");
    if (text !== undefined) out.system = text;
  }
  const expMessages = expected.messages;
  if (Array.isArray(expMessages) && Array.isArray(out.messages)) {
    out.messages = out.messages.map((m, i) =>
      normalizeMessage(expMessages[i], m),
    );
  }
  const expInput = expected.input;
  if (typeof expInput === "string") {
    const text = singleUserInputText(out.input);
    if (text !== undefined) out.input = text;
  } else if (Array.isArray(expInput) && Array.isArray(out.input)) {
    out.input = out.input.map((item, i) =>
      normalizeResponseInputItem(expInput[i], item),
    );
  }
  return out;
}

function alignZeroCounter(expected: Dict, actual: Dict, key: string) {
  if (!(key in expected) && actual[key] === 0) delete actual[key];
  else if (expected[key] === 0 && !(key in actual)) actual[key] = 0;
}

function alignNullish(expected: Dict, actual: Dict, key: string) {
  if (!(key in expected) && actual[key] === null) delete actual[key];
  else if (expected[key] === null && !(key in actual)) actual[key] = null;
}

function isZeroCacheCreation(value: unknown): boolean {
  if (!isPlain(value)) return false;
  return Object.values(value).every((v) => v === 0);
}

function normalizeUsage(
  expected: unknown,
  actual: unknown,
  allowExtraInputTokens = false,
): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  // Chat prompt_tokens_details / completion_tokens_details all-zero defaults
  if (
    !("prompt_tokens_details" in expected) &&
    isZeroCacheCreation(out.prompt_tokens_details)
  ) {
    delete out.prompt_tokens_details;
  }
  if (
    !("completion_tokens_details" in expected) &&
    isZeroCacheCreation(out.completion_tokens_details)
  ) {
    delete out.completion_tokens_details;
  }
  // Chat completion_tokens_details
  if (
    isPlain(expected.completion_tokens_details) &&
    isPlain(out.completion_tokens_details)
  ) {
    const det: Dict = { ...out.completion_tokens_details };
    alignZeroCounter(
      expected.completion_tokens_details,
      det,
      "accepted_prediction_tokens",
    );
    alignZeroCounter(
      expected.completion_tokens_details,
      det,
      "rejected_prediction_tokens",
    );
    out.completion_tokens_details = det;
  }
  // Anthropic Messages optional/zero usage fields
  if (
    !("cache_creation" in expected) &&
    isZeroCacheCreation(out.cache_creation)
  )
    delete out.cache_creation;
  if (
    !("output_tokens_details" in expected) &&
    isPlain(out.output_tokens_details) &&
    Object.keys(out.output_tokens_details).length === 1 &&
    out.output_tokens_details.thinking_tokens === 0
  ) {
    delete out.output_tokens_details;
  }
  alignZeroCounter(expected, out, "cache_creation_input_tokens");
  alignZeroCounter(expected, out, "cache_read_input_tokens");
  if (!("service_tier" in expected) && out.service_tier === "standard")
    delete out.service_tier;
  if (
    allowExtraInputTokens &&
    !("input_tokens" in expected) &&
    typeof out.input_tokens === "number"
  ) {
    delete out.input_tokens;
  }
  // Gemini usageMetadata zero counters
  alignZeroCounter(expected, out, "cachedContentTokenCount");
  alignZeroCounter(expected, out, "thoughtsTokenCount");
  alignZeroCounter(expected, out, "toolUsePromptTokenCount");
  return out;
}

function normalizeResponsePart(expected: unknown, actual: unknown): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  if (
    !("logprobs" in expected) &&
    Array.isArray(out.logprobs) &&
    out.logprobs.length === 0
  ) {
    delete out.logprobs;
  }
  return out;
}

function normalizeResponseItem(expected: unknown, actual: unknown): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  const expContent = expected.content;
  if (Array.isArray(expContent) && Array.isArray(out.content)) {
    out.content = out.content.map((p, i) =>
      normalizeResponsePart(expContent[i], p),
    );
  }
  return out;
}

const RESPONSES_OPTIONAL_DEFAULTS: Record<string, (v: unknown) => boolean> = {
  previous_response_id: (v) => v === null,
  background: (v) => v === false,
  frequency_penalty: (v) => v === 0,
  presence_penalty: (v) => v === 0,
  top_logprobs: (v) => v === 0,
  max_tool_calls: (v) => v === null,
  prompt_cache_key: (v) => v === null,
  reasoning: (v) => v === null,
  safety_identifier: (v) => v === null,
  truncation: (v) => v === "disabled",
  user: (v) => v === null,
  store: (v) => typeof v === "boolean",
  max_output_tokens: (v) => typeof v === "number" && v > 0,
  text: (v) =>
    isPlain(v) &&
    isPlain(v.format) &&
    Object.keys(v).length === 1 &&
    Object.keys(v.format).length === 1 &&
    v.format.type === "text",
};

const MINTED_RESPONSE_ID = /^resp_monoize_[0-9a-f]+$/;

export interface ReplyNormalizeState {
  mintedResponseId?: string;
  mintedIds?: Map<string, string>;
}

function alignMintedResponseId(
  expected: Dict,
  actual: Dict,
  state?: ReplyNormalizeState,
) {
  if (
    typeof expected.id === "string" &&
    expected.id.startsWith("resp_") &&
    typeof actual.id === "string" &&
    MINTED_RESPONSE_ID.test(actual.id)
  ) {
    const minted = actual.id;
    if (!state) {
      actual.id = expected.id;
    } else if (state.mintedResponseId === undefined) {
      state.mintedResponseId = minted;
      state.mintedIds?.set(expected.id, minted);
      actual.id = expected.id;
    } else if (state.mintedResponseId === minted) {
      actual.id = expected.id;
    }
  }
}

function normalizeResponseObject(
  expected: unknown,
  actual: unknown,
  intermediate: boolean,
  state?: ReplyNormalizeState,
): unknown {
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };
  alignMintedResponseId(expected, out, state);
  alignNullish(expected, out, "access_programs");
  for (const [key, matchesDefault] of Object.entries(
    RESPONSES_OPTIONAL_DEFAULTS,
  )) {
    if (!(key in expected) && key in out && matchesDefault(out[key])) {
      delete out[key];
    }
  }
  const expOutput = expected.output;
  if (Array.isArray(expOutput) && Array.isArray(out.output)) {
    out.output = out.output.map((item, i) =>
      normalizeResponseItem(expOutput[i], item),
    );
  }
  if (intermediate && expected.usage === null && isPlain(out.usage)) {
    out.usage = null;
  } else if ("usage" in expected && "usage" in out) {
    out.usage = normalizeUsage(expected.usage, out.usage);
  }
  return out;
}

/**
 * Canonicalize protocol-equivalent response payloads (optional null/zero defaults,
 * empty logprobs arrays, standard echoed Response defaults) without relaxing
 * explicitly asserted values.
 */
export function normalizeReplyData(
  expected: unknown,
  actual: unknown,
  state?: ReplyNormalizeState,
): unknown {
  if (envelopes) actual = stateFields(actual);
  if (!isPlain(expected) || !isPlain(actual)) return actual;
  const out: Dict = { ...actual };

  // Chat Completions JSON & SSE chunks
  if (Array.isArray(expected.choices) && Array.isArray(out.choices)) {
    out.choices = out.choices.map((choice, i) => {
      const expChoice =
        expected.choices && Array.isArray(expected.choices)
          ? expected.choices[i]
          : undefined;
      if (!isPlain(expChoice) || !isPlain(choice)) return choice;
      const next: Dict = { ...choice };
      alignNullish(expChoice, next, "logprobs");
      if (isPlain(expChoice.message) && isPlain(next.message)) {
        const msg: Dict = { ...next.message };
        alignNullish(expChoice.message, msg, "refusal");
        next.message = msg;
      }
      if (isPlain(expChoice.delta) && isPlain(next.delta)) {
        const delta: Dict = { ...next.delta };
        alignNullish(expChoice.delta, delta, "refusal");
        next.delta = delta;
      }
      return next;
    });
  }
  if ("usage" in expected || "usage" in out) {
    alignNullish(expected, out, "usage");
    if (isPlain(expected.usage) && isPlain(out.usage)) {
      const isMessageDelta = expected.type === "message_delta";
      out.usage = normalizeUsage(expected.usage, out.usage, isMessageDelta);
    }
  }

  // Anthropic Messages SSE events
  if (
    expected.type === "message_start" &&
    isPlain(expected.message) &&
    isPlain(out.message)
  ) {
    const msg: Dict = { ...out.message };
    if (isPlain(expected.message.usage) && isPlain(msg.usage)) {
      msg.usage = normalizeUsage(expected.message.usage, msg.usage);
    }
    out.message = msg;
  }
  if (
    expected.type === "message_delta" &&
    isPlain(expected.delta) &&
    isPlain(out.delta)
  ) {
    const delta: Dict = { ...out.delta };
    alignNullish(expected.delta, delta, "container");
    out.delta = delta;
  }

  // OpenAI Responses JSON & SSE/WS events
  if (expected.object === "response") {
    return normalizeResponseObject(expected, out, false, state);
  }
  if (
    typeof expected.type === "string" &&
    expected.type.startsWith("response.")
  ) {
    const intermediate =
      expected.type === "response.created" ||
      expected.type === "response.in_progress";
    if (isPlain(expected.response) && isPlain(out.response)) {
      out.response = normalizeResponseObject(
        expected.response,
        out.response,
        intermediate,
        state,
      );
    }
    if (isPlain(expected.part) && isPlain(out.part)) {
      out.part = normalizeResponsePart(expected.part, out.part);
    }
    if (isPlain(expected.item) && isPlain(out.item)) {
      out.item = normalizeResponseItem(expected.item, out.item);
    }
  }

  // Gemini usageMetadata
  if (isPlain(expected.usageMetadata) && isPlain(out.usageMetadata)) {
    out.usageMetadata = normalizeUsage(
      expected.usageMetadata,
      out.usageMetadata,
    );
  }

  return out;
}

export function normalizeReplyFrames(
  expected: Frame[],
  actual: Frame[],
  mintedIds?: Map<string, string>,
): Frame[] {
  const state: ReplyNormalizeState = { mintedIds };
  return actual.map((frame, i) => {
    const exp = expected[i];
    if (!exp || frame.binary || exp.binary) return frame;
    return { ...frame, data: normalizeReplyData(exp.data, frame.data, state) };
  });
}
