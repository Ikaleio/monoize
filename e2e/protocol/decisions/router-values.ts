import { request } from "../contract";
import { route, same, single, type Plan } from "../examples";
import {
  clip,
  jpeg,
  pdf,
  pdfURI,
  png,
  pngURI,
  uri,
  wave,
  webp,
} from "../fixtures/media";
import { orderedKeys } from "../match";
import {
  charges,
  decisions,
  decisionsPath,
  fail,
  id,
  judgment,
  noul,
  ok,
  routed,
  trace,
} from "./router";

const fields = "dec.router.extraction";
const values = "dec.router.values";
const mixed = "dec.router.mixed";
const migration = "dec.router.alpha";
const cloud = "cloudflare/clairic";
const scale = "scaledown/extract";
const pplx = "perplexity/pplx-decider-v1.3";
const mercury = "inception/mercury-decide";
const liquid = "liquid/d1.2";
const prefix = "extract/";
const source = "🚢 N27 N14 12.50 20 2026-12-23 09:30 45 minutes.";
const date = "2026-12-23";
const number = {
  type: "extract_number",
  instructions: "Fare",
  criteria: { decimals: 2, unit: "USD", null_threshold: 0.6 },
};
const ticket = { type: "extract_text", instructions: "First ticket number" };
const list = { type: "multi_extract_text", instructions: "Ticket numbers" };
const estimate = { min: 1, max: 100, scale: "linear", step: 1, unit: "people" };
const forecast = { ...estimate, horizon: 2, interval: "day" };
const settings = {
  provider: {
    only: ["cloudflare"],
    options: {
      cloudflare: { include_quantiles: true, return_state_text: true },
    },
  },
};
const value = {
  type: "extract_number",
  value: 12.5,
  guess: 12.5,
  p_null: 0,
  confidence: 0.98765,
  span: [10, 15],
  source: "state",
};
const first = { type: "extract_text", value: "N27", span: [2, 5] };
const tickets = {
  type: "multi_extract_text",
  value: ["N27", "N14"],
  spans: [
    [2, 5],
    [6, 9],
  ],
  confidences: [0.9, 0.94],
};
const distribution = {
  value: 20,
  mean: 20.4,
  median: 20,
  p10: 12,
  p90: 28,
  p_below: 0.005,
  p_above: 0,
  quantiles: Array.from({ length: 99 }, (_, i) => 11 + Math.floor(i / 5)),
};
const next = { ...distribution, mean: 20.8 };
const forecastAnswer = {
  type: "extract_forecast",
  value: [20, 20],
  mean: [20.4, 20.8],
  median: [20, 20],
  p10: [12, 12],
  p90: [28, 28],
  steps: [distribution, next],
};
const measurements = {
  input_tokens: 1078,
  output_tokens: 32,
  state_tokens: 24,
  image_tokens: 0,
  schema_tokens: 457,
  passes: 8,
};
const full = {
  id,
  provider: "Cloudflare",
  truncated: false,
  state_text: source,
  usage: { ...measurements, ...charges },
};
function* extraction(): Plan {
  const questions = {
    ticket,
    fare: number,
    day: { type: "extract_date", criteria: { unit: "calendar date" } },
    time: { type: "extract_time" },
    departure: { type: "extract_datetime", instructions: "Departure time" },
    duration: {
      type: "extract_duration",
      criteria: { unit: "hours", integer: false, decimals: 2 },
    },
    cancelled: {
      type: "extract_text",
      instructions: "Cancelled ticket",
      criteria: { null_threshold: 0.25 },
    },
    ids: list,
    totals: {
      type: "multi_extract_number",
      criteria: { unit: "USD", decimals: 2 },
    },
    days: { type: "multi_extract_date" },
    estimate: { type: "extract_estimate", criteria: estimate },
    forecast: { type: "extract_forecast", criteria: forecast },
  };
  const request = {
    model: cloud,
    state: source,
    questions,
    reference_date: "2026-12-18",
    ...settings,
    trace,
    session_id: "voyage",
    user: "fixture-customer",
  };
  const answers = buildExtractionAnswers();
  // Sources checked 2026-12-18 · dec.router.decisions dec.router.extraction dec.router.values
  // https://openrouter.ai/openapi.json
  // https://openrouter.ai/docs/guides/features/decisions
  // https://openrouter.ai/docs/guides/community/extractions
  yield routed(
    prefix + "main",
    decisions + " " + fields + " " + values,
    request,
    ok("cloudflare/clairic-20261029", answers, full),
    decisionsPath,
    "Offsets count Unicode code points. The boat takes one position.",
  );
  const old = {
    model: cloud,
    state: source,
    reference_date: "2026-12-18",
    ...settings,
    fields: {
      ticket: { type: "text", instructions: ticket.instructions },
      fare: {
        type: "number",
        instructions: "Fare",
        decimals: 2,
        unit: "USD",
        null_threshold: 0.6,
      },
      day: { type: "date", unit: "calendar date" },
      time: { type: "time" },
      departure: { type: "datetime", instructions: "Departure time" },
      duration: {
        type: "duration",
        unit: "hours",
        integer: false,
        decimals: 2,
      },
      cancelled: {
        type: "text",
        instructions: "Cancelled ticket",
        null_threshold: 0.25,
      },
      ids: { type: "list", items: "text", instructions: list.instructions },
      totals: { type: "list", items: "number", unit: "USD", decimals: 2 },
      days: { type: "list", items: "date" },
      estimate: { type: "estimate", ...estimate },
      forecast: { type: "forecast", ...forecast },
    },
  };
  const legacy = {
    ticket: { ...first, type: "text" },
    fare: { ...value, type: "number" },
    day: { ...answers.day, type: "date" },
    time: { ...answers.time, type: "time" },
    departure: { ...answers.departure, type: "datetime" },
    duration: { ...answers.duration, type: "duration" },
    cancelled: { ...answers.cancelled, type: "text" },
    ids: { ...tickets, type: "list" },
    totals: { ...answers.totals, type: "list" },
    days: { ...answers.days, type: "list" },
    estimate: { ...distribution, type: "estimate" },
    forecast: { ...forecastAnswer, type: "forecast" },
  };
  // Sources checked 2026-12-18 · dec.router.alpha
  // https://openrouter.ai/docs/guides/features/decisions
  // https://openrouter.ai/openapi.json
  yield routed(
    prefix + "legacy",
    migration,
    old,
    ok(cloud, legacy, { ...full, usage: { ...measurements, cost: 0.0001 } }),
    "/api/alpha/extractions",
  );
  yield* extractionObject();
}

