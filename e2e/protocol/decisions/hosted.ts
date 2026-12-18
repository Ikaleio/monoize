import {
  type Pair,
  json,
  request,
  type Headers,
  type Obj,
  type Reply,
  type Request,
} from "../contract";
import { dialogue, route, same, single, type Plan } from "../examples";
import { jpeg, paddedPNG, png, pngURI, uri, webp } from "../fixtures/media";
import { jevPath } from "./jev";

const native = "dec.hosted.answers";
const fields = "dec.hosted.fields";
const identity = "dec.hosted.identity";
const retry = "dec.hosted.idempotency";
const errors = "dec.hosted.errors";
const extraction = "dec.hosted.clairic";
const model = "jev";
const imageModel = "clef";
const claimant = "clairic";
const state = "Ticket A17 needs a refund.";
const query = { type: "noul", instructions: "Refund requested?" };
const questions = { refund: query };
const answers = { refund: { type: "noul", noul: 0.9982 } };
const standard = { model, state, questions };
const id = "req_sys_017";
const key = "78e51ca2-7366-4ad5-97e1-689df0207ef1";
const headers = { "idempotency-key": key };
const rates = {
  "x-ratelimit-limit": "120",
  "x-ratelimit-remaining": "12",
  "x-ratelimit-reset": "1798000440",
};
const provider = {
  "x-upstream-request-id": "up_sys_14",
  "x-typesafe-request-id": "up_sys_14",
  "x-upstream-ratelimit-limit": "200",
  "x-upstream-ratelimit-remaining": "57",
  "x-upstream-ratelimit-reset": "1798000441",
};
const tracking = { ...rates, "cache-control": "no-store", "x-request-id": id };
const modes = [
  "typesafe-native",
  "cloudflare-workers",
  "openrouter-adapted",
  "legacy-cache",
] as const;
type Mode = (typeof modes)[number];
const success = (mode: Mode, extra: Headers = {}) => ({
  ...tracking,
  "x-system-one-credits": "1",
  "x-system-one-response-mode": mode,
  ...extra,
});
const original = success("typesafe-native", provider);
// This catalog charges one credit per question or extraction request within its single billing block.
const billed = (n: number) => ({
  ...original,
  "x-system-one-credits": String(n),
});
const replay = {
  ...original,
  "x-system-one-credits": "0",
  "x-idempotency-replayed": "true",
  "x-ratelimit-remaining": "11",
};
const modelReply = {
  model: "jev-1.14.0",
  answers,
  usage: { input_tokens: 120, output_tokens: 0 },
};
const initial = json(modelReply, 200, original);
const cached = json(modelReply, 200, replay);
const target = (model: string) =>
  route("system_one", model, { dialect: "openai" });
const prefix = (s: string) => "decision/hosted/" + s;
const send = (body: Obj, options: Partial<Request> = {}) =>
  request(jevPath, body, options);
function sample(
  name: string,
  tag: string,
  body: Obj,
  reply: Reply,
  options: Partial<Request> = {},
  note?: string,
) {
  return single(
    prefix(name),
    tag,
    target(String(body.model ?? model)),
    same(send(body, options), reply),
    note,
  );
}
function platform(code: string, status = 422, headers: Headers = {}): Reply {
  const request_id = "req_sys_err_31";
  const unsettled = code === "request_reconciliation_pending";
  const reply = json(
    {
      request_id,
      error: { code, message: "Synthetic service error.", request_id },
    },
    status,
    {
      ...tracking,
      "x-request-id": request_id,
      "x-system-one-error-code": code,
      "x-system-one-error-source": "platform",
      ...(!unsettled ? { "x-system-one-credits": "0" } : {}),
      ...headers,
    },
  );
  if (status === 401)
    reply.headers!["www-authenticate"] = 'Bearer realm="System One"';
  if (unsettled) reply.absentHeaders = ["x-system-one-credits"];
  return reply;
}
const reject = () => platform("invalid_request");
const one = png(1, 512);
const two = { mediaType: "image/jpeg", base64: jpeg };
const first = { mediaType: "image/png", base64: one };
const image = { ...standard, model: imageModel, images: [first, two] };
const vision = json(
  {
    model: imageModel,
    answers,
    usage: { input_tokens: 1093, output_tokens: 0 },
  },
  200,
  success("cloudflare-workers"),
);
const choice = {
  type: "choice",
  instructions: "Route the ticket.",
  criteria: { sales: "New purchase", support: "Refund" },
};
const score = {
  type: "score",
  instructions: "Rate urgency.",
  criteria: ["Low", "Medium", "High"],
};
const mixed = {
  ...standard,
  questions: { ...questions, route: choice, level: score },
};
const scored = {
  ...answers,
  route: {
    type: "choice",
    choice: "support",
    probabilities: { sales: 0.1, support: 0.9 },
    confidence: 0.8,
  },
  level: {
    type: "score",
    score: 1.6,
    probabilities: { "0": 0.1, "1": 0.2, "2": 0.7 },
    legend: { "0": "Low", "1": "Medium", "2": "High" },
    confidence: 0.4,
  },
};

