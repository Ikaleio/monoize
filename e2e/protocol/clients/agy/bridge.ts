import {
  type Request,
  type Target,
  both,
  data,
  json,
  live,
  request,
  signal,
  stream,
  type Mode,
  type Obj,
  type Reply,
} from "../../contract";
import { route, single, variants, type Plan } from "../../examples";
import { googleError } from "../../fixtures/errors";
import { b64 } from "../../fixtures/media";
import {
  assistant,
  count,
  flash as publicModel,
  start,
  text,
  visitor,
} from "../../gemini/common";
import { board } from "../../gemini/media";
import { identifier, optional } from "../../match";
import {
  cloud,
  cloudTarget,
  credits,
  declaration,
  envelope,
  hint,
  oldUA,
  path,
  project,
  session,
  wrapper,
} from "./common";

const tag = "agy.bridge";
const sku = "gemini-3.8-flash-low";
const token = b64("trusted-same-model-session");
const signature = { thoughtSignature: b64("new-answer-signature") };
const tools = [declaration];
const prior = {
  functionCall: { name: "departure", id: "first", args: { port: "North" } },
  thoughtSignature: token,
};
const returned = {
  functionResponse: {
    name: "departure",
    id: "first",
    response: { time: "09:35" },
  },
};
const inquiry = visitor(text("Which other trip?"), board);
const controls = {
  generationConfig: {
    maxOutputTokens: 2048,
    thinkingConfig: { thinkingLevel: "LOW", includeThoughts: true },
  },
};
const systemInstruction = { parts: [text("Use local times.")] };
const common = {
  ...controls,
  tools,
  systemInstruction,
  contents: [start, assistant(prior), visitor(returned), inquiry],
};
const usageMetadata = count(660, 24, 88);
const version = "gemini-3.8-flash-n";
const ids = { responseId: "same-model-42", modelVersion: version };
const present = {
  content: assistant(text("Return at 19:05.", signature)),
  index: 0,
  finishReason: "STOP",
};
const later = {
  content: assistant(text(" at 19:05.", signature)),
  index: 0,
  finishReason: "STOP",
};
const first = { content: assistant(text("Return")), index: 0 };
const complete = { ...ids, candidates: [present], usageMetadata };
const fragments = [
  { ...ids, candidates: [first] },
  { ...ids, candidates: [later], usageMetadata },
];
const textProof = live("Return", "19:05");
const next1 = {
  functionCall: { name: "departure", id: "second", args: { port: "East" } },
  thoughtSignature: b64("new-call-signature"),
};
const next2 = {
  functionCall: { name: "departure", id: "third", args: { port: "West" } },
};
const callBody = {
  ...ids,
  candidates: [
    { index: 0, content: assistant(next1, next2), finishReason: "STOP" },
  ],
  usageMetadata,
};
const callFrames = [
  { ...ids, candidates: [{ index: 0, content: assistant(next1) }] },
  {
    ...ids,
    candidates: [{ index: 0, content: assistant(next2), finishReason: "STOP" }],
    usageMetadata,
  },
];
const callProof = live(
  signal("East", "arguments"),
  signal("West", "arguments"),
);
const formats = {
  text: { full: complete, chunks: fragments, gate: textProof },
  calls: { full: callBody, chunks: callFrames, gate: callProof },
};
const modes = ["json", "sse"] as const;
const select = (mode: Mode, object: Obj, items: Obj[]): Reply =>
  mode === "json"
    ? json(object)
    : stream(
        "sse",
        items.map((packet) => data(packet)),
        { fragment: true },
      );
const served = (mode: Mode) =>
  request(
    "/v1beta/models/" +
      publicModel +
      (mode === "json" ? ":generateContent" : ":streamGenerateContent?alt=sse"),
    common,
    { auth: "x-goog-api-key" },
  );

