import { live, signal, type Obj, type Observation } from "../contract";
import type { Plan } from "../examples";
import { rejected } from "../fixtures/failure";
import {
  gemini,
  geminiAPI,
  geminiCases,
  type GeminiOptions,
} from "../fixtures/gemini";
import { b64, inline, jpeg, orientedJPEG, png, wave } from "../fixtures/media";
import { assistant, body, count, text, visitor } from "../gemini/common";
import { layers, remote, video } from "../gemini/media";
import {
  heldMedia,
  instruction,
  markupXML,
  prompt,
  vectorPrompt,
} from "./common";

export const banana = "gemini-nano-banana-3";
const two = "gemini-nano-banana-2.1";
const fast = "gemini-3.1-flash-image";
const lite = "gemini-3.1-flash-lite-image";
const pro = "gemini-3-pro-image";
const old = "gemini-2.5-flash-image";
const generate = "img.gemini.generate";
const edit = "img.gemini.edit";
const alpha = "img.gemini.alpha";
const signature = "img.gemini.signature";
const maskTag = "img.gemini.mask";
const upscale = "img.gemini.upscale";
const svg = "img.gemini.svg";
const grounded = "img.gemini.grounding";
const legacy = { ...geminiAPI, version: "v1" as const };
const pngOutput = {
  responseFormat: { image: { mimeType: "IMAGE_PNG", delivery: "INLINE" } },
};
const visual = { responseModalities: ["IMAGE"] };
const mixed = { responseModalities: ["TEXT", "IMAGE"] };
const sig = (id: string) => ({ thoughtSignature: b64("picture-" + id) });
const image = (data: string, type = "image/png") => inline(type, data);
const annotated = (bytes: string, id: string, mime = "image/png") => ({
  ...image(bytes, mime),
  ...sig(id),
});
const input = image(png(1));
const input2 = image(png(5));
const marked = (bytes: string, referenceType: string, mime = "image/png") => ({
  ...image(bytes, mime),
  imageMetadata: { referenceType },
});
export const baseImage = (bytes = png(1)) => marked(bytes, "BASE_IMAGE");
export const binary = (bytes = png("binary")) => marked(bytes, "MASK");
const dimensions = {
  "1:1": [1024, 1024],
  "1:4": [512, 2048],
  "1:8": [352, 2816],
  "2:3": [832, 1248],
  "3:2": [1248, 832],
  "3:4": [864, 1152],
  "4:1": [2048, 512],
  "4:3": [1152, 864],
  "4:5": [895, 1120],
  "5:4": [1120, 895],
  "8:1": [2816, 352],
  "9:16": [756, 1344],
  "16:9": [1344, 756],
  "21:9": [1493, 640],
};
const path = (name: string) => "image/gemini/" + name;
const countParts = (num: number, cost = 1120, prompt = 26) =>
  count(prompt, num * cost, 0, 0, {
    candidatesTokensDetails: [{ modality: "IMAGE", tokenCount: num * cost }],
  });

export function pictureRequest(
  parts: Obj[] = [text(prompt)],
  imageConfig: Obj = {},
  controls: Obj = {},
  model = banana,
  extra: Obj = {},
) {
  return body(
    { generationConfig: { ...mixed, imageConfig, ...controls }, ...extra },
    model,
    parts,
  );
}

const bad = (
  name: string,
  tag: string,
  q: Obj,
  message: string,
  api = geminiAPI,
) => rejected(path(name), tag, api, q, { message });
type CaseMetadata = [note?: string, api?: typeof geminiAPI];
const plans = (
  name: string,
  tags: string,
  q: Obj,
  parts: Obj[],
  gate: Observation,
  options: GeminiOptions = {},
  ...[note, api = geminiAPI]: CaseMetadata
) =>
  geminiCases(
    path(name),
    tags,
    gemini(
      q,
      parts,
      parts.map((p) => [p]),
      gate,
      { fragment: true, ...options },
    ),
    api,
    note,
  );
const only =
  "One whole image arrives without any earlier deliverable output. The multi-image sibling exercises early delivery.";

