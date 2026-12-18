import {
  type Specimen,
  json,
  request,
  type Obj,
  type Reply,
} from "../contract";
import { route, same, single, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  clip,
  jpeg,
  mp3,
  pdf,
  pdfURI,
  png,
  pngURI,
  uri,
  wave,
} from "../fixtures/media";
import {
  base64,
  current,
  document,
  identity,
  input,
  list,
  multilingual,
  native,
  old,
  phrase,
  prefix,
  rows,
  small,
  stats,
  vector,
  word,
} from "./common";

const ollama = "embeddinggemma";
const mixed = "embeddinggemma2";
const compatible = "emb.ollama.format";
const local = "emb.ollama.native";
const images = "emb.ollama.media";

function* ollamaEmbeddings(): Plan {
  const target = identity(ollama, { dialect: "generic" });
  // Sources checked 2026-12-18 · emb.ollama.format
  // https://docs.ollama.com/api/openai-embeddings
  yield native(
    "ollama/minimal",
    compatible,
    input(ollama, word),
    json(list(ollama, [vector(768)], 4)),
    undefined,
    target,
  );
  for (const [label, extra, d] of [
    ["default", {}, 768],
    ["zero", { dimensions: 0 }, 768],
    ["reduced", { dimensions: 128 }, 128],
  ] as const)
    for (const encoding_format of ["float", "base64"]) {
      const values = [vector(d), vector(d, 1)];
      const q = input(ollama, [word, phrase], { ...extra, encoding_format });
      // Sources checked 2026-12-18 · emb.ollama.format
      // https://docs.ollama.com/api/openai-embeddings
      yield native(
        "ollama/" + label + "-" + encoding_format,
        compatible,
        q,
        json(
          list(
            ollama,
            encoding_format === "float" ? values : values.map(base64),
            13,
          ),
        ),
        undefined,
        target,
      );
    }
  for (const [label, q] of Object.entries({
    ids: input(ollama, [0, 1]),
    batched: input(ollama, [[13], [0, 1]]),
    negative: input(ollama, word, { dimensions: -1 }),
    empty: input(ollama, []),
    unknown: input(ollama, word, { encoding_format: "hex" }),
  }))
    // Sources checked 2026-12-18 · emb.ollama.format
    // https://docs.ollama.com/api/openai-embeddings
    yield native(
      "ollama/invalid-" + label,
      compatible,
      q,
      openaiError("json", "Invalid embedding input or settings.", null, null),
      undefined,
      target,
    );
  // Sources checked 2026-12-18 · emb.ollama.format
  // https://docs.ollama.com/api/openai-embeddings
  yield native(
    "ollama/not-found",
    compatible,
    input("fixture-missing", word),
    openaiError("json", "Model not found.", null, null, 404, "not_found_error"),
  );
  const endpoint = (
    label: string,
    tag: string,
    body: Obj,
    offered: Reply,
    path = "/api/embed",
  ) => {
    const wire = request(path, body);
    return single(
      prefix("ollama/local-" + label),
      tag,
      identity(String(body.model), { dialect: "generic", base: "/api" }),
      same(wire, offered, undefined, { ...wire, auth: "none" }),
    );
  };
  yield* ollamaEmbeddingsScalar(endpoint);
  // Sources checked 2026-12-18 · emb.ollama.media
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "video",
    images,
    input(mixed, [{ video: clip }]),
    json({ error: "Video is unsupported." }, 400),
  );
  // Sources checked 2026-12-18 · emb.ollama.native
  // https://docs.ollama.com/api/embed
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "legacy",
    local,
    {
      model: "all-minilm",
      prompt: phrase,
      options: { num_ctx: 512 },
      keep_alive: "2m",
    },
    json({ embedding: vector(384) }),
    "/api/embeddings",
  );
}

