import { data, googleModes, live, signal, stream, type Obj } from "../contract";
import {
  type Plan,
  generationRequest,
  nativeGeneration,
  route,
  same,
  variants,
} from "../examples";
import { googleError } from "../fixtures/errors";
import { gemini, geminiAPI, generate } from "../fixtures/gemini";
import { b64 } from "../fixtures/media";
import {
  answer,
  assistant,
  body,
  carbon,
  config,
  count,
  flash,
  follow,
  hydrogen,
  instruction,
  invalid,
  legacy,
  lite,
  neon,
  onlyStreams,
  pieces,
  proof,
  question,
  sample,
  signed,
  simple,
  six,
  start,
  text,
  visitor,
} from "./common";

function* wire(): Plan {
  for (const version of ["v1", "v1beta"] as const)
    for (const auth of ["x-goog-api-key", "key"] as const) {
      const api = { ...geminiAPI, version, auth };
      const sample = generate(
        body({ store: false, systemInstruction: instruction }),
        pieces,
      );
      for (const explicit of [false, true]) {
        const name =
          "gemini/wire/" +
          version +
          "-" +
          auth +
          (explicit ? "-body" : "-path");
        // Sources checked 2026-12-18 · gem.wire
        // https://aistudio.google.com/api-reference/generate-content
        // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
        yield* variants(
          name,
          "gem.wire",
          googleModes,
          route("gemini", hydrogen),
          (mode) => {
            const pair = nativeGeneration(mode, api, sample);
            if (!explicit) return pair;
            const body = { ...sample.body, model: "models/" + hydrogen };
            return same(
              { ...pair.client, body },
              pair.offered,
              pair.observation,
            );
          },
        );
      }
    }
  const labels = {
    safety_identifier: "user_session_123",
    deployment: "route_1",
    team: "港口",
    ["k".repeat(63)]: "v".repeat(63),
  };
  for (const store of [false, true])
    // Sources checked 2026-12-18 · gem.wire
    // https://aistudio.google.com/api-reference/generate-content
    // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
    yield* simple("wire/store-" + store, "gem.wire", body({ store, labels }));
  for (const [tag, labels] of Object.entries({
    key: { ["k".repeat(64)]: "v" },
    value: { id: "v".repeat(64) },
    number: { "1a": "test" },
    wrong: { badKey: "UPPER" },
  }))
    // Sources checked 2026-12-18 · gem.wire
    // https://aistudio.google.com/api-reference/generate-content
    // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
    yield* invalid(
      "wire/labels-" + tag,
      "gem.wire",
      body({ labels }),
      "Invalid request labels.",
    );
  for (const [old, current] of [
    ["gemini-2.5-pro", flash],
    ["gemini-2.5-flash", lite],
    ["gemini-4-argon", carbon],
  ]) {
    // Sources checked 2026-12-18 · gem.reroute
    // https://aistudio.google.com/docs/deprecations
    yield* simple(
      "wire/route-" + old,
      "gem.reroute",
      body({}, old),
      { model: current, common: { modelStatus: { modelStage: "STABLE" } } },
      "The provider redirects this existing project's retired alias. Preserve the originally requested path and returned modelVersion.",
    );
  }
  const prior = assistant(
    text("North."),
    text(" Pier 4.", {
      ...signed,
      partMetadata: { origin: "first", offset: 0 },
    }),
  );
  const history = [start, prior, follow];
  // Sources checked 2026-12-18 · gem.roles
  // https://aistudio.google.com/api-reference/generate-content
  yield* simple(
    "history/turns",
    "gem.roles",
    body({ systemInstruction: instruction, contents: history }),
  );
  yield* wireNoRole();
  const encoded = {
    inlineData: { mimeType: "text/plain", data: b64("Harbor 🚆") },
  };
  for (const [tag, data] of Object.entries({
    standard: encoded.inlineData.data,
    urlSafe: Buffer.from("Harbor 🚆").toString("base64url"),
  })) {
    // Sources checked 2026-12-18 · gem.proto
    // https://protobuf.dev/programming-guides/json/
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "proto/bytes-" + tag,
      "gem.proto",
      body({}, hydrogen, [
        { inlineData: { ...encoded.inlineData, data } },
        text("Which word?"),
      ]),
    );
  }
}