/** The private and public service refer to one authorized model and signature domain in this profile. */
function* cloudClient(): Plan {
  for (const [kind, { full, chunks, gate }] of Object.entries(formats)) {
    // Sources checked 2026-12-18 · agy.bridge
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
    // https://antigravity.google/docs/getting-started/
    // https://aistudio.google.com/api-reference/generate-content
    // Synthetic mixed profile. The 1.5.20 user agent accompanies optional 1.5.32 descriptor fields.
    // https://antigravity.google/docs/changelog/
    yield* variants(
      "agy/bridge/to-public-" + kind,
      tag,
      modes,
      route("gemini", publicModel, { models: { [sku]: publicModel } }),
      (mode) => {
        const privateRequest = wrapper(
          {
            ...common,
            sessionId: session,
            labels: {
              trajectory_id: hint,
              used_claude: "false",
              request_id: "private-id",
            },
          },
          {
            model: sku,
            userPromptId: "cloud-only",
            enabledCreditTypes: ["GOOGLE_ONE_AI"],
          },
        );
        const down = request(path(mode), privateRequest, {
          headers: { "user-agent": oldUA() },
        });
        const up = served(mode);
        up.absentHeaders = ["authorization", "x-goog-user-project"];
        const wrapped = (response: Obj) => ({
          response,
          traceId: optional(identifier("trace")),
          metadata: optional({}),
        });
        return {
          client: down,
          upstream: up,
          offered: select(mode, full, chunks),
          expected: select(mode, wrapped(full), chunks.map(wrapped)),
          observation: mode === "sse" ? gate : undefined,
        };
      },
      "Shared signature domain. Strip Cloud Code project, tracking labels and billing controls on the public hop. Keep numeric usage.",
    );
  }
}

function* cloudProvider(): Plan {
  const { projectHeader, target, tracking, provider } =
    cloudProviderProjectHeaderSetupCases();
  for (const [kind, { full, chunks, gate }] of Object.entries(formats)) {
    // Sources checked 2026-12-18 · agy.bridge
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
    // https://antigravity.google/docs/getting-started/
    // https://aistudio.google.com/api-reference/generate-content
    yield* variants(
      "agy/bridge/from-public-" + kind,
      tag,
      modes,
      target,
      (mode) => {
        const privateFeed = [
          envelope({ isKeepAlivePing: true }),
          envelope(chunks[0]),
          envelope({ isKeepAlivePing: true }),
          envelope(chunks[1], tracking),
        ];
        return {
          client: served(mode),
          upstream: provider(mode),
          offered: select(mode, envelope(full, tracking), privateFeed),
          expected: select(mode, full, chunks),
          observation: mode === "sse" ? gate : undefined,
        };
      },
      "Shared model and signature domain. The project and prefix come from the test origin. This profile uses legacy decimal session IDs. Never expose the tracing or credit envelope.",
    );
  }
  for (const [trafficType, serviceTier] of [
    ["ON_DEMAND", "standard"],
    ["ON_DEMAND_PRIORITY", "priority"],
  ] as const) {
    // Sources checked 2026-12-18 · agy.separation
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* variants(
      "agy/bridge/delivery-" + serviceTier,
      "agy.separation",
      both,
      target,
      (mode) => {
        const { client, upstream, hidden } = cloudProviderClientSetup(
          provider,
          mode,
        );
        const meters = {
          ...usageMetadata,
          trafficType,
          billablePromptUsage: { textCount: 510, imageCount: 1 },
          billableCachedContentUsage: { textCount: 0 },
          cacheWriteTokensDetails: [
            { modality: "TEXT", tokenCount: 33, ttl: "300s" },
          ],
        };
        const publicUsage = { ...usageMetadata, serviceTier };
        return {
          client,
          upstream,
          offered: select(
            mode,
            envelope(
              { ...complete, ...hidden, usageMetadata: meters },
              tracking,
            ),
            [
              envelope({ ...fragments[0], ...hidden }),
              envelope({ isKeepAlivePing: true }),
              envelope(
                { ...fragments[1], ...hidden, usageMetadata: meters },
                tracking,
              ),
            ],
          ),
          expected: select(mode, { ...complete, usageMetadata: publicUsage }, [
            fragments[0],
            { ...fragments[1], usageMetadata: publicUsage },
          ]),
          observation: mode === "sse" ? textProof : undefined,
        };
      },
      "The selected provider accepts priority. Report the delivered tier. Keep private routing and billing data inside the private service.",
    );
  }
  yield* cloudFailure(target, provider);
  const publicRequest = request(
    "/v1beta/models/" + publicModel + ":countTokens",
    { generateContentRequest: { ...common, model: "models/" + publicModel } },
    { auth: "x-goog-api-key" },
  );
  const cloudRequest = request(
    cloud + "/v1internal:countTokens",
    { request: { ...common, model: sku } },
    { headers: projectHeader },
  );
  // Sources checked 2026-12-18 · agy.bridge agy.count
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
  // https://antigravity.google/docs/getting-started/
  // https://aistudio.google.com/api-reference/generate-content
  yield single("agy/bridge/count-to-cloud", tag + " agy.count", target, {
    client: publicRequest,
    upstream: cloudRequest,
    offered: json({ totalTokens: 273 }),
    expected: json({ totalTokens: 273 }),
  });
  yield* cloudProviderToPublic(publicRequest, cloudRequest);
}
function* cloudFailure(
  target: Target,
  provider: (mode: Mode) => Request,
): Plan {
  // Sources checked 2026-12-18 · agy.bridge
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
  // https://antigravity.google/docs/getting-started/
  // https://aistudio.google.com/api-reference/generate-content
  yield* variants("agy/bridge/error", tag, both, target, (mode) => {
    const error = googleError(
      "No model capacity.",
      "RESOURCE_EXHAUSTED",
      429,
      [
        {
          "@type": "type.googleapis.com/google.rpc.RetryInfo",
          retryDelay: "3s",
        },
      ],
      { "retry-after": "3" },
    );
    return {
      client: served(mode),
      upstream: provider(mode),
      offered: error,
      expected: error,
      observation: mode === "sse" ? { control: "rejected" } : undefined,
    };
  });
}

