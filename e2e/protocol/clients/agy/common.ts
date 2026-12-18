import {
  both,
  data,
  json,
  live,
  request,
  stream,
  type Headers,
  type Mode,
  type Obj,
  type Observation,
  type Pair,
  type Reply,
} from "../../contract";
import { route, same, variants, type Plan } from "../../examples";
import { b64 } from "../../fixtures/media";
import { assistant, start, text, tool } from "../../gemini/common";

export const cloud = "/cloudcode-pa.googleapis.com";
export const model = "gemini-4-neon-high";
export const flash = "gemini-3.8-flash-low";
export const project = "protocol-lab";
export const oldUA = (platform: "darwin" | "windows" = "darwin") =>
  "antigravity/cli/1.5.20 (aidev_client; os_type=" +
  platform +
  "; arch=" +
  (platform === "darwin" ? "arm64" : "amd64") +
  "; cl=1031873201; auth_method=consumer)";
export const session = "-9223372036854775807";
export const order = "00000000-0000-4000-8000-000000000042";
export const hint = "00000000-0000-4000-8000-000000000058";
export const id = "agent/" + order + "/1798000120000/" + hint + "/4";
export const signature = b64("internal-only-signature");
export const signed = { thoughtSignature: signature };
export const fn = {
  ...tool,
  parameters: { ...tool.parameters, propertyOrdering: ["port"] },
};
export const declaration = { functionDeclarations: [fn] };
export const instruction = {
  role: "user",
  parts: [text("Read the synthetic timetable. Return a pier and a time.")],
};
export const answer = [text("North"), text(" pier at 09:35.")];
export const proof = live("North", "09:35");
export const credits = (creditAmount: string) => ({
  creditType: "GOOGLE_ONE_AI",
  creditAmount,
  minimumCreditAmountForUsage: "1",
});
export const usage = {
  promptTokenCount: 280,
  candidatesTokenCount: 12,
  totalTokenCount: 292,
};
export const responseId = "resp-ferry16";
export const traceId = "trace-ferry19";
export const cloudTarget = (model: string) =>
  route("gemini", model, { base: cloud });
export const path = (mode: Mode) =>
  mode === "sse"
    ? "/v1internal:streamGenerateContent?alt=sse"
    : "/v1internal:generateContent";
export const wrapper = (request: Obj, extra: Obj = {}) => ({
  project,
  requestId: id,
  request,
  model,
  userAgent: "antigravity",
  requestType: "agent",
  ...extra,
});
export const inner = (extra: Obj = {}) => ({
  contents: [start],
  systemInstruction: instruction,
  sessionId: session,
  tools: [declaration],
  generationConfig: {
    maxOutputTokens: 262144,
    thinkingConfig: { includeThoughts: true, thinkingLevel: "HIGH" },
  },
  ...extra,
});
export const service = (fields: Obj = {}, extra: Obj = {}) =>
  wrapper(inner(fields), {
    userPromptId: "prompt-54",
    enabledCreditTypes: ["GOOGLE_ONE_AI"],
    ...extra,
  });
export const envelope = (response: Obj, extra: Obj = {}) => ({
  response,
  traceId,
  metadata: {},
  ...extra,
});
const simple = (parts: Obj[], last: boolean, extra: Obj = {}) => ({
  content: assistant(...parts),
  ...(last ? { finishReason: "STOP", ...extra } : {}),
});

export interface Result {
  body: Obj;
  frames: Obj[];
  gate: Observation;
  dropped?: boolean;
}

interface Options {
  id?: string;
  modelVersion?: string;
  traceId?: string;
  candidate?: Obj;
  usage?: Obj;
  before?: Obj[];
  between?: Obj[];
  common?: Obj;
  terminal?: Obj;
  outer?: Obj;
  lastEnvelope?: Obj;
}

/** The provider identity, outer trace and billing fields are independent of the caller's request identifiers. */
export function content(
  full: Obj[],
  chunks: Obj[][],
  gate: Observation,
  options: Options = {},
): Result {
  const base = {
    modelVersion: options.modelVersion ?? model,
    responseId: options.id ?? responseId,
    ...options.common,
  };
  const wrap = (parts: Obj[], last: boolean) =>
    envelope(
      {
        ...base,
        candidates: [simple(parts, last, options.candidate)],
        ...(last
          ? { usageMetadata: options.usage ?? usage, ...options.terminal }
          : {}),
      },
      {
        traceId: options.traceId ?? traceId,
        ...options.outer,
        ...(last ? options.lastEnvelope : {}),
      },
    );
  const frames = chunks.flatMap((parts, i) => [
    ...(i === 0
      ? (options.before ?? [])
      : i === 1
        ? (options.between ?? [])
        : []),
    wrap(parts, i + 1 === chunks.length),
  ]);
  return { body: wrap(full, true), frames, gate };
}

export const ordinary = (options: Options = {}) =>
  content(
    [text("North pier at 09:35.")],
    [[answer[0]], [answer[1]], [text("")]],
    proof,
    options,
  );
export function reply(mode: Mode, result: Result): Reply {
  return mode === "json"
    ? json(result.body)
    : stream(
        "sse",
        result.frames.map((frame) => data(frame)),
        { fragment: true, disconnect: result.dropped },
      );
}

export function native(
  mode: Mode,
  body: Obj,
  output: Result,
  headers: Headers = {},
): Pair {
  const down = request(path(mode), body, { auth: "bearer", headers });
  return same(
    down,
    reply(mode, output),
    mode === "json" ? undefined : output.gate,
    {
      ...down,
      path: cloud + down.path,
    },
  );
}

export function sample(
  name: string,
  tags: string,
  input: Obj,
  output = ordinary(),
  note?: string,
): Plan {
  return variants(
    "agy/" + name,
    tags,
    both,
    cloudTarget(String(input.model)),
    (mode) => native(mode, input, output),
    note,
  );
}

export const ping = envelope({ isKeepAlivePing: true });
export const ghost = envelope({
  candidates: [{ content: assistant({ ...signed }, text("")) }],
});
export const head = [ping, ghost];
export const fieldsOnly =
  "Descriptor profile. Field availability does not imply that this release always sends each field.";
