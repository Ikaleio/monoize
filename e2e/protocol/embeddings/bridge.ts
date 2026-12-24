import {
  json,
  request,
  specimen,
  type Obj,
  type Request,
  type Target,
} from "../contract";
import { noUpstream, route, single, type Plan } from "../examples";
import { googleError, openaiError } from "../fixtures/errors";
import {
  clip,
  inline,
  pdf,
  pdfURI,
  png,
  pngURI,
  uri,
  wave,
} from "../fixtures/media";
import { matches, oneOf, optional } from "../match";
import {
  base64,
  current,
  document,
  identity,
  input,
  list,
  old,
  path,
  phrase,
  prefix,
  rows,
  stats,
  vector,
  word,
} from "./common";
import {
  embed,
  googleRequest,
  stats as googleUsage,
  text,
  values as components,
} from "./google";

const textTag = "emb.cross.text";
const encoding = "emb.cross.encoding";
const media = "emb.cross.document";
const clause =
  "Separate string inputs correspond to independent batch entries. The model and its vector space are the same on both sides.";
const label = (id: string) => prefix("convert/" + id);
/** gemini-embedding-001 ignores `embedContentConfig`. Checked against the API on 2026-12-25. */
const shortened = (outputDimensionality: number) => ({ outputDimensionality });

function* textConversion(): Plan {
  yield* textConversionDimension();
  const d = 128;
  const expected = vector(d);
  const values = [expected, vector(d, 1)];
  const wire = request(
    path,
    input(current, [word, phrase], { dimensions: d, encoding_format: "float" }),
  );
  const batch = googleRequest(
    current,
    {
      requests: [word, phrase].map((s) =>
        embed(current, [text(s)], shortened(d)),
      ),
    },
    true,
  );
  const output = json({
    embeddings: values.map((values) => ({ values })),
    usageMetadata: googleUsage(17),
  });
  // Sources checked 2026-12-18 · emb.cross.encoding
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield single(
    label("binary-backend"),
    encoding,
    identity(current),
    {
      client: batch,
      upstream: wire,
      offered: json(list(current, values.map(base64), 17)),
      expected: output,
    },
    "A compatibility origin returns float32 Base64 despite the preference. Convert all components without decimal rounding.",
  );
  const unsafe = json(
    {
      error: {
        type: matches(".+"),
        message: matches(".+"),
        code: optional(oneOf(null, matches(".+"))),
        param: optional(null),
      },
    },
    502,
  );
  for (const [name, returned] of Object.entries({
    short: [{ values: expected }],
    truncated: [{ values: expected }, { values: expected.slice(1) }],
  }))
    // Sources checked 2026-12-18 · emb.cross.encoding
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield single(
      label("bad-shape-" + name),
      encoding,
      route("gemini", current),
      {
        client: wire,
        upstream: batch,
        offered: json({ embeddings: returned, usageMetadata: googleUsage(17) }),
        expected: unsafe,
      },
      "No result may be silently padded, duplicated or omitted. The gateway error mapping is a suite convention.",
    );
  for (const [name, items] of Object.entries({
    duplicate: [rows(values)[1], rows(values)[1]],
    invalid: [rows(values)[0], { ...rows(values)[1], index: 9 }],
    base64: rows([base64(expected), "AQI="]),
  }))
    // Sources checked 2026-12-18 · emb.cross.encoding
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield single(
      label("bad-index-" + name),
      encoding,
      identity(current),
      {
        client: batch,
        upstream: wire,
        offered: json({
          object: "list",
          model: current,
          data: items,
          usage: stats(17),
        }),
        expected: json(
          { error: { status: "INTERNAL", code: 502, message: matches(".+") } },
          502,
        ),
      },
      "Ambiguous row assignment or invalid binary data must yield a visible translation error.",
    );
  yield* textConversionLimited(wire, batch);
}

function* textConversionLimited(wire: Request, batch: Request): Plan {
  const limited = googleError(
    "Rate limited.",
    "RESOURCE_EXHAUSTED",
    429,
    undefined,
    { "retry-after": "5" },
  );
  const throttled = openaiError(
    "json",
    "Rate limited.",
    null,
    "rate_limit_exceeded",
    429,
    "rate_limit_error",
    {
      "retry-after": "5",
    },
  );
  // Sources checked 2026-12-18 · emb.cross.text
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
  yield single(label("rate-to-google"), textTag, route("gemini", current), {
    client: wire,
    upstream: batch,
    offered: limited,
    expected: throttled,
  });
  // Sources checked 2026-12-18 · emb.cross.text
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
  yield single(label("rate-to-openai"), textTag, identity(current), {
    client: batch,
    upstream: wire,
    offered: throttled,
    expected: limited,
  });
}