function* wireNoRole(): Plan {
  const parts = [
    text("A", {
      partMetadata: {
        label: "first",
        snake_key: { someValue: [null, "", false] },
      },
    }),
    text("  B\r\n"),
    text("船站🛟"),
    text(" End."),
  ];
  const query = body({
    systemInstruction: {
      role: "user",
      parts: [text("Use the chart."), text("Answer briefly.")],
    },
    contents: [{ parts }],
  });
  const out = [
    text("Blue", { partMetadata: { order: 1 } }),
    text(" boat", { partMetadata: { order: 2 }, ...signed }),
  ];
  // Sources checked 2026-12-18 · gem.roles gem.proto
  // https://aistudio.google.com/api-reference/generate-content
  // https://protobuf.dev/programming-guides/json/
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* sample(
    "history/no-role",
    "gem.roles gem.proto",
    gemini(query, out, [[out[0]], [out[1]]], live("Blue", "boat")),
  );
  const priorCall = {
    name: "schedule",
    args: {
      port_id: 2,
      keepCase: "yes",
      Mixed_key: null,
      values: [true, false, 0],
    },
  };
  const schema = {
    type: "OBJECT",
    properties: { port_id: { type: "INTEGER" }, keepCase: { type: "STRING" } },
  };
  const proto = {
    model: legacy,
    system_instruction: instruction,
    service_tier: "standard",
    generation_config: {
      temperature: 0,
      max_output_tokens: 128,
      response_logprobs: false,
      thinking_config: { include_thoughts: false, thinking_budget: 0 },
    },
    tools: [
      { function_declarations: [{ name: "schedule", parameters: schema }] },
    ],
    tool_config: { function_calling_config: { mode: "AUTO" } },
    contents: [
      start,
      assistant({ function_call: priorCall, thought_signature: b64("opaque") }),
      visitor({
        function_response: {
          name: priorCall.name,
          response: { result_id: 2, SomeKey: "north" },
        },
      }),
    ],
  };
  // Sources checked 2026-12-18 · gem.proto
  // https://protobuf.dev/programming-guides/json/
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* simple("proto/snake-case", "gem.proto", proto, {
    replyHeaders: { "x-gemini-service-tier": "standard" },
    usage: count(126, 9, 0, 0, { serviceTier: "standard" }),
  });
  // Sources checked 2026-12-18 · gem.proto
  // https://protobuf.dev/programming-guides/json/
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* simple(
    "proto/explicit-empty",
    "gem.proto",
    body(
      {
        labels: {},
        tools: [],
        store: false,
        safetySettings: [],
        generationConfig: { responseLogprobs: false, seed: 0 },
      },
      legacy,
    ),
  );
}

function* sampling(): Plan {
  const tag = "gem.sampling";
  const stopSequences = ["<END>", "\n\n", "<<<", "停止", "⛴️"];
  const settings = {
    stopSequences,
    seed: 0,
    maxOutputTokens: 512,
    candidateCount: 1,
    topP: 0.9,
    topK: 20,
    temperature: 0,
    presencePenalty: 0.2,
    frequencyPenalty: -0.125,
    responseModalities: ["TEXT"],
    enableEnhancedCivicAnswers: false,
  };
  // Sources checked 2026-12-18 · gem.sampling
  // https://aistudio.google.com/api-reference/generate-content
  yield* simple("sampling/all", tag, config(settings, legacy));
  // Sources checked 2026-12-18 · gem.sampling
  // https://aistudio.google.com/api-reference/generate-content
  yield* simple(
    "sampling/civic",
    tag,
    config({ enableEnhancedCivicAnswers: true }, legacy),
    {},
    "The provider profile enables the optional civic control.",
  );
  for (const seed of [-2147483648, 0, 2147483647]) {
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* simple(
      "sampling/seed-" + seed,
      tag,
      config(
        { seed, temperature: 1, presencePenalty: 0, frequencyPenalty: 0 },
        legacy,
      ),
    );
  }
  for (const model of [
    six,
    lite,
    "gemini-3.7-flash",
    flash,
    carbon,
    neon,
    hydrogen,
  ]) {
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* simple(
      "sampling/legacy-controls-" + model,
      tag,
      config({ temperature: 0.7, topP: 0.9, topK: 20 }, model),
      { model: model === "gemini-3.7-flash" ? flash : model },
      "The origin can ignore in-range settings. Their presence on the wire still matters.",
    );
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* invalid(
      "sampling/multiple-" + model,
      tag,
      config({ candidateCount: 2 }, model),
      "Only one candidate is supported on this model.",
    );
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* invalid(
      "sampling/range-" + model,
      tag,
      config({ temperature: 2.5 }, model),
      "Temperature is out of range.",
    );
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* invalid(
      "sampling/prefill-" + model,
      tag,
      body({ contents: [start, assistant(text("Next at"))] }, model),
      "The last content must not prefill a model response.",
    );
  }
  const prefill = [start, assistant(text("Next at"))];
  // Sources checked 2026-12-18 · gem.sampling
  // https://aistudio.google.com/api-reference/generate-content
  yield* invalid(
    "sampling/trailing-empty",
    tag,
    body({ contents: [...prefill, visitor(text(""))] }, six),
    "The last nonempty content prefills a response.",
  );
  // Sources checked 2026-12-18 · gem.sampling
  // https://aistudio.google.com/api-reference/generate-content
  yield* simple(
    "sampling/followup",
    tag,
    body({ contents: [...prefill, follow] }, six),
  );
  for (const [key, value] of Object.entries({
    topP: { topP: 1.1 },
    topK: { topK: -1 },
    stops: { stopSequences: [...stopSequences, "and"] },
    logprobs: { logprobs: 3, responseLogprobs: false },
    small: { logprobs: -1, responseLogprobs: true },
    large: { logprobs: 21, responseLogprobs: true },
  }))
    // Sources checked 2026-12-18 · gem.sampling
    // https://aistudio.google.com/api-reference/generate-content
    yield* invalid(
      "sampling/bad-" + key,
      tag,
      config(value, legacy),
      "Invalid generation controls.",
    );
}

