import { request, type Obj, type Upload, type Mode } from "../contract";
import type { Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  b64,
  fieldPart,
  filePart,
  jpeg,
  orientedJPEG,
  paddedPNG,
  png,
  pngURI,
  rgb,
  still,
  uri,
  webp,
} from "../fixtures/media";
import {
  attachment,
  edit,
  editPath,
  fields,
  flare,
  form,
  input,
  instruction,
  markup,
  mask,
  pixels,
  publicMarkup,
  publicMask,
  quick,
  raster,
  reference,
  reject,
  sourceId,
  square,
  summer,
  sun,
  url,
  type Render,
} from "./common";

const primary = "img.edit.json";
const upload = "img.edit.multipart";
const masking = "img.edit.mask";
const overlay = "img.edit.markup";
const bad = "img.edit.errors";
const q = (fields: Obj = {}, model = sun) => input("edit", edit(fields, model));
const controls = fields({ model: sun, prompt: instruction });
const maskPart = attachment("mask", png("alpha"), "window.png");
const overlayPart = attachment("markup", png("markup"), "标记.png");
const many = (n: number) =>
  Array.from({ length: n }, (_, i) => ({
    file_id: "file-input-" + String(i).padStart(2, "0"),
  }));
const repeated = (n: number) =>
  Array.from({ length: n }, (_, i) =>
    attachment("image[]", png(i + 1), "ref-" + i + ".png"),
  );
const pngFile = (label: string, id: number) =>
  attachment("image[]", png(id), label);
const uploadCase = (
  name: string,
  tags: string,
  parts: Upload[],
  output: Render = {},
  note?: string,
) => raster("edit/upload-" + name, tags, form(parts), "edit", output, note);

function* references(): Plan {
  for (const [name, images] of Object.entries({
    file: [sourceId],
    remote: [url],
    embedded: [reference],
    jpeg: [{ image_url: uri("image/jpeg", jpeg) }],
    webp: [{ image_url: uri("image/webp", webp) }],
    ordered: [url, sourceId, reference, url],
    all: many(16),
  }))
    // Sources checked 2026-12-18 · img.edit.json
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* raster("edit/reference-" + name, primary, q({ images }), "edit");
  for (const [name, control] of Object.entries({
    absent: {},
    nullable: { model: null },
  }))
    // Sources checked 2026-12-18 · img.edit.json
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* raster(
      "edit/default-" + name,
      primary,
      input("edit", { images: [reference], prompt: instruction, ...control }),
      "edit",
    );
  // Sources checked 2026-12-18 · img.edit.json
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* raster(
    "edit/max-prompt",
    primary,
    q({ prompt: "船".repeat(32000) }),
    "edit",
  );
  // Sources checked 2026-12-18 · img.edit.json
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* raster(
    "edit/multiple-outputs",
    primary,
    q({ n: 2, moderation: "low", quality: "low", size: square }),
    "edit",
    { n: 2, quality: "low" },
  );
  for (const input_fidelity of ["high", "low"]) {
    // Sources checked 2026-12-18 · img.edit.json
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* raster(
      "edit/legacy-" + input_fidelity,
      primary,
      q({ input_fidelity }, "gpt-image-1.5"),
      "edit",
      { model: "gpt-image-1.5" },
      "Historical model. This profile predates the fixed high-fidelity default.",
    );
    for (const model of ["gpt-image-2", sun]) {
      // Sources checked 2026-12-18 · img.edit.errors
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield* reject(
        "edit/fidelity-" + model + "-" + input_fidelity,
        bad,
        q({ input_fidelity }, model),
        "input_fidelity",
        "Omit input_fidelity for this model.",
        model,
      );
    }
  }
}

