import { json, request, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import { jpeg, png, pngURI, uri, wave } from "../fixtures/media";

export const luna = "gpt-6-luna";
export const lunaPath = "/v1/decisions";
const target = route("openai_decisions", luna);
const inputTag = "dec.luna.input";
const partsTag = "dec.luna.parts";
const historyTag = "dec.luna.history";
const predicateTag = "dec.luna.predicate";
const choiceTag = "dec.luna.choice";
const scoreTag = "dec.luna.score";
const batchTag = "dec.luna.mixed";
const cacheTag = "dec.luna.cache";
const bounds = "dec.luna.boundaries";
const errors = "dec.luna.limits";
const evidence = "Two debit entries for ticket N27. Only one boarding pass.";
const check = {
  type: "predicate",
  instructions: "Is the same ticket charged twice?",
};
const answer = { type: "predicate", name: null, probability: 0.987654321 };
const mark = { mode: "explicit" };
const txt = (text: string) => ({ type: "input_text", text });
const data = (data: unknown) => ({ type: "input_json", data });
const img = (image_url: string, detail?: string | null) => ({
  type: "input_image",
  image_url,
  ...(detail === undefined ? {} : { detail }),
});
const note = (content: unknown) => ({ role: "user", content });
const attachment = pngURI(png(1, 320));
const reference = uri("image/jpeg", jpeg);
const publicPic = "https://example.invalid/piers/N%2F27.png?rev=4&copy=c%20d";
const make = (input: unknown, questions: Obj[] = [check], extra: Obj = {}) => ({
  model: luna,
  input,
  questions,
  ...extra,
});
export const lunaUsage = (
  input_tokens = 36,
  output_tokens = 2,
  reasoning_tokens = 0,
  cached_tokens = 0,
  cache_write_tokens = 0,
) => ({
  input_tokens,
  input_tokens_details: { cached_tokens, cache_write_tokens },
  output_tokens,
  output_tokens_details: { reasoning_tokens },
  total_tokens: input_tokens + output_tokens,
});
const complete = (answers: Obj[] = [answer], usage = lunaUsage()) =>
  json({ answers, model: luna, usage });
const native = (
  id: string,
  tags: string,
  body: Obj,
  offered: Reply,
  note?: string,
) =>
  single(
    "decision/luna/" + id,
    tags,
    target,
    same(request(lunaPath, body), offered),
    note,
  );
const invalid = (
  id: string,
  tags: string,
  body: Obj,
  param: string,
  message = "Invalid decision input.",
) =>
  native(
    "reject/" + id,
    errors + " " + tags,
    body,
    openaiError(
      "json",
      message,
      param,
      "invalid_value",
      400,
      "invalid_request_error",
      {
        "x-request-id": "req_luna_invalid",
      },
    ),
  );

const typed = {
  type: "choice",
  name: "action",
  instructions: "Which value appears in the ticket status?",
  choices: [
    { value: true },
    { value: "true", description: "Quoted value" },
    { value: false, description: "Boolean false" },
    { value: "false", description: "" },
  ],
};
const selection = {
  type: "choice",
  name: "action",
  choice: false,
  confidence: 0.69,
  probabilities: [
    { value: true, probability: 0.03 },
    { value: "true", probability: 0.14 },
    { value: false, probability: 0.8 },
    { value: "false", probability: 0.03 },
  ],
};
const scale = {
  type: "score",
  name: "impact",
  instructions: "Rate the financial impact.",
  levels: [
    { label: "None" },
    { label: "One fare", description: "One duplicate fare." },
    { label: "More", description: "" },
  ],
};
const score = {
  type: "score",
  name: "impact",
  score: 1.125,
  confidence: 0.53,
  probabilities: [
    { label: "None", value: 0, probability: 0.125 },
    { label: "One fare", value: 1, probability: 0.625 },
    { label: "More", value: 2, probability: 0.25 },
  ],
};

function* inputs(): Plan {
  for (const [id, input] of Object.entries({
    string: evidence,
    one: [note(evidence)],
    empty: "",
    none: [],
    emptyParts: [note([])],
    roles: [
      { role: "system", content: "Only consider confirmed debits." },
      {
        type: "message",
        role: "developer",
        content: [txt("A pending hold is not a debit.")],
      },
      note("Did the payment clear?"),
      { role: "assistant", content: "I will check.", phase: "commentary" },
      { type: "message", role: "user", content: [txt(evidence)] },
      {
        type: "message",
        role: "assistant",
        phase: "final_answer",
        content: [
          { type: "output_text", text: "Both cleared." },
          { type: "refusal", refusal: "No card details." },
        ],
      },
    ],
    optional: [
      { role: "system", content: [txt("")] },
      { role: "developer", content: "Check each line." },
      { role: "assistant", content: [], phase: null },
      note(evidence),
      { role: "assistant", content: "Confirmed." },
    ],
  }))
    // Sources checked 2026-12-18 · dec.luna.input dec.luna.predicate
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    // https://developers.openai.com/api/docs/guides/decisions
    yield native(
      "input/" + id,
      inputTag + " " + predicateTag,
      make(input),
      complete(),
      ["empty", "none", "emptyParts"].includes(id)
        ? "This mock accepts the zero-length shape in the reference schema."
        : undefined,
    );
  // Sources checked 2026-12-18 · dec.luna.choice
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield native(
    "typed",
    choiceTag,
    make([note([data({ status: false })])], [typed]),
    complete([selection]),
  );
  // Sources checked 2026-12-18 · dec.luna.score
  // https://developers.openai.com/api/docs/guides/decisions
  yield native(
    "fraction",
    scoreTag,
    make(evidence, [scale]),
    complete([score]),
  );
  // Sources checked 2026-12-18 · dec.luna.predicate dec.luna.choice dec.luna.score dec.luna.mixed
  // https://developers.openai.com/api/docs/guides/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield native(
    "mixed",
    [predicateTag, choiceTag, scoreTag, batchTag].join(" "),
    make(
      [note([data({ status: false }), txt(evidence)])],
      [
        { ...check, name: "paid" },
        typed,
        {
          type: "predicate",
          name: "restricted",
          instructions: "Verify the account owner.",
        },
        scale,
        { type: "predicate", instructions: "Are there three passes?" },
        { ...check, name: "" },
      ],
    ),
    complete(
      [
        { ...answer, name: "paid", probability: 1 },
        selection,
        { type: "refusal", name: "restricted" },
        score,
        { ...answer, probability: 0 },
        { ...answer, name: "" },
      ],
      lunaUsage(126, 36, 14),
    ),
  );
  yield* inputsRefusal();
}

