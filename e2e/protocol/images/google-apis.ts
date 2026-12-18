import {
  both,
  googleModes,
  json,
  live,
  request,
  signal,
  type Gate,
  type Mode,
  type Obj,
} from "../contract";
import {
  nativeGeneration,
  route,
  same,
  single,
  variants,
  type Plan,
} from "../examples";
import { googleError } from "../fixtures/errors";
import { gemini, geminiAPI } from "../fixtures/gemini";
import { b64, inline, jpeg, png } from "../fixtures/media";
import { count, text, visitor } from "../gemini/common";
import { generated, interaction } from "../gemini/interaction-common";
import { banana } from "./banana";
import {
  created,
  heldMedia,
  instruction,
  markupXML,
  prompt,
  square,
  vectorPrompt,
} from "./common";

const tag = "img.gemini.interaction";
const content = (data: string, mime_type = "image/png", extra: Obj = {}) => ({
  type: "image",
  mime_type,
  data,
  ...extra,
});
const phrase = (text: string) => ({ type: "text", text });
const format = {
  type: "image",
  image_size: "1K",
  aspect_ratio: "1:1",
  mime_type: "image/png",
};
const first = png(1);
const after = png("edited");
const key = "v1_poster_01";
const key2 = "v1_poster_02";
const stamp = "2026-12-10T04:36:25Z";
const headers = { "api-revision": "2026-05-20" };
const start = {
  model: banana,
  input: prompt,
  store: true,
  response_format: [{ type: "text" }, format],
};
const target = route("gemini", banana);

function signature(id: string) {
  const signature = b64("ix-poster-" + id);
  return {
    initial: { type: "thought" },
    full: { type: "thought", signature },
    deltas: [{ type: "thought_signature", signature }],
  };
}
const usage = (pictures: number, tokens = 1120, text = 3, inputs = 891) => ({
  total_input_tokens: inputs,
  total_cached_tokens: 0,
  total_thought_tokens: 162,
  total_output_tokens: pictures * tokens + text,
  total_tokens: inputs + 162 + pictures * tokens + text,
  output_tokens_by_modality: [
    { modality: "image", tokens: pictures * tokens },
    ...(text ? [{ modality: "text", tokens: text }] : []),
  ],
});
function draw(
  mode: Mode,
  q: Obj,
  items: Parameters<typeof interaction>[2],
  gate: Gate,
  extra: Obj,
) {
  const pair = interaction(mode, q, items, gate, { extra });
  return same({ ...pair.client, headers }, pair.offered, pair.observation);
}
function mixed(
  mode: Mode,
  q: Obj,
  image: string,
  follow = false,
  annotated?: Obj[],
) {
  const output = content(
    image,
    "image/png",
    annotated ? { annotations: annotated } : {},
  );
  const deltas = [
    phrase("Flag"),
    phrase(" panel."),
    content(image),
    ...(annotated
      ? [{ type: "image_annotation_delta", annotations: annotated }]
      : []),
  ];
  const call = follow ? key2 : key;
  const extra = {
    id: call,
    usage: usage(1),
    ...(follow ? { created: stamp, updated: "2026-12-10T04:36:27Z" } : {}),
    ...(q.previous_interaction_id ? { previous_interaction_id: key } : {}),
  };
  return draw(
    mode,
    q,
    [
      signature(call),
      generated([phrase("Flag panel."), output], deltas, { usage: usage(1) }),
    ],
    live("Flag", signal(image, "media", 1)),
    extra,
  );
}