function* masks(): Plan {
  const controls = {
    id: { file_id: "file-mask" },
    inline: mask,
    url: { image_url: publicMask },
  };
  for (const [name, mask] of Object.entries(controls)) {
    // Sources checked 2026-12-18 · img.edit.json img.edit.mask
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://developers.openai.com/api/docs/guides/image-generation
    yield* raster(
      "edit/mask-" + name,
      primary + " " + masking,
      q({
        mask,
        images: [
          reference,
          { image_url: pngURI(png(6, 1536, 1024)) },
          sourceId,
        ],
      }),
      "edit",
    );
  }
  for (const model of [sun, flare, summer, quick]) {
    for (const [name, layer] of Object.entries({
      id: { file_id: "file-overlay" },
      inline: markup,
      url: { image_url: publicMarkup },
    }))
      // Sources checked 2026-12-18 · img.edit.json img.edit.markup
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield* raster(
        "edit/overlay-" + model + "-" + name,
        primary + " " + overlay,
        q(
          {
            images: [reference, { image_url: pngURI(png(3, 1024, 1536)) }],
            markup: layer,
          },
          model,
        ),
        "edit",
        { model },
      );
  }
  const portrait = { image_url: uri("image/jpeg", orientedJPEG) };
  const match = { image_url: pngURI(png("markup", 1024, 1536)) };
  // Sources checked 2026-12-18 · img.edit.json img.edit.markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* raster(
    "edit/orientation",
    primary + " " + overlay,
    q({
      images: [portrait],
      markup: match,
      size: "1024x1536",
    }),
    "edit",
    { size: "1024x1536" },
  );
  // Sources checked 2026-12-18 · img.edit.errors img.edit.markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* reject(
    "edit/overlay-before-rotation",
    bad + " " + overlay,
    q({
      images: [portrait],
      markup: { image_url: pngURI(png("markup", 1536, 1024)) },
    }),
    "markup",
    "Overlay dimensions must match the displayed image.",
  );
  // Sources checked 2026-12-18 · img.edit.errors img.edit.markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* reject(
    "edit/overlay-unavailable",
    bad + " " + overlay,
    q({ markup }, "gpt-image-2"),
    "markup",
    "Unsupported markup model.",
    "gpt-image-2",
  );
}

function* multipart(): Plan {
  const mixed = [
    pngFile("same.png", 1),
    filePart("image[]", "a.jpeg", "image/jpeg", jpeg),
    fieldPart("prompt", instruction),
    filePart("image[]", "b.webp", "image/webp", webp),
    pngFile("same.png", 5),
    pngFile("same.png", 1),
  ];
  // Sources checked 2026-12-18 · img.edit.multipart
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("single", upload, [pixels(), ...controls]);
  // Sources checked 2026-12-18 · img.edit.multipart
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("repeated", upload, [fieldPart("model", sun), ...mixed]);
  // Sources checked 2026-12-18 · img.edit.multipart
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("array-of-one", upload, [...controls, pixels("image[]")]);
  // Sources checked 2026-12-18 · img.edit.multipart
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("maximum", upload, [...controls, ...repeated(16)]);
  // Sources checked 2026-12-18 · img.edit.multipart
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase(
    "metadata",
    upload,
    [
      pixels(),
      ...controls,
      ...fields({
        user: "fallback",
        safety_identifier: "chosen",
        background: "opaque",
        complexity: "medium",
        n: 1,
        size: square,
        quality: "max",
        moderation: "low",
        output_format: "jpeg",
        output_compression: 0,
      }),
    ],
    { quality: "max", format: "jpeg", safety: "chosen" },
  );
  // Sources checked 2026-12-18 · img.edit.multipart img.edit.mask
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("alpha", upload + " " + masking, [
    pixels(),
    maskPart,
    ...controls,
  ]);
  // Sources checked 2026-12-18 · img.edit.multipart img.edit.mask
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase("mask-first", upload + " " + masking, [
    maskPart,
    fieldPart("model", sun),
    ...mixed,
    fieldPart("size", square),
  ]);
  // Sources checked 2026-12-18 · img.edit.multipart img.edit.markup
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* uploadCase(
    "overlay",
    upload + " " + overlay,
    [
      fieldPart("model", flare),
      pixels("image[]"),
      fieldPart("prompt", instruction),
      overlayPart,
      filePart("image[]", "one.webp", "image/webp", webp),
    ],
    { model: flare },
  );
  // Sources checked 2026-12-18 · img.edit.multipart img.edit.markup
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* uploadCase(
    "overlay-exif",
    upload + " " + overlay,
    [
      ...controls,
      filePart("image", "tall.jpg", "image/jpeg", orientedJPEG),
      attachment("markup", png("markup", 1024, 1536)),
      fieldPart("size", "1024x1536"),
    ],
    { size: "1024x1536" },
  );
  // Sources checked 2026-12-18 · img.edit.multipart img.edit.mask
  // https://developers.openai.com/api/docs/guides/image-generation
  // https://www.rfc-editor.org/rfc/rfc7578
  yield* uploadCase(
    "mask-under-four",
    upload + " " + masking,
    [pixels(), ...controls, attachment("mask", paddedPNG(3999999, "alpha"))],
    {},
    "Below both published mask limits. The padded ancillary chunk does not alter alpha.",
  );
}