function* inputsRefusal(): Plan {
  for (const [name, q] of Object.entries({
    predicate: check,
    choice: typed,
    score: scale,
  })) {
    const { name: ignored, ...rest } = q as Obj;
    // Sources checked 2026-12-18 · dec.luna.mixed
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield native(
      "refusal/" + name,
      batchTag,
      make(evidence, [rest]),
      complete([{ type: "refusal", name: null }]),
    );
  }
  const { name: _choiceName, ...anonymous } = typed;
  const { name: _scoreName, ...unkeyed } = scale;
  // Sources checked 2026-12-18 · dec.luna.choice dec.luna.score dec.luna.cache
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://developers.openai.com/api/docs/guides/decisions
  yield native(
    "quoted-winner",
    choiceTag + " " + scoreTag + " " + cacheTag,
    make([note([data({ status: "false" })])], [anonymous, unkeyed]),
    complete(
      [
        {
          ...selection,
          name: null,
          choice: "false",
          probabilities: [
            { value: true, probability: 0.03 },
            { value: "true", probability: 0.14 },
            { value: false, probability: 0.03 },
            { value: "false", probability: 0.8 },
          ],
        },
        { ...score, name: null },
      ],
      lunaUsage(98, 0),
    ),
    "Keep zero output tokens and anonymous answers.",
  );
  const images = [
    img(publicPic, "low"),
    img(attachment, "high"),
    img("http://example.invalid/north.png", "auto"),
    img(reference, "original"),
    img(reference, null),
    img(publicPic),
  ];
  const facts = [
    data({
      calls: 0,
      state: null,
      fields: { valid: false, empty: "", flags: [-1, 1.25, {}, []] },
    }),
    data([{ pier: "北岸" }, { pier: "N27" }]),
    data([]),
    data({}),
  ];
  const compare = (text: string, i: number) => [
    txt(text),
    facts[i],
    images[i + 1],
    txt("Compare with N27."),
    images[i],
  ];
  // Sources checked 2026-12-18 · dec.luna.parts dec.luna.mixed dec.luna.choice dec.luna.score
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://developers.openai.com/api/docs/guides/decisions
  yield native(
    "multimodal",
    [partsTag, batchTag, choiceTag, scoreTag].join(" "),
    make(
      [note([images[0], txt(evidence), ...facts, ...images.slice(1)])],
      [
        { ...check, instructions: compare(check.instructions, 0) },
        { ...typed, instructions: compare(typed.instructions, 1) },
        { ...scale, instructions: compare(scale.instructions, 2) },
      ],
    ),
    complete([answer, selection, score], lunaUsage(4921, 42, 20)),
  );
}