function* ollamaEmbeddingsScalar(
  endpoint: (
    label: string,
    tag: string,
    body: Obj,
    offered: Reply,
    path?: string,
  ) => Specimen,
): Plan {
  const output = (
    model: string,
    embeddings: number[][],
    prompt_eval_count: number,
  ) =>
    json({
      model,
      embeddings,
      load_duration: 1110032,
      total_duration: 18000250,
      prompt_eval_count,
    });
  // Sources checked 2026-12-18 · emb.ollama.native
  // https://docs.ollama.com/api/embed
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "scalar",
    local,
    input(ollama, word),
    output(ollama, [vector(768)], 4),
  );
  // Sources checked 2026-12-18 · emb.ollama.native
  // https://docs.ollama.com/api/embed
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "array",
    local,
    input(ollama, document, {
      dimensions: 128,
      truncate: false,
      keep_alive: "10m",
      options: { temperature: 0, num_ctx: 2048 },
    }),
    output(
      ollama,
      [0, 1, 2, 0].map((i) => vector(128, i)),
      33,
    ),
  );
  const long = "The ferry. ".repeat(1200);
  // Sources checked 2026-12-18 · emb.ollama.native
  // https://docs.ollama.com/api/embed
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "truncate",
    local,
    input(ollama, long, {
      truncate: true,
      dimensions: 256,
      options: { num_ctx: 128 },
    }),
    output(ollama, [vector(256)], 128),
  );
  // Sources checked 2026-12-18 · emb.ollama.native
  // https://docs.ollama.com/api/embed
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "too-long",
    local,
    input(ollama, long, {
      truncate: false,
      dimensions: 256,
      options: { num_ctx: 128 },
    }),
    json({ error: "Input exceeds the context length." }, 400),
  );
  const picture = png(1, 320);
  const sound = wave();
  for (const [label, media] of Object.entries({
    audio: { audio: sound },
    caption: { text: word, image: picture },
    both: { image: picture, audio: sound, text: phrase },
  }))
    // Sources checked 2026-12-18 · emb.ollama.media
    // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
    yield endpoint(
      label,
      images,
      input(mixed, media, { dimensions: 128 }),
      output(mixed, [vector(128)], 582),
    );
  // Sources checked 2026-12-18 · emb.ollama.media
  // https://github.com/ollama/ollama/blob/main/docs/api.md#generate-embeddings
  yield endpoint(
    "mixed",
    images,
    input(
      mixed,
      [
        word,
        { image: picture },
        { audio: sound },
        { text: word, image: picture },
      ],
      {
        dimensions: 128,
        keep_alive: "1m30s",
      },
    ),
    output(
      mixed,
      [0, 1, 2, 3].map((i) => vector(128, i)),
      738,
    ),
  );
}

const or = "/api/v1/embeddings";
const context = "emb.router.context";
const media = "emb.router.media";
const errors = "emb.router.errors";
const virtual = "fixture/contextual-document";
const multimodal = "google/" + current;
const first = vector(128);
const next = vector(128, 1);
const trace = {
  trace_id: "63a43603fb99457dae1f907162130221",
  trace_name: "index",
  span_name: "north",
  generation_name: "batch",
  parent_span_id: "09123101abd45f00",
  document: { count: 3 },
};
const cost = {
  cost: 0.000015,
  is_byok: false,
  cost_details: {
    upstream_inference_prompt_cost: 0.000013,
    upstream_inference_completions_cost: 0,
    upstream_inference_request_cost: 0.000002,
    upstream_inference_cost: 0.000015,
  },
};
const requestId = "gen-1798000100-PierEmbeddings01";
const tracking = { session_id: "ferry-batch", trace, user: "viewer7" };
const provider = {
  require_parameters: true,
  sort: "price",
  allow_fallbacks: true,
  data_collection: "deny",
  zdr: true,
};
const asText = (text: string) => ({ type: "text", text });
const img = { type: "image_url", image_url: { url: pngURI(png(7, 512)) } };
const remote = {
  type: "image_url",
  image_url: { url: "https://example.invalid/pier.jpg?r=4%2F4" },
};
const sound = {
  type: "input_audio",
  input_audio: { data: uri("audio/wav", wave()), format: "wav" },
};
const music = {
  type: "input_audio",
  input_audio: { data: uri("audio/mpeg", mp3), format: "mp3" },
};
const video = {
  type: "input_video",
  input_video: { data: uri("video/mp4", clip), format: "mp4" },
};
const file = {
  type: "input_file",
  input_file: { data: pdfURI, format: "pdf" },
};
const entry = (...content: Obj[]) => ({ content });
const status = (code: number, message: string, metadata: Obj = {}) =>
  json(
    { error: { message, code, metadata } },
    code,
    code === 429 ? { "retry-after": "5" } : {},
  );
const routed = (
  key: string,
  tag: string,
  body: Obj,
  offered: Reply,
  note?: string,
) =>
  single(
    prefix("router/" + key),
    tag,
    identity(String(body.model), { base: "/api", dialect: "openrouter" }),
    same(
      request(or, body, { headers: { "x-session-id": "header-session" } }),
      offered,
    ),
    note,
  );