function* interactions(): Plan {
  yield* interactionsImageInteraction();
  const annotate = (reference_type: string) => [
    { type: "image_metadata", reference_type },
  ];
  const input = [
    content(first, "image/png", { annotations: annotate("base_image") }),
    content(png("binary"), "image/png", { annotations: annotate("mask") }),
    phrase(instruction),
  ];
  yield* interactionsInteractionMasked(input);
  const imageOnly = { ...start, response_format: format };
  yield* layeredImages();
  const svg = {
    ...imageOnly,
    input: vectorPrompt,
    response_modalities: ["text", "image"],
    generation_config: {
      thinking_level: "medium",
      image_config: { task: "svg_layering" },
    },
    response_format: { type: "image", image_size: "1K", aspect_ratio: "1:1" },
  };
  const layers = [content(markupXML, "image/svg+xml"), content(png(9))];
  // Sources checked 2026-12-18 · img.gemini.interaction
  // https://aistudio.google.com/docs/image-generation
  // https://aistudio.google.com/docs/streaming
  yield* variants("image/interaction/svg", tag, both, target, (mode) =>
    draw(
      mode,
      svg,
      [signature(key), generated(layers)],
      heldMedia(markupXML, png(9)),
      {
        id: key,
        usage: usage(1, 1120, 110),
      },
    ),
  );
  for (const [name, extra] of Object.entries({
    jpeg: {
      ...imageOnly,
      response_format: {
        ...format,
        mime_type: "image/jpeg",
        background: "transparent",
      },
    },
    svgHistory: { ...svg, previous_interaction_id: key },
    svgTools: { ...svg, tools: [{ type: "google_search" }] },
    textUpscale: {
      ...start,
      generation_config: { image_config: { task: "upscale" } },
    },
    emptyMask: {
      ...start,
      input: [
        input[0],
        content(png("black"), "image/png", { annotations: annotate("mask") }),
        input[2],
      ],
    },
  }))
    // Sources checked 2026-12-18 · img.gemini.interaction
    // https://aistudio.google.com/docs/image-generation
    // https://aistudio.google.com/docs/streaming
    yield* variants(
      "image/interaction/reject-" + name,
      tag,
      both,
      target,
      (mode) => {
        const query = mode === "json" ? extra : { ...extra, stream: true };
        return same(
          request("/v1beta/interactions", query, {
            auth: "x-goog-api-key",
            headers,
          }),
          json(
            {
              error: {
                code: "invalid_argument",
                message: "Invalid image configuration.",
              },
            },
            400,
          ),
          mode === "sse" ? { control: "rejected" } : undefined,
        );
      },
    );
}
function* layeredImages(): Plan {
  const imageOnly = { ...start, response_format: format };
  for (const [name, settings, images, cost] of [
    [
      "layers",
      {
        input: [
          content(first),
          phrase("Separate this graphic into three layers."),
        ],
      },
      [content(png(3)), content(png(-4)), content(png(-5))],
      1120,
    ],
    [
      "upscale",
      {
        generation_config: { image_config: { task: "upscale" } },
        input: [content(first), content(png(2))],
        response_format: {
          type: "image",
          image_size: "2K",
          mime_type: "image/png",
        },
      },
      [content(png(1, 2048)), content(png(2, 2048))],
      1680,
    ],
  ] as [string, Obj, ReturnType<typeof content>[], number][]) {
    // Sources checked 2026-12-18 · img.gemini.interaction
    // https://aistudio.google.com/docs/image-generation
    // https://aistudio.google.com/docs/streaming
    yield* variants("image/interaction/" + name, tag, both, target, (mode) =>
      draw(
        mode,
        { ...imageOnly, ...settings },
        images.flatMap((part, i) => [
          signature(String(i)),
          generated([part], [part], {
            usage: usage(i + 1, cost, 0, name === "upscale" ? 2240 : 1120),
          }),
        ]),
        heldMedia(images[0].data, images[1].data),
        {
          id: key,
          usage: usage(
            images.length,
            cost,
            0,
            name === "upscale" ? 2240 : 1120,
          ),
        },
      ),
    );
  }
}

function* interactionsInteractionMasked(
  input: (
    | { type: string; mime_type: string; data: string }
    | { type: string; text: string }
  )[],
): Plan {
  // Sources checked 2026-12-18 · img.gemini.interaction
  // https://aistudio.google.com/docs/image-generation
  // https://aistudio.google.com/docs/streaming
  yield* variants("image/interaction/masked", tag, both, target, (mode) =>
    mixed(mode, { ...start, input }, after),
  );
  const q = {
    ...start,
    input: "Use a source flag for the palette.",
    tools: [
      { type: "google_search", search_types: ["image_search", "web_search"] },
    ],
  };
  const source = {
    type: "url_citation",
    url: "https://example.invalid/port",
    title: "Port",
    image_url: "https://example.invalid/flag.png",
  };
  // Sources checked 2026-12-18 · img.gemini.interaction
  // https://aistudio.google.com/docs/image-generation
  // https://aistudio.google.com/docs/streaming
  yield* variants("image/interaction/annotation", tag, both, target, (mode) =>
    mixed(mode, q, png(6), false, [source]),
  );
}

