import { json, request } from "../contract";
import { route, single, type Plan } from "../examples";
import { png } from "../fixtures/media";
import { jsonString } from "../match";
import { googleDecision } from "./google";
import { jev, jevPath, vision } from "./jev";
import { luna, lunaUsage } from "./luna";
import { decisionsPath, jev as routerModel } from "./router";
import {
  noul,
  sequence,
  predicate,
  system,
  asArray,
  prefix,
  errors,
  targets,
  jevError,
  router,
  asMap,
  google,
  detail,
  short,
  arrayForm,
  mapForm,
  decision,
  severity,
  verdict,
  loss,
  modelName,
  upstreamBad,
  refuse,
  binary,
  asGoogle,
  googleVerdict,
  rated,
  intent,
  choose,
  fields,
  reverse,
  media,
  rate,
  score,
  selected,
  routing,
} from "./bridge-common";

export function* unsafe(): Plan {
  const input = { open: noul };
  const state = "North pier.";
  const origin = sequence(luna, state, [predicate]);
  const fromJev = system(luna, state, input);
  const declined = asArray(luna, [{ type: "refusal", name: "open" }]);
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield single(
    prefix("refused-to-jev"),
    errors,
    targets.luna,
    {
      client: fromJev,
      upstream: origin,
      offered: declined,
      expected: jevError(502),
    },
    "A refusal has no probability. Never fabricate a negative answer.",
  );
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://openrouter.ai/docs/guides/features/decisions
  yield single(prefix("refused-to-router"), errors, targets.luna, {
    client: router(luna, state, input),
    upstream: origin,
    offered: declined,
    expected: asMap(luna, { open: { type: "refusal" } }),
  });
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://openrouter.ai/docs/guides/features/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(prefix("refused-to-luna"), errors, targets.router, {
    client: sequence(routerModel, state, [predicate]),
    upstream: router(routerModel, state, input),
    offered: asMap(routerModel, { open: { type: "refusal" } }),
    expected: asArray(routerModel, [{ type: "refusal", name: "open" }]),
  });
  const blocked = json({
    answers: {},
    prompt_feedback: {
      block_reason: "safety",
      block_reason_message: "Request blocked.",
    },
  });
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield single(
    prefix("safety-to-luna"),
    errors,
    targets.google,
    {
      client: sequence(googleDecision, state, [predicate]),
      upstream: google(googleDecision, state, input),
      offered: blocked,
      expected: json(
        {
          error: {
            message: "Request blocked.",
            type: "invalid_request_error",
            code: "safety",
            param: detail,
          },
        },
        400,
      ),
    },
    "The provider evaluated no question. Emit a request error without making up item scores.",
  );
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield single(prefix("safety-http-to-luna"), errors, targets.google, {
    client: sequence(googleDecision, state, [predicate]),
    upstream: google(googleDecision, state, input),
    offered: json(
      { error: { code: "safety", message: "Request blocked." } },
      400,
    ),
    expected: json(
      {
        error: {
          message: "Request blocked.",
          type: "invalid_request_error",
          code: "safety",
          param: detail,
        },
      },
      400,
    ),
  });
  yield* unsafeClient(input);
}