function described(
  name: string,
  tags: string,
  q: Obj,
  bytes: string,
  options: GeminiOptions = {},
  mime = "image/png",
  ...[note, api = geminiAPI]: CaseMetadata
) {
  const signed = q.model !== old;
  const title = text("Two panels.", signed ? sig("title") : {});
  const result = signed ? annotated(bytes, "result", mime) : image(bytes, mime);
  const parts = [title, result];
  const chunks = [
    [text("Two", signed ? sig("title") : {})],
    [text(" panels.")],
    [result],
  ];
  return geminiCases(
    path(name),
    tags,
    gemini(q, parts, chunks, live("Two", signal(bytes, "media")), {
      usage: count(26, 1125, 0, 0, {
        candidatesTokensDetails: [
          { modality: "IMAGE", tokenCount: 1120 },
          { modality: "TEXT", tokenCount: 5 },
        ],
      }),
      fragment: true,
      ...options,
    }),
    api,
    note,
  );
}

function* profiles(): Plan {
  for (const [aspectRatio, [width, height]] of Object.entries(dimensions)) {
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "aspect-" + aspectRatio.replace(":", "-"),
      generate,
      pictureRequest(undefined, { aspectRatio, imageSize: "1K" }, pngOutput),
      png(16, width, height),
    );
  }
  const tiers: [string, [string, number, number][]][] = [
    [
      banana,
      [
        ["1K", 1024, 1120],
        ["2K", 2048, 1680],
        ["4K", 4096, 3780],
        ["8K", 8192, 11340],
      ],
    ],
    [
      two,
      [
        ["1K", 1024, 1120],
        ["2K", 2048, 1680],
        ["4K", 4096, 2520],
      ],
    ],
    [
      fast,
      [
        ["512", 512, 747],
        ["1K", 1024, 1120],
        ["2K", 2048, 1680],
        ["4K", 4096, 2520],
      ],
    ],
    [
      pro,
      [
        ["1K", 1024, 1120],
        ["2K", 2048, 1120],
        ["4K", 4096, 2000],
      ],
    ],
  ];
  for (const [model, resolutions] of tiers)
    for (const [imageSize, side, imageTokens] of resolutions) {
      const query = pictureRequest(
        undefined,
        { imageSize, aspectRatio: "1:1" },
        pngOutput,
        model,
      );
      const usage = count(28, imageTokens + 5, 32, 0, {
        candidatesTokensDetails: [
          { modality: "IMAGE", tokenCount: imageTokens },
          { modality: "TEXT", tokenCount: 5 },
        ],
      });
      // Sources checked 2026-12-18 · img.gemini.generate
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      yield* described(
        "tier-" + model + "-" + imageSize,
        generate,
        query,
        png(11, side),
        { usage },
      );
    }
  yield* profilesStable();
}

function* profilesStable(): Plan {
  for (const model of [old, lite, fast, banana, two, pro]) {
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "stable-" + model,
      generate,
      pictureRequest(undefined, { aspectRatio: "1:1" }, {}, model),
      jpeg,
      { usage: count(28, model === old ? 1295 : 1125) },
      "image/jpeg",
      undefined,
      legacy,
    );
    const first = model === old ? image(png(61)) : annotated(png(61), "first");
    const second =
      model === old ? image(png(63)) : annotated(png(63), "second");
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* plans(
      "image-only-" + model,
      generate,
      pictureRequest(
        [text("Return two different flags.")],
        {},
        { ...visual, ...pngOutput },
        model,
      ),
      [first, second],
      heldMedia(png(61), png(63)),
      { usage: countParts(2, model === old ? 1290 : 1120) },
    );
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "audio-" + model,
      generate,
      pictureRequest(
        [inline("audio/wav", wave()), text(prompt)],
        {},
        {},
        model,
      ),
      "Audio input is unsupported.",
    );
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "limit-" + model,
      generate,
      pictureRequest(undefined, {}, { maxOutputTokens: 80 }, model),
      "Remove maxOutputTokens for this image profile.",
    );
  }
  for (const model of [banana, two, fast, lite]) {
    for (const thinkingLevel of ["MINIMAL", "LOW", "MEDIUM", "HIGH"]) {
      const q = pictureRequest(
        undefined,
        {},
        { thinkingConfig: { thinkingLevel, includeThoughts: true } },
        model,
      );
      const name = "thinking-" + model + "-" + thinkingLevel;
      if (
        thinkingLevel === "LOW" ||
        (thinkingLevel === "MEDIUM" && [fast, lite].includes(model))
      )
        // Sources checked 2026-12-18 · img.gemini.generate
        // https://aistudio.google.com/docs/image-generation?generate-content=true
        yield* bad(
          name,
          generate,
          q,
          "Unsupported level for this image model.",
        );
      else
        // Sources checked 2026-12-18 · img.gemini.generate
        // https://aistudio.google.com/docs/image-generation?generate-content=true
        yield* described(
          name,
          generate,
          q,
          jpeg,
          { usage: count(28, 1125, 87) },
          "image/jpeg",
        );
    }
  }
  yield* profilesBadTier();
}