function* textConversionDimension(): Plan {
  for (const model of [old, current])
    for (const dimension of [128, 768, 3072]) {
      const root = model + "-" + dimension;
      const v = (index: number) => components(model, dimension, index);
      const target = route("gemini", model);
      const inputs = (value: string) =>
        embed(model, [text(value)], shortened(dimension));
      for (const [name, data, order, usage] of [
        ["single", word, [0], 4],
        ["one", [word], [0], 4],
        ["batch", document, [0, 1, 2, 0], 39],
      ] as [string, string | string[], number[], number][]) {
        const many = Array.isArray(data);
        const query = many ? { requests: data.map(inputs) } : inputs(data);
        const google = googleRequest(model, query, many);
        const rowsInOrder = order.map(v);
        const answers = rowsInOrder.map((values) => ({ values }));
        const response = {
          ...(many ? { embeddings: answers } : { embedding: answers[0] }),
          usageMetadata: googleUsage(usage),
        };
        for (const encoding_format of ["float", "base64", undefined]) {
          const open = request(
            path,
            input(model, data, {
              dimensions: dimension,
              ...(encoding_format ? { encoding_format } : {}),
            }),
          );
          const vectors =
            encoding_format === "base64"
              ? rowsInOrder.map(base64)
              : rowsInOrder;
          // Sources checked 2026-12-18 · emb.cross.text emb.cross.encoding
          // https://developers.openai.com/api/reference/resources/embeddings/methods/create
          // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
          // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
          // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
          yield single(
            label(
              "to-google-" +
                root +
                "-" +
                name +
                "-" +
                (encoding_format ?? "default"),
            ),
            textTag + " " + encoding,
            target,
            {
              client: open,
              upstream: google,
              offered: json(response),
              expected: json(list(model, vectors, usage)),
            },
            clause,
          );
        }
        const chat = request(
          path,
          input(model, data, {
            dimensions: dimension,
            encoding_format: "float",
          }),
        );
        const output = list(model, rowsInOrder, usage);
        // Sources checked 2026-12-18 · emb.cross.text
        // https://developers.openai.com/api/reference/resources/embeddings/methods/create
        // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
        yield single(
          label("to-openai-" + root + "-" + name),
          textTag,
          identity(model),
          {
            client: google,
            upstream: chat,
            offered: json(output),
            expected: json(response),
          },
          clause,
        );
        if (many && answers.length > 1) {
          const reverse = [
            output.data[2],
            output.data[3],
            output.data[1],
            output.data[0],
          ];
          // Sources checked 2026-12-18 · emb.cross.text
          // https://developers.openai.com/api/reference/resources/embeddings/methods/create
          // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
          yield single(
            label("index-" + root),
            textTag,
            identity(model),
            {
              client: google,
              upstream: chat,
              offered: json({ ...output, data: reverse }),
              expected: json(response),
            },
            "Google rows have no explicit index. Restore the input order before dropping OpenAI indices.",
          );
        }
      }
    }
}

function* multimodal(): Plan {
  const model = "google/" + current;
  const photo = png(6, 512);
  const audio = wave();
  const first = {
    content: [
      { type: "text", text: word },
      { type: "image_url", image_url: { url: pngURI(photo) } },
      {
        type: "input_audio",
        input_audio: { data: uri("audio/wav", audio), format: "wav" },
      },
    ],
  };
  const second = {
    content: [
      {
        type: "input_video",
        input_video: { data: uri("video/mp4", clip), format: "mp4" },
      },
      { type: "input_file", input_file: { data: pdfURI, format: "pdf" } },
      { type: "text", text: phrase },
    ],
  };
  const input = {
    model,
    input: [first, second],
    dimensions: 128,
    encoding_format: "float",
  };
  const upstream = request("/api/v1/embeddings", input);
  const google = googleRequest(
    current,
    {
      requests: [
        embed(
          current,
          [text(word), inline("image/png", photo), inline("audio/wav", audio)],
          shortened(128),
        ),
        embed(
          current,
          [
            inline("video/mp4", clip),
            inline("application/pdf", pdf),
            text(phrase),
          ],
          shortened(128),
        ),
      ],
    },
    true,
  );
  const vectors = [vector(128), vector(128, 1)];
  const routerAnswer = json(
    list(model, vectors, 805, {
      usage: {
        ...stats(805),
        prompt_tokens_details: {
          text_tokens: 11,
          image_tokens: 258,
          audio_tokens: 3,
          video_tokens: 258,
          file_tokens: 275,
        },
      },
    }),
  );
  const counts = [
    ["TEXT", 11],
    ["IMAGE", 258],
    ["AUDIO", 3],
    ["VIDEO", 258],
    ["DOCUMENT", 275],
  ];
  const googleAnswer = json({
    embeddings: vectors.map((values) => ({ values })),
    usageMetadata: googleUsage(
      805,
      counts.map(([modality, tokenCount]) => ({ modality, tokenCount })),
    ),
  });
  // Sources checked 2026-12-18 · emb.cross.document
  // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
  // https://aistudio.google.com/docs/embeddings
  yield single(
    label("media-to-google"),
    media,
    route("gemini", current, { models: { [model]: current } }),
    {
      client: upstream,
      upstream: google,
      offered: googleAnswer,
      expected: routerAnswer,
    },
  );
  // Sources checked 2026-12-18 · emb.cross.document
  // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
  // https://aistudio.google.com/docs/embeddings
  yield single(
    label("media-to-router"),
    media,
    identity(model, {
      base: "/api",
      dialect: "openrouter",
      models: { [current]: model },
    }),
    {
      client: google,
      upstream,
      offered: routerAnswer,
      expected: googleAnswer,
    },
  );
}

