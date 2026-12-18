import { json, request, type Headers, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import { png, pngURI } from "../fixtures/media";
import { lunaPath } from "./luna";

const luna = "openai/gpt-6-luna-decisions";
const jev = "typesafe-ai/jev";
const fallback = "openai/gpt-6-astra";
const legacy = "/v1/evaluate";
const system = "/typesafe/v1/systemone";
const decisions = "dec.vercel.luna";
const options = "dec.vercel.inputs";
const rules = "dec.vercel.conditions";
const metadata = "dec.vercel.attempts";
const typesafe = "dec.vercel.system";
const evidence = "My ferry was cancelled. Please issue a refund.";
const predicate = {
  type: "predicate",
  name: "refund",
  instructions: "Does the passenger request a refund?",
};
const intent = {
  type: "choice",
  name: "intent",
  instructions: "Select a department.",
  choices: [{ value: "billing", description: "Refunds" }, { value: "travel" }],
};
const level = {
  type: "score",
  name: "priority",
  instructions: "How urgent is this?",
  levels: [{ label: "Low" }, { label: "High", description: "Action today" }],
};
const refund = { type: "predicate", name: "refund", probability: 0.98 };
const selection = {
  type: "choice",
  name: "intent",
  choice: "billing",
  confidence: 0.81,
  probabilities: [
    { value: "billing", probability: 0.81 },
    { value: "travel", probability: 0.19 },
  ],
};
const rating = {
  type: "score",
  name: "priority",
  score: 0.75,
  confidence: 0.5,
  probabilities: [
    { label: "Low", value: 0, probability: 0.25 },
    { label: "High", value: 1, probability: 0.75 },
  ],
};
const form = {
  model: luna,
  input: evidence,
  questions: [predicate, intent, level],
};
const charges = {
  cost: "0.00001234",
  marketCost: "0.00001234",
  surchargeCost: "0",
  gatewayCost: "0.00001234",
};
const meta = (model: string) => ({
  gateway: {
    generationId: "gen_primary",
    ...charges,
    routing: {
      originalModelId: model,
      canonicalSlug: model,
      resolvedProvider: model.split("/")[0],
      finalProvider: model.split("/")[0],
    },
  },
});
const counts = (input_tokens: number, output_tokens: number) => ({
  input_tokens,
  output_tokens,
  total_tokens: input_tokens + output_tokens,
});
const main = (answers: Obj[] = [refund, selection, rating], model = luna) =>
  json({
    model,
    usage: counts(126, 0),
    answers,
    provider_metadata: meta(model),
  });
const bad = (param: string) =>
  openaiError(
    "json",
    "Invalid gateway decision parameter.",
    param,
    "invalid_request_error",
  );
const query = (model: string, when: Obj) => ({ model, when });
const policy = (...models: unknown[]) => ({
  providerOptions: { gateway: { models } },
});
const probability = { question: "refund", probabilityBetween: [0.4, 0.6] };
const low = { question: "intent", confidenceBelow: 0.6 };
const uncertain = { question: "priority", confidenceBelow: 0.7 };
const prefix = "decision/vercel/";
function sample(
  id: string,
  tags: string,
  body: Obj,
  offered: Reply,
  path = lunaPath,
  note?: string,
) {
  const api =
    path === system || path === legacy ? "system_one" : "openai_decisions";
  return single(
    prefix + id,
    tags,
    route(api, String(body.model), {
      dialect: "vercel",
      ...(path === system ? { base: "/typesafe" } : {}),
    }),
    same(request(path, body), offered),
    note,
  );
}
function* inputs(): Plan {
  // Sources checked 2026-12-18 · dec.vercel.luna
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield sample("core", decisions, form, main());
  const { image, receipt, withParts, data, detail, boolean, booleanAnswer } =
    inputsImageSetup();
  const parts = [
    data(receipt),
    detail,
    data([receipt, { fare: 0 }]),
    ...["low", "high", "auto", "original"].map(image),
  ];
  // Sources checked 2026-12-18 · dec.vercel.luna dec.vercel.inputs
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield sample(
    "typed",
    decisions + " " + options,
    {
      ...form,
      input: [{ role: "user", content: evidence }, ...withParts(...parts)],
      questions: [
        { type: "predicate", instructions: predicate.instructions },
        boolean,
        level,
        intentForRefusal(),
      ],
      safety_identifier: "n".repeat(65),
      providerOptions: {
        gateway: {
          zeroDataRetention: true,
          only: ["openai"],
          models: [fallback],
        },
      },
    },
    main([
      { ...refund, name: null },
      booleanAnswer,
      rating,
      { type: "refusal", name: "private" },
    ]),
    lunaPath,
    "The hosted service truncates the safety identifier internally. The provider-facing HTTP request retains the caller's value.",
  );
  // Sources checked 2026-12-18 · dec.vercel.luna
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield sample(
    "text-model",
    decisions,
    { model: jev, input: withParts(data([receipt])), questions: [predicate] },
    main([refund], jev),
  );
  yield* inputsSize();
  for (const n of [128, 129])
    // Sources checked 2026-12-18 · dec.vercel.inputs
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
    yield sample(
      "images/" + n,
      options,
      { ...form, input: withParts(...Array(n).fill(image("low"))) },
      n === 128 ? main() : bad("input"),
    );
  yield* rejectedVercelInputs();
}
function* rejectedVercelInputs(): Plan {
  const { withParts, detail, image, data } = inputsImageSetup();
  for (const [label, patch, field] of [
    [
      "remote",
      {
        input: withParts(detail, {
          ...image("low"),
          image_url: "https://example.invalid/a.png",
        }),
      },
      "input[0].content[1].image_url",
    ],
    [
      "file",
      { input: withParts({ type: "input_image", file_id: "file-north" }) },
      "input[0].content[0].file_id",
    ],
    ["jev", { model: jev, input: withParts(image("auto")) }, "input"],
    ["empty-json", { input: withParts(data([])) }, "input[0].content[0].data"],
    [
      "raw-array",
      { input: withParts(data(["fare", 2])) },
      "input[0].content[0].data",
    ],
    [
      "system",
      { input: [{ role: "system", content: evidence }] },
      "input[0].role",
    ],
    [
      "collision",
      {
        questions: [
          { ...intent, choices: [{ value: true }, { value: "true" }] },
        ],
      },
      "questions[0].choices",
    ],
    [
      "duplicate",
      { questions: [intent, { ...level, name: intent.name }] },
      "questions[1].name",
    ],
    ["safety", { safety_identifier: "" }, "safety_identifier"],
    [
      "short",
      { questions: [{ ...level, levels: [{ label: "Single" }] }] },
      "questions[0].levels",
    ],
    [
      "long",
      {
        questions: [
          {
            ...level,
            levels: Array.from({ length: 11 }, (_, i) => ({ label: "L" + i })),
          },
        ],
      },
      "questions[0].levels",
    ],
  ] as const)
    // Sources checked 2026-12-18 · dec.vercel.inputs
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
    yield sample("reject/" + label, options, { ...form, ...patch }, bad(field));
  // Sources checked 2026-12-18 · dec.vercel.inputs
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield sample(
    "route-error",
    options,
    form,
    json(
      {
        error: {
          message: "No eligible provider.",
          type: "provider_error",
          param: { model: luna, tried: ["openai"] },
        },
      },
      502,
    ),
  );
}

function inputsImageSetup() {
  const pic = pngURI(png(1, 320));
  const image = (detail: string) => ({
    type: "input_image",
    image_url: pic,
    detail,
  });
  const receipt = {
    payment: { id: "01", total: 2.25, void: false, note: null },
  };
  const withParts = (...parts: Obj[]) => [{ role: "user", content: parts }];
  const data = (data: unknown) => ({ type: "input_json", data });
  const detail = { type: "input_text", text: evidence };
  const boolean = {
    ...intent,
    choices: [{ value: false }, { value: true, description: "Approved" }],
  };
  const booleanAnswer = {
    ...selection,
    choice: true,
    probabilities: [
      { value: false, probability: 0.19 },
      { value: true, probability: 0.81 },
    ],
  };
  return { image, receipt, withParts, data, detail, boolean, booleanAnswer };
}

function* inputsSize(): Plan {
  for (const n of [1, 255, 256]) {
    const choices = Array.from({ length: n }, (_, i) => ({
      value: "option" + i,
    }));
    // Sources checked 2026-12-18 · dec.vercel.inputs
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
    yield sample(
      "size/" + n,
      options,
      { ...form, model: jev, questions: [{ ...intent, choices }] },
      n === 256
        ? bad("questions[0].choices")
        : main(
            [
              {
                ...selection,
                confidence: 1,
                choice: "option0",
                probabilities: choices.map(({ value }, i) => ({
                  value,
                  probability: i === 0 ? 1 : 0,
                })),
              },
            ],
            jev,
          ),
    );
  }
}
const intentForRefusal = () => ({
  ...intent,
  name: "private",
  instructions: "Identify the account owner.",
});
const trigger = (question: string, reason: string) => ({ question, reason });
function attempts(primary: string, triggers: Obj[], final = fallback) {
  return {
    gateway: {
      ...charges,
      generationId: "gen_secondary",
      routing: {
        originalModelId: primary,
        canonicalSlug: final,
        finalProvider: final.split("/")[0],
        modelAttempts: [
          {
            canonicalSlug: primary,
            success: true,
            generationId: "gen_primary",
            cost: "0.00000234",
            usage: { inputTokens: 217, outputTokens: 0 },
          },
          {
            canonicalSlug: final,
            success: true,
            generationId: "gen_secondary",
            cost: "0.00001000",
            usage: { inputTokens: 326, outputTokens: 43 },
            triggeredBy: triggers,
          },
        ],
      },
    },
  };
}
const generated = [
  { ...refund, probability: 0.998 },
  { type: "choice", name: "intent", choice: "travel" },
  { type: "score", name: "priority", score: 1 },
];
const reply = (triggers: Obj[]) =>
  json({
    model: fallback,
    answers: generated,
    provider_metadata: attempts(luna, triggers),
    usage: counts(543, 43),
  });

function* conditions(): Plan {
  const tags = rules + " " + metadata;
  const below = trigger("intent", "confidence_below");
  const inside = trigger("refund", "probability_between");
  const unavailable = trigger("priority", "confidence_unavailable");
  const cases: [string, Obj, Obj[]][] = [
    ["choice", low, [below]],
    ["score", uncertain, [unavailable]],
    ["range", probability, [inside]],
    ["equal", { probabilityBetween: [0.5, 0.5] }, [inside]],
    ["refused", { confidenceBelow: 0 }, [trigger("priority", "refused")]],
    ["any", { any: [probability, low] }, [inside]],
    ["all", { all: [low, uncertain] }, [below, unavailable]],
    [
      "count",
      { atLeast: { count: 2, conditions: [probability, low, uncertain] } },
      [inside, below],
    ],
    ["nest", { any: [{ all: [{ any: [{ all: [low] }] }] }] }, [below]],
  ];
  for (const [name, when, triggers] of cases)
    // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
    // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
    yield sample(
      "fallback/" + name,
      tags,
      {
        ...form,
        providerOptions: {
          gateway: {
            models: [query(fallback, when), "anthropic/claude-sonnet-5"],
          },
          openai: { reasoningEffort: "low" },
        },
      },
      reply(triggers),
      lunaPath,
      "The provider returns the complete second-stage result. A language model supplies no distribution.",
    );
  yield* conditionsFallbackPrimary(tags, below);
  const many = Array(20).fill(low);
  // Sources checked 2026-12-18 · dec.vercel.conditions
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "fallback/twenty",
    rules,
    { ...form, ...policy(query(fallback, { any: many })) },
    main(),
  );
  for (const [id, invalid] of Object.entries({
    same: [query(luna, low)],
    two: [query(fallback, low), query(jev, probability)],
    second: [jev, query(fallback, low)],
    type: [query(fallback, { ...low, question: "refund" })],
    reverse: [query(fallback, { ...probability, question: "intent" })],
    missing: [query(fallback, { ...low, question: "unknown" })],
    blank: [query(fallback, { ...low, question: "" })],
    long: [query(fallback, { ...low, question: "i".repeat(257) })],
    bounds: [query(fallback, { probabilityBetween: [0.8, 0.6] })],
    range: [query(fallback, { probabilityBetween: [-0.1, 1.1] })],
    confidence: [query(fallback, { confidenceBelow: 1.01 })],
    all: [query(fallback, { all: [] })],
    any: [query(fallback, { any: [...many, low] })],
    count: [query(fallback, { atLeast: { count: 2, conditions: [low] } })],
    zero: [query(fallback, { atLeast: { count: 0, conditions: [low] } })],
    fraction: [
      query(fallback, {
        atLeast: { count: 1.1, conditions: [low, uncertain] },
      }),
    ],
    depth: [
      query(fallback, {
        all: [{ any: [{ all: [{ any: [{ all: [{ any: [low] }] }] }] }] }],
      }),
    ],
  }))
    // Sources checked 2026-12-18 · dec.vercel.conditions
    // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
    yield sample(
      "reject/rules-" + id,
      rules,
      { ...form, ...policy(...invalid) },
      bad("providerOptions.gateway.models"),
    );
}

