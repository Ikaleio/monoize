import {
  json,
  named,
  request,
  stream,
  type Obj,
  type Upload,
} from "../contract";
import { dialogue, same, single, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import { png } from "../fixtures/media";
import {
  created,
  edit,
  fields,
  fidelity,
  flare,
  form,
  generatePath,
  heldMedia,
  imagePair,
  imageTarget,
  images,
  input,
  instruction,
  invalid,
  markup,
  mask,
  pixels,
  prompt,
  quick,
  raster,
  reject,
  source,
  square,
  summer,
  sun,
  type Operation,
  type Render,
  type Wire,
} from "./common";

const make = "img.generate";
const size = "img.size";
const quality = "img.quality";
const render = "img.raster";
const current = [sun, flare];
const prior = [summer, quick, summer + "-2026-09-08", quick + "-2026-09-08"];
const oldest = ["gpt-image-2", "gpt-image-2-2026-04-21"];
const generate = (
  id: string,
  tag: string,
  options: Obj,
  response: Render = {},
  model = sun,
  note?: string,
) =>
  raster(
    "generation/" + id,
    tag,
    input("generation", source(model, options)),
    "generation",
    { model, ...response },
    note,
  );

function* models(): Plan {
  // Sources checked 2026-12-18 · img.generate
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield* generate("auto", make, {
    quality: "auto",
    size: "auto",
    background: "auto",
    moderation: "auto",
    n: 1,
  });
  // Sources checked 2026-12-18 · img.generate
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield* generate("omitted", make, {});
  // Sources checked 2026-12-18 · img.generate
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield* generate(
    "null",
    make,
    {
      quality: null,
      size: null,
      output_format: null,
      moderation: null,
      n: null,
      complexity: null,
      safety_identifier: null,
      background: null,
      output_compression: null,
    },
    { safety: null },
  );
  for (const [key, selection] of Object.entries({
    auto: { moderation: "auto" },
    low: { moderation: "low" },
    explicit: { background: "opaque" },
  }))
    // Sources checked 2026-12-18 · img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* generate("profile-" + key, make, selection);
  for (const model of current)
    for (const budget of ["low", "medium", "high"]) {
      for (const level of ["auto", "low", "medium", "high", "xhigh", "max"]) {
        const q = { complexity: budget, quality: level };
        const spec = { quality: level === "auto" ? "high" : level };
        // Sources checked 2026-12-18 · img.quality
        // https://developers.openai.com/api/docs/guides/image-generation
        yield* generate(
          [model, level, budget].join("-"),
          quality,
          q,
          spec,
          model,
        );
        // Sources checked 2026-12-18 · img.quality img.edit.json
        // https://developers.openai.com/api/docs/guides/image-generation
        // https://developers.openai.com/api/reference/resources/images/methods/edit
        yield* raster(
          "edit/quality/" + [model, level, budget].join("-"),
          quality + " img.edit.json",
          input("edit", edit(q, model)),
          "edit",
          { model, ...spec },
        );
      }
    }
  yield* modelsGenerationUnsupported();
}

function* modelsGenerationUnsupported(): Plan {
  for (const model of [...prior, ...oldest]) {
    for (const level of ["low", "medium", "high", "xhigh", "max"]) {
      const id = model + "-" + level;
      if (oldest.includes(model) && ["xhigh", "max"].includes(level)) {
        // Sources checked 2026-12-18 · img.quality
        // https://developers.openai.com/api/docs/guides/image-generation
        yield* reject(
          "generation/unsupported-" + id,
          quality,
          input("generation", source(model, { quality: level })),
          "quality",
          "Quality is unavailable for this model.",
          model,
        );
      } else
        // Sources checked 2026-12-18 · img.quality
        // https://developers.openai.com/api/docs/guides/image-generation
        yield* generate(
          id,
          quality,
          { quality: level },
          { quality: level },
          model,
        );
    }
  }
  for (const model of [summer, quick, "gpt-image-2"]) {
    const snapshot =
      model + (model === "gpt-image-2" ? "-2026-04-21" : "-2026-09-08");
    // Sources checked 2026-12-18 · img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* raster(
      "generation/snapshot-" + model,
      make,
      input("generation", source(model)),
      "generation",
      { model: snapshot, requestedModel: model },
      "The requested alias and the returned version identify different names for the same model.",
    );
  }
  for (const [key, override, expected] of [
    ["absent", {}, "original"],
    ["empty", { safety_identifier: "" }, "original"],
    ["null", { safety_identifier: null }, "original"],
    ["explicit", { safety_identifier: "replacement" }, "replacement"],
    ["maximum", { safety_identifier: "a".repeat(128) }, "a".repeat(128)],
  ] as const) {
    // Sources checked 2026-12-18 · img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* generate(
      "identifier-" + key,
      make,
      { user: "original", ...override },
      { safety: expected },
    );
    // Sources checked 2026-12-18 · img.edit.json
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* raster(
      "edit/identifier-" + key,
      "img.edit.json",
      input("edit", edit({ user: "original", ...override })),
      "edit",
      { safety: expected },
    );
  }
  for (const explicit of [false, null]) {
    const data = source(sun, { stream: explicit, partial_images: null });
    // Sources checked 2026-12-18 · img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield single(
      "image/generation/stream-" + explicit,
      make,
      imageTarget(),
      same(request(generatePath, data), json(images("generation").result)),
    );
  }
}