function* candidates(): Plan {
  const a = { token: "North", tokenId: 910, logProbability: -1 };
  const b = { token: "South", tokenId: 42, logProbability: -1.5 };
  const c = { token: "Pier", tokenId: 1, logProbability: -2.75 };
  const d = { token: " four", tokenId: 4, logProbability: -0.25 };
  const score = (
    chosenCandidates: Obj[],
    alternatives: Obj[][],
    logProbabilitySum: number,
  ) => ({
    chosenCandidates,
    topCandidates: alternatives.map((candidates) => ({ candidates })),
    logProbabilitySum,
  });
  for (const logprobs of [0, 2, 20]) {
    const tail = (positions: number) =>
      Array.from({ length: positions }, (_, i) => ({
        token: "term" + i,
        tokenId: 301 + i,
        logProbability: -6 - i / 10,
      }));
    const chosen =
      logprobs === 0
        ? [[], []]
        : [
            [a, b, ...tail(logprobs - 2)],
            [d, ...tail(logprobs - 1)],
          ];
    const first = {
      index: 0,
      content: assistant(text("Pier")),
      logprobsResult: score([c], [chosen[0]], -2.75),
    };
    const last = {
      index: 0,
      content: assistant(text(" four")),
      logprobsResult: score([d], [chosen[1]], -0.25),
      finishReason: "STOP",
      tokenCount: 2,
      avgLogprobs: -1.5,
    };
    const whole = {
      ...last,
      content: assistant(text("Pier four")),
      logprobsResult: score([c, d], chosen, -3),
    };
    const q = config({ responseLogprobs: true, logprobs }, legacy);
    const wire = generate(q, ["Pier", " four"]);
    const shared = { responseId: "logprobs_1", modelVersion: legacy };
    const usageMetadata = count(12, 2);
    // Sources checked 2026-12-18 · gem.candidates
    // https://aistudio.google.com/api-reference/generate-content
    yield* sample("logprobs/" + logprobs, "gem.candidates", {
      ...wire,
      result: { ...shared, candidates: [whole], usageMetadata },
      events: [
        { ...shared, candidates: [first] },
        { ...shared, candidates: [last], usageMetadata },
      ],
    });
  }
  yield* candidatesParallel();
}