function* conditionsFallbackPrimary(
  tags: string,
  below: { question: string; reason: string },
): Plan {
  const conditional = { ...form, ...policy(query(fallback, low)) };
  // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample("fallback/primary", tags, conditional, main());
  // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "fallback/malformed",
    tags,
    conditional,
    json(
      {
        error: {
          type: "internal_server_error",
          message: "Primary answer is missing.",
        },
      },
      500,
    ),
  );
  const third = "anthropic/claude-sonnet-5";
  const attemptMetadata = attempts(luna, [below]);
  const [first, last] = attemptMetadata.gateway.routing.modelAttempts;
  // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "fallback/third",
    tags,
    { ...form, ...policy(query(fallback, low), third) },
    json({
      model: third,
      answers: generated,
      usage: counts(543, 43),
      provider_metadata: {
        gateway: {
          ...charges,
          generationId: "gen_last",
          routing: {
            originalModelId: luna,
            canonicalSlug: third,
            finalProvider: "anthropic",
            modelAttempts: [
              first,
              { canonicalSlug: fallback, success: false, triggeredBy: [below] },
              {
                canonicalSlug: third,
                success: true,
                generationId: "gen_last",
                cost: last.cost,
                usage: last.usage,
              },
            ],
          },
        },
      },
    }),
  );
  // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "fallback/unavailable",
    tags,
    conditional,
    json(
      {
        error: {
          type: "provider_error",
          message: "No fallback was available.",
          param: { model: fallback },
        },
      },
      502,
    ),
  );
  // Sources checked 2026-12-18 · dec.vercel.conditions dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "fallback/native",
    tags,
    { ...form, ...policy(query(jev, low)) },
    json({
      model: jev,
      answers: [refund, { ...selection, confidence: 0.62 }, rating],
      provider_metadata: attempts(luna, [below], jev),
      usage: counts(543, 43),
    }),
  );
}