function* profiles(): Plan {
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "minimal",
    native,
    standard,
    json({ model, answers }, 200, original),
    {
      absentHeaders: ["idempotency-key"],
    },
  );
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "preserve-json",
    native,
    standard,
    {
      raw: '{ "model":"jev-1.14.0", "answers":{"refund":{"type":"noul","noul":0.9982000000000000001}} }\n',
      headers: { ...original, "content-type": "application/json" },
    },
    {},
    "The typesafe-native profile preserves JSON text and decimal precision.",
  );
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "native",
    native,
    mixed,
    json(
      {
        ...modelReply,
        answers: scored,
        request_id: "provider_opaque",
        replayed: false,
        billing: { source: "model" },
        warnings: [{ code: "review" }, "uncertain"],
      },
      200,
      billed(3),
    ),
  );
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "nullable",
    native,
    {
      model,
      state: null,
      questions: {
        refund: {
          type: "noul",
          instructions: null,
          criteria: { true: "Requires a refund" },
        },
        route: { type: "choice", criteria: { a: null } },
      },
    },
    json(
      {
        model,
        answers: {
          ...answers,
          route: {
            type: "choice",
            choice: "a",
            confidence: 1,
            probabilities: { a: 1 },
          },
        },
        usage: { input_tokens: null, output_tokens: 0 },
      },
      200,
      billed(2),
    ),
    {},
    "The hosted mock enables the nullable TypeSafe schema.",
  );
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "configured-default",
    native,
    { state, questions },
    initial,
    {},
    "The deployment resolves an omitted model. The provider receives the original body.",
  );
  yield* profilesNoDefault();
}

function* profilesNoDefault(): Plan {
  // Sources checked 2026-12-18 · dec.hosted.errors
  // https://docs.system-one.dev/en/docs/api/errors
  // https://docs.system-one.dev/en/docs/api
  yield sample(
    "no-default",
    errors,
    { state, questions },
    reject(),
    {},
    "No hosted default is available.",
  );
  for (const images of [
    [],
    [pngURI(one)],
    [first, two],
    [uri("image/webp", webp), two, first, pngURI(one)],
  ])
    // Sources checked 2026-12-18 · dec.hosted.answers
    // https://system-one.dev/openapi.json
    yield sample(
      "media/" + images.length,
      native,
      { ...image, images },
      vision,
    );
  // Sources checked 2026-12-18 · dec.hosted.answers
  // https://system-one.dev/openapi.json
  yield sample(
    "workers",
    native,
    { ...mixed, model: "clef-flash", images: [first] },
    json(
      {
        model: "clef-flash",
        answers: scored,
        rounding: { probabilityDecimals: 4, scoreDecimals: 4 },
        warnings: [],
        usage: { input_tokens: 812, output_tokens: null },
      },
      200,
      success("cloudflare-workers", { "x-system-one-credits": "3" }),
    ),
  );
  const adapted = { ...mixed, model: "fixture-routed" };
  for (const [name, values] of Object.entries({
    omitted: {
      ...answers,
      route: { type: "choice", choice: "support" },
      level: { type: "score", score: 1.6 },
    },
    partial: {
      ...answers,
      route: {
        type: "choice",
        choice: "support",
        probabilities: scored.route.probabilities,
      },
      level: { type: "score", score: 1.6, confidence: 0.4 },
    },
    full: scored,
  }))
    // Sources checked 2026-12-18 · dec.hosted.answers
    // https://system-one.dev/openapi.json
    yield sample(
      "adapted/" + name,
      native,
      adapted,
      json(
        { model: "fixture-provider", answers: values },
        200,
        success("openrouter-adapted", { "x-system-one-credits": "3" }),
      ),
    );
  // Sources checked 2026-12-18 · dec.hosted.answers dec.hosted.idempotency
  // https://system-one.dev/openapi.json
  yield sample(
    "legacy",
    native + " " + retry,
    standard,
    json({ model, answers, historical_record: "unversioned" }, 200, {
      ...replay,
      "x-system-one-response-mode": "legacy-cache",
    }),
    { headers },
    "A successful replay can recover a record that predates versioned responses.",
  );
}

