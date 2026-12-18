import { json, request, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { jpeg, png } from "../fixtures/media";

export const decisionsPath = "/api/v1/decisions";
const system = "/api/v1/systemone";
export const alpha = "/api/alpha/decisions";
export const jev = "typesafe/jev-1.14";
export const gemini = "google/gemini-decision-1";
export const heygen = "heygen/heygen-decision-1";
export const luna = "openai/gpt-6-luna-decisions";
export const systag = "dec.router.system";
export const decisions = "dec.router.decisions";
const evidence = "dec.router.evidence";
const limits = "dec.router.constraints";
export const state = "North pier is closed.";
export const noul = { type: "noul", instructions: "Is boarding suspended?" };
export const judgment = { type: "noul", noul: 0.974321 };
export const routeChoice = {
  type: "choice",
  instructions: "Select one desk.",
  criteria: { travel: "Departures", payments: null },
};
export const rating = {
  type: "score",
  instructions: "Rate delay.",
  criteria: ["None", "Brief", "Cancelled"],
};
export const id = "gen-dec-1798000000-northPier42";
export const trace = {
  trace_id: "63a43603fb99457dae1f907162130221",
  trace_name: "triage",
  span_name: "north",
  generation_name: "score",
  parent_span_id: "09123101abd45f00",
};
export const charges = {
  cost: 0.00000942,
  is_byok: false,
  cost_details: {
    upstream_inference_prompt_cost: 0.000009,
    upstream_inference_completions_cost: 0.00000042,
    upstream_inference_cost: 0.00000942,
  },
};
export const ok = (
  model: string,
  answers: Obj = { closed: judgment },
  extra: Obj = {},
) =>
  json({
    model,
    answers,
    usage: { input_tokens: 132, output_tokens: 0, ...charges },
    ...extra,
  });
export const fail = (message: string, code = 400, metadata: Obj = {}) =>
  json(
    { error: { code, message, metadata } },
    code,
    code === 429 ? { "retry-after": "3" } : {},
  );
export function routed(
  name: string,
  tags: string,
  body: Obj,
  offered: Reply,
  path = decisionsPath,
  note?: string,
) {
  const provider =
    path === system || path.endsWith("extractions")
      ? "system_one"
      : "openai_decisions";
  return single(
    "decision/router/" + name,
    tags,
    route(provider, String(body.model), {
      dialect: "openrouter",
      base: "/api",
    }),
    same(request(path, body), offered),
    note,
  );
}
const photo = png(1, 512);
const box = { type: "box", instructions: "Locate the left panel in ref-12." };
const direction = {
  type: "choice",
  choice: "travel",
  probabilities: { payments: 0.1, travel: 0.9 },
  confidence: 0.8,
};
const delay = {
  type: "score",
  score: 1.625,
  confidence: 0.4375,
  legend: { "0": "None", "1": "Brief", "2": "Cancelled" },
  probabilities: { "0": 0.125, "1": 0.125, "2": 0.75 },
};
const decision = {
  model: jev,
  state,
  questions: { closed: noul, desk: routeChoice, delay: rating },
};
const normal = { closed: judgment, desk: direction, delay };
function* common(): Plan {
  for (const [label, path] of Object.entries({
    system,
    stable: decisionsPath,
    alpha,
  })) {
    const root = label + "/";
    const tags =
      path === system
        ? systag
        : decisions + (path === alpha ? " dec.router.alpha" : "");
    // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(root + "minimal", tags, decision, ok(jev, normal), path);
    const input = {
      ...decision,
      session_id: "s".repeat(256),
      user: "u".repeat(256),
      trace,
      state: {
        prompt: state,
        references: [{ code: 0, label: "North", active: false }, null],
      },
      provider: {
        order: ["typesafe"],
        only: ["typesafe"],
        allow_fallbacks: false,
        data_collection: "deny",
        require_parameters: true,
      },
      questions: {
        ...decision.questions,
        sensitive: {
          ...noul,
          criteria: { true: ["Yes"], false: { test: "Other" } },
        },
      },
    };
    // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/decisions
    yield routed(
      root + "routed",
      tags,
      input,
      ok(
        "typesafe/jev-1.14-20261014",
        {
          desk: direction,
          sensitive: { type: "refusal" },
          closed: judgment,
          delay,
        },
        {
          id,
          provider: "TypeSafe",
          usage: {
            input_tokens: 2160,
            output_tokens: 82,
            input_tokens_details: { cached_tokens: 1536 },
            ...charges,
            is_byok: true,
          },
        },
      ),
      path,
    );
    yield* commonAssets(path, root, tags);
    if (path === decisionsPath)
      // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
      // https://openrouter.ai/openapi.json
      // https://openrouter.ai/docs/guides/features/decisions
      yield routed(
        root + "predicate",
        tags,
        {
          model: jev,
          state,
          questions: {
            closed: {
              ...noul,
              type: "predicate",
              criteria: { true: "Yes", false: "No" },
            },
          },
        },
        ok(jev),
        path,
      );
    for (const status of [
      400, 401, 402, 403, 404, 408, 413, 422, 429, 499, 500, 502, 503, 504, 524,
      529,
    ])
      // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
      // https://openrouter.ai/openapi.json
      // https://openrouter.ai/docs/guides/features/decisions
      yield routed(
        root + "status-" + status,
        tags,
        decision,
        fail("Provider error.", status, { provider_name: "TypeSafe" }),
        path,
      );
  }
}

function* commonAssets(path: string, root: string, tags: string): Plan {
  const assets = {
    "ref-12": { type: "image", format: "png", data_base64: photo },
    logo: { format: "jpg", data_base64: jpeg },
  };
  const batch = {
    model: jev,
    state: ["Notice ref-12", { reference: "ref-12" }],
    assets,
    questions: {
      panel: box,
      closed: {
        ...noul,
        instructions: "Does logo match ref-12?",
        criteria: { true: { example: "logo" }, false: null },
      },
    },
  };
  // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
  // https://openrouter.ai/openapi.json
  // https://openrouter.ai/docs/guides/features/decisions
  yield routed(
    root + "assets",
    tags,
    batch,
    ok(jev, {
      closed: judgment,
      panel: {
        type: "box",
        box: { left: 0, top: 0, right: 0.33203125, bottom: 1 },
        confidence: 0.678,
      },
    }),
    path,
  );
  // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
  // https://openrouter.ai/openapi.json
  // https://openrouter.ai/docs/guides/features/decisions
  yield routed(
    root + "older-jev",
    tags,
    { ...batch, model: "typesafe/jev-1.13" },
    fail("Box requires a newer model."),
    path,
  );
  const sparse = {
    closed: { ...judgment, confidence: 0.974321 },
    desk: { type: "choice", choice: "travel" },
    delay: { type: "score", score: 1.625 },
  };
  // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
  // https://openrouter.ai/openapi.json
  // https://openrouter.ai/docs/guides/features/decisions
  yield routed(
    root + "sparse",
    tags,
    { ...decision, model: "fixture/sparse" },
    ok("fixture/sparse", sparse),
    path,
  );
  const multiple = {
    ...decision,
    model: "fixture/multi-choice",
    questions: {
      effects: {
        type: "multi_choice",
        instructions: "Select all effects.",
        criteria: {
          delays: "Delay",
          refunds: "Reimbursement",
          injury: "Injury",
        },
      },
    },
  };
  if (path === decisionsPath)
    for (const n of [0, 2])
      // Sources checked 2026-12-18 · dec.router.evidence
      // https://openrouter.ai/docs/guides/features/decisions-schema
      yield routed(
        root + "multi-" + n,
        evidence,
        multiple,
        ok(multiple.model, {
          effects: n
            ? {
                type: "multi_choice",
                choices: ["refunds", "delays"],
                confidence: 0.77,
                probabilities: { refunds: 0.84, delays: 0.98, injury: 0.16 },
              }
            : { type: "multi_choice", choices: [] },
        }),
        path,
        "The guide lists this shape. The mock exposes an independent selection per option.",
      );
  if (path === system)
    for (const alias of ["jev-1.13", "jev-latest"])
      // Sources checked 2026-12-18 · dec.router.system dec.router.decisions dec.router.alpha
      // https://openrouter.ai/openapi.json
      // https://openrouter.ai/docs/guides/features/decisions
      yield routed(
        root + "alias-" + alias,
        tags,
        { ...decision, model: alias },
        ok(alias, normal),
        path,
      );
}

function* citations(): Plan {
  const model = "fixture/langsmith";
  const messages = [
    { role: "user", content: "Refund please." },
    {
      role: "assistant",
      content: [
        {
          type: "tool_call",
          name: "refund",
          args: { order: { amount: "25" } },
        },
        { type: "text", text: "Issued." },
      ],
    },
  ];
  const first = {
    text: "Refund",
    start: 8,
    end: 14,
    score: 0.97,
    sources: [{ message: 0, path: ["content"], start: 0, end: 6 }],
    native_sources: [{ message: 0, block: null, start: 0, end: 6 }],
  };
  const amount = buildCitationsAmount();
  const partial = {
    text: "Issued.",
    start: 58,
    end: 65,
    score: 0.55,
    sources: [],
    native_sources: [
      { message: 1, block: 1, start: 0 },
      { message: 1, block: 1, end: 7 },
      { message: 0, block: null },
    ],
  };
  const block = {
    text: "Issued",
    start: 58,
    end: 64,
    score: 0.61,
    sources: [{ message: 1, block: 1, start: 0, end: 6 }],
  };
  const annotations = [
    {
      type: "url_citation",
      url_citation: {
        url: "https://example.invalid/review?x=1",
        title: "Review",
        content: "Refund requested.",
      },
    },
    {
      type: "url_citation",
      url_citation: { url: "https://example.invalid/other" },
    },
  ];
  for (const [name, path] of Object.entries({ system, main: decisionsPath })) {
    const input = { ...decision, state: messages, model };
    // Sources checked 2026-12-18 · dec.router.evidence dec.router.system
    // https://openrouter.ai/docs/guides/features/decisions-schema
    // https://openrouter.ai/openapi.json
    yield routed(
      "citations/" + name,
      evidence + " " + systag,
      input,
      ok(
        model,
        {
          closed: { ...judgment, evidence: [first, partial, block] },
          desk: { ...direction, evidence: [amount] },
          delay: { ...delay, evidence: [] },
        },
        { id, annotations },
      ),
      path,
      "The mock reports both formatted input ranges and original message references.",
    );
    // Sources checked 2026-12-18 · dec.router.evidence
    // https://openrouter.ai/docs/guides/features/decisions-schema
    yield routed(
      "citations/path-" + name,
      evidence,
      { ...input, state: [{ notice: state }, { content: "Refund please." }] },
      ok(model, {
        ...normal,
        delay: {
          ...delay,
          evidence: [
            {
              text: "Refund",
              start: 55,
              end: 61,
              score: 0.9,
              sources: [{ path: [1, "content"], start: 0, end: 6 }],
            },
          ],
        },
      }),
      path,
    );
  }
}

function buildCitationsAmount() {
  const amount = {
    text: "25",
    start: 48,
    end: 50,
    score: 0.84,
    sources: [
      {
        message: 1,
        path: ["content", 0, "args", "order", "amount"],
        start: 0,
        end: 2,
      },
    ],
    native_sources: [
      {
        message: 1,
        block: 0,
        path: ["args", "order", "amount"],
        start: 0,
        end: 2,
      },
    ],
  };
  return amount;
}

function* restrictions(): Plan {
  const tags = limits + " " + systag;
  for (const [model, keys] of [
    [gemini, ["a.b", "q".repeat(65)]],
    ["fixture/parallel-fast", ["a.b", "two words"]],
    [heygen, ["a:b", " x", "x ", "a\nb"]],
  ] as const) {
    for (const [i, name] of keys.entries())
      // Sources checked 2026-12-18 · dec.router.constraints dec.router.system
      // https://openrouter.ai/docs/guides/features/decisions-schema
      // https://openrouter.ai/openapi.json
      yield routed(
        "key/" + model + "-" + i,
        tags,
        { model, state, questions: { [name]: noul } },
        fail("Invalid question key."),
      );
  }
  // Sources checked 2026-12-18 · dec.router.constraints
  // https://openrouter.ai/docs/guides/features/decisions-schema
  yield routed(
    "key/heygen-internal",
    limits,
    { model: heygen, state, questions: { "two words": noul } },
    ok(heygen, { "two words": judgment }),
  );
  for (const n of [64, 65]) {
    let value: unknown = "cancelled";
    for (let i = 0; i < n; i++) value = i % 2 ? [value] : { child: value };
    for (const [label, patch] of Object.entries({
      state: { state: value },
      instructions: { questions: { closed: { ...noul, instructions: value } } },
      criteria: {
        questions: { closed: { ...noul, criteria: { true: value } } },
      },
    }))
      // Sources checked 2026-12-18 · dec.router.constraints dec.router.system
      // https://openrouter.ai/docs/guides/features/decisions-schema
      // https://openrouter.ai/openapi.json
      yield routed(
        "depth/" + label + "-" + n,
        tags,
        { model: jev, state, questions: { closed: noul }, ...patch },
        n === 64 ? ok(jev) : fail("Too many levels in " + label + "."),
        system,
      );
  }
  const valid = { data_base64: photo, format: "png" };
  for (const [name, patch] of Object.entries({
    session: { session_id: "s".repeat(257) },
    user: { user: "u".repeat(257) },
    questions: { questions: {} },
    missingUse: { assets: { "unused-1": valid } },
    keyOnly: { state: { token: "north" }, assets: { token: valid } },
    empty: { assets: { " ": valid } },
    media: { assets: { North: { ...valid, type: "audio" } } },
    prefix: {
      assets: {
        North: { format: "png", data_base64: "data:image/png;base64," + photo },
      },
    },
    extra: { assets: { North: { ...valid, filename: "note.png" } } },
    whitespace: {
      assets: { North: { format: "png", data_base64: photo + "\n" } },
    },
  }))
    // Sources checked 2026-12-18 · dec.router.constraints dec.router.system
    // https://openrouter.ai/docs/guides/features/decisions-schema
    // https://openrouter.ai/openapi.json
    yield routed(
      "error/" + name,
      tags,
      { ...decision, ...patch },
      fail("Invalid System One input."),
      system,
    );
}
export function* routerDecisions(): Plan {
  yield* common();
  yield* citations();
  yield* restrictions();
}