function* unsafeClient(input: {
  open: { type: string; instructions: string };
}): Plan {
  const client = sequence(jev, short, arrayForm);
  const upstream = system(jev, short, mapForm);
  const action = { ...decision, confidence: 0.5 };
  const impact = { ...severity, confidence: 0.25 };
  for (const [id, invalid] of Object.entries({
    missing: { open: verdict, action },
    wrong: { open: verdict, action, impact: verdict },
    unknown: { open: verdict, action, impact, unexpected: impact },
    mass: {
      open: verdict,
      action: { ...action, probabilities: { billing: 0.7, travel: 0.7 } },
      impact,
    },
    winner: { open: verdict, action: { ...action, choice: "travel" }, impact },
    wrongType: { open: { type: "noul", noul: "0" }, action, impact },
    range: { open: { type: "noul", noul: 1.01 }, action, impact },
    label: {
      open: verdict,
      action: { ...action, choice: "elsewhere" },
      impact,
    },
    distribution: {
      open: verdict,
      action: { ...action, probabilities: { billing: 1 } },
      impact,
    },
  }))
    // Sources checked 2026-12-18 · dec.cross.loss dec.cross.failure
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    // https://api.typesafe.ai/openapi.json
    yield single(
      prefix("bad-answer-" + id),
      loss + " " + errors,
      targets.jev,
      {
        client,
        upstream,
        offered: asMap(modelName("jev"), invalid),
        expected: upstreamBad,
      },
      "A malformed required answer invalidates this translation.",
    );
  yield* unsafeBox();
  const history = [
    { type: "function_call", name: "check", arguments: "{}", call_id: "c1" },
    { type: "function_call_output", call_id: "c1", output: "Open" },
  ];
  // Sources checked 2026-12-18 · dec.cross.naming
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield single(prefix("history-to-jev"), "dec.cross.naming", targets.jev, {
    client: sequence(jev, history, [predicate]),
    upstream: system(
      jev,
      [
        {
          type: "function_call",
          call_id: "c1",
          arguments: "{}",
          name: "check",
        },
        { type: "function_call_output", call_id: "c1", output: "Open" },
      ],
      input,
    ),
    offered: asMap(modelName("jev"), { open: verdict }),
    expected: asArray(modelName("jev"), [binary]),
  });
  // Sources checked 2026-12-18 · dec.cross.naming
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield single(
    prefix("history-to-google"),
    "dec.cross.naming",
    targets.google,
    {
      client: sequence(googleDecision, history, [predicate]),
      upstream: google(googleDecision, jsonString(history), input),
      offered: asGoogle({ open: googleVerdict }),
      expected: asArray(googleDecision, [binary]),
    },
  );
  // Sources checked 2026-12-18 · dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield single(prefix("rate-limit"), errors, targets.jev, {
    client,
    upstream,
    offered: json({ detail: "Slow down." }, 429, { "retry-after": "3" }),
    expected: json(
      {
        error: {
          type: "rate_limit_error",
          message: "Slow down.",
          param: detail,
          code: detail,
        },
      },
      429,
      { "retry-after": "3" },
    ),
  });
}

function* unsafeBox(): Plan {
  for (const [id, target] of Object.entries({
    luna: targets.luna,
    google: targets.google,
  })) {
    const box = { type: "box", instructions: "Locate the receipt." };
    // Sources checked 2026-12-18 · dec.cross.loss dec.cross.failure
    // https://api.typesafe.ai/openapi.json
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    // https://docs.typesafe.ai/images
    // https://aistudio.google.com/api-reference/decisions/create-decision
    yield refuse(
      "box-" + id,
      target,
      {
        ...system(
          target.model,
          "photo",
          { where: box },
          {
            assets: {
              photo: {
                type: "image",
                format: "png",
                data_base64: png(6, 320),
              },
            },
          },
        ),
        headers: vision,
      },
      jevError(400),
    );
  }
}