function* recovery(): Plan {
  const name = (s: string) => prefix("recovery/" + s);
  const tag = retry + " " + identity;
  const requestWithKey = (body: Obj) => send(body, { headers });
  const operation = requestWithKey(standard);
  const first = same(operation, initial);
  const conflict = platform("idempotency_conflict", 409, {
    "x-ratelimit-remaining": "10",
  });
  const rawAnswer =
    '{ "model":"jev-1.14.0","answers":{"refund":{"type":"noul","noul":0.9982000000000000001}} }\n';
  // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/api/idempotency
  yield dialogue(name("replay-exact"), tag, "json", target(model), [
    same(operation, {
      raw: rawAnswer,
      status: 201,
      headers: { ...original, "content-type": "application/json" },
      absentHeaders: ["x-idempotency-replayed"],
    }),
    same(operation, {
      raw: rawAnswer,
      status: 201,
      headers: { ...replay, "content-type": "application/json" },
    }),
  ]);
  // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/api/idempotency
  yield dialogue(
    name("default-to-explicit"),
    tag,
    "json",
    target(model),
    [
      same(requestWithKey({ state, questions }), initial),
      same(operation, cached),
    ],
    "The origin resolves the default to jev before comparing the retained request.",
  );
  // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/api/idempotency
  yield dialogue(
    name("replay"),
    tag,
    "json",
    target(model),
    [
      first,
      same(requestWithKey({ questions, state, model }), cached),
      same(
        requestWithKey({ ...standard, state: state + " New evidence." }),
        conflict,
      ),
      same(operation, {
        ...cached,
        headers: { ...replay, "x-ratelimit-remaining": "9" },
      }),
    ],
    "Same canonical object, replayed provider result. A conflicting operation does not replace the retained answer.",
  );
  const raw = (value: string) =>
    request(jevPath, undefined, {
      headers,
      raw:
        '{"state":{"total":' +
        value +
        '},"model":"jev","questions":' +
        JSON.stringify(questions) +
        "}",
      numericJSON: true,
    });
  for (const [label, a, b, equivalent] of [
    ["wide", "9007199254740993", "9007199254740992", false],
    ["subnormal", "1e-400", "0", false],
    ["scale", "10.000e-1", "1", true],
    ["exact", "9007199254740993.00", "900719925474099300e-2", true],
  ] as const)
    // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/api/idempotency
    yield dialogue(name(label), tag, "json", target(model), [
      same(raw(a), initial),
      same(raw(b), equivalent ? cached : conflict),
    ]);
  yield* recoveryRetained(
    name,
    tag,
    requestWithKey,
    operation,
    first,
    conflict,
  );
  for (const [label, value, valid] of [
    ["one", "a", true],
    ["max", "A.-:_".padEnd(128, "x"), true],
    ["long", "a".repeat(129), false],
    ["first", "_op", false],
    ["space", "a b", false],
  ] as const)
    // Sources checked 2026-12-18 · dec.hosted.idempotency
    // https://system-one.dev/openapi.json
    yield sample(
      "key/" + label,
      retry,
      standard,
      valid ? initial : platform("invalid_idempotency_key"),
      {
        headers: { "idempotency-key": value },
      },
    );
}