function buildExtractionAnswers() {
  const answers = {
    ticket: first,
    fare: value,
    day: { type: "extract_date", value: date, span: [19, 29] },
    time: { type: "extract_time", value: "09:30:00", span: [30, 35] },
    departure: {
      type: "extract_datetime",
      value: date + "T09:30:00",
      span: [19, 35],
    },
    duration: {
      type: "extract_duration",
      value: 0.75,
      unit: "hours",
      span: [36, 46],
    },
    cancelled: {
      type: "extract_text",
      value: null,
      guess: "N14",
      p_null: 0.95,
      confidence: 0.02,
      span: [6, 9],
    },
    ids: tickets,
    totals: {
      type: "multi_extract_number",
      value: [12.5, 20],
      spans: [
        [10, 15],
        [16, 18],
      ],
      confidences: [1, 0.97],
    },
    days: { type: "multi_extract_date", value: [date], spans: [[19, 29]] },
    estimate: { type: "extract_estimate", ...distribution },
    forecast: forecastAnswer,
  };
  return answers;
}

function* extractionObject(): Plan {
  const record = { ticket: "N27", active: false };
  // Sources checked 2026-12-18 · dec.router.values
  // https://openrouter.ai/docs/guides/community/extractions
  yield routed(
    prefix + "object",
    values,
    { model: cloud, state: record, questions: { ticket }, ...settings },
    ok(
      cloud,
      { ticket: { ...first, span: [11, 14] } },
      { truncated: true, state_text: '{"ticket":"N27","active":false}' },
    ),
  );
  for (const step of ["month", "year", 1]) {
    const dates = { min: "2026-01-01", max: "2029-01-01", step };
    // Sources checked 2026-12-18 · dec.router.values
    // https://openrouter.ai/docs/guides/community/extractions
    yield routed(
      prefix + "date-" + step,
      values,
      {
        model: cloud,
        state: source,
        questions: { next: { type: "extract_estimate", criteria: dates } },
      },
      ok(cloud, {
        next: {
          type: "extract_estimate",
          value: "2027-01-01",
          median: "2027-01-01",
          mean: "2027-02-01",
          p10: "2026-01-01",
          p90: "2028-01-01",
        },
      }),
    );
  }
  for (const interval of [
    "step",
    "minute",
    "hour",
    "day",
    "week",
    "month",
    "quarter",
    "year",
  ]) {
    const horizon = interval === "step" ? 64 : 1;
    const criteria = { ...forecast, horizon, interval, scale: "log" };
    // Sources checked 2026-12-18 · dec.router.values
    // https://openrouter.ai/docs/guides/community/extractions
    yield routed(
      prefix + "forecast-" + interval,
      values,
      {
        model: cloud,
        state: source,
        questions: { next: { type: "extract_forecast", criteria } },
      },
      ok(cloud, {
        next: {
          type: "extract_forecast",
          value: Array.from({ length: horizon }, (_, i) => 10 + i),
        },
      }),
    );
  }
  for (const [period, days] of [
    ["P1Y", 365],
    ["P12M", 360],
  ] as const)
    // Sources checked 2026-12-18 · dec.router.values
    // https://openrouter.ai/docs/guides/community/extractions
    yield routed(
      prefix + "sage-" + period,
      values,
      {
        model: "fixture/sage",
        state: period,
        questions: {
          length: {
            type: "extract_duration",
            criteria: { unit: "days", integer: true },
          },
        },
      },
      ok("fixture/sage", {
        length: { type: "extract_duration", value: days, unit: "days" },
      }),
    );
}