function* localBridge(): Plan {
  const model = "embeddinggemma";
  const values = [vector(128), vector(128, 1)];
  const target = identity(model, { dialect: "generic", base: "/api" });
  const local = request("/api/embed", {
    model,
    input: [word, phrase],
    dimensions: 128,
  });
  const result = json({
    model,
    embeddings: values,
    prompt_eval_count: 13,
    total_duration: 23456789,
    load_duration: 41234,
  });
  // Sources checked 2026-12-18 · emb.cross.encoding
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield single(
    label("to-ollama"),
    encoding,
    target,
    {
      client: request(
        path,
        input(model, [word, phrase], {
          dimensions: 128,
          encoding_format: "base64",
        }),
      ),
      upstream: { ...local, auth: "none" },
      offered: result,
      expected: json(list(model, values.map(base64), 13)),
    },
    "The configured local profile invokes the Ollama native embedding API.",
  );
  // Sources checked 2026-12-18 · emb.cross.text
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
  yield single(
    label("from-ollama"),
    textTag,
    identity(model, { dialect: "openai" }),
    {
      client: local,
      upstream: request(
        path,
        input(model, [word, phrase], {
          dimensions: 128,
          encoding_format: "float",
        }),
      ),
      offered: json(list(model, values, 13)),
      expected: json({ model, embeddings: values, prompt_eval_count: 13 }),
    },
    "The source does not report load duration. Do not infer a number.",
  );
}

function* rejections(): Plan {
  const message = matches(".+");
  const open = json(
    {
      error: {
        type: "invalid_request_error",
        message,
        param: optional(oneOf(null, matches(".+"))),
        code: optional(oneOf(null, matches(".+"))),
      },
    },
    400,
  );
  const google = json(
    { error: { code: 400, status: "INVALID_ARGUMENT", message } },
    400,
  );
  const deny = (key: string, target: Target, q: Request, toGoogle = true) =>
    specimen(
      label("unrepresentable-" + key),
      encoding + " " + media,
      "json",
      target,
      noUpstream("deny", q, toGoogle ? open : google),
      "No tokenizer, contextual chunk model or task adapter is configured for this target.",
    );
  for (const [key, data] of Object.entries({
    ids: [0, 931],
    batch: [
      [0, 931],
      [931, 931],
    ],
    media: [
      {
        content: [
          { type: "text", text: phrase },
          { type: "image_url", image_url: { url: pngURI(png(1)) } },
        ],
      },
    ],
  }))
    // Sources checked 2026-12-18 · emb.cross.encoding emb.cross.document
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
    // https://aistudio.google.com/docs/embeddings
    yield deny(key, route("gemini", old), request(path, input(old, data)));
  // Sources checked 2026-12-18 · emb.cross.encoding emb.cross.document
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
  // https://aistudio.google.com/docs/embeddings
  yield deny(
    "contextual",
    route("gemini", current),
    request("/api/v1/embeddings", {
      model: current,
      input: [[word, phrase], [phrase]],
      input_type: "search_document",
    }),
  );
  const notText = googleRequest(
    current,
    embed(current, [text(phrase), inline("image/png", png(1))]),
  );
  // Sources checked 2026-12-18 · emb.cross.encoding emb.cross.document
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
  // https://aistudio.google.com/docs/embeddings
  yield deny(
    "multimedia",
    identity(current, { dialect: "openai" }),
    notText,
    false,
  );
  const task: Obj = {
    taskType: "RETRIEVAL_DOCUMENT",
    title: "Summer timetable",
  };
  // Sources checked 2026-12-18 · emb.cross.encoding emb.cross.document
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request
  // https://aistudio.google.com/docs/embeddings
  yield deny(
    "title",
    identity(old, { dialect: "openai" }),
    googleRequest(old, embed(old, [text(phrase)], task)),
    false,
  );
}
export function* embeddingConversions(): Plan {
  yield* textConversion();
  yield* multimodal();
  yield* localBridge();
  yield* rejections();
}