function* recoveryRetained(
  name: (s: string) => string,
  tag: string,
  requestWithKey: (body: Obj) => Request,
  operation: Request,
  first: Pair,
  conflict: Reply,
): Plan {
  const scoredAnswer = json({ ...modelReply, answers: scored }, 200, billed(3));
  for (const [id, before, after, start] of [
    [
      "null",
      standard,
      { ...standard, questions: { refund: { ...query, criteria: null } } },
      initial,
    ],
    ["empty-images", standard, { ...standard, images: [] }, initial],
    ["order", image, { ...image, images: [two, image.images[0]] }, vision],
    [
      "replace",
      image,
      { ...image, images: [{ ...image.images[0], base64: png(2, 512) }, two] },
      vision,
    ],
    ["representation", image, { ...image, images: [pngURI(one), two] }, vision],
    [
      "rubric",
      mixed,
      {
        ...mixed,
        questions: {
          ...mixed.questions,
          level: { ...score, criteria: ["High", "Medium", "Low"] },
        },
      },
      scoredAnswer,
    ],
  ] as const)
    // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/api/idempotency
    yield dialogue(name(id), tag, "json", target(before.model), [
      same(requestWithKey(before), start),
      same(requestWithKey(after), conflict),
    ]);
  const versions = target(model);
  versions.models = { "jev-1.14.0": "jev-1.14.0" };
  // Sources checked 2026-12-18 · dec.hosted.idempotency dec.hosted.identity
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/api/idempotency
  yield dialogue(
    name("resolved-id"),
    tag,
    "json",
    versions,
    [
      first,
      same(requestWithKey({ ...standard, model: "jev-1.14.0" }), conflict),
    ],
    "An explicit alias and its resolved model are distinct request values.",
  );
  const pending = platform("request_in_progress", 409, { "retry-after": "2" });
  // Sources checked 2026-12-18 · dec.hosted.idempotency
  // https://system-one.dev/openapi.json
  yield dialogue(
    name("pending"),
    retry,
    "json",
    target(model),
    [same(operation, pending), same(operation, cached)],
    "The origin has an in-progress operation at the start. Advance its state between requests without waiting for a real clock.",
  );
  // Sources checked 2026-12-18 · dec.hosted.idempotency
  // https://system-one.dev/openapi.json
  yield dialogue(name("failed"), retry, "json", target(model), [
    same(operation, platform("provider_timeout", 504)),
    same(operation, platform("idempotency_failed", 409)),
  ]);
  for (const [label, reply] of Object.entries({
    expired: platform("idempotency_expired", 410),
    abandoned: platform("request_expired", 409),
    pending: platform("request_reconciliation_pending", 503),
  }))
    // Sources checked 2026-12-18 · dec.hosted.idempotency
    // https://system-one.dev/openapi.json
    yield sample(
      "retained/" + label,
      retry,
      standard,
      reply,
      { headers },
      "The provider starts with a retained operation. This checks the wire outcome only.",
    );
  // Sources checked 2026-12-18 · dec.hosted.idempotency
  // https://system-one.dev/openapi.json
  yield dialogue(
    name("outside-window"),
    retry,
    "json",
    target(model),
    [
      first,
      same(
        operation,
        json(modelReply, 200, {
          ...original,
          "x-request-id": "req_sys_018",
          "x-upstream-request-id": "up_sys_15",
          "x-typesafe-request-id": "up_sys_15",
          "x-ratelimit-reset": "1798086960",
        }),
      ),
    ],
    "The mock advances beyond the recovery window. The same key can now identify a new evaluation.",
  );
}