function cloudProviderClientSetup(
  provider: (mode: Mode) => Request,
  mode: "json" | "sse",
) {
  const client = {
    ...served(mode),
    body: { ...common, serviceTier: "priority" },
  };
  const incoming = provider(mode);
  const base = incoming.body as Obj;
  const upstream = {
    ...incoming,
    body: {
      ...base,
      request: {
        ...(base.request as Obj),
        serviceTier: "SERVICE_TIER_PRIORITY",
        sessionId: optional(identifier("private-session")),
      },
    },
  };
  const hidden = {
    internalDebugInfo: { routedModelName: "private-scheduler-17" },
    createTime: "2026-12-18T03:01:00.112Z",
    sendTime: "2026-12-18T03:01:01.551Z",
  };
  return { client, upstream, hidden };
}

function cloudProviderProjectHeaderSetupCases() {
  const { projectHeader, target, tracking } = cloudProviderProjectHeaderSetup();
  const provider = (mode: Mode) =>
    request(
      cloud + path(mode),
      {
        project,
        model: sku,
        userAgent: "antigravity",
        requestType: "agent",
        requestId: identifier("cloud-request", "^[A-Za-z0-9/_.:-]+$"),
        request: {
          ...common,
          sessionId: optional(identifier("session", "^-?[0-9]+$")),
        },
      },
      {
        auth: "bearer",
        headers: projectHeader,
        absentHeaders: ["x-goog-api-key"],
      },
    );
  return { projectHeader, target, tracking, provider };
}

function cloudProviderProjectHeaderSetup() {
  const projectHeader = { "x-goog-user-project": project };
  const target = {
    ...cloudTarget(sku),
    headers: projectHeader,
    models: { [publicModel]: sku },
  };
  const tracking = {
    remainingCredits: [credits("9812")],
    consumedCredits: [credits("8")],
    metadata: {
      remoteContext: {
        ragState: "RAG_FOUND",
        remoteSnippets: [
          {
            type: "SUMMARY",
            content: "Private metadata. Never output this.",
            filePath: "demo",
          },
        ],
      },
    },
  };
  return { projectHeader, target, tracking };
}

function* cloudProviderToPublic(
  publicRequest: Request,
  cloudRequest: Request,
): Plan {
  // Sources checked 2026-12-18 · agy.bridge agy.count
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · v1internal/prediction_service.proto @84414634.
  // https://antigravity.google/docs/getting-started/
  // https://aistudio.google.com/api-reference/generate-content
  yield single(
    "agy/bridge/count-to-public",
    tag + " agy.count",
    route("gemini", publicModel, { models: { [sku]: publicModel } }),
    {
      client: { ...cloudRequest, path: "/v1internal:countTokens", headers: {} },
      upstream: publicRequest,
      offered: json({
        totalTokens: 273,
        promptTokensDetails: [
          { modality: "TEXT", tokenCount: 43 },
          { modality: "IMAGE", tokenCount: 230 },
        ],
      }),
      expected: json({ totalTokens: 273 }),
    },
    "The internal CountTokensResponse has only totalTokens.",
  );
}

export function* cloudBridge(): Plan {
  yield* cloudClient();
  yield* cloudProvider();
}