function* profilesBadTier(): Plan {
  for (const [model, imageSize] of [
    [banana, "512"],
    [two, "512"],
    [two, "8K"],
    [fast, "8K"],
    [pro, "8K"],
    [banana, "0.5K"],
  ]) {
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "bad-tier-" + model + "-" + imageSize,
      generate,
      pictureRequest(undefined, { imageSize }, {}, model),
      "Resolution is unavailable for this model.",
    );
  }
  // Sources checked 2026-12-18 · img.gemini.generate
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* bad(
    "bad-stable-8K",
    generate,
    pictureRequest(undefined, { imageSize: "8K" }),
    "Use v1beta for 8K.",
    legacy,
  );
  for (const aspectRatio of ["1:1.5", "12:9", "2:1"])
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "aspect-invalid-" + aspectRatio.replace(":", "-"),
      generate,
      pictureRequest(undefined, { aspectRatio }),
      "Unsupported aspect ratio.",
    );
  for (const [imageSize, pixels] of [
    ["IMAGE_SIZE_FIVE_TWELVE", 512],
    ["IMAGE_SIZE_ONE_K", 1024],
    ["IMAGE_SIZE_TWO_K", 2048],
    ["IMAGE_SIZE_FOUR_K", 4096],
  ] as const) {
    const q = body(
      {
        generationConfig: {
          ...mixed,
          responseFormat: {
            text: { mimeType: "TEXT_PLAIN" },
            image: {
              mimeType: "IMAGE_PNG",
              aspectRatio: "ASPECT_RATIO_ONE_BY_ONE",
              imageSize,
              delivery: "INLINE",
            },
          },
        },
      },
      fast,
      prompt,
    );
    // Sources checked 2026-12-18 · img.gemini.generate
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "response-format-" + pixels,
      generate,
      q,
      png(30, pixels),
      {
        usage: count(
          36,
          { 512: 747, 1024: 1120, 2048: 1680, 4096: 2520 }[pixels] + 4,
        ),
      },
    );
  }
  const result = { ...remote("image/jpeg", "asset13"), ...sig("uri") };
  // Sources checked 2026-12-18 · img.gemini.generate
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "response-file",
    generate,
    body(
      {
        generationConfig: {
          ...mixed,
          responseFormat: {
            image: { mimeType: "IMAGE_JPEG", delivery: "URI" },
          },
        },
      },
      banana,
      prompt,
    ),
    [text("Here.", sig("intro")), result],
    live("Here", signal(result.fileData.fileUri, "result")),
    { usage: countParts(1) },
  );
}

function* inputs(): Plan {
  for (const model of [banana, two, fast, pro])
    for (const n of [1, 2, 5, 10, 14]) {
      const sources = Array.from({ length: n }, (_, i) =>
        i % 3 === 0
          ? remote("image/png", "source" + i)
          : image(png(i + 1, 512)),
      );
      const parts = [
        text("Compare references."),
        sources[0],
        text("Preserve their order."),
        ...sources.slice(1),
        text(instruction),
      ];
      // Sources checked 2026-12-18 · img.gemini.edit
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      yield* described(
        "ordered-" + model + "-" + n,
        edit,
        pictureRequest(parts, {}, {}, model),
        jpeg,
        {
          usage: count(35 + n * 560, 1125, 75),
        },
        "image/jpeg",
      );
    }
  for (const model of [lite, old])
    // Sources checked 2026-12-18 · img.gemini.edit
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "earlier-" + model,
      edit,
      pictureRequest([input, text(instruction)], {}, {}, model),
      jpeg,
      { usage: count(580, model === old ? 1294 : 1130) },
      "image/jpeg",
    );
  yield* inputsSignaturePositions();
}