const p = png(1, 512);
const front = { type: "image", format: "png", data_base64: p };
const back = { format: "webp", data_base64: webp };
const doc = { type: "document", format: "pdf", data_base64: pdf };
const missing = fail("Invalid value question, asset or provider option.");
function* assets(): Plan {
  const model = cloud;
  const read = { model, questions: { id: ticket }, assets: { cover: front } };
  const answer = {
    id: {
      type: "extract_text",
      value: "N27",
      confidence: 0.971,
      source: "image",
      spell_confidence: 0.993,
    },
  };
  for (const [tag, patch] of Object.entries({
    omitted: {},
    empty: { state: "" },
    reference: { state: "cover" },
    text: { state: "Check cover." },
    question: {
      state: "Check the receipt.",
      questions: { id: { ...ticket, instructions: "Read cover." } },
    },
  }))
    // Sources checked 2026-12-18 · dec.router.extraction
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "image-" + tag,
      fields,
      { ...read, ...patch },
      ok(model, answer, { state_text: null, truncated: false }),
    );
  const input = {
    ...read,
    state: "Read front then back. Match signature.",
    assets: { front, back, signature: { format: "jpeg", data_base64: jpeg } },
  };
  const client = request(decisionsPath, input);
  // Sources checked 2026-12-18 · dec.router.values
  // https://openrouter.ai/docs/guides/community/extractions
  yield single(
    "decision/router/extract/asset-order",
    values,
    route("openai_decisions", cloud, { base: "/api", dialect: "openrouter" }),
    same(client, ok(cloud, answer), undefined, {
      ...client,
      body: { ...input, assets: orderedKeys(input.assets) },
    }),
    "Clairic reads images in key insertion order.",
  );
  // Sources checked 2026-12-18 · dec.router.extraction
  // https://openrouter.ai/docs/guides/features/decisions
  yield routed(
    prefix + "document",
    fields,
    {
      model: scale,
      assets: { form: doc },
      questions: { id: ticket },
      provider: { options: { scaledown: { threshold: 0.6, top_n: 1 } } },
    },
    ok(scale, { id: { ...answer.id, source: "document" } }),
  );
  yield* assetsLineBreak();
  for (const [id, body] of Object.entries({
    pdf: { ...read, assets: { doc } },
    unused: { ...read, state: "No references." },
    ambiguous: {
      ...input,
      state: "front",
      questions: {
        id: { ...ticket, instructions: "Compare with back and signature." },
      },
    },
    choice: { ...read, questions: { q: noul } },
    wholeInstructions: {
      ...input,
      questions: { id: { ...ticket, instructions: "front" } },
    },
    count: {
      ...read,
      assets: { a: front, b: front, c: front, d: front, e: front },
    },
    scaleWebP: { ...read, model: scale, assets: { back } },
    scaleMixed: { ...read, model: scale, state: "Read cover." },
    liquidText: {
      ...read,
      model: liquid,
      questions: { id: { ...ticket, criteria: { null_threshold: 0.6 } } },
    },
    mercury: { ...read, model: mercury },
    missing: { model: cloud, questions: { id: ticket } },
    tooMany: { ...read, model: scale, assets: { front, doc } },
  }))
    // Sources checked 2026-12-18 · dec.router.extraction
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(prefix + "asset-error-" + id, fields, body, missing);
}

