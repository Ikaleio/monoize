import { responseModes, type Obj } from "../contract";
import {
  type Plan,
  nativeGeneration,
  responsesTarget,
  variants,
} from "../examples";
import { astra, respond, responses, responsesAPI } from "../fixtures/responses";
import {
  ask,
  developer,
  exampleParts,
  format,
  input,
  invalid,
  model62,
  sequence,
  simple,
  text,
  timed,
  timeTool,
  user,
} from "./common";
import { picture, recording, videoSource } from "./media";

const prompt_cache_key = "board/tenant_A:week-12";
const comparison_response_id = "resp_diagnose_only";
const stable = "Ferry route 77. Gate 4. Depart 09:35. Arrival 10:15.\n".repeat(
  160,
);
const cached = developer(stable);
const mark = (ttl?: "30m" | "12h") => ({
  prompt_cache_breakpoint: { mode: "explicit", ...(ttl ? { ttl } : {}) },
});
const prefix = (value: string, ttl?: "30m" | "12h") => ({
  ...text(value),
  ...mark(ttl),
});
const usage = (
  cached_tokens: number,
  ttl_30m_tokens: number,
  ttl_12h_tokens: number,
  output_tokens = 8,
) => ({
  input_tokens: 7400,
  input_tokens_details: {
    cached_tokens,
    cache_write_tokens: ttl_30m_tokens + ttl_12h_tokens,
    cache_write_tokens_details: { ttl_30m_tokens, ttl_12h_tokens },
  },
  output_tokens,
  output_tokens_details: { reasoning_tokens: 0 },
  total_tokens: 7400 + output_tokens,
});

function* lifetime(): Plan {
  for (const prompt_cache_retention of ["in_memory", "24h", null]) {
    // Sources checked 2026-12-18 · resp.cache
    // https://developers.openai.com/api/docs/guides/prompt-caching
    yield* simple(
      "cache/deprecated-" + prompt_cache_retention,
      "resp.cache",
      input(
        [cached, user()],
        { prompt_cache_key, prompt_cache_retention },
        "gpt-5.4",
      ),
      { common: { prompt_cache_key, prompt_cache_retention } },
    );
  }
  // Sources checked 2026-12-18 · resp.cache
  // https://developers.openai.com/api/docs/guides/prompt-caching
  yield* invalid(
    "cache/no-short-retention",
    "resp.cache",
    ask({ prompt_cache_retention: "in_memory" }, "gpt-5.5"),
    "prompt_cache_retention",
    "Only 24h retention is supported.",
  );
  const both = [
    developer([prefix(stable, "12h")]),
    user([prefix(stable, "30m"), text("Use just the last row.")]),
  ];
  for (const [label, mode, ttl, records, tokens] of [
    ["mixed", "explicit", "30m", both, usage(0, 3000, 2000)],
    [
      "longer-last",
      "explicit",
      "30m",
      [developer([prefix(stable, "30m")]), user([prefix(stable, "12h")])],
      usage(0, 0, 5000),
    ],
    [
      "inherited",
      "explicit",
      "12h",
      [developer([prefix(stable)]), user()],
      usage(0, 0, 3200),
    ],
    ["no-writes", "explicit", "12h", [cached, user()], usage(0, 0, 0)],
    ["short", "implicit", "30m", [cached, user()], usage(0, 2921, 0)],
    ["read-plus-short", "implicit", "30m", both, usage(2000, 3000, 0)],
    ["long-implicit", "implicit", "12h", [cached, user()], usage(0, 0, 2120)],
  ] as const) {
    const prompt_cache_options = { mode, ttl };
    // Sources checked 2026-12-18 · resp.cache resp.usage
    // https://developers.openai.com/api/docs/guides/prompt-caching
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "cache/" + label,
      "resp.cache resp.usage",
      input([...records], { prompt_cache_key, prompt_cache_options }),
      { common: { prompt_cache_options, prompt_cache_key }, usage: tokens },
    );
  }
  const first = input([developer([prefix(stable)]), user()], {
    prompt_cache_key,
    prompt_cache_options: { mode: "explicit", ttl: "30m" },
  });
  const next = input([developer([prefix(stable)]), user("What time?")], {
    prompt_cache_key,
    prompt_cache_options: { mode: "explicit", ttl: "12h" },
  });
  // Sources checked 2026-12-18 · resp.cache resp.usage
  // https://developers.openai.com/api/docs/guides/prompt-caching
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sequence(
    "cache/upgrade",
    "resp.cache resp.usage",
    [
      respond(
        first,
        exampleParts,
        { id: "resp_short", usage: usage(0, 3416, 0) },
        "msg_warm",
      ),
      respond(
        next,
        ["Same departure", " at 09:35"],
        { id: "resp_long", usage: usage(0, 0, 3416) },
        "msg_new",
      ),
    ],
    "Upgrading cached tokens to a longer lifetime counts as a write.",
  );
  yield* lifetimeCachePart();
}