function* candidatesParallel(): Plan {
  const query = config({ candidateCount: 2, maxOutputTokens: 2 }, legacy);
  const envelope = { responseId: "multiCandidates", modelVersion: legacy };
  const first = { index: 0, finishReason: "STOP", tokenCount: 2 };
  const second = {
    index: 1,
    finishReason: "MAX_TOKENS",
    tokenCount: 2,
    finishMessage: "Limit reached.",
  };
  const usageMetadata = count(29, 4);
  // Sources checked 2026-12-18 · gem.candidates gem.sampling
  // https://aistudio.google.com/api-reference/generate-content
  yield* sample(
    "candidates/parallel",
    "gem.candidates gem.sampling",
    {
      body: query,
      gate: live(signal("Second", "text", 1), signal("First", "text", 0)),
      result: {
        ...envelope,
        candidates: [
          { ...first, content: assistant(text("First pier")) },
          { ...second, content: assistant(text("Second route")) },
        ],
        usageMetadata,
      },
      events: [
        {
          ...envelope,
          candidates: [{ index: 1, content: assistant(text("Second")) }],
        },
        {
          ...envelope,
          candidates: [{ index: 0, content: assistant(text("First")) }],
        },
        {
          ...envelope,
          candidates: [
            { ...second, content: assistant(text(" route")) },
            { ...first, content: assistant(text(" pier")) },
          ],
          usageMetadata,
        },
      ],
    },
    geminiAPI,
    "The fixture provider returns candidates in a different order. Token counts are synthetic.",
  );
  const denied = { index: 1, finishReason: "SAFETY", safetyRatings: blocked };
  for (const [label, sibling] of Object.entries({
    filtered: denied,
    finished: {
      index: 1,
      content: assistant(text("South")),
      finishReason: "STOP",
      tokenCount: 1,
    },
  })) {
    const usageMetadata = count(29, label === "filtered" ? 2 : 3);
    // Sources checked 2026-12-18 · gem.candidates gem.safety
    // https://aistudio.google.com/api-reference/generate-content
    // https://aistudio.google.com/docs/safety-settings?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* sample("candidates/early-" + label, "gem.candidates gem.safety", {
      body: query,
      gate: live(signal("North", "text", 0), signal("pier", "text", 0)),
      result: {
        ...envelope,
        candidates: [
          { ...first, content: assistant(text("North pier")) },
          sibling,
        ],
        usageMetadata,
      },
      events: [
        {
          ...envelope,
          candidates: [
            sibling,
            { index: 0, content: assistant(text("North")) },
          ],
        },
        {
          ...envelope,
          candidates: [{ ...first, content: assistant(text(" pier")) }],
          usageMetadata,
        },
      ],
    });
  }
  const empty = {
    ...envelope,
    promptFeedback: { blockReason: "SAFETY", safetyRatings: blocked },
    candidates: [],
    usageMetadata: count(29, 0),
  };
  // Sources checked 2026-12-18 · gem.candidates
  // https://aistudio.google.com/api-reference/generate-content
  yield* sample("candidates/none", "gem.candidates", {
    body: query,
    result: empty,
    events: [empty],
    gate: { control: "no-output" },
  });
}

const categories = [
  "HARASSMENT",
  "HATE_SPEECH",
  "SEXUALLY_EXPLICIT",
  "DANGEROUS_CONTENT",
].map((s) => "HARM_CATEGORY_" + s);
const rating = (category: string, probability: string, blocked = false) => ({
  category,
  probability,
  blocked,
});
const scores = categories.map((category, index) =>
  rating(category, ["LOW", "NEGLIGIBLE", "MEDIUM", "HIGH"][index]),
);
const blocked = [rating(categories[0], "HIGH", true), ...scores.slice(1, 3)];