const headerNames = ["decision", "evaluation"].map(
  (name) => "x-ai-gateway-" + name + "-fallback-",
);
const fields = [
  "triggered",
  "final-model",
  "primary-model",
  "triggering-questions",
  "triggering-questions-truncated",
];
const absentHeaders = headerNames.flatMap((prefix) =>
  fields.map((field) => prefix + field),
);
function headersFor(questions: string[], truncated = false): Headers {
  const headers: Headers = {};
  for (const prefix of headerNames) {
    headers[prefix + "triggered"] = "true";
    headers[prefix + "final-model"] = fallback;
    headers[prefix + "primary-model"] = jev;
    headers[prefix + "triggering-questions"] = encodeURIComponent(
      JSON.stringify(questions),
    );
    if (truncated) headers[prefix + "triggering-questions-truncated"] = "true";
  }
  headers["access-control-expose-headers"] = Object.keys(headers).join(", ");
  return headers;
}
const typesafeChoice = {
  type: "choice",
  instructions: intent.instructions,
  criteria: { billing: "Refunds", travel: "Ferry operations" },
};
const typesafeScore = {
  type: "score",
  instructions: level.instructions,
  criteria: ["Low", "High"],
};
const noul = { type: "noul", instructions: predicate.instructions };
const primary = {
  model: jev,
  state: evidence,
  questions: { intent: typesafeChoice, priority: typesafeScore, refund: noul },
};
const answerMap = {
  intent: {
    type: "choice",
    choice: "billing",
    confidence: 0.8,
    probabilities: { billing: 0.9, travel: 0.1 },
  },
  priority: {
    type: "score",
    score: 0.75,
    legend: { "0": "Low", "1": "High" },
    confidence: 0.5,
    probabilities: { "0": 0.25, "1": 0.75 },
  },
  refund: { type: "noul", noul: 0.98 },
};
function* typeSafe(): Plan {
  const labels = typesafe + " " + metadata;
  const body = { ...primary, ...policy(query(fallback, low)) };
  const normal: Reply = {
    ...json({
      model: jev,
      answers: answerMap,
      usage: { input_tokens: 291, output_tokens: 19 },
      provider_metadata: meta(jev),
    }),
    absentHeaders,
  };
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "system/malformed",
    labels,
    body,
    {
      ...json(
        { message: "Primary answer is missing.", error_type: "internal_error" },
        500,
      ),
      absentHeaders,
    },
    system,
  );
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "system/alias",
    labels,
    { ...body, model: "jev-latest" },
    {
      ...json({
        model: "jev-latest",
        answers: answerMap,
        usage: { input_tokens: 291, output_tokens: 19 },
        provider_metadata: meta(jev),
      }),
      absentHeaders,
    },
    system,
  );
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample("system/primary", labels, body, normal, system);
  yield* typeSafeSystemOrdinary(labels);
  const sentinel = { confidence: 0, probabilities: {} };
  const finalUsage = { input_tokens: 543, output_tokens: 43 };
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "system/triggered",
    labels,
    body,
    {
      ...json(
        {
          model: fallback,
          answers: {
            intent: { type: "choice", choice: "billing", ...sentinel },
            priority: {
              type: "score",
              score: 1,
              legend: answerMap.priority.legend,
              ...sentinel,
            },
            refund: { type: "noul", noul: 0.93 },
          },
          usage: finalUsage,
          provider_metadata: attempts(jev, [
            trigger("intent", "confidence_below"),
          ]),
        },
        200,
        headersFor(["intent"]),
      ),
      absentHeaders: headerNames.map(
        (p) => p + "triggering-questions-truncated",
      ),
    },
    system,
  );
  yield* typeSafeSystemEncoded(labels, finalUsage);
}