function* lifetimeCachePart(): Plan {
  for (const [label, part] of Object.entries({
    image: picture,
    audio: recording,
    file: { type: "input_file", file_id: "file-01", detail: "high" },
  })) {
    // Sources checked 2026-12-18 · resp.cache
    // https://developers.openai.com/api/docs/guides/prompt-caching
    yield* simple(
      "cache/part-" + label,
      "resp.cache",
      input(
        [
          cached,
          user([
            text("Answer with one word."),
            { ...part, ...mark("12h") },
            text("Ready?"),
          ]),
        ],
        {
          prompt_cache_options: { mode: "explicit" },
        },
      ),
      { usage: usage(0, 0, 3416) },
    );
  }
  const { reference, optionsForCall, meta, metaResult, call, output } =
    videoSource("client");
  // Sources checked 2026-12-18 · resp.cache resp.video.client
  // https://developers.openai.com/api/docs/guides/prompt-caching
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "cache/video",
    "resp.cache resp.video.client",
    input(
      [
        cached,
        user([{ ...reference, ...mark() }, text("Check the board.")]),
        meta,
        metaResult,
        call,
        { ...output, output: { ...output.output, ...mark("12h") } },
      ],
      {
        ...optionsForCall,
        prompt_cache_options: { mode: "explicit", ttl: "30m" },
      },
    ),
    { usage: usage(0, 0, 4831) },
  );
  for (const mode of ["implicit", "explicit"]) {
    for (const count of [3, 4, 5, 49, 50, 51, 52, 53, 79, 80, 81]) {
      const blocks = Array.from({ length: count }, (_, n) =>
        prefix(
          (n === 0 ? stable : "Board ") + "row " + n,
          n % 2 === 0 ? "30m" : "12h",
        ),
      );
      // Sources checked 2026-12-18 · resp.cache.depth
      // https://developers.openai.com/api/docs/guides/prompt-caching
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* simple(
        "cache/depth-" + mode + "-" + count,
        "resp.cache.depth",
        input(
          [
            developer(blocks.slice(0, 2)),
            user([...blocks.slice(2), text("Select a row.")]),
          ],
          {
            prompt_cache_options: { mode },
            prompt_cache_key,
          },
        ),
        { usage: usage(0, 0, 0) },
      );
    }
  }
  yield* lifetimeImplicitLookback();
}

function* lifetimeImplicitLookback(): Plan {
  for (const n of [19, 20, 21]) {
    const turns = Array.from({ length: n }, (_, i) => [
      user("Row " + i),
      { role: "assistant", content: "Next " + i },
    ]).flat();
    // Sources checked 2026-12-18 · resp.cache.depth
    // https://developers.openai.com/api/docs/guides/prompt-caching
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "cache/implicit-lookback-" + n,
      "resp.cache.depth",
      input([cached, ...turns, user()], {
        prompt_cache_options: { mode: "implicit" },
      }),
      { usage: usage(2029, 152, 0) },
    );
  }
  // Sources checked 2026-12-18 · resp.cache
  // https://developers.openai.com/api/docs/guides/prompt-caching
  yield* simple(
    "cache/retention-with-lifetime",
    "resp.cache",
    input([cached, user()], {
      prompt_cache_options: { ttl: "12h" },
      prompt_cache_retention: "24h",
    }),
    {
      common: {
        prompt_cache_options: { mode: "implicit", ttl: "12h" },
        prompt_cache_retention: "24h",
      },
      usage: usage(0, 0, 4212),
    },
  );
  for (const [tag, mistake, key] of [
    [
      "ttl",
      { prompt_cache_options: { ttl: "24h" } },
      "prompt_cache_options.ttl",
    ],
    [
      "marker",
      {
        input: [
          user([
            { ...text(stable), prompt_cache_breakpoint: { mode: "implicit" } },
          ]),
        ],
      },
      "input[0].content[0].prompt_cache_breakpoint.mode",
    ],
    [
      "additional",
      {
        input: [
          {
            type: "additional_tools",
            role: "developer",
            tools: [timeTool],
            ...mark(),
          },
          user(),
        ],
      },
      "input[0].prompt_cache_breakpoint",
    ],
    ["instructions", { instructions: [prefix(stable)] }, "instructions"],
  ] as const) {
    // Sources checked 2026-12-18 · resp.cache
    // https://developers.openai.com/api/docs/guides/prompt-caching
    yield* invalid(
      "cache/invalid-" + tag,
      "resp.cache",
      ask(mistake),
      key,
      "Unsupported cache setting.",
    );
  }
  // Sources checked 2026-12-18 · resp.cache
  // https://developers.openai.com/api/docs/guides/prompt-caching
  yield* invalid(
    "cache/older-model",
    "resp.cache",
    input([developer([prefix(stable)]), user()], {}, "gpt-5.4"),
    "input[0].content[0].prompt_cache_breakpoint",
    "Explicit caching requires a later model.",
  );
}

function* diagnostics(): Plan {
  yield* diagnosticsIndependent();
  // Sources checked 2026-12-18 · resp.cache.diagnostics
  // https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics
  yield* simple(
    "diagnostics/null-comparison",
    "resp.cache.diagnostics",
    ask({ prompt_cache_options: { comparison_response_id: null } }),
    {
      common: {
        prompt_cache_options: {
          comparison_response_id: null,
          mode: "implicit",
          ttl: "30m",
        },
      },
    },
  );
}