function* dimensions(): Plan {
  for (const value of [
    square,
    "1024x1536",
    "1536x1024",
    "1536x864",
    "1024x640",
    "640x1024",
    "3840x2160",
    "2160x3840",
    "1536x512",
    "512x1536",
    "3840x1280",
    "2560x1440",
  ]) {
    // Sources checked 2026-12-18 · img.size
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* generate("size-" + value, size, { size: value }, { size: value });
    // Sources checked 2026-12-18 · img.size img.edit.json
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* raster(
      "edit/size-" + value,
      size + " img.edit.json",
      input("edit", edit({ size: value })),
      "edit",
      {
        size: value,
      },
    );
  }
  for (const n of [1, 2, 10])
    // Sources checked 2026-12-18 · img.size img.raster
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* generate(
      "outputs-" + n,
      size + " " + render,
      { n, size: square },
      { n },
    );
  for (const pattern of ["x", "船", "🚢"]) {
    const max = pattern.repeat(32000);
    const key = "char-" + pattern.codePointAt(0);
    // Sources checked 2026-12-18 · img.size
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* generate("limit-" + key, size, { prompt: max });
    // Sources checked 2026-12-18 · img.size
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* reject(
      "generation/too-long-" + key,
      size,
      input("generation", source(sun, { prompt: max + pattern })),
      "prompt",
      "Maximum prompt length is 32000 characters.",
    );
  }
  for (const value of [
    "1000x1024",
    "1024x1000",
    "0x1024",
    "-16x1024",
    "1024x624",
    "624x1024",
    "3840x2176",
    "2176x3840",
    "3856x1536",
    "1536x3856",
    "1552x512",
    "512x1552",
    "1024",
    "256x256",
    "512x512",
    "1024x",
  ])
    // Sources checked 2026-12-18 · img.size
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* reject(
      "generation/bad-size-" + value,
      size,
      input("generation", source(sun, { size: value })),
      "size",
      "Invalid image dimensions.",
    );
  yield* dimensionsGenerationBad();
}