function* inputsSignaturePositions(): Plan {
  const signedText = text("Two flags.", sig("first"));
  const main = annotated(png(35), "flag-one");
  const secondary = annotated(png(37), "flag-two");
  const scratch = { ...image(png(40)), thought: true };
  const reasoning = text("Check layout.", { thought: true });
  const sequence = [
    reasoning,
    scratch,
    signedText,
    text(" First."),
    main,
    text(" Next."),
    secondary,
  ];
  const request = pictureRequest(
    [text("Describe and draw two flags.")],
    {},
    {
      ...pngOutput,
      thinkingConfig: { includeThoughts: true, thinkingLevel: "HIGH" },
    },
    fast,
  );
  // Sources checked 2026-12-18 · img.gemini.signature img.gemini.generate
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "signature-positions",
    signature + " " + generate,
    request,
    sequence,
    heldMedia(png(35), png(37)),
    {
      usage: count(47, 2258, 426),
      candidate: { finishReason: "STOP" },
    },
  );
  // Sources checked 2026-12-18 · img.gemini.signature
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "thought-not-image",
    signature,
    request,
    [
      reasoning,
      { ...image(png(35)), thought: true },
      signedText,
      main,
      secondary,
    ],
    heldMedia(png(35), png(37)),
    { usage: count(47, 2249, 532) },
    "The visual thought deliberately matches the delivered image bytes. Its thought flag excludes it from incremental evidence.",
  );
  for (const [name, parts] of Object.entries({
    complete: sequence,
    hidden: sequence.slice(2),
  })) {
    const prior = visitor(text("Describe and draw two flags."));
    const q = {
      ...request,
      contents: [
        prior,
        assistant(...parts),
        visitor(text("Make only the second flag green.")),
      ],
    };
    // Sources checked 2026-12-18 · img.gemini.edit img.gemini.signature
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described("history-" + name, edit + " " + signature, q, png(29), {
      usage: count(2478, 1128, 370),
    });
  }
  // Sources checked 2026-12-18 · img.gemini.edit
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* bad(
    "too-many-images",
    edit,
    pictureRequest([
      ...Array.from({ length: 15 }, (_, i) => remote("image/jpeg", "s" + i)),
      text(instruction),
    ]),
    "An image request can contain at most 14 references.",
  );
}

function* transparency(): Plan {
  const rgba = png("layer");
  for (const [background, bytes, mime] of [
    ["AUTO", rgba, "image/png"],
    ["AUTO", jpeg, "image/jpeg"],
    ["OPAQUE", jpeg, "image/jpeg"],
    ["TRANSPARENT", rgba, "image/png"],
  ])
    // Sources checked 2026-12-18 · img.gemini.alpha
    // https://aistudio.google.com/docs/models/gemini-nano-banana-3
    yield* described(
      "background-" + background + "-" + mime.split("/")[1],
      alpha,
      pictureRequest([text("Two flags with a clear background.")], {
        background,
      }),
      bytes,
      {},
      mime,
    );
  for (const background of ["AUTO", "TRANSPARENT", "OPAQUE"]) {
    const q = pictureRequest(
      [image(rgba), text("Make the blue element green.")],
      { background },
    );
    const opaque = background === "OPAQUE";
    // Sources checked 2026-12-18 · img.gemini.alpha img.gemini.edit
    // https://aistudio.google.com/docs/models/gemini-nano-banana-3
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "alpha-edit-" + background,
      alpha + " " + edit,
      q,
      opaque ? jpeg : png(-8),
      { usage: count(1150, 1125) },
      opaque ? "image/jpeg" : "image/png",
    );
  }
  // Sources checked 2026-12-18 · img.gemini.alpha
  // https://aistudio.google.com/docs/models/gemini-nano-banana-3
  yield* bad(
    "transparent-jpeg",
    alpha,
    pictureRequest(
      undefined,
      { background: "TRANSPARENT" },
      {
        responseFormat: { image: { mimeType: "IMAGE_JPEG" } },
      },
    ),
    "A transparent background requires PNG.",
  );
  // Sources checked 2026-12-18 · img.gemini.alpha
  // https://aistudio.google.com/docs/models/gemini-nano-banana-3
  yield* bad(
    "stable-alpha",
    alpha,
    pictureRequest(undefined, { background: "TRANSPARENT" }),
    "Use v1beta for transparency.",
    legacy,
  );
  yield* transparencyLayers();
}

