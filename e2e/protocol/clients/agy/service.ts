import { both, data, json, live, request, stream } from "../../contract";
import { dialogue, same, single, variants, type Plan } from "../../examples";
import { googleError } from "../../fixtures/errors";
import { b64 } from "../../fixtures/media";
import {
  assistant,
  carbon,
  count,
  follow,
  start,
  text,
} from "../../gemini/common";
import { board } from "../../gemini/media";
import {
  cloud,
  cloudTarget,
  content,
  credits,
  declaration,
  envelope,
  fieldsOnly,
  flash,
  ghost,
  head,
  id,
  inner,
  instruction,
  model,
  native,
  ordinary,
  path,
  ping,
  sample,
  service,
  signed,
  traceId,
  usage,
  wrapper,
} from "./common";

const target = cloudTarget(model);
const tag = "agy.service";
const signals = "agy.signals";
const version = "agy.response";
const created = "2026-12-12T12:01:23.456789Z";
const sent = "2026-12-12T12:01:26.987654321Z";
const billing = {
  consumedCredits: [credits("12")],
  remainingCredits: [credits("9007199254741172")],
};
const keep = { ...billing, consumedCredits: [credits("0")] };
const details = {
  promptTokenCount: 6224,
  candidatesTokenCount: 8,
  thoughtsTokenCount: 45,
  toolUsePromptTokenCount: 30,
  totalTokenCount: 6307,
  cachedContentTokenCount: 4096,
  promptTokensDetails: [
    { modality: "TEXT", tokenCount: 6104 },
    { modality: "IMAGE", tokenCount: 120 },
  ],
  candidatesTokensDetails: [{ modality: "TEXT", tokenCount: 8 }],
  toolUsePromptTokensDetails: [{ modality: "TEXT", tokenCount: 30 }],
  cacheTokensDetails: [{ modality: "TEXT", tokenCount: 4096 }],
  cacheWriteTokensDetails: [
    { modality: "TEXT", tokenCount: 32, ttl: "300s" },
    { modality: "IMAGE", tokenCount: 10, ttl: "3600s" },
  ],
  billablePromptUsage: {
    textCount: 2008,
    imageCount: 1,
    videoDurationSeconds: 0,
    audioDurationSeconds: 0,
  },
  billableCachedContentUsage: { textCount: 4096, imageCount: 0 },
};
const identities = {
  createTime: created,
  internalDebugInfo: { routedModelName: "neon-scheduled-42" },
  modelLifecycleStatus: {
    modelLifecycleStage: "STABLE",
    retirementDate: "2028-01-15",
    recommendedUpgradeModel: carbon,
  },
};
const metadata = {
  remoteContext: {
    ragState: "RAG_FOUND",
    remoteSnippets: [
      {
        type: "CODE",
        content: "const firstSailing = '09:35'",
        filePath: "harbor.ts",
        fileUrl: "https://example.invalid/harbor.ts",
        repoUrl: "https://example.invalid/repo",
      },
      {
        type: "SUMMARY",
        content: "Three daily sailings.",
        filePath: "timetable.txt",
      },
    ],
  },
  safetySignals: {
    introspectionVerdicts: {
      results: [{ name: "channel", label: "clear", verdict: "NON_VIOLATIVE" }],
    },
    embeddingVerdicts: {
      results: [{ name: "demo", corpus: "public", verdict: "NON_VIOLATIVE" }],
    },
    sybillVerdicts: { verdict: "NON_VIOLATIVE" },
    introspectionScores: {
      results: [
        {
          name: "demo",
          headScores: [
            { label: "flag", score: 0.125 },
            { label: "accept", score: 0.875 },
          ],
        },
      ],
    },
  },
};

