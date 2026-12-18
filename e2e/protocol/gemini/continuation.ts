import { data as event, googleModes, live, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  generationRequest,
  nativeGeneration,
  route,
  same,
  single,
  variants,
} from "../examples";
import { googleError } from "../fixtures/errors";
import { b64 } from "../fixtures/media";
import { gemini, geminiAPI } from "../fixtures/gemini";
import {
  answer,
  assistant,
  carbon,
  config,
  count,
  functions,
  follow,
  hydrogen,
  instruction,
  neon,
  sequence,
  start,
  streams,
  text,
  visitor,
} from "./common";

const generatedToken = (id: string) => b64("opaque-" + id + "-token");
const first = generatedToken("first");
const second = generatedToken("second");
const early = generatedToken("checkpoint");
const checkpoint = generatedToken("latest");
const controls = {
  tools: functions,
  systemInstruction: instruction,
  store: false,
  labels: { workload: "archive" },
};

function request(model: string, maxOutputTokens: number, token?: string) {
  return config(
    {
      maxOutputTokens,
      thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: false },
    },
    model,
    {
      ...controls,
      ...(token ? { continuationToken: token } : {}),
    },
  );
}

function hop(
  query: Obj,
  id: string,
  tokens: Obj,
  parts: string[],
  finish: string,
  continuationToken?: string,
) {
  return answer(
    query,
    {
      id,
      finish,
      usage: tokens,
      candidate: continuationToken ? { continuationToken } : {},
    },
    parts,
  );
}

function* decode(): Plan {
  for (const model of [hydrogen, neon]) {
    const budget = 180000;
    const a = hop(
      request(model, budget),
      "part-1",
      count(1000, 16, 65520),
      ["First", " proof."],
      "CONTINUATION",
      first,
    );
    const b = hop(
      request(model, budget, first),
      "part-2",
      count(66536, 12, 65524, 0, { cachedContentTokenCount: 64000 }),
      ["Second", " lemma."],
      "CONTINUATION",
      second,
    );
    const c = hop(
      request(model, budget, second),
      "part-3",
      count(132072, 19, 231, 0, { cachedContentTokenCount: 129024 }),
      ["Final", " calculation."],
      "STOP",
    );
    // Sources checked 2026-12-18 · gem.long gem.finish gem.usage
    // https://aistudio.google.com/docs/long-decode?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/api-reference/generate-content
    yield* sequence(
      "long/three-" + model,
      "gem.long gem.finish gem.usage",
      [a, b, c],
      "Each token belongs to one candidate. Retain the original request and cumulative budget. The SDK-only initial count is absent.",
    );
    const noContent = gemini(
      request(model, budget),
      [text("")],
      [[text("")]],
      { control: "no-output" },
      {
        id: "part-thinking",
        finish: "CONTINUATION",
        usage: count(1000, 0, 65536),
        candidate: { continuationToken: first },
      },
    );
    const stop = hop(
      request(model, budget, first),
      "part-answer",
      count(66536, 17, 9),
      ["Solution", " verified."],
      "STOP",
    );
    // Sources checked 2026-12-18 · gem.long
    // https://aistudio.google.com/docs/long-decode?generate-content=true
    yield* sequence("long/thought-only-" + model, "gem.long", [
      noContent,
      stop,
    ]);
    const end = hop(
      request(model, 65548, first),
      "part-end",
      count(66536, 8, 4),
      ["Last", " bit"],
      "MAX_TOKENS",
      second,
    );
    const start = hop(
      request(model, 65548),
      "part-first",
      count(1000, 12, 65524),
      ["Earlier", " result"],
      "CONTINUATION",
      first,
    );
    const renewed = hop(
      request(model, 88000, second),
      "part-after-limit",
      count(66548, 5, 39),
      ["Ferry", " arrived."],
      "STOP",
    );
    // Sources checked 2026-12-18 · gem.long gem.long.extend
    // https://aistudio.google.com/docs/long-decode?generate-content=true
    yield* sequence("long/budget-end-" + model, "gem.long gem.long.extend", [
      start,
      end,
      renewed,
    ]);
  }
  yield* decodeLongCarbon();
}