export function* extensions(): Plan {
  yield* extensionsTag();
  const alias = "cloudflare/clairic";
  const hosted = route("system_one", "clairic", {
    dialect: "openai",
    models: { [alias]: "clairic" },
  });
  const via = route("openai_decisions", alias, {
    base: "/api",
    dialect: "openrouter",
    models: { clairic: alias },
  });
  const image = png(6, 512);
  const { hostedFields, routerFields, pair } =
    extensionsHostedFieldsSetup(alias);
  // Sources checked 2026-12-18 · dec.cross.fields
  // https://docs.system-one.dev/en/docs/sdk/clairic
  // https://openrouter.ai/docs/guides/features/decisions
  yield single(
    prefix("fields-to-questions"),
    fields,
    via,
    pair,
    "Translate the field type, settings and list item type. Keep Unicode spans in code points.",
  );
  // Sources checked 2026-12-18 · dec.cross.fields
  // https://openrouter.ai/docs/guides/features/decisions
  // https://docs.system-one.dev/en/docs/sdk/clairic
  yield single(
    prefix("questions-to-fields"),
    fields,
    hosted,
    reverse(pair),
    "Restore the configured client alias for the hosted extraction model.",
  );
  const photo = { value: 12.5, source: "image", spell_confidence: 0.971 };
  const counters = { input_tokens: 412, output_tokens: 1, image_tokens: 316 };
  const mediaPair = {
    client: request(jevPath, {
      model: "clairic",
      state: "",
      fields: { fare: hostedFields.fare },
      images: [{ mediaType: "image/png", base64: image }],
    }),
    upstream: request(decisionsPath, {
      model: alias,
      state: "",
      questions: { fare: routerFields.fare },
      assets: {
        "ref-1": { type: "image", format: "png", data_base64: image },
      },
    }),
    offered: json({
      model: alias,
      answers: { fare: { type: "extract_number", ...photo } },
      usage: counters,
    }),
    expected: json({
      model: "clairic",
      answers: { fare: photo },
      usage: counters,
    }),
  };
  // Sources checked 2026-12-18 · dec.cross.fields dec.cross.media
  // https://docs.system-one.dev/en/docs/sdk/clairic
  // https://openrouter.ai/docs/guides/features/decisions
  // https://docs.typesafe.ai/images
  yield single(prefix("field-photo"), fields + " " + media, via, mediaPair);
  // Sources checked 2026-12-18 · dec.cross.fields dec.cross.media
  // https://openrouter.ai/docs/guides/features/decisions
  // https://docs.system-one.dev/en/docs/sdk/clairic
  // https://docs.typesafe.ai/images
  yield single(
    prefix("question-photo"),
    fields + " " + media,
    hosted,
    reverse(mediaPair),
  );
  yield* extensionsVmodel();
}

function extensionsHostedFieldsSetup(alias: string) {
  const state = "🚢 N27 N14 12.50";
  const reference_date = "2026-12-18";
  const hostedFields = {
    fare: { type: "number", decimals: 2, unit: "USD" },
    tickets: { type: "list", items: "text" },
    due: { type: "date", null_threshold: 0.75 },
  };
  const routerFields = {
    fare: { type: "extract_number", criteria: { decimals: 2, unit: "USD" } },
    tickets: { type: "multi_extract_text" },
    due: { type: "extract_date", criteria: { null_threshold: 0.75 } },
  };
  const usage = {
    input_tokens: 146,
    output_tokens: 5,
    state_tokens: 22,
    schema_tokens: 124,
    image_tokens: 0,
    passes: 1,
  };
  const fare = { value: 12.5, span: [10, 15], p_null: 0.001, confidence: 0.98 };
  const tickets = {
    value: ["N27", "N14"],
    spans: [
      [2, 5],
      [6, 9],
    ],
    confidences: [0.99, 0.98],
  };
  const due = { value: null, guess: "2026-12-19", p_null: 0.9 };
  const pair = {
    client: request(jevPath, {
      model: "clairic",
      state,
      fields: hostedFields,
      reference_date,
      options: { return_state_text: true },
    }),
    upstream: request(decisionsPath, {
      model: alias,
      state,
      questions: routerFields,
      reference_date,
      provider: { options: { cloudflare: { return_state_text: true } } },
    }),
    offered: json({
      model: alias,
      answers: {
        due: { type: "extract_date", ...due },
        fare: { type: "extract_number", ...fare },
        tickets: { type: "multi_extract_text", ...tickets },
      },
      usage,
      truncated: false,
      state_text: state,
    }),
    expected: json({
      model: "clairic",
      answers: { fare, tickets, due },
      usage,
      truncated: false,
      state_text: state,
    }),
  };
  return { hostedFields, routerFields, pair };
}