const fn = {
  type: "function_call",
  name: "debits.find",
  arguments: '{ "id": "N27", "scan": true }',
  call_id: "call_fn",
};
const custom = {
  type: "custom_tool_call",
  name: "read-pass",
  input: "N27\n\0Δ",
  call_id: "call_raw",
};
const result = (call_id: string, output: unknown, custom = false) => ({
  type: custom ? "custom_tool_call_output" : "function_call_output",
  call_id,
  output,
});
function* history(): Plan {
  const parts = [txt("One boarding pass"), img(attachment, "original")];
  for (const [id, entries] of Object.entries({
    parallel: [
      { ...fn, id: "fc_north", namespace: "ticket_fn", status: "completed" },
      { ...custom, id: "ct_north", namespace: null, status: null },
      { ...result(custom.call_id, parts, true), id: null, status: "completed" },
      { ...result(fn.call_id, '{"debits":2}'), id: "fco_north", status: null },
    ],
    reversed: [
      { ...custom, input: "", namespace: "box-1", status: "incomplete" },
      {
        ...result(custom.call_id, "", true),
        id: "cto_north",
        status: "incomplete",
      },
      { ...fn, namespace: null, id: null, status: "in_progress" },
      { ...result(fn.call_id, parts), status: "in_progress" },
    ],
    minimal: [
      fn,
      result(fn.call_id, []),
      custom,
      result(custom.call_id, "Ticket N27", true),
    ],
    boundaries: [
      {
        ...fn,
        call_id: "f".repeat(64),
        name: "a.".repeat(63) + "YZ",
        namespace: "s".repeat(128),
      },
      result("f".repeat(64), "OK"),
      {
        ...custom,
        call_id: "c".repeat(64),
        namespace: "_".repeat(64),
        name: "b".repeat(64),
      },
      result("c".repeat(64), [txt("")], true),
    ],
  }))
    // Sources checked 2026-12-18 · dec.luna.history dec.luna.input
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield native(
      "history/" + id,
      historyTag + " " + inputTag,
      make([
        note(evidence),
        {
          role: "assistant",
          phase: "commentary",
          content: "Checking the operator's records.",
        },
        ...entries,
        {
          role: "assistant",
          phase: "final_answer",
          content: "I found one pass.",
        },
      ]),
      complete([answer], lunaUsage(492, 5, 1)),
    );
  for (const [id, bad] of Object.entries({
    dot: { ...custom, name: "invalid.dot" },
    namespace: { ...fn, namespace: "a.b" },
    longNamespace: { ...custom, namespace: "x".repeat(65) },
    name: { ...fn, name: "x".repeat(129) },
    customName: { ...custom, name: "x".repeat(65) },
    callId: { ...fn, call_id: "" },
    longId: { ...fn, call_id: "x".repeat(65) },
    unknown: result("unknown", "OK"),
    args: { ...fn, arguments: {} },
    raw: { ...custom, input: {} },
    status: { ...fn, status: "failed" },
  }))
    // Sources checked 2026-12-18 · dec.luna.history dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "history-" + id,
      historyTag,
      make([note(evidence), bad]),
      "input[1]",
    );
  // Sources checked 2026-12-18 · dec.luna.history dec.luna.limits
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield invalid(
    "item-vs-call",
    historyTag,
    make([{ ...fn, id: "fc_item" }, result("fc_item", "OK")]),
    "input[1].call_id",
  );
  // Sources checked 2026-12-18 · dec.luna.history dec.luna.limits
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield invalid(
    "output-json",
    historyTag,
    make([fn, result(fn.call_id, [data({ debit: true })])]),
    "input[1].output[0]",
  );
}