function* assetsLineBreak(): Plan {
  // Sources checked 2026-12-18 · dec.router.values
  // https://openrouter.ai/docs/guides/community/extractions
  yield routed(
    prefix + "line-break",
    values,
    { model: scale, state: "North\nPier; N27", questions: { points: list } },
    ok(scale, {
      points: {
        type: "multi_extract_text",
        value: ["North Pier", "N27"],
        spans: [null, [12, 15]],
        confidences: [0.72, 1],
      },
    }),
  );
  const photoEstimate = {
    model: liquid,
    assets: { front, back },
    questions: { people: { type: "extract_estimate", criteria: estimate } },
  };
  // Sources checked 2026-12-18 · dec.router.values
  // https://openrouter.ai/docs/guides/community/extractions
  yield routed(
    prefix + "liquid-images",
    values,
    photoEstimate,
    ok(liquid, { people: { type: "extract_estimate", value: 20, median: 21 } }),
  );
}

function* variants(): Plan {
  const basic = {
    model: pplx,
    state: source,
    questions: {
      port: ticket,
      others: list,
      closed: noul,
      likely: { ...noul, type: "predicate" },
    },
  };
  const locate = {
    port: first,
    others: tickets,
    closed: judgment,
    likely: judgment,
  };
  for (const model of [pplx, "perplexity/pplx-decider-flash-v1.3"]) {
    // Sources checked 2026-12-18 · dec.router.mixed
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "mixed-" + model,
      mixed,
      { ...basic, model },
      ok(model, locate, { id, provider: "Perplexity" }),
    );
    // Sources checked 2026-12-18 · dec.router.mixed
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "refusal-" + model,
      mixed,
      { ...basic, model },
      ok(model, { ...locate, port: { type: "refusal" } }),
    );
    for (const n of [128, 129]) {
      const labels = Array.from({ length: n }, (_, i) => "q" + i);
      // Sources checked 2026-12-18 · dec.router.values
      // https://openrouter.ai/docs/guides/community/extractions
      yield routed(
        prefix + "count-" + model + "-" + n,
        values,
        {
          model,
          state: source,
          questions: Object.fromEntries(labels.map((k) => [k, ticket])),
        },
        n === 128
          ? ok(model, Object.fromEntries(labels.map((k) => [k, first])))
          : missing,
      );
    }
  }
  const accepted = [
    "noul",
    "predicate",
    "choice",
    "score",
    "extract_text",
    "multi_extract_text",
  ];
  // Sources checked 2026-12-18 · dec.router.mixed
  // https://openrouter.ai/docs/guides/features/decisions
  yield routed(
    prefix + "mix-failure",
    mixed,
    {
      ...basic,
      questions: { closed: noul, total: { type: "multi_extract_number" } },
    },
    fail(
      "Question total requires multi_extract_number. Accepted types: " +
        accepted.join(", "),
      400,
      {
        accepted_question_types: accepted,
      },
    ),
  );
  for (const [type, obj] of Object.entries({
    image_url: { url: pngURI(p) },
    input_audio: { format: "wav", data: wave() },
    video_url: { url: uri("video/mp4", clip) },
    file: { file_data: pdfURI },
  }))
    // Sources checked 2026-12-18 · dec.router.mixed
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "inline-" + type,
      mixed,
      { ...basic, state: [source, { type, [type]: obj }] },
      missing,
    );
  const schema = {
    code: ticket,
    total: { type: "extract_number" },
    when: { type: "extract_datetime" },
    numbers: { type: "multi_extract_number" },
    days: { type: "multi_extract_date" },
  };
  for (const model of [
    "inference-net/schematron-v2-small",
    "inference-net/schematron-v2-turbo",
  ])
    // Sources checked 2026-12-18 · dec.router.values
    // https://openrouter.ai/docs/guides/community/extractions
    yield routed(
      prefix + model,
      values,
      { model, questions: schema, state: source },
      ok(model, {
        code: { type: "extract_text", value: "N27" },
        total: { type: "extract_number", value: 12.5 },
        when: { type: "extract_datetime", value: date + "T09:30:00Z" },
        numbers: { type: "multi_extract_number", value: [12.5, 20] },
        days: { type: "multi_extract_date", value: [date] },
      }),
    );
  yield* variantsMercury();
}