function* transparencyLayers(): Plan {
  for (const length of [3, 4, 6])
    for (const background of [undefined, "AUTO", "TRANSPARENT"]) {
      const all = background === "TRANSPARENT";
      const parts = [
        annotated(
          all ? png(-11) : jpeg,
          "layer-0",
          all ? "image/png" : "image/jpeg",
        ),
        ...Array.from({ length: length - 1 }, (_, i) =>
          annotated(png(-i - 2), "layer-" + (i + 1)),
        ),
      ];
      const extra = background ? { background } : {};
      const query = pictureRequest(
        [
          input,
          text(
            "Decompose this poster into " +
              length +
              " registered layers, back to front.",
          ),
        ],
        extra,
        visual,
      );
      // Sources checked 2026-12-18 · img.gemini.alpha
      // https://aistudio.google.com/docs/models/gemini-nano-banana-3
      yield* plans(
        "layers-" + length + "-" + (background ?? "default"),
        alpha,
        query,
        parts,
        heldMedia(parts[0].inlineData.data, parts[1].inlineData.data),
        { usage: countParts(length, 1120, 1171) },
      );
    }
  for (const [name, parts] of Object.entries({
    single: [input],
    multiple: [input, input2],
    guided: [input, image(png("boxed"))],
  })) {
    const q = pictureRequest(
      [...parts, text("Isolate the selected panels as separate RGBA cutouts.")],
      { background: "TRANSPARENT" },
      visual,
    );
    const result =
      name === "multiple"
        ? [annotated(png(-8), "a"), annotated(png(-9), "b")]
        : [annotated(png(-8), "a")];
    // Sources checked 2026-12-18 · img.gemini.alpha
    // https://aistudio.google.com/docs/models/gemini-nano-banana-3
    yield* plans(
      "segment-" + name,
      alpha,
      q,
      result,
      result.length > 1
        ? heldMedia(png(-8), png(-9))
        : { control: "terminal-only" },
      { usage: countParts(result.length, 1120, 1190) },
      result.length === 1 ? only : undefined,
    );
  }
  for (const perception of [
    "instance segmentation",
    "metric depth",
    "camera-space surface normals",
  ]) {
    const q = pictureRequest(
      [
        input,
        text(
          "Return a pixel-aligned RGB map for " +
            perception +
            " and a short legend.",
        ),
      ],
      { background: "OPAQUE" },
      { thinkingConfig: { thinkingLevel: "HIGH" } },
    );
    // Sources checked 2026-12-18 · img.gemini.alpha
    // https://aistudio.google.com/docs/models/gemini-nano-banana-3
    yield* described(
      "map-" + perception.replaceAll(" ", "-"),
      alpha,
      q,
      jpeg,
      { usage: count(1175, 1125, 683) },
      "image/jpeg",
      "The small color control tests media transport. It does not assess the visual accuracy of a prediction.",
    );
  }
}

function* masks(): Plan {
  const source = baseImage();
  const window = binary();
  const request = (parts: Obj[]) =>
    pictureRequest([...parts, text(instruction)], {}, pngOutput);
  for (const [name, inputs] of Object.entries({
    normal: [source, window],
    implicit: [input, window],
    reflected: [source, input2, window],
    compare: [input2, source, window, image(png(19))],
    threshold: [source, binary(png("threshold"))],
  })) {
    // Sources checked 2026-12-18 · img.gemini.mask
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "masked-" + name,
      maskTag,
      request(inputs),
      png("edited"),
      { usage: count(2281, 1124, 51) },
    );
  }
  for (const width of [512, 2048]) {
    const marked = baseImage(png(1, width));
    // Sources checked 2026-12-18 · img.gemini.mask
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* described(
      "masked-edge-" + width,
      maskTag,
      request([marked, binary(png("binary", width))]),
      png("edited", width),
      { usage: count(2281, width === 2048 ? 1684 : 1124) },
    );
  }
  const rotated = marked(orientedJPEG, "BASE_IMAGE", "image/jpeg");
  // Sources checked 2026-12-18 · img.gemini.mask
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* described(
    "masked-exif",
    maskTag,
    request([rotated, binary(png("binary", 1024, 1536))]),
    png("edited", 1024, 1536),
    { usage: count(2281, 1124) },
    "image/png",
    "The reference JPEG stores a landscape but displays as a portrait. Match the oriented dimensions.",
  );
  for (const [name, parts] of Object.entries({
    repeatedBase: [source, source, window],
    repeatedMask: [source, window, window],
    jpeg: [source, marked(jpeg, "MASK", "image/jpeg")],
    empty: [source, binary(png("black"))],
    small: [baseImage(png(1, 480)), binary(png("binary", 480))],
    large: [baseImage(png(1, 3072)), binary(png("binary", 3072))],
    mismatch: [source, binary(png("binary", 512))],
    orientation: [rotated, binary(png("binary", 1536, 1024))],
    ratio: [baseImage(png(1, 4608, 512)), binary(png("binary", 4608, 512))],
  }))
    // Sources checked 2026-12-18 · img.gemini.mask
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "masked-invalid-" + name,
      maskTag,
      request(parts),
      "Invalid image mask or base image.",
    );
  // Sources checked 2026-12-18 · img.gemini.mask
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* bad(
    "masked-stable",
    maskTag,
    request([source, window]),
    "Use v1beta for hard mask editing.",
    legacy,
  );
  // Sources checked 2026-12-18 · img.gemini.mask
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* bad(
    "masked-older",
    maskTag,
    { ...request([source, window]), model: two },
    "The model does not support hard masking.",
  );
}