const routerModel = "openai/" + small;
const routerBase = { dimensions: 128, provider, ...tracking };
const routerSettings = { ...routerBase, input_type: "search_document" };
const routerParagraphs = [[word, phrase], [word], [multilingual, word, phrase]];

function* router(): Plan {
  const paragraphs = routerParagraphs,
    model = routerModel,
    settings = routerSettings,
    base = routerBase;
  for (const encoding_format of ["float", "base64"]) {
    const values = [
      first,
      next,
      vector(128, 2),
      vector(128, 3),
      vector(128, 4),
      vector(128, 5),
    ];
    const data = rows(
      encoding_format === "float" ? values : values.map(base64),
      [0, 0, 1, 2, 2, 2],
    );
    const response = {
      id: requestId,
      model: virtual,
      object: "list",
      data,
      usage: { ...stats(68), ...cost },
    };
    // Sources checked 2026-12-18 · emb.router.context
    // https://openrouter.ai/openapi.json
    yield routed(
      "context-" + encoding_format,
      context,
      input(virtual, paragraphs, { ...settings, encoding_format }),
      json(response),
      "The mock supports contextual embeddings. Equal strings from different documents can have distinct vectors.",
    );
  }
  // Sources checked 2026-12-18 · emb.router.context
  // https://openrouter.ai/openapi.json
  yield routed(
    "single-document",
    context,
    input(virtual, [[word]], settings),
    json({
      object: "list",
      model: virtual,
      data: rows([first], [0]),
    }),
  );
  // Sources checked 2026-12-18 · emb.router.context
  // https://openrouter.ai/openapi.json
  yield routed(
    "query",
    context,
    input(virtual, [word, phrase], {
      input_type: "search_query",
      ...base,
      session_id: "a".repeat(256),
    }),
    json(
      list(virtual, [first, next], 13, {
        id: requestId,
        usage: { ...stats(13), ...cost, is_byok: true },
      }),
    ),
  );
  // Sources checked 2026-12-18 · emb.router.context
  // https://openrouter.ai/openapi.json
  yield routed(
    "no-index",
    context,
    input(model, word, base),
    json({
      object: "list",
      model,
      data: [{ object: "embedding", embedding: first }],
    }),
    "OpenRouter's embedding row schema does not require an index, and usage and response ID are optional.",
  );
  for (const [name, data, vectors, count] of [
    ["string", word, [first], 3],
    ["batch", [word, phrase], [first, next], 12],
    ["ids", [931, 0], [first], 2],
    ["nested", [[931], [0, 931]], [first, next], 3],
  ] as [string, unknown, number[][], number][]) {
    const body = input(model, data, {
      ...base,
      encoding_format: "float",
      provider: {
        ...provider,
        only: ["openai"],
        order: ["openai"],
        options: { openai: { dimensions: 128 } },
      },
    });
    // Sources checked 2026-12-18 · emb.router.context
    // https://openrouter.ai/openapi.json
    yield routed(
      "openai-" + name,
      context,
      body,
      json(list(model, vectors, count)),
    );
  }
  yield* routerMedia();
  yield* routerFailures();
}
function* routerMedia(): Plan {
  const base = routerBase;
  for (const [name, content, usage, total] of [
    ["image", [asText(word), img], { text_tokens: 3, image_tokens: 258 }, 261],
    [
      "remote",
      [remote, asText(word)],
      { text_tokens: 3, image_tokens: 258 },
      261,
    ],
    [
      "jpeg",
      [
        { type: "image_url", image_url: { url: uri("image/jpeg", jpeg) } },
        asText(phrase),
      ],
      { image_tokens: 258, text_tokens: 8 },
      266,
    ],
    ["wav", [sound, asText(word)], { audio_tokens: 3, text_tokens: 3 }, 6],
    ["mp3", [asText(word), music], { audio_tokens: 5, text_tokens: 3 }, 8],
    [
      "video",
      [video, asText(phrase)],
      { text_tokens: 8, video_tokens: 258 },
      266,
    ],
    ["file", [asText(word), file], { text_tokens: 3, file_tokens: 275 }, 278],
    [
      "all",
      [asText(word), sound, img, video, asText(phrase), file],
      {
        text_tokens: 11,
        image_tokens: 258,
        audio_tokens: 3,
        video_tokens: 258,
        file_tokens: 275,
      },
      805,
    ],
  ] as [string, Obj[], Obj, number][]) {
    const q = input(multimodal, [entry(...content)], base);
    // Sources checked 2026-12-18 · emb.router.media
    // https://openrouter.ai/openapi.json
    yield routed(
      "media-" + name,
      media,
      q,
      json(
        list(multimodal, [first], total, {
          id: requestId,
          usage: { ...stats(total), prompt_tokens_details: usage, ...cost },
        }),
      ),
    );
  }
  const groups = [
    entry(asText(word), img),
    entry(file, asText(phrase)),
    entry(video, sound),
  ];
  // Sources checked 2026-12-18 · emb.router.media
  // https://openrouter.ai/openapi.json
  yield routed(
    "independent",
    media,
    input(multimodal, groups, { ...base, encoding_format: "base64" }),
    json(
      list(multimodal, [first, next, vector(128, 2)].map(base64), 805, {
        usage: {
          ...stats(805),
          ...cost,
          is_byok: true,
          prompt_tokens_details: {
            text_tokens: 11,
            image_tokens: 258,
            audio_tokens: 3,
            video_tokens: 258,
            file_tokens: 275,
          },
        },
      }),
    ),
  );
  for (const [label, field] of [
    ["audio", "wav"],
    ["file", "pdf"],
    ["video", "mp4"],
  ]) {
    const data = field === "pdf" ? pdf : field === "mp4" ? clip : wave();
    const type = "input_" + label;
    // Sources checked 2026-12-18 · emb.router.media
    // https://openrouter.ai/openapi.json
    yield routed(
      "formatless-" + label,
      media,
      input(multimodal, [entry({ type, [type]: { data } })], base),
      json(list(multimodal, [first], 258)),
      "Compatibility origin accepts the optional format key's omission.",
    );
  }
}
function* routerFailures(): Plan {
  const paragraphs = routerParagraphs,
    model = routerModel,
    settings = routerSettings;
  for (const [key, q] of Object.entries({
    query: input(virtual, paragraphs, { input_type: "search_query" }),
    unqualified: input(model, paragraphs, { input_type: "search_document" }),
    empty: input(virtual, [[word], []], settings),
    blank: input(virtual, [[word, ""]], settings),
    mixed: input(virtual, [word, [phrase]], settings),
    missingMedia: input(multimodal, [
      entry({ type: "input_file", input_file: { format: "pdf" } }),
    ]),
    badMedia: input(multimodal, [entry()]),
    session: input(model, word, { session_id: "a".repeat(257) }),
    dimension: input(model, word, { dimensions: 0 }),
  }))
    // Sources checked 2026-12-18 · emb.router.errors
    // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
    yield routed(
      "bad-" + key,
      errors,
      q,
      status(400, "Invalid embedding input."),
    );
  for (const code of [
    401, 402, 403, 404, 408, 413, 429, 499, 500, 502, 503, 504, 524, 529,
  ])
    // Sources checked 2026-12-18 · emb.router.errors
    // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
    yield routed(
      "http-" + code,
      errors,
      input(model, word),
      status(code, "Synthetic router error.", { provider_name: "OpenAI" }),
    );
}