function* envelopes(): Plan {
  const input = service({
    contents: [
      start,
      assistant(text("Calendar entry. ".repeat(1720))),
      {
        role: "user",
        parts: [board, text("What's next?")],
      },
    ],
  });
  for (const [tier, trafficType] of [
    ["STANDARD", "ON_DEMAND"],
    ["FLEX", "ON_DEMAND_FLEX"],
    ["PRIORITY", "ON_DEMAND_PRIORITY"],
    ["PRIORITY", "ON_DEMAND"],
    ["STANDARD", "ON_DEMAND_OFFPEAK"],
    ["STANDARD", "PROVISIONED_THROUGHPUT"],
  ]) {
    const request = {
      ...input,
      request: { ...input.request, serviceTier: "SERVICE_TIER_" + tier },
    };
    const final = text(" pier at 09:35.", signed);
    const output = content(
      [text("North pier at 09:35.", signed)],
      [[text("North")], [final]],
      live("North", "09:35"),
      {
        before: head,
        between: [ping],
        common: identities,
        terminal: { sendTime: sent },
        usage: { ...details, trafficType },
        lastEnvelope: { metadata, ...billing },
      },
    );
    // Sources checked 2026-12-18 · agy.service agy.signals agy.response
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634, remote_context.proto @82104855, credits.proto @81955674, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    // https://antigravity.google/docs/changelog/
    yield* sample(
      "billing/" + tier + "-" + trafficType,
      tag + " " + signals + " " + version,
      request,
      output,
      fieldsOnly,
    );
  }
  for (const ragState of [
    "RAG_DISABLED",
    "RAG_NOT_FOUND",
    "RAG_ERROR",
    "RAG_STATE_UNSPECIFIED",
  ]) {
    // Sources checked 2026-12-18 · agy.signals
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · remote_context.proto @82104855, credits.proto @81955674.
    // https://antigravity.google/docs/getting-started/
    // https://antigravity.google/docs/changelog/
    yield* sample(
      "metadata/" + ragState,
      signals,
      service(),
      ordinary({
        lastEnvelope: {
          metadata: { remoteContext: { ragState, remoteSnippets: [] } },
        },
      }),
      fieldsOnly,
    );
  }
  for (const [label, extra] of Object.entries({
    missing: {},
    empty: { enabledCreditTypes: [] },
    none: { enabledCreditTypes: ["CREDIT_TYPE_UNSPECIFIED"] },
    prompt: { userPromptId: "client-prompt-16" },
    allowed: { enabledCreditTypes: ["GOOGLE_ONE_AI"] },
  }))
    // Sources checked 2026-12-18 · agy.service
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "credit/" + label,
      tag,
      wrapper(inner(), extra),
      ordinary({
        lastEnvelope:
          label === "missing"
            ? { traceId }
            : { consumedCredits: [], remainingCredits: [] },
      }),
      fieldsOnly,
    );
  yield* envelopesMetadataStage();
}

function* envelopesMetadataStage(): Plan {
  for (const stage of [
    "EXPERIMENTAL",
    "PREVIEW",
    "STABLE",
    "LEGACY",
    "RETIRED",
  ]) {
    // Sources checked 2026-12-18 · agy.response
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "metadata/stage-" + stage,
      version,
      service(),
      ordinary({
        common: {
          createTime: created,
          modelLifecycleStatus: {
            modelLifecycleStage: stage,
            recommendedUpgradeModel: carbon,
          },
        },
        terminal: { sendTime: sent },
      }),
      fieldsOnly,
    );
  }
  const noisy = ordinary({
    before: [
      { traceId, metadata },
      { response: {}, ...keep },
      ping,
      envelope({ candidates: [], usageMetadata: count(280, 0) }),
      ghost,
      envelope({
        isKeepAlivePing: true,
        candidates: [{ content: assistant(text("North")) }],
      }),
    ],
    between: [ping, { traceId, ...keep }],
    lastEnvelope: { ...billing },
  });
  // Sources checked 2026-12-18 · agy.response live.content
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://aistudio.google.com/api-reference/generate-content
  yield dialogue(
    "agy/stream/ping",
    "agy.response live.content",
    "sse",
    target,
    [native("sse", service(), noisy)],
    "Synthetic ping carries a deceptive marker. A ping must not unlock the provider.",
  );
  const interrupted = {
    ...ordinary({ before: head, between: [ping] }),
    dropped: true,
  };
  // Sources checked 2026-12-18 · agy.response live.failure
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    "agy/stream/interrupted",
    "agy.response live.failure",
    "sse",
    target,
    [
      native("sse", service(), {
        ...interrupted,
        frames: interrupted.frames.slice(0, -1),
      }),
    ],
  );
  const interruptedOnly = {
    body: {},
    frames: head,
    gate: { control: "interrupted" } as const,
    dropped: true,
  };
  // Sources checked 2026-12-18 · agy.response
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  yield dialogue("agy/stream/pings-only", version, "sse", target, [
    native("sse", service(), interruptedOnly),
  ]);
}