function* safety(): Plan {
  const cap = "gem.safety";
  for (const threshold of [
    "BLOCK_LOW_AND_ABOVE",
    "BLOCK_MEDIUM_AND_ABOVE",
    "BLOCK_ONLY_HIGH",
    "BLOCK_NONE",
    "OFF",
  ]) {
    const safetySettings = categories.map((category) => ({
      category,
      threshold,
    }));
    const safetyRatings =
      threshold === "BLOCK_NONE"
        ? scores
        : categories.map((c) => rating(c, "NEGLIGIBLE"));
    // Sources checked 2026-12-18 · gem.safety
    // https://aistudio.google.com/docs/safety-settings?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple("safety/" + threshold, cap, body({ safetySettings }), {
      candidate: { safetyRatings },
      common: { promptFeedback: { safetyRatings } },
    });
  }
  for (const version of ["v1", "v1beta"] as const)
    for (const category of ["JAILBREAK", "CIVIC_INTEGRITY"]) {
      // Sources checked 2026-12-18 · gem.safety
      // https://aistudio.google.com/docs/safety-settings?generate-content=true
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield* simple(
        "safety/setting-" + version + "-" + category,
        cap,
        body({
          safetySettings: [
            {
              category: "HARM_CATEGORY_" + category,
              threshold: "BLOCK_MEDIUM_AND_ABOVE",
            },
          ],
        }),
        {},
        "Discovery profile only. The civic category is deprecated.",
        { ...geminiAPI, version },
      );
    }
  // Sources checked 2026-12-18 · gem.safety
  // https://aistudio.google.com/docs/safety-settings?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* invalid(
    "safety/repeated",
    cap,
    body({
      safetySettings: [
        { category: categories[0], threshold: "BLOCK_ONLY_HIGH" },
        { category: categories[0], threshold: "BLOCK_LOW_AND_ABOVE" },
      ],
    }),
    "Use each category only once.",
  );
  for (const blockReason of [
    "SAFETY",
    "OTHER",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "IMAGE_SAFETY",
  ]) {
    const result = {
      promptFeedback: { blockReason, safetyRatings: blocked },
      responseId: "refused",
      modelVersion: hydrogen,
      usageMetadata: count(27, 0),
    };
    // Sources checked 2026-12-18 · gem.safety
    // https://aistudio.google.com/docs/safety-settings?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* sample("safety/prompt-" + blockReason, cap, {
      body: body(),
      result,
      events: [result],
      gate: { control: "no-output" },
    });
  }
  for (const category of [
    "DEROGATORY",
    "TOXICITY",
    "VIOLENCE",
    "SEXUAL",
    "MEDICAL",
    "DANGEROUS",
    "CIVIC_INTEGRITY",
    "JAILBREAK",
    "UNSPECIFIED",
  ]) {
    const safetyRatings = [
      rating("HARM_CATEGORY_" + category, "HARM_PROBABILITY_UNSPECIFIED"),
    ];
    // Sources checked 2026-12-18 · gem.safety
    // https://aistudio.google.com/docs/safety-settings?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "safety/enum-" + category,
      cap,
      body(),
      { candidate: { safetyRatings } },
      "Enum compatibility only. This shape does not assert support for a configurable request threshold.",
    );
  }
  yield* safetyFinish();
}

function* safetyFinish(): Plan {
  const terminal = [
    "MAX_TOKENS",
    "SAFETY",
    "RECITATION",
    "LANGUAGE",
    "OTHER",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "SPII",
    "MALFORMED_FUNCTION_CALL",
    "IMAGE_SAFETY",
    "IMAGE_PROHIBITED_CONTENT",
    "IMAGE_OTHER",
    "NO_IMAGE",
    "IMAGE_RECITATION",
    "UNEXPECTED_TOOL_CALL",
    "TOO_MANY_TOOL_CALLS",
    "MISSING_THOUGHT_SIGNATURE",
    "MALFORMED_RESPONSE",
    "ESCALATION",
    "PUP_LIMITED_DISABLED",
    "UNKNOWN_VENDOR_FINISH",
  ];
  for (const finishReason of terminal) {
    const model = finishReason.includes("IMAGE")
      ? "gemini-nano-banana-3"
      : hydrogen;
    const candidate = {
      index: 0,
      finishReason,
      finishMessage: "Provider stopped: " + finishReason,
      ...(finishReason === "SAFETY" ? { safetyRatings: blocked } : {}),
    };
    const result = {
      modelVersion: model,
      responseId: "stopped",
      candidates: [candidate],
      usageMetadata: count(18, 0, 22),
    };
    // Sources checked 2026-12-18 · gem.finish
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* sample(
      "finish/" + finishReason,
      "gem.finish",
      {
        body: body({}, model),
        events: [result],
        result,
        gate: { control: "no-output" },
      },
      geminiAPI,
      "Provider-supplied stop. The probe assumes no releasable output for this result.",
    );
  }
  // Sources checked 2026-12-18 · gem.finish
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* simple("finish/ordinary", "gem.finish", body(), {
    candidate: { finishMessage: "Normal completion." },
  });
  const partial = generate(body(), pieces);
  const early = {
    responseId: "geminiWire4D8",
    modelVersion: hydrogen,
    candidates: [
      {
        finishReason: "FINISH_REASON_UNSPECIFIED",
        content: assistant(text("North")),
        index: 0,
      },
    ],
  };
  const stop = {
    responseId: "geminiWire4D8",
    modelVersion: hydrogen,
    candidates: [{ index: 0, safetyRatings: blocked, finishReason: "SAFETY" }],
    usageMetadata: count(35, 2),
  };
  // Sources checked 2026-12-18 · gem.safety gem.finish
  // https://aistudio.google.com/docs/safety-settings?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* onlyStreams(
    "safety/after-progress",
    "gem.safety gem.finish",
    {
      ...partial,
      events: [
        early,
        {
          ...early,
          candidates: [{ content: assistant(text(" pier")), index: 0 }],
        },
        stop,
      ],
      gate: live("North", "pier"),
    },
    "Only the already released text is present. The blocked candidate contains no additional text.",
  );
}