function* compatibility(): Plan {
  const model = "openai/" + small;
  for (const [kind, values, embeddings] of [
    ["one", word, [vector(1536)]],
    ["array", [word, phrase], [vector(768), vector(768, 1)]],
  ] as const) {
    const q = input(
      model,
      values,
      kind === "one"
        ? {}
        : { dimensions: 768, providerOptions: { openai: { user: "demo" } } },
    );
    const answer = list(model, [...embeddings], kind === "one" ? 3 : 12, {
      providerMetadata: { gateway: { routing: {}, cost: "0.00000012" } },
    });
    // Sources checked 2026-12-18 · emb.vercel
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/embeddings
    yield native("vercel/" + kind, "emb.vercel", q, json(answer), undefined, {
      dialect: "vercel",
    });
  }
  for (const model of [current, old])
    // Sources checked 2026-12-18 · emb.google.openai
    // https://aistudio.google.com/docs/openai#embeddings
    yield single(
      prefix("google-openai/" + model),
      "emb.google.openai",
      route("chat_completion", model, { base: "/v1beta/openai" }),
      same(
        request("/v1beta/openai/embeddings", input(model, word)),
        json(list(model, [vector(3072)], 4)),
      ),
    );
}

export function* embeddingProviders(): Plan {
  yield* ollamaEmbeddings();
  yield* router();
  yield* compatibility();
}