function* caching(): Plan {
  const long = txt(
    "Quarterly ferry receipt for the northern pier. ".repeat(256),
  );
  const parts = [
    long,
    txt("Nov 15\n"),
    img(attachment, "high"),
    txt(evidence),
    txt("Record ends."),
  ];
  const keys = {
    prompt_cache_key: "k".repeat(64),
    safety_identifier: "s".repeat(128),
  };
  for (const mode of ["explicit", "implicit"])
    for (const count of [0, 1, 4, 5]) {
      const content = parts.map((part, i) =>
        i < count ? { ...part, prompt_cache_breakpoint: mark } : part,
      );
      const usage =
        mode === "explicit" && !count
          ? lunaUsage(3412, 7, 3)
          : count === 1 && mode === "explicit"
            ? lunaUsage(3412, 7, 3, 0, 2114)
            : lunaUsage(3412, 7, 3, 2114, 1234);
      // Sources checked 2026-12-18 · dec.luna.cache dec.luna.boundaries
      // https://developers.openai.com/api/docs/guides/decisions
      // https://developers.openai.com/api/reference/resources/decisions/methods/create
      yield native(
        "cache/" + mode + "-" + count,
        cacheTag + " " + bounds,
        make([note(content)], [check], {
          ...keys,
          prompt_cache_options: { mode, ttl: "30m" },
        }),
        complete([answer], usage),
        "The origin reports cache accounting. Preserve all marks even if the provider limits writes to four boundaries.",
      );
    }
  for (const [id, extra] of Object.entries({
    absent: {},
    key: { prompt_cache_key: "", safety_identifier: "" },
    options: { prompt_cache_options: {} },
    nulls: {
      prompt_cache_key: null,
      prompt_cache_options: null,
      safety_identifier: null,
    },
    default: { prompt_cache_options: { mode: null } },
    ttl: { prompt_cache_options: { ttl: "30m" } },
  }))
    // Sources checked 2026-12-18 · dec.luna.cache
    // https://developers.openai.com/api/docs/guides/decisions
    yield native(
      "cache/" + id,
      cacheTag,
      make(
        [
          note([
            { ...txt(evidence), prompt_cache_breakpoint: null },
            { ...img(publicPic), prompt_cache_breakpoint: null },
          ]),
        ],
        [check],
        extra,
      ),
      complete(),
    );
  // Sources checked 2026-12-18 · dec.luna.cache dec.luna.history
  // https://developers.openai.com/api/docs/guides/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield native(
    "cache/tool-output",
    cacheTag + " " + historyTag,
    make(
      [
        {
          role: "system",
          content: [{ ...long, prompt_cache_breakpoint: mark }],
        },
        {
          role: "developer",
          content: [{ ...txt("Count debits"), prompt_cache_breakpoint: mark }],
        },
        fn,
        result(fn.call_id, [
          { ...txt(evidence), prompt_cache_breakpoint: mark },
        ]),
        custom,
        result(
          custom.call_id,
          [{ ...img(attachment, "low"), prompt_cache_breakpoint: mark }],
          true,
        ),
      ],
      [check],
      { prompt_cache_options: { mode: "explicit" } },
    ),
    complete([answer], lunaUsage(3150, 3, 1, 2114, 971)),
  );
  yield* cachingCache(long);
}

function* cachingCache(long: { type: string; text: string }): Plan {
  for (const [id, patch] of Object.entries({
    key: { prompt_cache_key: "k".repeat(65) },
    safety: { safety_identifier: "s".repeat(129) },
    ttl: { prompt_cache_options: { ttl: "24h" } },
    mode: { prompt_cache_options: { mode: "force" } },
  }))
    // Sources checked 2026-12-18 · dec.luna.cache dec.luna.boundaries dec.luna.limits
    // https://developers.openai.com/api/docs/guides/decisions
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "cache-" + id,
      cacheTag + " " + bounds,
      make(evidence, [check], patch),
      Object.keys(patch)[0],
    );
  for (const [name, part] of Object.entries({
    text: txt("Check it."),
    image: img(publicPic),
    json: data({}),
  }))
    // Sources checked 2026-12-18 · dec.luna.cache dec.luna.limits
    // https://developers.openai.com/api/docs/guides/decisions
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "breakpoint-" + name,
      cacheTag,
      make(evidence, [
        {
          ...check,
          instructions: [{ ...part, prompt_cache_breakpoint: mark }],
        },
      ]),
      "questions[0].instructions[0].prompt_cache_breakpoint",
    );
  for (const n of [80, 81]) {
    const marked = [
      long,
      ...Array.from({ length: n - 1 }, (_, i) => txt("Checkpoint " + i)),
    ];
    // Sources checked 2026-12-18 · dec.luna.cache
    // https://developers.openai.com/api/docs/guides/decisions
    yield native(
      "cache/lookback-" + n,
      cacheTag,
      make(
        [
          note(
            marked.map((part) => ({ ...part, prompt_cache_breakpoint: mark })),
          ),
        ],
        [check],
        {
          prompt_cache_options: { mode: "explicit" },
        },
      ),
      complete([answer], lunaUsage(2832, 0, 0, 2310, 410)),
      "Retain all input parts. The provider controls which historical breakpoints it can match.",
    );
  }
  // Sources checked 2026-12-18 · dec.luna.cache
  // https://developers.openai.com/api/docs/guides/decisions
  yield native(
    "cache/question-only",
    cacheTag,
    make("OK", [{ ...check, instructions: [long, txt(check.instructions)] }]),
    complete([answer], lunaUsage(2750, 0)),
    "Question content does not extend the shared prefix.",
  );
  // Sources checked 2026-12-18 · dec.luna.cache dec.luna.limits
  // https://developers.openai.com/api/docs/guides/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield invalid(
    "mark-implicit",
    cacheTag,
    make([note([{ ...long, prompt_cache_breakpoint: { mode: "implicit" } }])]),
    "input[0].content[0].prompt_cache_breakpoint.mode",
  );
  // Sources checked 2026-12-18 · dec.luna.cache dec.luna.limits
  // https://developers.openai.com/api/docs/guides/decisions
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield invalid(
    "mark-json",
    cacheTag,
    make([note([{ ...data({}), prompt_cache_breakpoint: mark }])]),
    "input[0].content[0].prompt_cache_breakpoint",
  );
}