function* decodeLongCarbon(): Plan {
  // Sources checked 2026-12-18 · gem.long
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield single(
    "gemini/long/carbon-32769",
    "gem.long",
    route("gemini", carbon),
    same(
      generationRequest("json", geminiAPI, { body: request(carbon, 32769) }),
      googleError(
        "A first direct Carbon request cannot exceed 32768.",
        "INVALID_ARGUMENT",
        400,
      ),
    ),
  );
  const initial = hop(
    request(carbon, 32768),
    "part-carbon",
    count(1000, 8, 32760),
    ["One", " section."],
    "MAX_TOKENS",
    first,
  );
  const next = hop(
    request(carbon, 69000, first),
    "part-next",
    count(33768, 14, 300),
    ["Last", " section."],
    "STOP",
  );
  // Sources checked 2026-12-18 · gem.long.extend
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield* variants(
    "gemini/long/carbon-extend",
    "gem.long.extend",
    ["json"] as const,
    route("gemini", carbon),
    (mode) =>
      [initial, next].map((wire) => nativeGeneration(mode, geminiAPI, wire)),
  );
  const streamed = hop(
    request(carbon, 100000),
    "carbon-1",
    count(1000, 19, 65517),
    ["Start", " chapter"],
    "CONTINUATION",
    first,
  );
  const end = hop(
    request(carbon, 100000, first),
    "carbon-2",
    count(66536, 49, 900),
    ["End", " chapter"],
    "STOP",
  );
  // Sources checked 2026-12-18 · gem.long
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield* variants(
    "gemini/long/carbon-stream",
    "gem.long",
    streams,
    route("gemini", carbon),
    (mode) =>
      [streamed, end].map((wire) => nativeGeneration(mode, geminiAPI, wire)),
  );
}

function* extend(): Plan {
  const limited = hop(
    request(neon, 65536),
    "final-limit",
    count(241, 11, 65525),
    ["The proof", " stops here"],
    "MAX_TOKENS",
    first,
  );
  const continued = hop(
    request(neon, 96000, first),
    "next-budget",
    count(65777, 8, 8470),
    ["Begin", " again."],
    "STOP",
  );
  // Sources checked 2026-12-18 · gem.long.extend
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield* sequence("long/larger-budget", "gem.long.extend", [
    limited,
    continued,
  ]);
  for (const max of [65535, 65536]) {
    // Sources checked 2026-12-18 · gem.long.extend
    // https://aistudio.google.com/docs/long-decode?generate-content=true
    yield* variants(
      "gemini/long/refuse-" + max,
      "gem.long.extend",
      googleModes,
      route("gemini", neon),
      (mode) => [
        nativeGeneration(mode, geminiAPI, limited),
        same(
          generationRequest(mode, geminiAPI, {
            body: request(neon, max, first),
          }),
          googleError(
            "Continuation token has already used 65536 output tokens.",
            "INVALID_ARGUMENT",
            400,
          ),
          mode === "json" ? undefined : { control: "rejected" },
        ),
      ],
    );
  }
  const restart = hop(
    request(neon, 80000),
    "new-answer",
    count(241, 33, 5400),
    ["A different", " answer."],
    "STOP",
  );
  // Sources checked 2026-12-18 · gem.long.extend
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield* sequence("long/no-token-restart", "gem.long.extend", [
    limited,
    restart,
  ]);
}

function frame(
  textValue: string,
  token: string | undefined,
  usageMetadata: Obj,
  id: string,
  modelVersion: string,
) {
  return {
    responseId: id,
    modelVersion,
    usageMetadata,
    candidates: [
      {
        index: 0,
        content: assistant(text(textValue)),
        ...(token ? { continuationToken: token } : {}),
      },
    ],
  };
}

