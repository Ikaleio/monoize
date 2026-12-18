import { json, request, type Obj, type Reply, type Request } from "../contract";
import { route, same, single, type Plan } from "../examples";
import {
  clip,
  jpeg,
  paddedPNG,
  png,
  pngURI,
  wave,
  webp,
} from "../fixtures/media";
import { orderedKeys } from "../match";
import { jevPath } from "./jev";

const images = "dec.clef.images";
const local = "dec.clef.local";
const budgets = "dec.clef.budgets";
const stats = "dec.clef.concentration";
const clef = "clef";
const cloud = "clef:cloud";
const state = "The north platform is closed until Thursday.";
const question = {
  type: "noul",
  instructions: "Is the north platform open today?",
};
const response = { type: "noul", noul: 0.0001 };
const closed = { platform: response };
const make = (model: string, extra: Obj = {}) => ({
  model,
  state,
  questions: { platform: question },
  ...extra,
});
const baseModel = (model: string) =>
  model === cloud ? "clef" : model === "clef:27b-cloud" ? "clef:27b" : model;
const answer = (
  model: string,
  answers: Obj = closed,
  input_tokens = 51,
  output_tokens = 1,
) =>
  json({
    model: baseModel(model),
    answers,
    usage: { input_tokens, output_tokens },
  });
const error = (error: string, status = 400, extra: Obj = {}) =>
  json({ error, ...extra }, status);
const noImageOptIn = [
  "typesafe-danger-zone-images",
  "typesafe-danger-zone-long-context",
];
const amount = 1024 * 1024;

function sample(
  id: string,
  tags: string,
  body: Obj,
  offered: Reply,
  expected = body,
  direct = false,
  note?: string,
) {
  const wire = request(jevPath, body);
  const origin: Request = {
    ...wire,
    body: expected,
    auth: direct ? "bearer" : "none",
    absentHeaders: noImageOptIn,
  };
  const pair = same(wire, offered, undefined, origin);
  if (
    offered.body &&
    typeof offered.body === "object" &&
    "answers" in offered.body
  ) {
    pair.upstream = {
      ...origin,
      body: { ...expected, questions: orderedKeys(expected.questions) },
    };
    pair.expected = {
      ...offered,
      body: { ...offered.body, answers: orderedKeys(offered.body.answers) },
    };
  }
  return single(
    "decision/ollama/" + id,
    tags,
    route("system_one", String(body.model), {
      dialect: direct ? "openai" : "generic",
    }),
    pair,
    note,
  );
}

function* core(): Plan {
  const labels = { west: "Western pier", east: null };
  const choice = {
    type: "choice",
    instructions: "Which pier?",
    criteria: labels,
  };
  const scale = {
    type: "score",
    instructions: { task: "How disruptive?" },
    criteria: ["Minor", "Severe", "Closed"],
  };
  const qs = {
    pier: choice,
    level: scale,
    platform: {
      ...question,
      instructions: ["Is it open?", { time: "Wednesday" }],
      criteria: { true: "Open", false: "Closed" },
    },
  };
  const output = {
    pier: {
      type: "choice",
      choice: "west",
      probabilities: { west: 0.5, east: 0.5 },
      confidence: 0,
    },
    level: {
      type: "score",
      score: 1.25,
      confidence: 0.0536,
      legend: { "0": "Minor", "1": "Severe", "2": "Closed" },
      probabilities: { "0": 0.25, "1": 0.25, "2": 0.5 },
    },
    platform: response,
  };
  for (const model of ["nimble", "tev1", clef, "clef-flash", cloud]) {
    const body = make(model, {
      questions: qs,
      state: { status: state, order: ["Thursday", "Tuesday"], note: null },
    });
    // Sources checked 2026-12-18 · dec.clef.local dec.clef.concentration
    // https://docs.ollama.com/api/systemone
    yield sample(
      "ordered/" + model,
      local + " " + stats,
      body,
      answer(model, output, 504, 8),
      {
        ...body,
        questions: {
          ...qs,
          pier: { ...choice, criteria: orderedKeys(labels) },
        },
      },
      false,
      "The mock uses the first model option as the tie winner. Keep the order of this map.",
    );
  }
  yield* coreKeep();
  const panel = png(1, 512);
  const impl = "dec.clef.implementation";
  const precise = {
    ...output,
    level: { ...output.level, confidence: 0.0536053696428139 },
  };
  for (const n of [undefined, 0, 55])
    // Sources checked 2026-12-18 · dec.clef.implementation dec.clef.concentration
    // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
    // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
    // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
    // https://docs.ollama.com/api/systemone
    yield sample(
      "runner/" + (n ?? "absent"),
      impl + " " + stats,
      make(clef, { questions: qs, runner: "llama.cpp" }),
      json({
        model: clef,
        answers: precise,
        usage: { input_tokens: 102, output_tokens: 3 },
        ...(n === undefined ? {} : { prompt_eval_cached_count: n }),
      }),
    );
  // Sources checked 2026-12-18 · dec.clef.implementation
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
  yield sample(
    "runner/unknown",
    impl,
    make(clef, { runner: "unknown" }),
    error("Unsupported runner."),
  );
  // Sources checked 2026-12-18 · dec.clef.implementation
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
  yield sample(
    "runner/extension",
    impl,
    make(clef, { tools: [], stream: true, temperature: 0.1 }),
    answer(clef),
    undefined,
    false,
    "A permissive origin ignores unknown generation controls and still emits a single JSON result.",
  );
  yield* coreRunnerImplicit(choice, panel, impl);
}