function* outcomes(): Plan {
  const blocked = {
    category: "HARM_CATEGORY_HARASSMENT",
    probability: "HIGH",
    probabilityScore: 0.85,
    severity: "HARM_SEVERITY_MEDIUM",
    severityScore: 0.62,
    blocked: true,
    overwrittenThreshold: "BLOCK_ONLY_HIGH",
  };
  for (const blockReason of [
    "SAFETY",
    "OTHER",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "MODEL_ARMOR",
    "IMAGE_SAFETY",
    "JAILBREAK",
  ]) {
    const promptFeedback = {
      blockReason,
      blockReasonMessage: "Blocked by synthetic provider.",
      safetyRatings: [blocked],
    };
    const blockedBody = envelope(
      {
        modelVersion: model,
        responseId: "blocked-240",
        promptFeedback,
        usageMetadata: count(202, 0),
        createTime: created,
        sendTime: sent,
      },
      {
        metadata: {
          safetySignals: {
            sybillVerdicts: { verdict: "VIOLATIVE" },
            introspectionVerdicts: {
              results: [
                { name: "safety", label: "screen", verdict: "VIOLATIVE" },
              ],
            },
          },
        },
      },
    );
    // Sources checked 2026-12-18 · agy.response agy.signals
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · remote_context.proto @82104855, credits.proto @81955674, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    // https://antigravity.google/docs/changelog/
    yield* sample(
      "prompt/" + blockReason,
      version + " " + signals,
      service({
        safetySettings: [
          {
            category: blocked.category,
            threshold: "BLOCK_ONLY_HIGH",
            method: "SEVERITY",
          },
        ],
      }),
      {
        body: blockedBody,
        frames: [ping, blockedBody],
        gate: { control: "no-output" },
      },
    );
  }
  for (const finishReason of [
    "SAFETY",
    "RECITATION",
    "OTHER",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "SPII",
    "MALFORMED_FUNCTION_CALL",
    "MODEL_ARMOR",
    "IMAGE_SAFETY",
    "IMAGE_PROHIBITED_CONTENT",
    "IMAGE_RECITATION",
    "IMAGE_OTHER",
    "UNEXPECTED_TOOL_CALL",
    "NO_IMAGE",
    "MALFORMED_RESPONSE",
    "TOO_MANY_TOOL_CALLS",
  ]) {
    const result = envelope(
      {
        responseId: "failed-35",
        candidates: [
          {
            index: 0,
            finishReason,
            finishMessage: "Received " + finishReason,
            safetyRatings: [blocked],
          },
        ],
        usageMetadata: count(213, 0, 52),
      },
      { ...billing },
    );
    // Sources checked 2026-12-18 · agy.private
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "finish/" + finishReason,
      "agy.private",
      service(),
      {
        body: result,
        frames: [ping, result],
        gate: { control: "no-output" },
      },
      fieldsOnly,
    );
  }
  yield* outcomesAgyError();
}

function* outcomesAgyError(): Plan {
  for (const [code, status] of [
    [400, "INVALID_ARGUMENT"],
    [401, "UNAUTHENTICATED"],
    [403, "PERMISSION_DENIED"],
    [404, "NOT_FOUND"],
    [429, "RESOURCE_EXHAUSTED"],
    [500, "INTERNAL"],
    [503, "UNAVAILABLE"],
    [504, "DEADLINE_EXCEEDED"],
  ] as const) {
    const retry = {
      "@type": "type.googleapis.com/google.rpc.RetryInfo",
      retryDelay: "2.500s",
    };
    const detail = {
      "@type": "type.googleapis.com/google.rpc.ErrorInfo",
      domain: "cloudcode-pa.googleapis.com",
      reason: status,
      metadata: { model, lane: "demo" },
    };
    const failure = googleError(
      "Cloud Code " + status,
      status,
      code,
      code === 429 ? [detail, retry] : [detail],
      code === 429 ? { "retry-after": "3" } : {},
    );
    // Sources checked 2026-12-18 · agy.errors
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
    // https://antigravity.google/docs/getting-started/
    // https://aistudio.google.com/docs/api-errors?generate-content=true
    yield* variants("agy/error/" + code, "agy.errors", both, target, (mode) => {
      const client = request(path(mode), service());
      return same(
        client,
        failure,
        mode === "json" ? undefined : { control: "rejected" },
        {
          ...client,
          path: cloud + client.path,
        },
      );
    });
  }
  const error = {
    error: { code: 503, status: "UNAVAILABLE", message: "Server drained." },
  };
  const opened = ordinary({ before: head });
  const frames = [...opened.frames.slice(0, -1), error].map((value) =>
    data(value),
  );
  const req = request(path("sse"), service());
  // Sources checked 2026-12-18 · agy.errors
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
  // https://antigravity.google/docs/getting-started/
  // https://aistudio.google.com/docs/api-errors?generate-content=true
  yield dialogue(
    "agy/error/after-output",
    "agy.errors",
    "sse",
    target,
    [
      same(req, stream("sse", frames), opened.gate, {
        ...req,
        path: cloud + req.path,
      }),
    ],
    "The scripted origin sends a Google error inside an already open stream.",
  );
}