function* rejected(): Plan {
  const double = { ...reference, ...sourceId };
  const invalidUrl = { image_url: "data:image/png;base64,!not-base64!" };
  const tiny = { image_url: pngURI(png("alpha", 512)) };
  for (const [name, extra, field] of [
    ["none", { images: [] }, "images"],
    ["over", { images: many(17) }, "images"],
    ["both", { images: [reference, double] }, "images[1]"],
    ["missing", { images: [{}, sourceId] }, "images[0]"],
    ["url", { images: [url, sourceId, invalidUrl] }, "images[2].image_url"],
    ["plain", { images: ["not-an-object"] }, "images[0]"],
    ["no-prompt", { prompt: "" }, "prompt"],
    ["long", { prompt: "a".repeat(32001) }, "prompt"],
    [
      "mime",
      { images: [{ image_url: uri("image/gif", still) }] },
      "images[0].image_url",
    ],
    ["safety", { safety_identifier: "a".repeat(129) }, "safety_identifier"],
    ["mask-double", { mask: double }, "mask"],
    ["mask-empty", { mask: {} }, "mask"],
    [
      "mask-dimensions",
      { mask: tiny, images: [reference, { image_url: pngURI(png(3, 512)) }] },
      "mask",
    ],
    ["mask-rgb", { mask: { image_url: pngURI(rgb) } }, "mask"],
    ["markup-empty", { markup: {} }, "markup"],
    ["markup-double", { markup: double }, "markup"],
    ["markup-dimensions", { markup: tiny }, "markup"],
    ["markup-opaque", { markup: reference }, "markup"],
    [
      "markup-format",
      { markup: { image_url: uri("image/jpeg", jpeg) } },
      "markup",
    ],
    ["competing", { markup, mask }, "markup"],
    ["format", { response_format: "url" }, "response_format"],
  ] as const) {
    // Sources checked 2026-12-18 · img.edit.errors
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* reject(
      "edit/invalid-" + name,
      bad,
      q(extra),
      field,
      "Invalid edit input at " + field + ".",
    );
  }
  // Sources checked 2026-12-18 · img.edit.errors
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* reject(
    "edit/missing-file",
    bad,
    q({ images: [reference, { file_id: "file-missing" }] }),
    "images[1].file_id",
    "",
    sun,
    openaiError(
      "json",
      "Image was not found.",
      "images[1].file_id",
      "file_not_found",
      404,
    ),
  );
  yield* rejectedInvalidForm();
}

function* rejectedInvalidForm(): Plan {
  for (const [name, files, field] of [
    ["none", [], "image"],
    ["too-many", repeated(17), "image"],
    ["empty", [attachment("image", "")], "image"],
    ["bytes", [attachment("image", b64("invalid"))], "image"],
    ["gif", [filePart("image", "still.gif", "image/gif", still)], "image"],
    ["duplicate", [pixels(), maskPart, maskPart], "mask"],
    [
      "wrong-type",
      [pixels(), filePart("mask", "m.jpg", "image/jpeg", jpeg)],
      "mask",
    ],
    ["no-alpha", [pixels(), attachment("mask", rgb)], "mask"],
    ["wrong-size", [pixels(), attachment("mask", png("alpha", 512))], "mask"],
    ["overlay", [pixels(), attachment("markup", png(2))], "markup"],
    ["overlay-mask", [pixels(), maskPart, overlayPart], "markup"],
    ["missing-image", [overlayPart], "image"],
  ] as [string, Upload[], string][]) {
    // Sources checked 2026-12-18 · img.edit.errors
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* reject(
      "edit/invalid-form-" + name,
      bad,
      form([...controls, ...files]),
      field,
      "Invalid multipart field " + field + ".",
    );
  }
  for (const field of ["image", "mask"])
    // Sources checked 2026-12-18 · img.edit.errors
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    yield* reject(
      "edit/oversize-" + field,
      bad,
      form([
        ...controls,
        ...(field === "mask" ? [pixels()] : []),
        attachment(
          field,
          paddedPNG(50 * 1024 * 1024 + 1, field === "mask" ? "alpha" : 1),
        ),
      ]),
      field,
      "Image exceeds the upload limit.",
    );
  const badForm = (mode: Mode) =>
    request(editPath, undefined, {
      headers: { "content-type": "multipart/form-data; boundary=broken" },
      raw:
        '--broken\r\nContent-Disposition: form-data; name="stream"\r\n\r\n' +
        (mode === "sse" ? "true" : "false") +
        '\r\n--broken\r\nContent-Disposition: form-data; name="image"; filename="flag.png"\r\n\r\nunfinished',
    });
  // Sources checked 2026-12-18 · img.edit.errors
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield* reject(
    "edit/truncated-form",
    bad,
    badForm,
    "image",
    "Truncated multipart upload.",
  );
}