function* dimensionsGenerationBad(): Plan {
  for (const [key, override, param] of [
    ["count-low", { n: 0 }, "n"],
    ["count-high", { n: 11 }, "n"],
    ["fraction", { n: 1.5 }, "n"],
    ["identifier", { safety_identifier: "a".repeat(129) }, "safety_identifier"],
    ["complexity", { complexity: "xhigh" }, "complexity"],
    ["quality", { quality: "hd" }, "quality"],
    ["style", { style: "natural" }, "style"],
    ["format", { response_format: "url" }, "response_format"],
    ["format-old", { response_format: "b64_json" }, "response_format"],
    [
      "compressed",
      { output_compression: 10, output_format: "png" },
      "output_compression",
    ],
    [
      "negative",
      { output_compression: -1, output_format: "webp" },
      "output_compression",
    ],
    [
      "large",
      { output_compression: 101, output_format: "jpeg" },
      "output_compression",
    ],
    [
      "transparent",
      { background: "transparent", output_format: "jpeg" },
      "background",
    ],
    ["moderation", { moderation: "high" }, "moderation"],
  ] as const)
    // Sources checked 2026-12-18 · img.size img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* reject(
      "generation/bad-" + key,
      size + " " + make,
      input("generation", source(sun, override)),
      param,
      "Invalid setting " + param + ".",
    );
  // Sources checked 2026-12-18 · img.generate
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield* reject(
    "generation/required-model",
    make,
    input("generation", { prompt }),
    "model",
    "Specify a model.",
  );
  // Sources checked 2026-12-18 · img.generate
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield* reject(
    "generation/required-prompt",
    make,
    input("generation", { model: sun }),
    "prompt",
    "Specify a prompt.",
  );
}

function* formats(): Plan {
  for (const op of ["generation", "edit"] as const) {
    for (const format of ["jpeg", "webp", "png"] as const) {
      for (const output_compression of format === "png"
        ? [undefined]
        : [0, 1, 50, 100]) {
        const extra = {
          output_format: format,
          ...(output_compression === undefined ? {} : { output_compression }),
        };
        const q = op === "edit" ? edit(extra) : source(sun, extra);
        // Sources checked 2026-12-18 · img.raster
        // https://developers.openai.com/api/reference/resources/images/methods/generate
        yield* raster(
          op + "/format-" + format + "-" + (output_compression ?? "raw"),
          render,
          input(op, q),
          op,
          {
            format,
          },
        );
      }
      if (format !== "jpeg") {
        const extra = { output_format: format, background: "transparent" };
        // Sources checked 2026-12-18 · img.raster
        // https://developers.openai.com/api/reference/resources/images/methods/generate
        yield* raster(
          op + "/transparent-" + format,
          render,
          input(op, op === "edit" ? edit(extra) : source(sun, extra)),
          op,
          { format, background: "transparent" },
        );
      }
    }
  }
  const thin = { created, data: [{ b64_json: png(7) }] };
  // Sources checked 2026-12-18 · img.raster
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield single(
    "image/generation/minimal-output",
    render,
    imageTarget(),
    same(request(generatePath, source()), json(thin)),
  );
  for (const stage of ["input", "output", "unknown"]) {
    const failure = openaiError(
      "json",
      "The provider blocked this image.",
      "prompt",
      "moderation_blocked",
      400,
      "image_generation_user_error",
      { "x-request-id": "req_moderation_1" },
      {
        moderation_details: {
          moderation_stage: stage,
          categories: ["harassment", "violence"],
        },
      },
    );
    // Sources checked 2026-12-18 · img.generate
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    yield* reject(
      "generation/blocked-" + stage,
      make,
      input("generation", source()),
      "prompt",
      "",
      sun,
      failure,
    );
    // Sources checked 2026-12-18 · img.edit.errors
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* reject(
      "edit/blocked-" + stage,
      "img.edit.errors",
      input("edit", edit()),
      "prompt",
      "",
      sun,
      failure,
    );
  }
}