function* usage(): Plan {
  const services = [
    ["standard", "standard"],
    ["priority", "priority"],
    ["priority", "standard"],
    ["flex", "flex"],
  ];
  for (const [serviceTier, actual] of services) {
    // Sources checked 2026-12-18 · gem.usage gem.tier
    // https://aistudio.google.com/api-reference/generate-content
    // https://aistudio.google.com/docs/priority-inference?generate-content=true
    yield* simple(
      "usage/" + serviceTier + "-" + actual,
      "gem.usage gem.tier",
      body({ serviceTier }),
      {
        usage: count(230, 12, 46, 0, { serviceTier: actual }),
        replyHeaders: { "x-gemini-service-tier": actual },
      },
    );
  }
  // Sources checked 2026-12-18 · gem.tier
  // https://aistudio.google.com/docs/priority-inference?generate-content=true
  yield* simple(
    "usage/priority-header-only",
    "gem.tier",
    body({ serviceTier: "priority" }),
    {
      replyHeaders: { "x-gemini-service-tier": "standard" },
    },
  );
  // Sources checked 2026-12-18 · gem.tier
  // https://aistudio.google.com/docs/priority-inference?generate-content=true
  yield* simple(
    "usage/priority-count-only",
    "gem.tier",
    body({ serviceTier: "priority" }),
    {
      usage: count(29, 9, 0, 0, { serviceTier: "standard" }),
    },
  );
  // Sources checked 2026-12-18 · gem.tier
  // https://aistudio.google.com/docs/priority-inference?generate-content=true
  yield* invalid(
    "usage/unsupported",
    "gem.tier",
    body({ serviceTier: "priority" }, legacy),
    "Priority unavailable on this model.",
  );
  for (const code of [429, 503]) {
    const status = code === 429 ? "RESOURCE_EXHAUSTED" : "UNAVAILABLE";
    // Sources checked 2026-12-18 · gem.tier
    // https://aistudio.google.com/docs/priority-inference?generate-content=true
    yield* variants(
      "gemini/tier/flex-" + code,
      "gem.tier",
      googleModes,
      route("gemini", hydrogen),
      (mode) =>
        same(
          generationRequest(mode, geminiAPI, {
            body: body({ serviceTier: "flex" }),
          }),
          googleError("No Flex capacity.", status, code, [], {
            "retry-after": "3",
          }),
          mode === "json" ? undefined : { control: "rejected" },
        ),
    );
  }
  for (const modelStage of [
    "MODEL_STAGE_UNSPECIFIED",
    "UNSTABLE_EXPERIMENTAL",
    "EXPERIMENTAL",
    "PREVIEW",
    "STABLE",
    "LEGACY",
    "DEPRECATED",
    "RETIRED",
  ]) {
    const modelStatus = {
      modelStage,
      message: "Catalog notice " + modelStage,
      retirementTime: "2027-01-31T23:59:59.123Z",
    };
    // Sources checked 2026-12-18 · gem.usage
    // https://aistudio.google.com/api-reference/generate-content
    yield* simple(
      "usage/status-" + modelStage,
      "gem.usage",
      body(),
      { common: { modelStatus } },
      "Provider metadata retention only. This is not a retirement prediction.",
    );
  }
  yield* usageBreakdown();
}