function* boundaries(): Plan {
  const cap = "img.edit.boundaries";
  const limit = 20971520;
  const room = Math.floor((limit - pngURI("").length) / 4) * 3;
  for (const name of ["images", "mask", "markup"]) {
    const style = name === "images" ? 1 : name === "mask" ? "alpha" : "markup";
    const request = (image_url: string) =>
      q({ [name]: name === "images" ? [{ image_url }] : { image_url } });
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* raster(
      "edit/below-" + name,
      cap,
      request(pngURI(paddedPNG(room, style))),
      "edit",
      {},
      "Use the longest complete Base64 group within the URI length limit. Apply the guide's 50 MB mask policy.",
    );
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* reject(
      "edit/above-" + name,
      cap,
      request(pngURI(paddedPNG(room + 3, style))),
      name === "images" ? "images[0].image_url" : name + ".image_url",
      "Image reference exceeds 20971520 characters.",
    );
    const prefix = "https://example.invalid/image/";
    const exact = prefix + "a".repeat(limit - prefix.length);
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* raster(
      "edit/exact-" + name,
      cap,
      request(exact),
      "edit",
      {},
      "The mock resolves an exact-length HTTPS reference without fetching the address.",
    );
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* reject(
      "edit/one-over-" + name,
      cap,
      request(exact + "a"),
      name,
      "Image reference is too long.",
    );
  }
  const area = (width: number) =>
    q({
      images: [{ image_url: pngURI(png(1, width, 4096)) }],
      markup: { image_url: pngURI(png("markup", width, 4096)) },
    });
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* raster("edit/markup-maximum", cap, area(4096), "edit");
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* reject(
    "edit/markup-over",
    cap,
    area(4112),
    "markup",
    "Markup exceeds the pixel limit.",
  );
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* reject(
    "edit/insecure-markup",
    cap,
    q({ markup: { image_url: "http://example.invalid/overlay.png" } }),
    "markup.image_url",
    "Use HTTPS for remote markup.",
  );
  yield* boundariesByteLimit(cap);
}

function* boundariesByteLimit(cap: string): Plan {
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* reject(
    "edit/markup-byte-limit",
    cap,
    form([
      ...controls,
      pixels(),
      attachment("markup", paddedPNG(50 * 1024 * 1024 + 1, "markup")),
    ]),
    "markup",
    "Markup exceeds the size limit.",
  );
  const dispute = form([
    ...controls,
    pixels(),
    attachment("mask", paddedPNG(5000000, "alpha")),
  ]);
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* raster(
    "edit/guide-mask-limit",
    cap,
    dispute,
    "edit",
    {},
    "Provider uses the guide's mask limit.",
  );
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* reject(
    "edit/sdk-mask-limit",
    cap,
    dispute,
    "mask",
    "Mask must be smaller than four MB.",
    sun,
    undefined,
    "This origin follows the SDK's stricter limit for the same five-megabyte mask.",
  );
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* reject(
    "edit/guide-mismatched-type",
    cap,
    form([
      ...controls,
      filePart("image", "a.jpg", "image/jpeg", jpeg),
      maskPart,
    ]),
    "mask",
    "Use matching source and mask formats.",
  );
  for (const n of [0, 11])
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* reject(
      "edit/count-" + n,
      cap,
      q({ n }),
      "n",
      "Choose 1 to 10 images.",
    );
  // Sources checked 2026-12-18 · img.edit.boundaries
  // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
  yield* raster("edit/ten", cap, q({ n: 10 }), "edit", { n: 10 });
  for (const [label, props] of Object.entries({
    prompt: { model: sun, images: [reference] },
    images: { model: sun, prompt: instruction },
  }))
    // Sources checked 2026-12-18 · img.edit.boundaries
    // https://developers.openai.com/api/docs/guides/image-generation#guide-an-edit-with-markup
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/images.ts#L750-L756
    yield* reject(
      "edit/missing-" + label,
      cap,
      input("edit", props),
      label,
      "Required field.",
    );
}

export function* edits(): Plan {
  yield* boundaries();
  yield* references();
  yield* masks();
  yield* multipart();
  yield* rejected();
}