function* coreRunnerImplicit(
  choice: {
    type: string;
    instructions: string;
    criteria: { west: string; east: null };
  },
  panel: string,
  impl: string,
): Plan {
  // Sources checked 2026-12-18 · dec.clef.implementation
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
  yield sample(
    "runner/implicit",
    impl,
    make(clef, { questions: { platform: { type: "noul" } } }),
    answer(clef),
    undefined,
    false,
    "The Clef encoder can use a question key as its default instruction.",
  );
  // Sources checked 2026-12-18 · dec.clef.implementation
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
  yield sample(
    "runner/vision",
    impl,
    make("nimble", { images: [panel] }),
    error("Text-only model."),
  );
  // Sources checked 2026-12-18 · dec.clef.implementation
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/api/types.go#L744-L778
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/decision/systemone.go#L340-L417
  // https://github.com/ollama/ollama/blob/f15458bf676886a48e2d8792f8cf6735fae19794/server/cloud_proxy.go#L106-L135
  yield sample(
    "runner/no-cloud",
    impl,
    make(cloud),
    error("Cloud forwarding is disabled.", 403),
  );
  const media = [panel, jpeg, webp, panel];
  for (const model of [
    clef,
    "clef:27b",
    "clef-flash",
    cloud,
    "clef:27b-cloud",
  ]) {
    const body = make(model, { images: media });
    // Sources checked 2026-12-18 · dec.clef.images
    // https://ollama.com/library/clef
    yield sample(
      "images/" + model,
      images,
      body,
      answer(model, closed, 971, 0),
    );
  }
  // Sources checked 2026-12-18 · dec.clef.images
  // https://ollama.com/library/clef
  yield sample(
    "direct",
    images,
    make(clef, { images: [panel] }),
    answer(clef),
    undefined,
    true,
    "The request goes directly to the cloud. A local Ollama forwarding endpoint needs no provider key.",
  );
  const audio = "fixture-audio";
  // Sources checked 2026-12-18 · dec.clef.local
  // https://docs.ollama.com/api/systemone
  yield sample(
    "wav",
    local,
    make(audio, { images: [panel, wave(), wave(24000), jpeg] }),
    answer(audio, closed, 730, 2),
    undefined,
    false,
    "Synthetic local model with both audio and vision in the ordered images field.",
  );
  for (const [name, controls] of Object.entries({
    videos: { videos: [clip] },
    noBytes: { images: [""] },
    tools: { tools: [] },
    stream: { stream: true },
    temp: { temperature: 0.1 },
    video: { images: [clip] },
    dataURL: { images: [pngURI(panel)] },
    remote: { images: ["https://example.invalid/north.png"] },
    schema: { images: [{ type: "image", data_base64: panel }] },
    badBytes: { images: ["not-base64"] },
    blank: { state: "\t " },
    key: { questions: { " ": question } },
    instructions: { questions: { q: { type: "noul" } } },
    extra: { questions: { q: { ...question, criteria: { other: "Maybe" } } } },
    option: {
      questions: {
        q: { ...choice, criteria: { " ": null, east: "Eastern pier" } },
      },
    },
  }))
    // Sources checked 2026-12-18 · dec.clef.local
    // https://docs.ollama.com/api/systemone
    yield sample(
      "reject/" + name,
      local,
      make(name === "instructions" ? "nimble" : clef, controls),
      error("Invalid System One request."),
      undefined,
      false,
      "A strict provider rejects unsupported parameters.",
    );
}