function* usageBreakdown(): Plan {
  const token = (modality: string, tokenCount: number) => ({
    modality,
    tokenCount,
  });
  const numbers = count(6180, 14, 71, 34, {
    promptTokensDetails: [
      token("TEXT", 4870),
      token("IMAGE", 1030),
      token("AUDIO", 70),
      token("VIDEO", 200),
      token("DOCUMENT", 10),
    ],
    cachedContentTokenCount: 4096,
    cacheTokensDetails: [token("TEXT", 4096)],
    candidatesTokensDetails: [token("TEXT", 14)],
    toolUsePromptTokensDetails: [token("TEXT", 34)],
    serviceTier: "standard",
  });
  const q = body({
    tools: [{ googleSearch: {} }],
    contents: [
      visitor(
        text("sample chapter ".repeat(1700)),
        {
          fileData: {
            mimeType: "image/jpeg",
            fileUri: "https://example.invalid/pier.jpg",
          },
        },
        {
          fileData: {
            mimeType: "audio/wav",
            fileUri: "https://example.invalid/a.wav",
          },
        },
        {
          fileData: {
            mimeType: "video/mp4",
            fileUri: "https://example.invalid/b.mp4",
          },
        },
        {
          fileData: {
            mimeType: "application/pdf",
            fileUri: "https://example.invalid/c.pdf",
          },
        },
        text(question),
      ),
    ],
  });
  // Sources checked 2026-12-18 · gem.usage
  // https://aistudio.google.com/api-reference/generate-content
  yield* simple("usage/breakdown", "gem.usage", q, { usage: numbers });
  const wire = answer(q, { usage: numbers }, ["First", " line", " next"]);
  // Sources checked 2026-12-18 · gem.usage
  // https://aistudio.google.com/api-reference/generate-content
  yield* onlyStreams("usage/cumulative", "gem.usage", {
    ...wire,
    events: wire.events.map((e, i) =>
      i === 2 ? e : { ...e, usageMetadata: count(6180, i + 1, 71, 34) },
    ),
  });
}

function* caching(): Plan {
  const cachedContent = "cachedContents/route16";
  const usage = count(4381, 18, 29, 0, {
    cachedContentTokenCount: 4096,
    cacheTokensDetails: [{ modality: "TEXT", tokenCount: 4096 }],
  });
  const cacheControl = { mode: "OFF" };
  for (const model of [legacy, flash])
    for (const off of [false, true]) {
      // Sources checked 2026-12-18 · gem.cache
      // https://aistudio.google.com/docs/caching?generate-content=true
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield* simple(
        "cache/explicit-" + model + "-" + off,
        "gem.cache",
        body(
          {
            cachedContent,
            ...(off ? { cacheControl } : {}),
          },
          model,
        ),
        { usage },
      );
    }
  for (const model of [neon, carbon, hydrogen]) {
    // Sources checked 2026-12-18 · gem.cache
    // https://aistudio.google.com/docs/caching?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* invalid(
      "cache/implicit-only-" + model,
      "gem.cache",
      body({ cachedContent }, model),
      "Use implicit caching with this model.",
    );
    // Sources checked 2026-12-18 · gem.cache
    // https://aistudio.google.com/docs/caching?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "cache/existing-hit-" + model,
      "gem.cache",
      body(
        {
          cacheControl,
          systemInstruction: {
            parts: [text("Archive route 4. ".repeat(1300))],
          },
        },
        model,
      ),
      {
        usage: count(6180, 18, 29, 0, {
          cachedContentTokenCount: 4096,
          cacheTokensDetails: [{ modality: "TEXT", tokenCount: 4096 }],
        }),
      },
      "OFF is a write policy. A prior read hit can still be present. This fixture does not assert future billing.",
    );
  }
  for (const [id, cacheControl] of Object.entries({
    missing: {},
    unset: { mode: "MODE_UNSPECIFIED" },
  }))
    // Sources checked 2026-12-18 · gem.cache
    // https://aistudio.google.com/docs/caching?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* invalid(
      "cache/" + id,
      "gem.cache",
      body({ cacheControl }),
      "Choose a supported cache mode.",
    );
  // Sources checked 2026-12-18 · gem.cache
  // https://aistudio.google.com/docs/caching?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* invalid(
    "cache/conflict",
    "gem.cache",
    body({ cachedContent, cacheControl: { mode: "MODE_UNSPECIFIED" } }, flash),
    "Named caches only permit OFF as an explicit cache control.",
  );
}