function* typeSafeSystemEncoded(
  labels: string,
  finalUsage: { input_tokens: number; output_tokens: number },
): Plan {
  for (const count of [1, 18]) {
    const ids = Array.from({ length: count }, (_, i) =>
      count === 1
        ? "refund / 北岸?"
        : String(i).padStart(3, "x") + "t".repeat(117),
    );
    const request = {
      model: jev,
      state: evidence,
      questions: Object.fromEntries(ids.map((id) => [id, noul])),
      ...policy(query(fallback, { probabilityBetween: [0, 1] })),
    };
    const names = count === 1 ? ids : ids.slice(0, 15);
    // 15 encoded entries of 120 ASCII bytes plus quotes, commas and brackets use 1938 characters. Sixteen use 2067.
    // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
    // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
    yield sample(
      "system/encoded-" + count,
      labels,
      request,
      json(
        {
          model: fallback,
          answers: Object.fromEntries(ids.map((id) => [id, answerMap.refund])),
          usage: finalUsage,
          provider_metadata: attempts(
            jev,
            ids.map((id) => trigger(id, "probability_between")),
          ),
        },
        200,
        headersFor(names, count > 1),
      ),
      system,
    );
  }
  yield* typeSafeSystemAuth();
}

function* typeSafeSystemOrdinary(labels: string): Plan {
  const failedPrimary = {
    gateway: {
      generationId: "gen_recovered",
      ...charges,
      routing: {
        originalModelId: jev,
        canonicalSlug: luna,
        finalProvider: "openai",
        modelAttempts: [
          { canonicalSlug: jev, success: false },
          {
            canonicalSlug: luna,
            success: true,
            generationId: "gen_recovered",
            cost: "0.00001234",
            usage: { inputTokens: 93, outputTokens: 0 },
          },
        ],
      },
    },
  };
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "system/ordinary",
    labels,
    { ...primary, ...policy(luna) },
    {
      ...json({
        model: luna,
        answers: answerMap,
        usage: { input_tokens: 93, output_tokens: 0 },
        provider_metadata: failedPrimary,
      }),
      absentHeaders,
    },
    system,
  );
  // Sources checked 2026-12-18 · dec.vercel.system dec.vercel.attempts
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  // https://vercel.com/docs/ai-gateway/models-and-providers/decision-fallbacks
  yield sample(
    "system/no-primary",
    labels,
    { ...primary, ...policy(query(luna, low)) },
    {
      ...json({
        model: luna,
        answers: answerMap,
        usage: { input_tokens: 93, output_tokens: 0 },
        provider_metadata: failedPrimary,
      }),
      absentHeaders,
    },
    system,
    "The primary attempt failed before it could trigger an uncertainty condition.",
  );
}