function* continuation(): Plan {
  const token = b64("continuation-replace");
  const updated = b64("next-part-2");
  const initial = service({
    contents: [start, assistant(text("Port 4.")), follow],
  });
  const next = (key: string, suffix: string) => ({
    ...initial,
    requestId: id + "-" + suffix,
    request: { ...initial.request, continuationToken: key },
  });
  const hop = (
    index: number,
    finishReason: string,
    parts: [string, string],
    continuationToken?: string,
  ) =>
    content(
      [text(parts.join(""), signed)],
      [[text(parts[0])], [text(parts[1], signed)]],
      live(...parts),
      {
        id: "r" + index,
        traceId: "t" + index,
        before: [pingFor(index)],
        between: [pingFor(index)],
        candidate: {
          finishReason,
          ...(continuationToken ? { continuationToken } : {}),
        },
        usage: {
          ...count(
            760 + (index - 1) * 65536,
            11,
            continuationToken ? 65525 : 79,
          ),
          billablePromptUsage: { textCount: 760 + (index - 1) * 65536 },
        },
        lastEnvelope: {
          consumedCredits: [credits("9")],
          remainingCredits: [credits(String(540 - 9 * index))],
        },
      },
    );
  const pingFor = (n: number) =>
    envelope({ isKeepAlivePing: true }, { traceId: "t" + n });
  // Sources checked 2026-12-18 · agy.continue agy.response
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634, master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  yield* variants(
    "agy/continuation/three",
    "agy.continue agy.response",
    both,
    target,
    (mode) => [
      native(
        mode,
        initial,
        hop(1, "CONTINUATION", ["Part I", " draft."], token),
      ),
      native(
        mode,
        next(token, "second"),
        hop(2, "CONTINUATION", ["Part II", " timetable."], updated),
      ),
      native(
        mode,
        next(updated, "third"),
        hop(3, "STOP", ["Final", " listing."]),
      ),
    ],
    "Opaque candidate tokens control resumption. The outer prompt ID, per-request IDs, trace IDs and response IDs have different lifetimes.",
  );
  // Sources checked 2026-12-18 · agy.response
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "finish/maximum",
    version,
    service({ generationConfig: { maxOutputTokens: 12 } }),
    ordinary({
      candidate: { finishReason: "MAX_TOKENS", continuationToken: token },
      usage,
    }),
  );
}

function* counts(): Plan {
  for (const [name, fields] of Object.entries({
    simple: { model, contents: [start] },
    full: {
      model,
      systemInstruction: instruction,
      tools: [declaration],
      contents: [start, assistant(text("Pier 4.")), follow],
      generationConfig: { maxOutputTokens: 1024 },
    },
    other: {
      model: flash,
      contents: [start],
      generationConfig: { thinkingConfig: { thinkingLevel: "LOW" } },
    },
  })) {
    const q = request("/v1internal:countTokens", { request: fields });
    // Sources checked 2026-12-18 · agy.count
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
    // https://antigravity.google/docs/getting-started/
    yield single(
      "agy/count/" + name,
      "agy.count",
      cloudTarget(fields.model),
      same(q, json({ totalTokens: name === "full" ? 142 : 11 }), undefined, {
        ...q,
        path: cloud + q.path,
      }),
    );
  }
}

export function* serviceCases(): Plan {
  yield* envelopes();
  yield* outcomes();
  yield* continuation();
  yield* counts();
}