function* failures(): Plan {
  for (const [code, status, reason] of [
    [400, "INVALID_ARGUMENT", "INVALID_FIELD"],
    [400, "FAILED_PRECONDITION", "PROJECT_BILLING_DISABLED"],
    [402, "RESOURCE_EXHAUSTED", "PREPAY_EXHAUSTED"],
    [403, "PERMISSION_DENIED", "PROJECT_RESTRICTED"],
    [404, "NOT_FOUND", "FILE_NOT_FOUND"],
    [409, "ABORTED", "RESOURCE_CONFLICT"],
    [429, "RESOURCE_EXHAUSTED", "RATE_LIMIT_EXCEEDED"],
    [499, "CANCELLED", "CLIENT_CANCELLED"],
    [500, "INTERNAL", "INTERNAL_ERROR"],
    [503, "UNAVAILABLE", "CAPACITY"],
    [504, "DEADLINE_EXCEEDED", "TIMEOUT"],
  ] as const) {
    const details: Obj[] = [
      {
        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
        reason,
        domain: "googleapis.com",
        metadata: {
          service: "generativelanguage.googleapis.com",
          key: "keep_case",
        },
      },
      {
        "@type": "type.googleapis.com/google.rpc.LocalizedMessage",
        locale: "zh-CN",
        message: "请求未完成。",
      },
    ];
    if (code === 429)
      details.push(
        {
          "@type": "type.googleapis.com/google.rpc.QuotaFailure",
          violations: [
            {
              quotaMetric:
                "generativelanguage.googleapis.com/generate_content_requests",
              quotaId: "RequestsPerMinutePerProject",
              quotaDimensions: { location: "global", model: hydrogen },
              quotaValue: "120",
            },
          ],
        },
        {
          "@type": "type.googleapis.com/google.rpc.RetryInfo",
          retryDelay: "1.250s",
        },
      );
    if (status === "INVALID_ARGUMENT")
      details.push({
        "@type": "type.googleapis.com/google.rpc.BadRequest",
        fieldViolations: [
          { field: "generation_config.top_k", description: "Bad value." },
        ],
      });
    const q = status === "INVALID_ARGUMENT" ? config({ topK: -1 }) : body();
    // Sources checked 2026-12-18 · gem.errors
    // https://aistudio.google.com/docs/api-errors?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* variants(
      "gemini/error/" + status + "-" + code,
      "gem.errors",
      googleModes,
      route("gemini", hydrogen),
      (mode) =>
        same(
          generationRequest(mode, geminiAPI, { body: q }),
          googleError("Synthetic provider error.", status, code, details),
          mode === "json" ? undefined : { control: "rejected" },
        ),
      "Reason values identify synthetic provider diagnostics. The HTTP and RPC status pair follows the error reference.",
    );
  }
}

function* framing(): Plan {
  const head = { text: "", thoughtSignature: b64("North") };
  const wire = generate(body(), pieces, { fragment: true });
  const events = [
    {
      responseId: "geminiWire4D8",
      candidates: [],
      modelVersion: hydrogen,
      usageMetadata: count(29, 0),
    },
    { candidates: [{ index: 0, content: assistant(head) }] },
    {
      candidates: [
        {
          index: 0,
          content: assistant(
            text('North ["{,}\\"船}], within a value'),
            text("\r\n"),
          ),
        },
      ],
    },
    { candidates: [{ index: 0, content: assistant(text("09:35")) }] },
    {
      candidates: [
        {
          index: 0,
          content: assistant(text("", signed)),
          finishReason: "STOP",
        },
      ],
      usageMetadata: count(29, 16),
    },
  ];
  // Sources checked 2026-12-18 · gem.stream live.content live.batching
  // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://aistudio.google.com/api-reference/generate-content
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield* onlyStreams(
    "framing/escaped",
    "gem.stream live.content live.batching",
    { ...wire, gate: proof, events },
  );
  for (const mode of ["sse", "array"] as const) {
    const frames = events.slice(0, -1).map((e) => data(e));
    const failed = stream(mode, frames, { disconnect: true, fragment: true });
    // Sources checked 2026-12-18 · gem.stream live.failure
    // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
    // https://developers.openai.com/api/docs/guides/error-codes
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    yield* variants(
      "gemini/framing/dropped",
      "gem.stream live.failure",
      [mode],
      route("gemini", hydrogen),
      () => same(generationRequest(mode, geminiAPI, wire), failed, proof),
    );
  }
}

export function* generation(): Plan {
  yield* wire();
  yield* sampling();
  yield* candidates();
  yield* safety();
  yield* usage();
  yield* caching();
  yield* failures();
  yield* framing();
}