function* coreKeep(): Plan {
  for (const keep_alive of ["5m", "1h20m", 30, 0, -1])
    // Sources checked 2026-12-18 · dec.clef.local
    // https://docs.ollama.com/api/systemone
    yield sample(
      "keep/" + keep_alive,
      local,
      make(clef, { keep_alive, state: [state, "Today is Tuesday."] }),
      answer(clef),
    );
  for (const criteria of [
    {},
    { true: "Boarding allowed" },
    { false: "No boarding." },
  ])
    // Sources checked 2026-12-18 · dec.clef.local
    // https://docs.ollama.com/api/systemone
    yield sample(
      "noul/" + (Object.keys(criteria)[0] ?? "empty"),
      local,
      make("nimble", { questions: { platform: { ...question, criteria } } }),
      answer("nimble"),
    );
}

function* limits(): Plan {
  for (const model of [clef, cloud]) {
    const max = model === cloud ? 255 : 26;
    for (const n of [1, 2, max, max + 1]) {
      const labels = Array.from({ length: n }, (_, i) => "pier" + i);
      const criteria = Object.fromEntries(labels.map((key) => [key, null]));
      const body = make(model, {
        questions: {
          q: { type: "choice", instructions: "Which pier?", criteria },
        },
      });
      // Sources checked 2026-12-18 · dec.clef.budgets
      // https://docs.ollama.com/api/systemone
      // https://ollama.com/library/clef
      yield sample(
        "options/" + model + "-" + n,
        budgets,
        body,
        n < 2 || n > max
          ? error("Invalid choice count.")
          : answer(model, {
              q: {
                type: "choice",
                choice: labels[n - 1],
                confidence: 1,
                probabilities: Object.fromEntries(
                  labels.map((label, i) => [label, i === n - 1 ? 1 : 0]),
                ),
              },
            }),
      );
    }
    for (const n of [1, 2, 10, 11]) {
      const criteria = Array.from({ length: n }, (_, i) => "Impact " + i);
      const body = make(model, {
        questions: {
          q: { type: "score", instructions: "Rate impact", criteria },
        },
      });
      // Sources checked 2026-12-18 · dec.clef.budgets
      // https://docs.ollama.com/api/systemone
      // https://ollama.com/library/clef
      yield sample(
        "levels/" + model + "-" + n,
        budgets,
        body,
        n < 2 || n > 10
          ? error("Invalid level count.")
          : answer(model, {
              q: {
                type: "score",
                score: n - 1,
                legend: { ...criteria },
                confidence: 1,
                probabilities: Object.fromEntries(
                  criteria.map((_, i) => [i, i === n - 1 ? 1 : 0]),
                ),
              },
            }),
      );
    }
    for (const n of [0, 1, 64, 65]) {
      const names = Array.from({ length: n }, (_, i) => "q-" + i);
      const questions = Object.fromEntries(
        names.map((label) => [label, question]),
      );
      // Sources checked 2026-12-18 · dec.clef.budgets
      // https://docs.ollama.com/api/systemone
      // https://ollama.com/library/clef
      yield sample(
        "count/" + model + "-" + n,
        budgets,
        make(model, { questions }),
        n === 0 || n > 64
          ? error("Expected between 1 and 64 questions.")
          : answer(
              model,
              Object.fromEntries(names.map((label) => [label, response])),
              102 * n,
              n,
            ),
      );
    }
  }
  for (const [id, name, ok] of [
    ["max", "N.-_" + "x".repeat(96), true],
    ["long", "N".repeat(101), false],
    ["space", "two words", false],
    ["nonascii", "北", false],
  ] as const)
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "key/" + id,
      budgets,
      make(cloud, { questions: { [name]: question } }),
      ok
        ? answer(cloud, { [name]: response })
        : error("Invalid cloud question name."),
    );
  for (const n of [4, 5])
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "pictures/" + n,
      budgets,
      make(cloud, { images: Array(n).fill(png(1, 400)) }),
      n === 4 ? answer(cloud) : error("Too many images."),
    );
  yield* limitsBytesPer();
}