function* extensionsTag(): Plan {
  const tag = "dec.cross.details";
  const arrayAnswer = (model: string) =>
    asArray(
      model,
      [
        binary,
        { type: "refusal", name: "action" },
        { ...rated, confidence: 0.25 },
      ],
      lunaUsage(2150, 17, 0, 1536),
    );
  const mappedAnswer = (model: string) =>
    json({
      model,
      answers: {
        impact: { ...severity, confidence: 0.25 },
        action: { type: "refusal" },
        open: verdict,
      },
      usage: {
        input_tokens: 2150,
        input_tokens_details: { cached_tokens: 1536 },
        output_tokens: 17,
      },
    });
  const context = "Timetable. ".repeat(690) + short;
  // Sources checked 2026-12-18 · dec.cross.details
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://openrouter.ai/docs/guides/features/decisions
  yield single(prefix("refusal-and-cache-to-router"), tag, targets.luna, {
    client: router(luna, context, mapForm),
    upstream: sequence(luna, context, arrayForm),
    offered: arrayAnswer(luna),
    expected: mappedAnswer(luna),
  });
  // Sources checked 2026-12-18 · dec.cross.details
  // https://openrouter.ai/docs/guides/features/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(prefix("refusal-and-cache-to-luna"), tag, targets.router, {
    client: sequence(routerModel, context, arrayForm),
    upstream: router(routerModel, context, mapForm),
    offered: mappedAnswer(routerModel),
    expected: arrayAnswer(routerModel),
  });
  // Sources checked 2026-12-18 · dec.cross.details
  // https://openrouter.ai/docs/guides/features/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(
    prefix("sparse-to-luna"),
    tag,
    targets.router,
    {
      client: sequence(routerModel, short, [intent]),
      upstream: router(routerModel, short, { action: choose }),
      offered: asMap(routerModel, {
        action: { type: "choice", choice: "billing" },
      }),
      expected: upstreamBad,
    },
    "A sparse Router choice is valid there. Luna requires both a distribution and a confidence value.",
  );
}

function* extensionsVmodel(): Plan {
  const vmodel = "typesafe-ai/jev";
  const names = {
    refund: { type: "boolean", instructions: "Is a refund requested?" },
    action: choose,
    impact: rate,
  };
  const old = request("/v1/evaluate", {
    model: vmodel,
    state: short,
    questions: names,
  });
  const current = sequence(vmodel, short, [
    {
      type: "predicate",
      name: "refund",
      instructions: "Is a refund requested?",
    },
    intent,
    score,
  ]);
  const vusage = { inputTokens: 73, outputTokens: 4, totalTokens: 77 };
  const metadata = {
    gateway: {
      cost: "0.0000101",
      generationId: "gen_fixture_123",
      routing: {
        originalModelId: vmodel,
        canonicalSlug: vmodel,
        finalProvider: "typesafe-ai",
        resolvedProvider: "typesafe-ai",
      },
    },
  };
  const wire = {
    client: old,
    upstream: current,
    offered: json({
      model: vmodel,
      answers: [
        { type: "predicate", name: "refund", probability: 0.125 },
        { ...selected, confidence: 0.5 },
        { ...rated, confidence: 0.25 },
      ],
      usage: { input_tokens: 73, output_tokens: 4, total_tokens: 77 },
      provider_metadata: metadata,
    }),
    expected: json({
      model: vmodel,
      answers: {
        refund: { type: "boolean", probability: 0.125 },
        action: { ...decision, confidence: 0.5 },
        impact: { ...severity, confidence: 0.25 },
      },
      usage: vusage,
      providerMetadata: metadata,
    }),
  };
  // Sources checked 2026-12-18 · dec.cross.routing
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield single(
    prefix("evaluate-to-decisions"),
    routing,
    route("openai_decisions", vmodel, { dialect: "vercel" }),
    wire,
  );
  // Sources checked 2026-12-18 · dec.cross.routing
  // https://vercel.com/docs/ai-gateway/modalities/decision
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
  yield single(
    prefix("decisions-to-evaluate"),
    routing,
    route("system_one", vmodel, { dialect: "vercel" }),
    reverse(wire),
  );
}