function* resizing(): Plan {
  const resize = (parts: Obj[], imageSize?: string, options: Obj = {}) =>
    pictureRequest(
      parts,
      { task: "UPSCALE", ...(imageSize ? { imageSize } : {}), ...options },
      { ...visual, ...pngOutput },
    );
  for (const [name, tier, edge, width, cost] of [
    ["automatic", undefined, 1024, 2048, 1680],
    ["twice", "2K", 1024, 2048, 1680],
    ["small-four", "4K", 512, 2048, 1680],
    ["four", "4K", 1024, 4096, 3780],
    ["already-two", "4K", 2048, 4096, 3780],
    ["eight", "8K", 2048, 8192, 11340],
    ["minimum", "4K", 16, 64, 1120],
  ] as const) {
    const q = resize([image(png(1, edge))], tier);
    // Sources checked 2026-12-18 · img.gemini.upscale
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* plans(
      "upscale-" + name,
      upscale,
      q,
      [annotated(png(1, width), name)],
      { control: "terminal-only" },
      { usage: countParts(1, cost, 1120) },
      only,
    );
  }
  for (const n of [2, 14]) {
    const inputs = Array.from({ length: n }, (_, i) =>
      image(png(140 + i, 512)),
    );
    const outputs = inputs.map((_, i) =>
      annotated(png(140 + i, 2048), "up-" + i),
    );
    // Sources checked 2026-12-18 · img.gemini.upscale
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* plans(
      "upscale-many-" + n,
      upscale,
      resize(inputs, "4K"),
      outputs,
      heldMedia(outputs[0].inlineData.data, outputs[1].inlineData.data),
      { usage: countParts(n, 1680, n * 1120) },
    );
  }
  const mixed = resize([image(png(13, 512)), image(png(14, 1024))], "4K");
  const renders = [
    annotated(png(13, 2048), "small"),
    annotated(png(14, 4096), "large"),
  ];
  // Sources checked 2026-12-18 · img.gemini.upscale
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "upscale-mixed",
    upscale,
    mixed,
    renders,
    heldMedia(png(13, 2048), png(14, 4096)),
    {
      usage: count(2240, 5460),
    },
  );
  const previous = [
    visitor(text(prompt)),
    assistant(annotated(png(21), "older"), annotated(png(22), "later")),
  ];
  // Sources checked 2026-12-18 · img.gemini.upscale
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "upscale-previous",
    upscale,
    { ...resize([], "2K"), contents: previous },
    [annotated(png(21, 2048), "one"), annotated(png(22, 2048), "two")],
    heldMedia(png(21, 2048), png(22, 2048)),
    { usage: countParts(2, 1680, 2240) },
  );
  const ready = resize([input], "4K");
  for (const [name, q] of Object.entries({
    zero: resize([]),
    many: resize(
      Array.from({ length: 15 }, (_, i) => remote("image/png", "s" + i)),
    ),
    low: resize([input], "1K"),
    insufficient: resize([input], "8K"),
    exactly2048: resize([image(png(3, 2048, 1024))], "8K"),
    text: resize([input, text("Larger.")]),
    ratio: resize([input], "2K", { aspectRatio: "1:1" }),
    narrow: resize([image(png(4, 15, 32))]),
    wide: resize([image(png(5, 4096, 511))]),
    edge: resize([image(png(5, 16385, 4096))]),
    area: resize([image(png(5, 8192, 8193))]),
    tools: { ...ready, tools: [{ googleSearch: {} }] },
    previousModel: { ...ready, model: two },
  }))
    // Sources checked 2026-12-18 · img.gemini.upscale
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "upscale-invalid-" + name,
      upscale,
      q,
      "Unsupported direct upsampling request.",
    );
}