function* clairic(): Plan {
  const tag = fields + " " + extraction;
  const { source, estimate, forecast, all, body, values, reply } =
    clairicSourceSetup();
  // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/sdk/clairic
  yield sample(
    "extract/all",
    tag,
    body,
    reply(values, {
      state_text: source,
      truncated: false,
      usage: {
        input_tokens: 312,
        output_tokens: 0,
        state_tokens: 105,
        schema_tokens: 207,
        passes: 2,
      },
    }),
    { headers },
    "Clairic only guarantees value. The mock supplies optional distribution fields using HTTP names.",
  );
  // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
  // https://system-one.dev/openapi.json
  // https://docs.system-one.dev/en/docs/sdk/clairic
  yield sample(
    "extract/image",
    tag,
    {
      model: claimant,
      state: "",
      fields: { fare: all.fare },
      images: [first, pngURI(one)],
    },
    reply(
      { fare: { value: null } },
      { truncated: true, usage: { input_tokens: 500, image_tokens: 484 } },
    ),
  );
  for (const n of [64, 65, 128]) {
    const label = "k".repeat(n);
    // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/sdk/clairic
    yield sample(
      "extract/name-" + n,
      tag,
      {
        model: claimant,
        state: source,
        fields: { [label]: { type: "text", null_threshold: 0.5 } },
      },
      reply({ [label]: { value: "N27", p_null: 0.5, span: [0, 3] } }),
      {},
      "The HTTP profile accepts 128 characters. A probability exactly at the threshold retains the value.",
    );
  }
  for (const horizon of [1, 64]) {
    const range = { ...forecast, horizon, scale: "log", min: 1, max: 1000 };
    // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/sdk/clairic
    yield sample(
      "extract/range-" + horizon,
      tag,
      { model: claimant, fields: { passengers: range }, state: source },
      reply({
        passengers: {
          value: Array.from({ length: horizon }, (_, i) => 20 + i),
        },
      }),
    );
  }
  yield* clairicExtractUnit(tag, reply);
  for (const [id, patch] of Object.entries({
    field: { fields: { q: { type: "url" } } },
    unknown: { fields: { q: { type: "text", extension: true } } },
    empty: { fields: {} },
    name: { fields: { ["n".repeat(129)]: all.date } },
    state: { state: "" },
    invalid: { state: { receipt: "N27" } },
    date: { reference_date: "12/18" },
    both: { questions },
    decision: { model },
  }))
    // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/sdk/clairic
    yield sample("extract/error-" + id, tag, { ...body, ...patch }, reject());
  for (const [id, spec] of Object.entries({
    low: { ...forecast, horizon: 0 },
    high: { ...forecast, horizon: 65 },
    scale: { ...estimate, scale: "bad" },
    threshold: { type: "number", null_threshold: 0 },
    decimals: { type: "number", decimals: 7 },
    list: { type: "list" },
  }))
    // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/sdk/clairic
    yield sample(
      "extract/model-error-" + id,
      tag,
      { ...body, fields: { q: spec } },
      upstreamError(422, true),
      {},
      "Provider validation can reject field-specific values after the platform accepts a known field name.",
    );
}

function clairicSourceSetup() {
  const source =
    "N27, N14. Fare 12.50 USD. Arrive Dec 23 at 09:30. Journey 45 minutes. 20 travelers.";
  const estimate = {
    type: "estimate",
    min: 1,
    max: 100,
    unit: "people",
    step: 1,
    scale: "linear",
  };
  const forecast = {
    ...estimate,
    type: "forecast",
    horizon: 2,
    interval: "day",
  };
  const all = {
    ticket: {
      type: "text",
      instructions: "First ticket number",
      null_threshold: 0.75,
    },
    missing: { type: "text", instructions: "Invoice number" },
    fare: { type: "number", decimals: 2, unit: "USD" },
    travelers: { type: "number", integer: true },
    date: { type: "date" },
    clock: { type: "time" },
    arrival: { type: "datetime" },
    elapsed: { type: "duration", unit: "hours", decimals: 2 },
    tickets: { type: "list", items: "text" },
    fares: { type: "list", items: "number", unit: "USD", decimals: 2 },
    dates: { type: "list", items: "date" },
    estimate,
    forecast,
  };
  const body = {
    model: claimant,
    state: source,
    fields: all,
    reference_date: "2026-12-18",
    options: {
      null_threshold: 0.5,
      return_state_text: true,
      include_quantiles: true,
    },
  };
  const quantiles = Array.from(
    { length: 99 },
    (_, i) => 11 + Math.floor(i / 5),
  );
  const distribution = {
    value: 20,
    median: 20,
    mean: 20.4,
    p10: 12,
    p90: 28,
    p_below: 0,
    p_above: 0,
    quantiles,
  };
  const values = {
    ticket: {
      value: "N27",
      guess: "N27",
      span: [0, 3],
      confidence: 0.94,
      p_null: 0.06,
    },
    missing: {
      value: null,
      guess: "N14",
      span: [5, 8],
      confidence: 0.05,
      p_null: 0.95,
    },
    fare: { value: 12.5 },
    travelers: { value: 20 },
    date: { value: "2026-12-23" },
    clock: { value: "09:30:00" },
    arrival: { value: "2026-12-23T09:30:00" },
    elapsed: { value: 0.75 },
    tickets: {
      value: ["N27", "N14"],
      spans: [
        [0, 3],
        [5, 8],
      ],
    },
    fares: { value: [12.5] },
    dates: { value: ["2026-12-23"] },
    estimate: distribution,
    forecast: {
      value: [20, 20],
      steps: [distribution, { ...distribution, mean: 20.6 }],
    },
  };
  const reply = (answers: Obj, other: Obj = {}) =>
    json(
      { model: claimant, answers, ...other },
      200,
      success("cloudflare-workers"),
    );
  return { source, estimate, forecast, all, body, values, reply };
}