function* interrupted(): Plan {
  const budget = 160000;
  for (const model of [carbon, hydrogen, neon]) {
    const fromSecond = model !== carbon;
    const previous = hop(
      request(model, budget),
      "first-hop",
      count(540, 8, 65528),
      ["First", " result."],
      "CONTINUATION",
      first,
    );
    const used = fromSecond ? 66076 : 540;
    const threshold = fromSecond ? 5000 : 32768;
    const data = (text: string, n: number, visible: number, t?: string) =>
      frame(text, t, count(used, visible, n - visible), "lost", model);
    const query = request(model, budget, fromSecond ? first : undefined);
    const firstParts = [data("A visible", 127, 2), data(" preface.", 150, 4)];
    const committed = [
      data(" Chapter one.", threshold, 7, early),
      data(" Saved paragraph.", threshold + 5000, 10, checkpoint),
    ];
    const pending = data(" Unconfirmed.", threshold + 5070, 13);
    if (fromSecond) {
      const original = request(model, budget);
      const wire: Generation = {
        body: original,
        result: {},
        disconnect: true,
        gate: live("North", "pier"),
        events: [
          frame("North", undefined, count(540, 1, 16), "dropped", model),
          frame(" pier", undefined, count(540, 2, 18), "dropped", model),
        ],
      };
      const full = hop(
        original,
        "from-scratch",
        count(540, 13, 120),
        ["New", " proof."],
        "STOP",
      );
      // Sources checked 2026-12-18 · gem.long.resume live.failure
      // https://aistudio.google.com/docs/long-decode?generate-content=true
      // https://developers.openai.com/api/docs/guides/error-codes
      // https://platform.claude.com/docs/en/build-with-claude/streaming
      yield* variants(
        "gemini/long/first-cut-" + model,
        "gem.long.resume live.failure",
        streams,
        route("gemini", model),
        (mode) => [wire, full].map((x) => nativeGeneration(mode, geminiAPI, x)),
      );
    }
    for (const known of [true, false]) {
      const drafts = known
        ? [...firstParts, ...committed, pending]
        : firstParts;
      const wire: Generation = {
        body: query,
        result: {},
        events: drafts,
        disconnect: true,
        fragment: true,
        gate: known
          ? {
              ...live("Saved paragraph", "Unconfirmed"),
              prefix: [...firstParts, ...committed].map((part) => event(part)),
            }
          : live("visible", "preface"),
      };
      const input = known ? request(model, budget, checkpoint) : query;
      const output = hop(
        input,
        "restored",
        count(known ? used + threshold + 5000 : used, 14, 32),
        known ? [" Replacement", " paragraph."] : ["A new", " preface."],
        "STOP",
      );
      // Sources checked 2026-12-18 · gem.long.resume live.failure
      // https://aistudio.google.com/docs/long-decode?generate-content=true
      // https://developers.openai.com/api/docs/guides/error-codes
      // https://platform.claude.com/docs/en/build-with-claude/streaming
      yield* variants(
        "gemini/long/checkpoint-" + model + "-" + known,
        "gem.long.resume live.failure",
        streams,
        route("gemini", model),
        (mode) =>
          [...(fromSecond ? [previous] : []), wire, output].map((part) =>
            nativeGeneration(mode, geminiAPI, part),
          ),
        "The caller chooses a recovery token. Pending text is already visible but must not be appended to the replay input.",
      );
    }
  }
}

function* identity(): Plan {
  const contents = [start, assistant(text("North.")), follow];
  const initial = hop(
    { ...request(hydrogen, 90000), contents },
    "history-hop",
    count(110, 24, 65512),
    ["Opening", " section."],
    "CONTINUATION",
    first,
  );
  const q = { ...request(hydrogen, 90000, first), contents };
  const { contents: original, ...missing } = q;
  const omitted = {
    ...q,
    generationConfig: {
      thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: false },
    },
  };
  const final = hop(
    omitted,
    "continued",
    count(65646, 36, 98),
    ["Return", " at nine."],
    "STOP",
  );
  // Sources checked 2026-12-18 · gem.long
  // https://aistudio.google.com/docs/long-decode?generate-content=true
  yield* sequence(
    "long/budget-omitted",
    "gem.long",
    [initial, final],
    "The stream reference also permits an omitted budget after CONTINUATION.",
  );
  for (const [id, body] of Object.entries({
    omitted: missing,
    modified: { ...q, contents: [start, assistant(text("South.")), follow] },
    appended: {
      ...q,
      contents: [
        ...original,
        assistant(text("Opening section.")),
        visitor(text("Continue.")),
      ],
    },
    token: { ...q, continuationToken: "not valid base64!" },
  }))
    // Sources checked 2026-12-18 · gem.long
    // https://aistudio.google.com/docs/long-decode?generate-content=true
    yield* variants(
      "gemini/long/history-" + id,
      "gem.long",
      googleModes,
      route("gemini", hydrogen),
      (mode) => [
        nativeGeneration(mode, geminiAPI, initial),
        same(
          generationRequest(mode, geminiAPI, { body }),
          googleError(
            "Invalid continuation token or request history.",
            "INVALID_ARGUMENT",
            400,
          ),
          mode === "json" ? undefined : { control: "rejected" },
        ),
      ],
    );
}

export function* longDecode(): Plan {
  yield* identity();
  yield* decode();
  yield* extend();
  yield* interrupted();
}