function* vector(): Plan {
  const config = { task: "SVG_LAYERING", aspectRatio: "1:1", imageSize: "1K" };
  const q = pictureRequest([text(vectorPrompt)], config, {
    thinkingConfig: { thinkingLevel: "MEDIUM" },
  });
  const preview = png(53);
  const vector = annotated(markupXML, "vector", "image/svg+xml");
  const raster = annotated(preview, "preview");
  // Sources checked 2026-12-18 · img.gemini.svg
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans("svg", svg, q, [vector, raster], heldMedia(markupXML, preview), {
    usage: count(61, 1870, 478),
  });
  // Sources checked 2026-12-18 · img.gemini.svg
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* plans(
    "svg-raster-first",
    svg,
    q,
    [raster, vector],
    heldMedia(preview, markupXML),
    { usage: count(61, 1870, 478) },
    "Do not assume either format has a fixed array position.",
  );
  // Sources checked 2026-12-18 · img.gemini.svg
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  yield* bad(
    "svg-history",
    svg,
    {
      ...q,
      contents: [
        ...q.contents,
        assistant(vector, raster),
        visitor(text("Edit.")),
      ],
    },
    "SVG layering supports one turn.",
  );
  for (const [name, tool] of Object.entries({
    search: { googleSearch: {} },
    code: { codeExecution: {} },
  }))
    // Sources checked 2026-12-18 · img.gemini.svg
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    yield* bad(
      "svg-" + name,
      svg,
      { ...q, tools: [tool] },
      "SVG layering does not accept tools.",
    );
}

function* search(): Plan {
  const web = { web: { uri: "https://example.invalid/index", title: "Port" } };
  const photo = {
    image: {
      sourceUri: "https://example.invalid/index",
      imageUri: "https://example.invalid/flag.jpg",
      domain: "example.invalid",
      title: "Flag",
    },
  };
  for (const model of [banana, two, fast]) {
    for (const [label, searchTypes] of Object.entries({
      web: { webSearch: {} },
      images: { imageSearch: {} },
      both: { webSearch: {}, imageSearch: {} },
    })) {
      const q = pictureRequest(
        [text("Use regional harbor flags as reference.")],
        {},
        {},
        model,
        {
          tools: [{ googleSearch: { searchTypes } }],
        },
      );
      const groundingMetadata = {
        searchEntryPoint: { renderedContent: "<span>Flags</span>" },
        ...(label !== "images" ? { webSearchQueries: ["flag colors"] } : {}),
        ...(label !== "web" ? { imageSearchQueries: ["signal flag"] } : {}),
        groundingChunks:
          label === "web" ? [web] : label === "images" ? [photo] : [web, photo],
      };
      // Sources checked 2026-12-18 · img.gemini.grounding
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      yield* described(
        "grounded-" + model + "-" + label,
        grounded,
        q,
        jpeg,
        { usage: count(93, 1132, 82, 63), candidate: { groundingMetadata } },
        "image/jpeg",
      );
    }
  }
  for (const model of [banana, two, fast, lite, pro, old]) {
    const q = pictureRequest(
      [{ ...video, ...layers }, text("Design a thumbnail for the clip.")],
      {},
      {},
      model,
    );
    if (model === old || model === pro)
      // Sources checked 2026-12-18 · img.gemini.grounding
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      yield* bad(
        "video-invalid-" + model,
        grounded,
        q,
        "This model does not support video references.",
      );
    else
      // Sources checked 2026-12-18 · img.gemini.grounding
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      yield* described(
        "video-" + model,
        grounded,
        q,
        jpeg,
        { usage: count(2054, 1128, 47) },
        "image/jpeg",
      );
  }
}

export function* googleImages(): Plan {
  yield* profiles();
  yield* inputs();
  yield* transparency();
  yield* masks();
  yield* resizing();
  yield* vector();
  yield* search();
}