function* clairicExtractUnit(
  tag: string,
  reply: (answers: Obj, other?: Obj) => Reply,
): Plan {
  for (const unit of [
    "seconds",
    "minutes",
    "hours",
    "days",
    "weeks",
    "months",
    "years",
  ])
    // Sources checked 2026-12-18 · dec.hosted.fields dec.hosted.clairic
    // https://system-one.dev/openapi.json
    // https://docs.system-one.dev/en/docs/sdk/clairic
    yield sample(
      "extract/unit-" + unit,
      tag,
      {
        model: claimant,
        state: "Delay of 2 " + unit,
        fields: { wait: { type: "duration", unit, integer: true } },
      },
      reply({ wait: { value: 2 } }),
    );
}

function upstreamError(status: number, extraction = false) {
  const code = [429, 529].includes(status)
    ? "provider_busy"
    : [400, 422].includes(status)
      ? "provider_rejected_request"
      : "provider_unavailable";
  const reply = json(
    {
      detail: {
        location: extraction ? ["fields", "q"] : ["questions", "refund"],
        explanation: "Model service rejected the request.",
      },
    },
    status,
    {
      ...(extraction ? success("cloudflare-workers") : original),
      "x-system-one-credits": "0",
      "x-system-one-error-source": "upstream",
      "x-system-one-error-code": code,
      ...(status === 429
        ? { "retry-after": "Fri, 18 Dec 2026 05:03:00 GMT" }
        : status === 529
          ? { "retry-after": "9" }
          : {}),
    },
  );
  if (status === 401) reply.absentHeaders = ["www-authenticate"];
  return reply;
}
function* failures(): Plan {
  const tag = errors + " " + retry;
  for (const status of [400, 401, 403, 422, 429, 502, 529])
    // Sources checked 2026-12-18 · dec.hosted.errors dec.hosted.idempotency
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    // https://system-one.dev/openapi.json
    yield sample("upstream/" + status, tag, standard, upstreamError(status));
  for (const [status, code] of [
    [401, "invalid_api_key"],
    [402, "insufficient_credits"],
    [403, "account_disabled"],
    [422, "unsupported_model"],
    [429, "rate_limit_exceeded"],
    [499, "request_cancelled"],
    [500, "internal_error"],
    [502, "invalid_provider_response"],
    [503, "provider_not_configured"],
    [503, "provider_configuration_error"],
    [504, "provider_timeout"],
  ] as const) {
    // Sources checked 2026-12-18 · dec.hosted.errors dec.hosted.idempotency
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    // https://system-one.dev/openapi.json
    yield sample(
      "platform/" + code,
      tag,
      code === "unsupported_model"
        ? { ...standard, model: "fixture-missing" }
        : standard,
      platform(
        code,
        status,
        status === 429
          ? { "x-ratelimit-remaining": "0", "retry-after": "12" }
          : {},
      ),
    );
  }
  for (const [name, body] of Object.entries({
    array: [{ message: "Invalid credentials." }],
    number: 1,
    flag: false,
    absent: null,
    text: "Failure",
  }))
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield sample("upstream/raw-" + name, errors, standard, {
      ...upstreamError(502),
      body,
    });
  for (const extra of [0, 1]) {
    const images = [4194304, 2097152, 2097152 + extra].map((size, i) => ({
      ...first,
      base64: paddedPNG(size, i + 1),
    }));
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield sample(
      "total-images/" + extra,
      errors,
      { ...image, images },
      extra ? reject() : vision,
    );
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield sample(
      "image-wire/" + extra,
      errors,
      image,
      extra ? platform("request_too_large", 413) : vision,
      {
        raw: JSON.stringify(image).padEnd(13631488 + extra),
      },
    );
  }
  yield* failuresType();
}