function* interactionsImageInteraction(): Plan {
  for (const [name, profile] of Object.entries({
    standard: format,
    transparent: { ...format, background: "transparent" },
    auto: { ...format, background: "auto", delivery: "inline" },
    opaque: { ...format, background: "opaque" },
  })) {
    const bytes = name === "transparent" ? png("layer") : first;
    const query = { ...start, response_format: [{ type: "text" }, profile] };
    // Sources checked 2026-12-18 · img.gemini.interaction
    // https://aistudio.google.com/docs/image-generation
    // https://aistudio.google.com/docs/streaming
    yield* variants("image/interaction/" + name, tag, both, target, (mode) =>
      mixed(mode, query, bytes),
    );
  }
  const follow = { ...start, input: instruction, previous_interaction_id: key };
  // Sources checked 2026-12-18 · img.gemini.interaction
  // https://aistudio.google.com/docs/image-generation
  // https://aistudio.google.com/docs/streaming
  yield* variants("image/interaction/previous", tag, both, target, (mode) => [
    mixed(mode, start, first),
    mixed(mode, follow, after, true),
  ]);
  const prior = {
    type: "model_output",
    content: [phrase("Flag panel."), content(first)],
  };
  const manual = {
    ...start,
    input: [
      { type: "user_input", content: [phrase(prompt)] },
      signature(key).full,
      prior,
      { type: "user_input", content: [phrase(instruction)] },
    ],
    store: false,
  };
  // Sources checked 2026-12-18 · img.gemini.interaction
  // https://aistudio.google.com/docs/image-generation
  // https://aistudio.google.com/docs/streaming
  yield* variants("image/interaction/replay", tag, both, target, (mode) =>
    mixed(mode, manual, after, true),
  );
}

const prefix =
  "/v1/projects/protocol-lab/locations/global/publishers/google/models/";
const outputUriPrefix = "gs://protocol-output/flags/";
const file = (name: string, mimeType: string) => ({
  fileData: { mimeType, fileUri: outputUriPrefix + name },
});
const vertexPath = (mode: Mode, model = banana) =>
  prefix +
  model +
  (mode === "json"
    ? ":generateContent"
    : ":streamGenerateContent" + (mode === "sse" ? "?alt=sse" : ""));
const vertex = "img.vertex";
const vertexRequest = (imageConfig: Obj) => ({
  model: banana,
  contents: [visitor(text(prompt))],
  generationConfig: {
    responseModalities: ["TEXT", "IMAGE"],
    imageConfig,
    thinkingConfig: { thinkingLevel: "MEDIUM", includeThoughts: false },
  },
  outputConfig: { outputUriPrefix },
});
function* vertexImages(): Plan {
  const options = { mimeType: "image/jpeg", compressionQuality: 90 };
  for (const imageSize of [
    "1536x768",
    "1920x1080",
    "512x512",
    "2048x2048",
    "2048x256",
    "256x2048",
    "4K",
    "8K",
  ]) {
    const input = vertexRequest({ imageSize, imageOutputOptions: options });
    const picture = {
      ...file("image_987654321.jpeg", "image/jpeg"),
      thoughtSignature: b64("render-" + imageSize),
    };
    const title = text("Flag.", { thoughtSignature: b64("caption") });
    const tokens =
      imageSize === "8K"
        ? 11340
        : imageSize === "4K"
          ? 3780
          : ["512x512", "2048x256", "256x2048"].includes(imageSize)
            ? 1120
            : 1680;
    const response = gemini(
      input,
      [title, picture],
      [[title], [picture]],
      live("Flag", signal(picture.fileData.fileUri, "result")),
      {
        common: { createTime: "2026-12-12T06:01:00Z" },
        usage: count(43, tokens + 3, 90, 0, {
          trafficType: "ON_DEMAND",
          candidatesTokensDetails: [
            { modality: "IMAGE", tokenCount: tokens },
            { modality: "TEXT", tokenCount: 3 },
          ],
        }),
      },
    );
    // Sources checked 2026-12-18 · img.vertex
    // https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
    yield* variants(
      "image/vertex/size-" + imageSize,
      vertex,
      googleModes,
      target,
      (mode) =>
        nativeGeneration(
          mode,
          { ...geminiAPI, path: vertexPath(mode), auth: "bearer" },
          response,
        ),
    );
  }
  yield* vertexFileInputs();
  yield* vertexInline();
  const destination = { outputUriPrefix };
  for (const [name, imageConfig] of Object.entries({
    ratio: { imageSize: "1920x1080", aspectRatio: "16:9" },
    small: { imageSize: "32x32" },
    large: { imageSize: "4096x4096" },
    wide: { imageSize: "3072x256" },
    zero: { imageSize: "0x1110" },
    access: { imageSize: "1K" },
  })) {
    const denied = name === "access";
    const { generationConfig, contents } = vertexRequest(imageConfig);
    // Sources checked 2026-12-18 · img.vertex
    // https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
    yield* variants(
      "image/vertex/error-" + name,
      vertex,
      googleModes,
      target,
      (mode) =>
        same(
          request(vertexPath(mode), {
            generationConfig,
            contents,
            outputConfig: destination,
          }),
          denied
            ? googleError("Storage access denied.", "PERMISSION_DENIED", 403)
            : googleError("Unsupported dimensions.", "INVALID_ARGUMENT", 400),
          mode === "sse" || mode === "array"
            ? { control: "rejected" }
            : undefined,
        ),
    );
  }
}
function vertexImageQuery() {
  return vertexRequest({
    imageSize: "1K",
    imageOutputOptions: { mimeType: "image/png" },
  });
}
function* vertexFileInputs(): Plan {
  const thought = text("Compare palettes.", { thought: true });
  const a = {
    ...file("image_874209_0.png", "image/png"),
    thoughtSignature: b64("first"),
  };
  const b = {
    ...file("image_874209_1.png", "image/png"),
    thoughtSignature: b64("next"),
  };
  const q = vertexImageQuery();
  const content = [
    {
      fileData: {
        mimeType: "image/png",
        fileUri: "gs://protocol-input/front.png",
      },
    },
    text("Two variations."),
  ];
  const input = {
    ...q,
    contents: [visitor(...content)],
    generationConfig: {
      ...q.generationConfig,
      thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: true },
    },
  };
  const result = gemini(
    input,
    [thought, a, b],
    [[thought], [a], [b]],
    live(
      signal(a.fileData.fileUri, "result"),
      signal(b.fileData.fileUri, "result"),
    ),
    { usage: count(1125, 2240, 275, 0, { trafficType: "ON_DEMAND" }) },
  );
  // Sources checked 2026-12-18 · img.vertex
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
  yield* variants(
    "image/vertex/gcs-input",
    vertex,
    googleModes,
    target,
    (mode) =>
      nativeGeneration(
        mode,
        { ...geminiAPI, path: vertexPath(mode), auth: "bearer" },
        result,
      ),
  );
  const older = "gemini-3.1-flash-image";
  const thoughtImage = {
    ...file("thoughtimage874209_0.png", "image/png"),
    thought: true,
  };
  const sketch = gemini(
    { ...input, model: older },
    [thoughtImage, a, b],
    [[thoughtImage], [a], [b]],
    live(
      signal(a.fileData.fileUri, "result"),
      signal(b.fileData.fileUri, "result"),
    ),
    { usage: count(1125, 2240, 450, 0, { trafficType: "ON_DEMAND" }) },
  );
  // Sources checked 2026-12-18 · img.vertex
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
  yield* variants(
    "image/vertex/gcs-thought",
    vertex,
    googleModes,
    route("gemini", older),
    (mode) =>
      nativeGeneration(
        mode,
        { ...geminiAPI, path: vertexPath(mode, older), auth: "bearer" },
        sketch,
      ),
  );
}
function* vertexInline(): Plan {
  const { outputConfig: _destination, ...plain } = vertexImageQuery();
  const pixels = {
    ...inline("image/png", png(2)),
    thoughtSignature: b64("delivered"),
  };
  const lead = text("Layout.", { thoughtSignature: b64("lead") });
  const inlineResult = gemini(
    plain,
    [lead, pixels],
    [[lead], [pixels]],
    live("Layout", signal(png(2), "media")),
    {
      usage: count(42, 1123),
    },
  );
  // Sources checked 2026-12-18 · img.vertex
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
  yield* variants("image/vertex/inline", vertex, googleModes, target, (mode) =>
    nativeGeneration(
      mode,
      { ...geminiAPI, path: vertexPath(mode), auth: "bearer" },
      inlineResult,
    ),
  );
}

