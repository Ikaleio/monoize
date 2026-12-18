import { json, request, type Obj, type Request } from "../contract";
import { dialogue, same, single, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import { fieldPart, filePart, jpeg, png, pngURI, uri } from "../fixtures/media";
import {
  animation,
  attachment,
  author,
  created,
  editPath,
  fields,
  flare,
  generatePath,
  gif,
  imageTarget,
  invalid,
  markupXML,
  mask,
  path,
  pixels,
  prompt,
  reference,
  source,
  spending,
  square,
  sun,
  svgUsage,
  variationPath,
  vectorPrompt,
  type Operation,
} from "./common";

const nowGone =
  "Historical success profile only. The retired endpoint has a separate rejection transcript.";
const special = "img.nonstream.formats";
const target = imageTarget();
const imageRequest = (op: Operation, extra: Obj) =>
  request(path(op), {
    model: sun,
    ...(op === "edit" ? { images: [reference] } : {}),
    ...extra,
  });
const legacyData = (
  n: number,
  format: string,
  size: string,
  revised: boolean,
) => {
  const [width, height] = size.split("x").map(Number);
  return {
    created,
    data: Array.from({ length: n }, (_, i) => ({
      ...(format === "url"
        ? {
            url:
              "https://example.invalid/generated-" +
              i +
              ".png?ttl=3600&sig=synthetic",
          }
        : { b64_json: png(i + 2, width, height) }),
      ...(revised ? { revised_prompt: "A synthetic harbor flag." } : {}),
    })),
  };
};

function* retired(): Plan {
  const tag = "img.legacy";
  const variations = "img.variation";
  for (const model of ["dall-e-2", "dall-e-3"])
    for (const format of ["url", "b64_json"]) {
      const v3 = model.endsWith("3");
      const sizes = v3
        ? [square, "1792x1024", "1024x1792"]
        : ["256x256", "512x512", square];
      for (const size of sizes) {
        const n = v3 ? 1 : 2;
        const options = v3
          ? [
              { style: "vivid", quality: "hd" },
              { style: "natural", quality: "standard" },
            ]
          : [{}];
        for (const style of options) {
          const input = source(model, {
            size,
            n,
            response_format: format,
            ...style,
            user: "user42",
          });
          const key = [
            model,
            format,
            size,
            "style" in style ? style.style : "base",
          ].join("-");
          // Sources checked 2026-12-18 · img.legacy
          // https://developers.openai.com/api/reference/resources/images/methods/generate
          // https://developers.openai.com/api/reference/resources/images/methods/create_variation
          yield single(
            "image/retired/" + key,
            tag,
            imageTarget(model),
            same(
              request(generatePath, input),
              json(legacyData(n, format, size, v3)),
            ),
            nowGone,
          );
        }
        if (!v3) {
          const parts = [
            pixels(),
            ...fields({
              model,
              n,
              size,
              response_format: format,
              user: "user42",
            }),
          ];
          const name = format + "-" + size;
          // Sources checked 2026-12-18 · img.legacy img.variation
          // https://developers.openai.com/api/reference/resources/images/methods/generate
          // https://developers.openai.com/api/reference/resources/images/methods/create_variation
          yield single(
            "image/retired/variation-" + name,
            tag + " " + variations,
            imageTarget(model),
            same(
              request(variationPath, undefined, { multipart: parts }),
              json(legacyData(n, format, size, false)),
            ),
            nowGone,
          );
          // Sources checked 2026-12-18 · img.legacy
          // https://developers.openai.com/api/reference/resources/images/methods/generate
          // https://developers.openai.com/api/reference/resources/images/methods/create_variation
          yield single(
            "image/retired/edit-" + name,
            tag,
            imageTarget(model),
            same(
              request(editPath, undefined, {
                multipart: [
                  ...parts,
                  attachment("mask", png("alpha")),
                  fieldPart("prompt", prompt),
                ],
              }),
              json(legacyData(n, format, size, false)),
            ),
            nowGone,
          );
        }
      }
    }
  yield* retiredVariationRetired(variations);
}

function* retiredVariationRetired(variations: string): Plan {
  const gone = openaiError(
    "json",
    "Image variations have retired.",
    null,
    "endpoint_retired",
    410,
  );
  for (const [name, extra] of Object.entries({
    default: [],
    old: fields({ model: "dall-e-2" }),
    current: fields({ model: sun, n: 1 }),
  }))
    // Sources checked 2026-12-18 · img.variation
    // https://developers.openai.com/api/reference/resources/images/methods/create_variation
    yield single(
      "image/variation/retired-" + name,
      variations,
      imageTarget(name === "current" ? sun : "dall-e-2"),
      same(
        request(variationPath, undefined, { multipart: [pixels(), ...extra] }),
        gone,
      ),
    );
  for (const [name, picture] of Object.entries({
    rectangle: attachment("image", png(1, 1024, 1536)),
    photo: filePart("image", "flag.jpg", "image/jpeg", jpeg),
  }))
    // Sources checked 2026-12-18 · img.variation
    // https://developers.openai.com/api/reference/resources/images/methods/create_variation
    yield single(
      "image/variation/invalid-" + name,
      variations,
      imageTarget("dall-e-2"),
      same(
        request(variationPath, undefined, { multipart: [picture] }),
        invalid("image", "Use one square PNG."),
      ),
      nowGone,
    );
}

function* vectors(): Plan {
  for (const op of ["generation", "edit"] as const) {
    const base = {
      output_format: "svg",
      n: 1,
      prompt: vectorPrompt,
      quality: "high",
      complexity: "low",
    };
    const output = json({
      created,
      model: sun,
      data: [{ b64_json: markupXML }],
      output_format: "svg",
      size: square,
      quality: "high",
      usage: spending(op),
      svg_usage: svgUsage,
    });
    const id = "image/svg/" + op + "-";
    for (const [name, extra] of Object.entries({
      default: {},
      direct: { svg: { model: author } },
      reasoningNull: { svg: { model: author, reasoning: null } },
      ...Object.fromEntries(
        [
          "low",
          "medium",
          "high",
          "xhigh",
          "max",
          ...(op === "generation" ? [null] : []),
        ].map((effort) => [
          "effort-" + effort,
          { svg: { model: author, reasoning: { effort } } },
        ]),
      ),
    }))
      // Sources checked 2026-12-18 · img.svg
      // https://developers.openai.com/api/docs/guides/image-generation
      yield single(
        id + name,
        "img.svg",
        target,
        same(imageRequest(op, { ...base, ...extra }), output),
        "SVG author selection and effort availability are project specific. The outer image model renders a separate reference.",
      );
    for (const effort of ["none", "minimal"])
      // Sources checked 2026-12-18 · img.svg
      // https://developers.openai.com/api/docs/guides/image-generation
      yield single(
        id + "unsupported-" + effort,
        "img.svg",
        target,
        same(
          imageRequest(op, {
            ...base,
            svg: { model: author, reasoning: { effort } },
          }),
          invalid(
            "svg.reasoning.effort",
            "Unsupported effort on the selected SVG author.",
          ),
        ),
      );
    if (op === "edit") {
      // Sources checked 2026-12-18 · img.svg
      // https://developers.openai.com/api/docs/guides/image-generation
      yield single(
        id + "multipart",
        "img.svg",
        target,
        same(
          request(editPath, undefined, {
            multipart: [
              pixels(),
              ...fields({
                ...base,
                model: sun,
                "svg[model]": author,
                "svg[reasoning][effort]": "high",
              }),
            ],
          }),
          output,
        ),
      );
      for (const [name, image_url] of Object.entries({
        jpeg: uri("image/jpeg", jpeg),
        png: pngURI(png(1)),
      })) {
        // Sources checked 2026-12-18 · img.svg
        // https://developers.openai.com/api/docs/guides/image-generation
        yield single(
          id + "source-" + name,
          "img.svg",
          target,
          same(imageRequest(op, { ...base, images: [{ image_url }] }), output),
        );
      }
      // Sources checked 2026-12-18 · img.svg
      // https://developers.openai.com/api/docs/guides/image-generation
      yield single(
        id + "vector-input",
        "img.svg",
        target,
        same(
          imageRequest(op, {
            ...base,
            images: [{ image_url: uri("image/svg+xml", markupXML) }],
          }),
          invalid("images[0].image_url", "SVG edits require raster input."),
        ),
      );
    }
  }
}

function* animations(): Plan {
  for (const op of ["generation", "edit"] as const) {
    const base = {
      model: flare,
      prompt: animation,
      output_format: "gif",
      size: square,
    };
    const id = "image/gif/" + op + "-";
    const origin = imageTarget(flare);
    const response = (n: 2 | 9 | 16, delay: number) =>
      json({
        created,
        model: flare,
        size: square,
        quality: "medium",
        output_format: "gif",
        data: [{ b64_json: gif(n, delay) }],
        usage: spending(op),
      });
    // Sources checked 2026-12-18 · img.gif
    // https://developers.openai.com/api/docs/guides/image-generation
    yield single(
      id + "default",
      "img.gif",
      origin,
      same(imageRequest(op, { ...base, size: "auto" }), response(9, 20)),
    );
    for (const [duration, delay] of [
      [2001, 200],
      [655350, 65535],
      [655370, 65535],
    ]) {
      // Sources checked 2026-12-18 · img.delay
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://developers.openai.com/api/docs/guides/image-generation#generate-animated-gif-output
      yield single(
        id + "extended-" + duration,
        "img.delay",
        origin,
        same(
          imageRequest(op, {
            ...base,
            frame_count: 2,
            frame_duration_ms: duration,
          }),
          response(2, delay),
        ),
        "Reference profile. Only the encoded delay saturates. The preview profile has its own rejection at 2001 ms.",
      );
    }
    for (const [n, duration, delay] of [
      [2, 20, 2],
      [9, 123, 12],
      [9, 127, 13],
      [16, 2000, 200],
    ] as const) {
      const settings = { ...base, frame_count: n, frame_duration_ms: duration };
      const name = n + "-" + duration;
      // Sources checked 2026-12-18 · img.gif
      // https://developers.openai.com/api/docs/guides/image-generation
      yield single(
        id + name,
        "img.gif",
        origin,
        same(imageRequest(op, settings), response(n, delay)),
        "Keep the millisecond input exact. The fixture GIF stores the rounded delay in centiseconds.",
      );
      if (op === "edit")
        // Sources checked 2026-12-18 · img.gif
        // https://developers.openai.com/api/docs/guides/image-generation
        yield single(
          id + "form-" + name,
          "img.gif",
          origin,
          same(
            request(editPath, undefined, {
              multipart: [pixels(), ...fields(settings)],
            }),
            response(n, delay),
          ),
        );
    }
  }
}

function* formatErrors(): Plan {
  const refuse = (id: string, q: Request, field: string) =>
    single(
      "image/formats/" + id,
      special,
      target,
      same(q, invalid(field, "Incompatible output option.")),
    );
  for (const op of ["generation", "edit"] as const) {
    for (const output_format of ["gif", "svg"]) {
      const base = { output_format, prompt };
      const id = op + "-" + output_format;
      // Sources checked 2026-12-18 · img.nonstream.formats
      // https://developers.openai.com/api/docs/guides/image-generation
      yield dialogue("image/formats/stream-" + id, special, "sse", target, [
        same(
          imageRequest(op, { ...base, stream: true }),
          invalid("stream", "Streaming is unavailable."),
          {
            control: "rejected",
          },
        ),
      ]);
      // Sources checked 2026-12-18 · img.nonstream.formats
      // https://developers.openai.com/api/docs/guides/image-generation
      yield refuse(
        id + "-partial",
        imageRequest(op, { ...base, partial_images: 1 }),
        "partial_images",
      );
      // Sources checked 2026-12-18 · img.nonstream.formats
      // https://developers.openai.com/api/docs/guides/image-generation
      yield refuse(
        id + "-compression",
        imageRequest(op, { ...base, output_compression: 90 }),
        "output_compression",
      );
      if (op === "edit")
        // Sources checked 2026-12-18 · img.nonstream.formats
        // https://developers.openai.com/api/docs/guides/image-generation
        yield dialogue("image/formats/form-" + id, special, "sse", target, [
          same(
            request(editPath, undefined, {
              multipart: [
                pixels(),
                ...fields({ ...base, model: sun, stream: true }),
              ],
            }),
            invalid("stream", "Streaming is unavailable."),
            { control: "rejected" },
          ),
        ]);
    }
    // Sources checked 2026-12-18 · img.delay img.nonstream.formats
    // https://developers.openai.com/api/reference/resources/images/methods/generate
    // https://developers.openai.com/api/docs/guides/image-generation#generate-animated-gif-output
    // https://developers.openai.com/api/docs/guides/image-generation
    yield single(
      "image/formats/" + op + "-slow",
      "img.delay " + special,
      target,
      same(
        imageRequest(op, {
          prompt,
          output_format: "gif",
          frame_duration_ms: 2001,
        }),
        invalid("frame_duration_ms", "This preview accepts up to 2000 ms."),
      ),
      "Guide profile with the narrower delay range.",
    );
    for (const [name, value, field] of [
      ["zero", { frame_count: 1 }, "frame_count"],
      ["over", { frame_count: 17 }, "frame_count"],
      ["fast", { frame_duration_ms: 19 }, "frame_duration_ms"],
      ["multiple", { output_format: "svg", n: 2 }, "n"],
      ["no-author", { output_format: "svg", svg: {} }, "svg.model"],
      [
        "empty-author",
        { output_format: "svg", svg: { model: "" } },
        "svg.model",
      ],
      ["wrong-format", { output_format: "png", svg: { model: author } }, "svg"],
      ["wrong-frames", { output_format: "png", frame_count: 3 }, "frame_count"],
      [
        "wrong-delay",
        { output_format: "webp", frame_duration_ms: 200 },
        "frame_duration_ms",
      ],
      ["odd-width", { size: "1081x1024" }, "size"],
    ] as const)
      // Sources checked 2026-12-18 · img.nonstream.formats
      // https://developers.openai.com/api/docs/guides/image-generation
      yield refuse(
        op + "-" + name,
        imageRequest(op, { output_format: "gif", prompt, ...value }),
        field,
      );
  }
  // Sources checked 2026-12-18 · img.nonstream.formats
  // https://developers.openai.com/api/docs/guides/image-generation
  yield refuse(
    "gif-mask",
    imageRequest("edit", { output_format: "gif", prompt, mask }),
    "mask",
  );
}

export function* specialFormats(): Plan {
  yield* retired();
  yield* vectors();
  yield* animations();
  yield* formatErrors();
}