function* typeSafeSystemAuth(): Plan {
  // Sources checked 2026-12-18 · dec.vercel.system
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "system/auth",
    typesafe,
    primary,
    json(
      { message: "Authentication failed", error_type: "authentication_error" },
      401,
    ),
    system,
  );
  // Sources checked 2026-12-18 · dec.vercel.system
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "system/validation",
    typesafe,
    { ...primary, questions: {} },
    json(
      {
        message: "At least one question is required.",
        error_type: "validation_error",
      },
      400,
    ),
    system,
  );
  // Sources checked 2026-12-18 · dec.vercel.system
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
  yield sample(
    "system/credit",
    typesafe,
    primary,
    json(
      {
        error: {
          message: "Insufficient credits.",
          type: "insufficient_credits",
        },
      },
      402,
    ),
    system,
  );
}

function* evaluate(): Plan {
  const tag = "dec.vercel.legacy";
  const q = {
    refund: {
      type: "boolean",
      instructions: predicate.instructions,
      criteria: {
        true: "A refund is requested.",
        false: "Only asking about a fare.",
      },
    },
    intent: typesafeChoice,
    priority: typesafeScore,
  };
  const questions = {
    ...q,
    intent: { ...q.intent, instructions: { task: "route", field: "note" } },
  };
  const values = {
    ...answerMap,
    refund: { type: "boolean", probability: 0.98 },
  };
  const usage = { inputTokens: 275, outputTokens: 20, totalTokens: 295 };
  for (const [id, state] of Object.entries({
    text: evidence,
    record: { note: evidence },
    array: [{ note: evidence }],
    mixed: [1, evidence],
    scalar: false,
  }))
    // Sources checked 2026-12-18 · dec.vercel.legacy
    // https://vercel.com/docs/ai-gateway/modalities/decision
    yield sample(
      "legacy/" + id,
      tag,
      { model: jev, state, questions, ...policy(query(fallback, low)) },
      json({ model: jev, answers: values, usage, providerMetadata: meta(jev) }),
      legacy,
    );
  // Sources checked 2026-12-18 · dec.vercel.legacy
  // https://vercel.com/docs/ai-gateway/modalities/decision
  yield sample(
    "legacy/minimal",
    tag,
    { model: jev, state: evidence, questions: { refund: q.refund } },
    json({
      answers: { refund: values.refund },
      usage: { inputTokens: 42, outputTokens: 1 },
    }),
    legacy,
  );
  // Sources checked 2026-12-18 · dec.vercel.legacy
  // https://vercel.com/docs/ai-gateway/modalities/decision
  yield sample(
    "legacy/unsupported",
    tag,
    { model: jev, state: evidence, questions: { refund: predicate } },
    json(
      { error: { type: "invalid_request_error", message: "Use boolean." } },
      400,
    ),
    legacy,
  );
}
function* profiles(): Plan {
  const tag = "dec.vercel.variants";
  const model = "google/gemini-decision-2";
  const photo = png(5, 512);
  const input = [
    {
      role: "user",
      content: [
        { type: "input_text", text: evidence },
        { type: "input_image", image_url: pngURI(photo), detail: "low" },
      ],
    },
  ];
  // Sources checked 2026-12-18 · dec.vercel.variants
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/i/what-is-gemini-decision-2
  // https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
  yield sample(
    "google/decisions",
    tag,
    { model, input, questions: [predicate] },
    main([refund], model),
  );
  // Sources checked 2026-12-18 · dec.vercel.variants
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/i/what-is-gemini-decision-2
  // https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
  yield sample(
    "google/system",
    tag,
    {
      model,
      state: "Check photo-1.",
      assets: {
        "photo-1": { type: "image", format: "png", data_base64: photo },
      },
      questions: { refund: noul },
    },
    json({
      model,
      answers: { refund: answerMap.refund },
      usage: { input_tokens: 168, output_tokens: 0 },
      provider_metadata: meta(model),
    }),
    system,
    "The fixture uses the TypeSafe representation for an image-capable model.",
  );
  const probe =
    "The migration table mentions box. This origin supports the shape but the general HTTP question table does not list it.";
  const probeModel = "fixture/box";
  const box = { type: "box", instructions: "Locate the left panel." };
  const area = {
    type: "box",
    box: { top: 0, bottom: 1, left: 0, right: 0.33 },
  };
  const request = {
    model: probeModel,
    input,
    questions: [{ ...box, name: "panel" }],
  };
  // Sources checked 2026-12-18 · dec.vercel.variants
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/i/what-is-gemini-decision-2
  // https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
  yield sample(
    "box/legacy",
    tag,
    {
      model: probeModel,
      state: { image: pngURI(photo) },
      questions: { panel: box },
    },
    json({
      model: probeModel,
      answers: { panel: area },
      usage: { inputTokens: 190, outputTokens: 0 },
    }),
    legacy,
    probe,
  );
  // Sources checked 2026-12-18 · dec.vercel.variants
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/i/what-is-gemini-decision-2
  // https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
  yield sample(
    "box/current",
    tag,
    request,
    main([{ ...area, name: "panel" }], probeModel),
    lunaPath,
    probe,
  );
  // Sources checked 2026-12-18 · dec.vercel.variants
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/i/what-is-gemini-decision-2
  // https://github.com/vercel/ai/blob/824f1f5723836014d0774dc78e60d89ec3521067/packages/gateway/src/gateway-provider.test-d.ts#L40-L68
  yield sample(
    "box/validation",
    tag,
    { ...request, model: luna },
    bad("questions[0].type"),
  );
}
export function* vercelDecisions(): Plan {
  yield* profiles();
  yield* inputs();
  yield* conditions();
  yield* typeSafe();
  yield* evaluate();
}