function nested(n: number) {
  let leaf: unknown = 1;
  for (let i = 0; i < n; i++) leaf = { x: leaf };
  return leaf;
}
const values = (n: number) =>
  Object.fromEntries(Array.from({ length: n - 1 }, (_, i) => ["n" + i, i % 2]));
// The braces, quotes, colon and single-character key take eight bytes. Each cat takes three.
const bytes = (n: number) => ({
  x: "猫".repeat(Math.floor((n - 8) / 3)) + "x".repeat((n - 8) % 3),
});
const list = (n: number) =>
  Array.from({ length: n }, (_, i) => ({
    ...check,
    instructions: "Verify pass " + i,
    name: "q" + i,
  }));
const category = (n: number) => ({
  ...typed,
  choices: Array.from({ length: n }, (_, i) => ({ value: "pier" + i })),
});
const rating = (n: number) => ({
  ...scale,
  levels: Array.from({ length: n }, (_, i) => ({ label: "level" + i })),
});
function* boundaries(): Plan {
  for (const [id, f, limit] of [
    ["depth", nested, 32],
    ["count", values, 10000],
    ["bytes", bytes, 262144],
  ] as const) {
    for (const scope of ["input", "questions"]) {
      const q = (n: number) =>
        scope === "input"
          ? make([note([data(f(n))])])
          : make(evidence, [
              {
                ...check,
                instructions: [txt("Compare these entries."), data(f(n))],
              },
            ]);
      const key = "json-" + scope + "-" + id;
      // Sources checked 2026-12-18 · dec.luna.boundaries dec.luna.parts
      // https://developers.openai.com/api/reference/resources/decisions/methods/create
      yield native(
        key,
        bounds + " " + partsTag,
        q(limit),
        complete([answer], lunaUsage(id === "depth" ? 85 : 90000)),
        "This mock counts the root object as one value. Depth counts containers only. The origin accepts the exact schema limit.",
      );
      // Sources checked 2026-12-18 · dec.luna.boundaries dec.luna.limits
      // https://developers.openai.com/api/reference/resources/decisions/methods/create
      yield invalid(
        key,
        bounds,
        q(limit + 1),
        scope === "input"
          ? "input[0].content[0].data"
          : "questions[0].instructions[1].data",
      );
    }
  }
  // Sources checked 2026-12-18 · dec.luna.boundaries dec.luna.limits
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield invalid(
    "count-leaves",
    bounds,
    make([note([data(values(10002))])]),
    "input[0].content[0].data",
  );
  for (const n of [2, 255]) {
    const q = category(n);
    // Sources checked 2026-12-18 · dec.luna.choice
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield native(
      "choices-" + n,
      choiceTag,
      make(evidence, [q]),
      complete(
        [
          {
            type: "choice",
            name: "action",
            choice: "pier" + (n - 1),
            confidence: 1,
            probabilities: q.choices.map(({ value }, i) => ({
              value,
              probability: i === n - 1 ? 1 : 0,
            })),
          },
        ],
        lunaUsage(2001, 10),
      ),
    );
  }
  for (const n of [2, 10]) {
    const q = rating(n);
    // Sources checked 2026-12-18 · dec.luna.score
    // https://developers.openai.com/api/docs/guides/decisions
    yield native(
      "levels-" + n,
      scoreTag,
      make(evidence, [q]),
      complete([
        {
          type: "score",
          name: "impact",
          score: (n - 1) / 2,
          confidence: 0.25,
          probabilities: q.levels.map(({ label }, value) => ({
            label,
            value,
            probability: value === 0 || value === n - 1 ? 0.5 : 0,
          })),
        },
      ]),
    );
  }
  // Sources checked 2026-12-18 · dec.luna.mixed
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield native(
    "batch-400",
    batchTag,
    make(evidence, list(400)),
    complete(
      list(400).map(({ name }, i) =>
        i === 213
          ? { name, type: "refusal" }
          : { ...answer, name, probability: i / 400 },
      ),
      lunaUsage(8200, 1114, 27),
    ),
  );
  yield* boundariesBatch();
}