function* diagnosticsIndependent(): Plan {
  const base = input([cached, user()], {
    instructions: "Reply in local time for this answer.",
    prompt_cache_key,
    store: false,
    prompt_cache_options: { comparison_response_id },
  });
  const reported = {
    prompt_cache_options: {
      comparison_response_id,
      mode: "implicit",
      ttl: "30m",
    },
    prompt_cache_key,
  };
  // Sources checked 2026-12-18 · resp.cache.diagnostics
  // https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics
  yield* sequence(
    "diagnostics/independent",
    "resp.cache.diagnostics",
    [
      respond(
        input([cached, user()], {
          prompt_cache_key,
          instructions: "One line.",
          store: false,
        }),
        exampleParts,
        { id: comparison_response_id, usage: usage(0, 3761, 0) },
        "msg_first",
      ),
      respond(
        base,
        ["Time", " 09:35."],
        {
          id: "resp_compared",
          usage: usage(3761, 0, 0),
          complete: { prompt_cache_diagnostics: { type: "cache_hit" } },
          common: reported,
        },
        "msg_again",
      ),
    ],
    "The comparison record contains cache metadata. Neither query inherits the other response.",
  );
  const differences: Record<string, Obj> = {
    model_changed: { model: model62 },
    prompt_cache_key_changed: { prompt_cache_key: "other_ledger" },
    tools_changed: { tools: [timeTool] },
    text_format_changed: { text: { format } },
    reasoning_effort_changed: { reasoning: { effort: "high" } },
    verbosity_changed: { text: { verbosity: "low" } },
    context_compacted: {
      input: [
        { type: "compaction", encrypted_content: "gAAAAABfcGlld190aW1l" },
        user(stable),
      ],
    },
    input_changed: { input: [developer("A new chart. " + stable), user()] },
    service_tier_changed: { service_tier: "priority" },
  };
  for (const [reason, more] of Object.entries(differences)) {
    const prompt_cache_diagnostics = {
      type: "cache_miss",
      reason,
      cache_missed_tokens: 4509,
      ...(reason === "input_changed"
        ? {}
        : { comparison_reusable_tokens: 5629 }),
    };
    const common = {
      ...reported,
      prompt_cache_key: more.prompt_cache_key ?? prompt_cache_key,
      ...(more.service_tier ? { service_tier: "priority" } : {}),
      ...(more.text ? { text: more.text } : {}),
    };
    const complete = { prompt_cache_diagnostics };
    const body = { ...base, ...more };
    const wire = respond(
      body,
      reason === "text_format_changed"
        ? ['{"place":"Pier",', '"hour":9}']
        : exampleParts,
      { common, complete, usage: usage(0, 2037, 0) },
    );
    // Sources checked 2026-12-18 · resp.cache.diagnostics
    // https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics
    yield* variants(
      "responses/diagnostics/" + reason,
      "resp.cache.diagnostics",
      responseModes,
      (mode) => responsesTarget(String(body.model), mode),
      (mode) => nativeGeneration(mode, responsesAPI, wire),
      "The comparison ID requests metadata only. It never supplies prior input.",
    );
  }
  for (const type of [
    "cache_hit",
    "comparison_response_not_found",
    "unavailable",
  ]) {
    const counts = type === "cache_hit" ? usage(7142, 0, 0) : usage(0, 3412, 0);
    // Sources checked 2026-12-18 · resp.cache.diagnostics
    // https://developers.openai.com/api/docs/guides/prompt-caching/diagnostics
    yield* simple("diagnostics/" + type, "resp.cache.diagnostics", base, {
      common: reported,
      complete: { prompt_cache_diagnostics: { type } },
      usage: counts,
    });
  }
}

function* prewarm(): Plan {
  for (const mode of responseModes) {
    for (const skip of [true, false]) {
      const extra = mode === "ws" ? { generate: true } : {};
      const prepare = responses(
        input([cached], { prompt_cache_options: { prewarm: true }, ...extra }),
        [],
        { control: "no-output" },
        { id: "resp_warm_only", usage: usage(0, 2120, 0, 0) },
      );
      const options = skip ? {} : { prompt_cache_options: { prewarm: false } };
      const use = respond(input([cached, user()], options), exampleParts, {
        id: "resp_warm_real",
        usage: usage(2120, 0, 0),
      });
      // Sources checked 2026-12-18 · resp.cache.prewarm resp.cache.prepare
      // https://developers.openai.com/api/docs/guides/prompt-caching
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://developers.openai.com/api/reference/resources/responses/websocket-events
      yield* variants(
        "responses/prewarm/" + (skip ? "omitted" : "off"),
        mode === "json" ? "resp.cache.prewarm" : "resp.cache.prepare",
        [mode],
        responsesTarget(astra, mode),
        () => [
          nativeGeneration(mode, responsesAPI, prepare),
          nativeGeneration(mode, responsesAPI, timed(use, 1)),
        ],
      );
    }
  }
}

export function* responseCache(): Plan {
  yield* lifetime();
  yield* diagnostics();
  yield* prewarm();
}