function* streamCases(): Plan {
  const count = "img.stream.count";
  const recipe = (partial: number, extras: Upload[] = []) =>
    form(
      [...fields({ model: sun, prompt: instruction }), pixels(), ...extras],
      partial,
    );
  for (const [kind, op, factory] of [
    [
      "generation",
      "generation",
      (n: number) => input("generation", source(), n),
    ],
    ["edit-json", "edit", (n: number) => input("edit", edit({ mask }), n)],
    ["edit-overlay", "edit", (n: number) => input("edit", edit({ markup }), n)],
    ["edit-form", "edit", (n: number) => recipe(n)],
    [
      "edit-form-mask",
      "edit",
      (n: number) => recipe(n, [{ ...pixels("mask"), value: png("alpha") }]),
    ],
  ] as [string, Operation, (n: number) => Wire][]) {
    const cap = op === "generation" ? "img.stream.generate" : "img.stream.edit";
    const id = "image/stream/" + kind;
    for (const [n, delivered] of [
      [0, 0],
      [1, 1],
      [2, 2],
      [3, 3],
      [3, 1],
      [2, 0],
    ]) {
      const previews = Array.from({ length: delivered }, (_, i) => png(20 + i));
      // Sources checked 2026-12-18 · img.stream.generate img.stream.edit img.stream.count
      // https://developers.openai.com/api/reference/resources/images/generation-streaming-events
      // https://developers.openai.com/api/reference/resources/images/edit-streaming-events
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(
        id + "-" + n + "-" + delivered,
        cap + " " + count,
        "sse",
        imageTarget(),
        [imagePair("sse", factory(n), op, { previews })],
        delivered === 0 ? fidelity : undefined,
      );
    }
    for (const partial of [-1, 4, 0.5])
      // Sources checked 2026-12-18 · img.stream.count
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(id + "-bad-" + partial, count, "sse", imageTarget(), [
        same(
          factory(partial)("sse"),
          invalid("partial_images", "Choose 0 through 3."),
          { control: "rejected" },
        ),
      ]);
    const previews = [png(8), png(9)];
    const offer = images(op, { previews });
    const failure = named({
      type: "error",
      code: "server_error",
      message: "Renderer interrupted.",
      param: null,
    });
    for (const disconnect of [false, true]) {
      const frames = offer.progress.map(named);
      if (!disconnect) frames.push(failure);
      // Sources checked 2026-12-18 · img.stream.generate img.stream.edit img.stream.count live.failure
      // https://developers.openai.com/api/reference/resources/images/generation-streaming-events
      // https://developers.openai.com/api/reference/resources/images/edit-streaming-events
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      // https://developers.openai.com/api/docs/guides/error-codes
      // https://platform.claude.com/docs/en/build-with-claude/streaming
      yield dialogue(
        id + "-failed-" + disconnect,
        cap + " " + count + " live.failure",
        "sse",
        imageTarget(),
        [
          same(
            factory(3)("sse"),
            stream("sse", frames, { fragment: true, disconnect }),
            heldMedia(previews[0], previews[1]),
          ),
        ],
        "A failure can follow real previews. The image origin has not delivered a final raster.",
      );
    }
  }
  yield* streamCasesImageStream(count);
}

function* streamCasesImageStream(count: string): Plan {
  for (const [id, op, query] of [
    [
      "generation",
      "generation",
      request(generatePath, source(sun, { stream: true })),
    ],
    ["edit-json", "edit", request("/v1/images/edits", edit({ stream: true }))],
    [
      "edit-upload",
      "edit",
      request("/v1/images/edits", undefined, {
        multipart: [
          pixels(),
          ...fields({ model: sun, stream: true, prompt: instruction }),
        ],
      }),
    ],
  ] as const) {
    const image = images(op);
    // Sources checked 2026-12-18 · img.stream.count
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield dialogue(
      "image/stream/" + id + "-implicit-previews",
      count,
      "sse",
      imageTarget(),
      [same(query, stream("sse", image.frames), image.gate)],
      "Reference examples can send previews when the count is omitted. Do not discard real image updates.",
    );
    if (op === "edit")
      // Sources checked 2026-12-18 · img.stream.count
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(
        "image/stream/" + id + "-implicit-final",
        count,
        "sse",
        imageTarget(),
        [
          same(query, stream("sse", images(op, { previews: [] }).frames), {
            control: "terminal-only",
          }),
        ],
        fidelity,
      );
  }
  for (const [name, partial] of [
    ["omitted", {}],
    ["null", { partial_images: null }],
  ] as const) {
    const q = request(generatePath, source(sun, { stream: true, ...partial }));
    // Sources checked 2026-12-18 · img.stream.count
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield dialogue(
      "image/stream/default-" + name,
      count,
      "sse",
      imageTarget(),
      [
        same(q, stream("sse", images("generation", { previews: [] }).frames), {
          control: "terminal-only",
        }),
      ],
      fidelity,
    );
  }
}

export function* generations(): Plan {
  yield* models();
  yield* dimensions();
  yield* formats();
  yield* streamCases();
}