function* boundariesBatch(): Plan {
  for (const n of [0, 401])
    // Sources checked 2026-12-18 · dec.luna.mixed dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid("batch-" + n, batchTag, make(evidence, list(n)), "questions");
  for (const n of [0, 1, 256])
    // Sources checked 2026-12-18 · dec.luna.choice dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "choices-" + n,
      choiceTag,
      make(evidence, [category(n)]),
      "questions[0].choices",
    );
  for (const n of [0, 1, 11])
    // Sources checked 2026-12-18 · dec.luna.score dec.luna.limits
    // https://developers.openai.com/api/docs/guides/decisions
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "levels-" + n,
      scoreTag,
      make(evidence, [rating(n)]),
      "questions[0].levels",
    );
  for (const [id, value] of Object.entries({
    duplicate: [true, true],
    repeated: ["北", "北"],
    invalid: [1, 2],
  }))
    // Sources checked 2026-12-18 · dec.luna.choice dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      id,
      choiceTag,
      make(evidence, [
        { ...typed, choices: value.map((value) => ({ value })) },
      ]),
      "questions[0].choices",
    );
  for (const [id, input] of Object.entries({
    bare: note(evidence),
    reference: [{ type: "item_reference", id: "msg_1" }],
    audio: [
      note([
        { type: "input_audio", input_audio: { format: "wav", data: wave() } },
      ]),
    ],
    scalar: [note([data("raw")])],
    array: [note([data([{ n: 1 }, 0])])],
    file: [note([{ type: "input_file", file_id: "file-1" }])],
    developer: [{ role: "developer", content: [data({ value: 1 })] }],
    system: [{ role: "system", content: [img(publicPic)] }],
    assistant: [{ role: "assistant", content: [txt(evidence)] }],
    phase: [{ role: "assistant", content: evidence, phase: "draft" }],
  }))
    // Sources checked 2026-12-18 · dec.luna.input dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid("input-" + id, inputTag, make(input), "input");
  for (const [id, instructions] of Object.entries({
    empty: [],
    null: null,
    image: [img("file:///tmp/pier.png")],
    detail: [img(publicPic, "ultra")],
    invalid: [img("data:image/png;base64,!")],
    file: [{ type: "input_image", file_id: "file-1" }],
    nonobject: [data([1])],
    tooMany: Array(16385).fill(txt("")),
  }))
    // Sources checked 2026-12-18 · dec.luna.parts dec.luna.limits
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield invalid(
      "question-" + id,
      partsTag,
      make(evidence, [{ ...check, instructions }]),
      "questions[0].instructions",
    );
  // Sources checked 2026-12-18 · dec.luna.boundaries
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield native(
    "instructions-16384",
    bounds,
    make(evidence, [
      {
        ...check,
        instructions: [txt(check.instructions), ...Array(16383).fill(txt(""))],
      },
    ]),
    complete(),
  );
  for (const n of [1048576, 1048577]) {
    const tool = { ...custom, input: "x".repeat(n) };
    const body = make([tool, result(custom.call_id, "OK", true)]);
    // Sources checked 2026-12-18 · dec.luna.boundaries
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    yield n === 1048576
      ? native("custom-size", bounds, body, complete())
      : invalid("custom-size", bounds, body, "input[0].input");
  }
}

export function* lunaDecisions(): Plan {
  yield* inputs();
  yield* history();
  yield* caching();
  yield* boundaries();
}