function* compatibility(): Plan {
  const path = "/v1beta/openai/images/generations";
  for (const model of [
    "gemini-2.5-flash-image",
    "gemini-3-pro-image-preview",
  ]) {
    const google = {
      aspect_ratio: "1:1",
      generation_config: { responseModalities: ["IMAGE"], candidateCount: 2 },
      safety_settings: [
        { category: "HARM_CATEGORY_HATE_SPEECH", threshold: "BLOCK_ONLY_HIGH" },
      ],
      ...(model === "gemini-3-pro-image-preview"
        ? { tools: [{ google_search: {} }] }
        : {}),
    };
    const input = {
      model,
      prompt,
      response_format: "b64_json",
      n: 1,
      size: square,
    };
    const base = { created, data: [{ b64_json: jpeg }] };
    // Sources checked 2026-12-18 · img.gemini.compat
    // https://aistudio.google.com/docs/openai
    yield single(
      "image/google-compatible/" + model,
      "img.gemini.compat",
      route("openai_image", model),
      same(request(path, input), json(base)),
    );
    // Sources checked 2026-12-18 · img.gemini.compat
    // https://aistudio.google.com/docs/openai
    yield single(
      "image/google-compatible/extra-" + model,
      "img.gemini.compat",
      route("openai_image", model),
      same(
        request(path, { ...input, n: 2, extra_body: { google } }),
        json({
          created,
          data: [{ b64_json: jpeg }, { b64_json: png(27) }],
        }),
      ),
      "Compatibility-layer extensions are nested under extra_body.google.",
    );
  }
}

export function* alternateGoogle(): Plan {
  yield* interactions();
  yield* vertexImages();
  yield* compatibility();
}