function* limitsBytesPer(): Plan {
  for (const excess of [0, 1]) {
    const each = paddedPNG(4 * amount + excess);
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "bytes/per-" + excess,
      budgets,
      make(cloud, { images: [each] }),
      excess ? error("Image exceeds 4 MiB.") : answer(cloud),
    );
    const group = [
      paddedPNG(4 * amount, 3),
      paddedPNG(2 * amount, 4),
      paddedPNG(2 * amount + excess, 5),
    ];
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "bytes/sum-" + excess,
      budgets,
      make(cloud, { images: group }),
      excess ? error("Decoded images exceed 8 MiB.") : answer(cloud),
    );
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "pixels/" + excess,
      budgets,
      make(cloud, { images: [png(4, 4000, 4000 + excess)] }),
      excess ? error("Image exceeds 16 megapixels.") : answer(cloud),
      undefined,
      false,
      "This mock uses one million pixels per megapixel.",
    );
  }
  const envelope = Buffer.byteLength(JSON.stringify(make(clef, { state: "" })));
  for (const size of [65536, 65537])
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "local/schema-" + size,
      budgets,
      make(clef, {
        state: "x".repeat(size - envelope),
        images: [png(3, 512)],
      }),
      size === 65536
        ? answer(clef)
        : error("Text and schema exceed 64 KiB.", 413),
    );
  // Sources checked 2026-12-18 · dec.clef.budgets
  // https://docs.ollama.com/api/systemone
  // https://ollama.com/library/clef
  yield sample(
    "local/body",
    budgets,
    make(clef, { images: [paddedPNG(12 * amount), paddedPNG(12 * amount, 2)] }),
    error("Body exceeds 32 MiB.", 413),
  );
  // Sources checked 2026-12-18 · dec.clef.budgets
  // https://docs.ollama.com/api/systemone
  // https://ollama.com/library/clef
  yield sample(
    "cloud/body",
    budgets,
    make(cloud, { state: "x".repeat(13 * amount) }),
    error("Request exceeds 13 MiB.", 413),
  );
  // Sources checked 2026-12-18 · dec.clef.budgets
  // https://docs.ollama.com/api/systemone
  // https://ollama.com/library/clef
  yield sample(
    "context",
    budgets,
    make("nimble", { state: "north ".repeat(4000) }),
    error("Input and two scoring positions exceed the loaded context."),
    undefined,
    false,
    "This mock uses a 4,096-token context.",
  );
  for (const [id, status, direct] of [
    ["local-auth", 401, false],
    ["cloud-auth", 401, true],
    ["payment", 402, true],
    ["missing", 404, false],
    ["load", 500, false],
  ] as const)
    // Sources checked 2026-12-18 · dec.clef.budgets
    // https://docs.ollama.com/api/systemone
    // https://ollama.com/library/clef
    yield sample(
      "status/" + id,
      budgets,
      make(!direct && status === 401 ? cloud : clef),
      error(
        "Ollama request failed.",
        status,
        id === "local-auth"
          ? { signin_url: "https://example.invalid/signin" }
          : {},
      ),
      undefined,
      direct,
    );
}

export function* ollamaDecisions(): Plan {
  yield* core();
  yield* limits();
}