function* failuresType(): Plan {
  const raw = (
    name: string,
    value: string,
    reply: Reply,
    options: Partial<Request> = {},
  ) =>
    single(
      prefix("wire/" + name),
      errors,
      target(model),
      same(request(jevPath, undefined, { raw: value, ...options }), reply),
    );
  const data = JSON.stringify(standard);
  // Sources checked 2026-12-18 · dec.hosted.errors
  // https://docs.system-one.dev/en/docs/api/errors
  // https://docs.system-one.dev/en/docs/api
  yield raw("type", data, platform("unsupported_media_type", 415), {
    headers: { "content-type": "text/plain" },
  });
  for (const key of ['"state"', '"sta\\u0074e"'])
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield raw(
      key.includes("\\") ? "escaped" : "duplicate",
      "{" + key + ':"Other",' + data.slice(1),
      platform("invalid_json", 400),
    );
  for (const n of [65536, 65537])
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield raw(
      "bytes-" + n,
      data.padEnd(n),
      n === 65536 ? initial : platform("request_too_large", 413),
    );
  for (const n of [32, 33]) {
    let state: unknown = "Text";
    for (let i = 1; i < n; i++) state = [state];
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield sample(
      "depth/" + n,
      errors,
      { ...standard, state },
      n === 32 ? initial : reject(),
      {},
      "The mock counts the outer object as depth one.",
    );
  }
  yield* failuresCount();
}

function* failuresCount(): Plan {
  for (const n of [0, 1, 32, 33]) {
    const keys = Array.from({ length: n }, (_, i) => "q_" + i);
    // Sources checked 2026-12-18 · dec.hosted.answers
    // https://system-one.dev/openapi.json
    yield sample(
      "count/" + n,
      native,
      {
        ...standard,
        questions: Object.fromEntries(keys.map((k) => [k, query])),
      },
      n > 0 && n <= 32
        ? json(
            {
              model,
              answers: Object.fromEntries(keys.map((k) => [k, answers.refund])),
            },
            200,
            billed(n),
          )
        : reject(),
    );
  }
  for (const n of [1, 2, 255, 256]) {
    const keys = Array.from({ length: n }, (_, i) => "dock" + i);
    const route = {
      ...choice,
      criteria: Object.fromEntries(keys.map((key) => [key, null])),
    };
    const reply = json(
      {
        model: imageModel,
        answers: {
          dock: {
            type: "choice",
            choice: "dock0",
            probabilities: Object.fromEntries(
              keys.map((key, i) => [key, i === 0 ? 1 : 0]),
            ),
            confidence: 1,
          },
        },
      },
      200,
      vision.headers,
    );
    // Sources checked 2026-12-18 · dec.hosted.answers
    // https://system-one.dev/openapi.json
    yield sample(
      "choice/" + n,
      native,
      { ...image, questions: { dock: route } },
      n < 2 || n > 255 ? reject() : reply,
    );
  }
  for (const n of [1, 2, 10, 11]) {
    const levels = Array.from({ length: n }, (_, i) => "Level " + i);
    const reply = json(
      {
        model,
        answers: {
          severity: {
            type: "score",
            score: 0,
            confidence: 1,
            legend: { ...levels },
            probabilities: Object.fromEntries(
              levels.map((_, i) => [i, i === 0 ? 1 : 0]),
            ),
          },
        },
      },
      200,
      original,
    );
    // Sources checked 2026-12-18 · dec.hosted.answers
    // https://system-one.dev/openapi.json
    yield sample(
      "score/" + n,
      native,
      { ...standard, questions: { severity: { ...score, criteria: levels } } },
      n < 2 || n > 10 ? reject() : reply,
    );
  }
  for (const [label, extra] of Object.entries({
    required: { state: null },
    number: { state: 0 },
    instructions: { questions: { q: { type: "noul" } } },
    null: { questions: { q: { ...query, criteria: null } } },
    badKey: { questions: { "no space": query } },
    ext: { questions: { q: { ...query, criteria: { other: "No" } } } },
    remote: { images: ["https://example.invalid/a.jpg"] },
    base64: { images: [one] },
    badType: { images: [{ mediaType: "audio/wav", base64: one }] },
    invalid: { images: [{ ...first, base64: "YW I=" }] },
    count: { images: Array(5).fill(first) },
    big: { images: [{ ...first, base64: paddedPNG(4194305) }] },
  }))
    // Sources checked 2026-12-18 · dec.hosted.errors
    // https://docs.system-one.dev/en/docs/api/errors
    // https://docs.system-one.dev/en/docs/api
    yield sample("reject/" + label, errors, { ...image, ...extra }, reject());
}
export function* hostedDecisions(): Plan {
  yield* profiles();
  yield* recovery();
  yield* clairic();
  yield* failures();
}