function* variantsMercury(): Plan {
  const only = {
    model: mercury,
    state: source,
    questions: {
      code: ticket,
      other: { ...list, criteria: { null_threshold: 0.4 } },
    },
    provider: {
      options: {
        inception: { snap_to_words: true, threshold: 0.7, group_fields: true },
      },
    },
  };
  // Sources checked 2026-12-18 · dec.router.values
  // https://openrouter.ai/docs/guides/community/extractions
  yield routed(
    prefix + "mercury",
    values,
    only,
    ok(mercury, {
      code: first,
      other: {
        ...tickets,
        value: ["N14"],
        spans: [[6, 9]],
        confidences: [0.94],
      },
    }),
  );
  for (const model of [liquid, "liquid/d1.2-ultra"]) {
    // Sources checked 2026-12-18 · dec.router.mixed
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "liquid-" + model,
      mixed,
      {
        model,
        state: source,
        questions: {
          closed: noul,
          fare: { type: "extract_number", criteria: { null_threshold: 0.5 } },
          id: { ...ticket, criteria: { null_threshold: 0.7 } },
          ids: list,
        },
      },
      ok(model, { closed: judgment, fare: value, id: first, ids: tickets }),
    );
  }
  for (const [label, q] of Object.entries({
    decimal: { ...number, criteria: { decimals: 7 } },
    negative: { ...number, criteria: { decimals: -1 } },
    option: { ...number, criteria: { only: true } },
    unknown: { ...ticket, threshold: 1 },
    field: { type: "multi_extract_text", criteria: { items: "text" } },
    list: { ...list, criteria: { null_threshold: 0.7 } },
    horizon: {
      type: "extract_forecast",
      criteria: { ...forecast, horizon: 65 },
    },
    none: { type: "extract_forecast", criteria: estimate },
    zero: { type: "extract_forecast", criteria: { ...forecast, horizon: 0 } },
    step: { type: "extract_estimate", criteria: { ...estimate, step: 0 } },
    missing: { type: "extract_estimate", criteria: { min: 1 } },
    threshold: {
      type: "extract_estimate",
      criteria: { ...estimate, null_threshold: 0.6 },
    },
    limit: {
      type: "extract_forecast",
      criteria: { ...forecast, null_threshold: 0.4 },
    },
    instruction: { type: "extract_text", instructions: ["Find."] },
  }))
    // Sources checked 2026-12-18 · dec.router.extraction
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      prefix + "bad-field-" + label,
      fields,
      { model: cloud, state: source, questions: { item: q } },
      missing,
    );
  for (const [id, patch] of Object.entries({
    option: { provider: { options: { inception: { unknown: true } } } },
    date: { reference_date: date },
    top: { only: ["inception"] },
    type: { questions: { q: { type: "extract_date" } } },
  }))
    // Sources checked 2026-12-18 · dec.router.values
    // https://openrouter.ai/docs/guides/community/extractions
    yield routed(
      prefix + "bad-provider-" + id,
      values,
      { ...only, ...patch },
      missing,
    );
}
export function* routerValues(): Plan {
  yield* extraction();
  yield* assets();
  yield* variants();
}
