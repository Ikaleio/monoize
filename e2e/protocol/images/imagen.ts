import { json, request, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import { jpeg, png } from "../fixtures/media";
import { instruction, prompt } from "./common";

const family = "img.imagen";
const operations = "img.imagen.operations";
const endpoint =
  "/v1/projects/protocol-lab/locations/us-central1/publishers/google/models/";
const model = "imagen-4.0-generate-001";
const editor = "imagen-3.0-capability-001";
const prefix = "gs://protocol-output/scene/";
const input = "gs://protocol-input/public/";
const labels = { deployment: "north", variant: "control" };
const bytes = (bytesBase64Encoded: string, mimeType = "image/png") => ({
  bytesBase64Encoded,
  mimeType,
});
const gcs = (gcsUri: string, mimeType = "image/png") => ({ gcsUri, mimeType });
const raw = bytes(png(1));
const mask = bytes(png("binary"));
const product = bytes(jpeg, "image/jpeg");
const processed = bytes(png("edited"));
const safetyAttributes = {
  categories: ["Violence", "Health"],
  scores: [0.027, 0],
};
const reason = "An image was filtered by the synthetic provider.";
const filtered = { raiFilteredReason: reason };
const outputOptions = { mimeType: "image/png" };
const jpg = { mimeType: "image/jpeg", compressionQuality: 85 };
const origin =
  "Publisher prediction profile from the Google SDK. Model availability varies by region and release.";

export const predict = (model: string, body: Obj) =>
  request(endpoint + model + ":predict", body, { auth: "bearer" });
export const predicted = (predictions: Obj[], metadata: Obj = {}) =>
  json({ predictions, ...metadata });
function sample(
  id: string,
  model: string,
  instance: Obj,
  parameters: Obj,
  result: Reply,
  tags = family,
  note = origin,
) {
  return single(
    "image/imagen/" + id,
    tags,
    route("gemini", model),
    same(predict(model, { instances: [instance], parameters, labels }), result),
    note,
  );
}
function reference(
  referenceType: string,
  referenceId: number,
  referenceImage?: Obj,
  settings: Obj = {},
): Obj {
  return {
    referenceType: "REFERENCE_TYPE_" + referenceType,
    referenceId,
    ...(referenceImage ? { referenceImage } : {}),
    ...settings,
  };
}
const original = reference("RAW", 1, raw);
const before = reference("CONTENT", 1, raw);
const region = (mode: string, image?: Obj) =>
  reference("MASK", 2, image, {
    maskImageConfig: {
      maskMode: "MASK_MODE_" + mode,
      dilation: 0.02,
      ...(mode === "SEMANTIC" ? { maskClasses: [1, 3] } : {}),
    },
  });
const background = region("BACKGROUND");
const brush = region("USER_PROVIDED", mask);

function* generation(): Plan {
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield single(
    "image/imagen/only-prompt",
    family,
    route("gemini", model),
    same(
      predict(model, {
        instances: [{ prompt }],
        parameters: { sampleCount: 1 },
      }),
      predicted([bytes(png(3))]),
    ),
  );
  const settings = {
    sampleCount: 2,
    aspectRatio: "1:1",
    personGeneration: "DONT_ALLOW",
    safetySetting: "BLOCK_MEDIUM_AND_ABOVE",
    includeSafetyAttributes: true,
    includeRaiReason: true,
    addWatermark: true,
    enhancePrompt: true,
    language: "en",
    sampleImageSize: "1K",
    outputOptions: jpg,
  };
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "safety",
    model,
    { prompt },
    settings,
    predicted([
      { contentType: "Positive Prompt", safetyAttributes },
      {
        ...product,
        contentType: "Generated Image",
        prompt: "An enhanced two-panel flag.",
        safetyAttributes,
      },
      filtered,
    ]),
  );
  for (const sampleImageSize of ["1K", "2K"]) {
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "storage-" + sampleImageSize,
      model,
      { prompt },
      {
        sampleCount: 2,
        sampleImageSize,
        aspectRatio: "16:9",
        storageUri: prefix,
        enhancePrompt: false,
        outputOptions,
        addWatermark: false,
        seed: 0,
      },
      predicted([gcs(prefix + "v1.png"), gcs(prefix + "v2.png")]),
    );
  }
  for (const [profile, safetySetting, personGeneration] of [
    ["low", "BLOCK_LOW_AND_ABOVE", "DONT_ALLOW"],
    ["medium", "BLOCK_MEDIUM_AND_ABOVE", "ALLOW_ADULT"],
    ["high", "BLOCK_ONLY_HIGH", "ALLOW_ALL"],
    ["none", "BLOCK_NONE", "DONT_ALLOW"],
  ])
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "filters-" + profile,
      model,
      { prompt },
      {
        safetySetting,
        personGeneration,
        includeSafetyAttributes: true,
        sampleCount: 1,
        outputOptions,
      },
      predicted([{ ...bytes(png(9)), safetyAttributes }]),
    );
  yield* generationFiltered();
}

function* generationFiltered(): Plan {
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "filtered",
    model,
    { prompt },
    { sampleCount: 1, includeRaiReason: true },
    predicted([filtered]),
  );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "older-guidance",
    "imagen-3.0-generate-001",
    { prompt },
    {
      sampleCount: 1,
      negativePrompt: "lettering",
      guidanceScale: 7.5,
      addWatermark: false,
      seed: 42,
      outputOptions,
      enhancePrompt: false,
      language: "auto",
    },
    predicted([bytes(png(17))]),
    family,
    "Historical generation options from the SDK schema.",
  );
  for (const name of [
    "imagen-4.0-fast-generate-001",
    "imagen-4.0-ultra-generate-001",
  ])
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "generation-" + name,
      name,
      { prompt },
      { sampleCount: 1, aspectRatio: "1:1" },
      predicted([bytes(png(10))]),
    );
  for (const [scenario, fields] of Object.entries({
    low: { sampleCount: 0 },
    format: { outputOptions: { mimeType: "image/unknown" } },
    ratio: { aspectRatio: "negative" },
    size: { sampleImageSize: "16K" },
  }))
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "invalid-" + scenario,
      model,
      { prompt },
      fields,
      googleError("Invalid prediction option."),
    );
  const legacy = request(
    "/v1beta/models/" + model + ":predict",
    {
      instances: [{ prompt }],
      parameters: { sampleCount: 1 },
    },
    { auth: "x-goog-api-key" },
  );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield single(
    "image/imagen/retired",
    family,
    route("gemini", model),
    same(
      legacy,
      googleError(
        "The model is unavailable on this endpoint.",
        "NOT_FOUND",
        404,
      ),
    ),
    "Retired Developer API. The 404 is the scripted origin's error.",
  );
}

function* edit(): Plan {
  const custom = (
    editMode: string,
    referenceImages: Obj[],
    extra: Obj = {},
    prompt = instruction,
  ) =>
    sample(
      "mode-" + editMode,
      editor,
      { referenceImages, prompt },
      {
        ...extra,
        editMode: "EDIT_MODE_" + editMode,
        editConfig: { baseSteps: 55 },
        outputOptions,
        includeRaiReason: true,
        sampleCount: 1,
      },
      predicted([processed]),
    );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom("DEFAULT", [original]);
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom("INPAINT_INSERTION", [original, brush], {
    negativePrompt: "dark blues",
    guidanceScale: 12.5,
  });
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "INPAINT_REMOVAL",
    [original, region("FOREGROUND")],
    {},
    "Remove the foreground.",
  );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "BGSWAP",
    [original, background],
    {},
    "Use a new blue backdrop.",
  );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "OUTPAINT",
    [original, brush],
    {},
    "Extend the design into the white region.",
  );
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "PRODUCT_IMAGE",
    [original, background],
    {},
    "Place the flag on a studio backdrop.",
  );
  const style = reference("STYLE", 2, product, {
    styleImageConfig: { styleDescription: "Two-tone geometric design." },
  });
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "STYLE",
    [before, style],
    {},
    "Redraw content [1] in the style of [2].",
  );
  const drawing = reference("CONTROL", 2, raw, {
    controlImageConfig: {
      controlType: "CONTROL_TYPE_CANNY",
      computeControl: true,
    },
  });
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield custom(
    "CONTROLLED_EDITING",
    [original, drawing],
    {},
    "Use the outline in [2].",
  );
  yield* editMask(style);
}

function* editMask(style: Obj): Plan {
  for (const mask of [
    region("SEMANTIC"),
    region("DEFAULT", bytes(png("binary"))),
    region("USER_PROVIDED", gcs(input + "mask.png")),
  ]) {
    const kind = (mask.maskImageConfig as Obj).maskMode;
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "mask-" + kind,
      editor,
      { prompt: instruction, referenceImages: [original, mask] },
      { sampleCount: 1, editMode: "EDIT_MODE_INPAINT_INSERTION" },
      predicted([processed]),
    );
  }
  for (const controlType of [
    "CONTROL_TYPE_SCRIBBLE",
    "CONTROL_TYPE_CANNY",
    "CONTROL_TYPE_FACE_MESH",
    "CONTROL_TYPE_DEFAULT",
  ]) {
    const rawControl = reference("CONTROL", 1, gcs(input + "reference.png"), {
      controlImageConfig: { controlType, computeControl: false },
    });
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "control-" + controlType,
      editor,
      { prompt: "Follow control [1].", referenceImages: [rawControl] },
      { sampleCount: 1 },
      predicted([processed]),
    );
  }
  for (const kind of ["PRODUCT", "ANIMAL", "PERSON", "DEFAULT"]) {
    const subjectImageConfig = {
      subjectType: "SUBJECT_TYPE_" + kind,
      subjectDescription: "Reference subject.",
    };
    const subject = reference("SUBJECT", 1, gcs(input + "subject.png"), {
      subjectImageConfig,
    });
    const side = reference("SUBJECT", 1, gcs(input + "side.png"), {
      subjectImageConfig,
    });
    // Sources checked 2026-12-18 · img.imagen
    // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "subject-" + kind,
      editor,
      {
        prompt: "Place subject [1] on a blue field in style [2].",
        referenceImages: [subject, side, style],
      },
      {
        sampleCount: 1,
        storageUri: prefix,
        outputOptions: jpg,
        includeRaiReason: true,
      },
      predicted([gcs(prefix + "subject.jpg", "image/jpeg")]),
    );
  }
  // Sources checked 2026-12-18 · img.imagen
  // https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "missing-reference",
    editor,
    { prompt: "Use [2].", referenceImages: [] },
    { sampleCount: 1 },
    googleError("Missing reference 2."),
  );
}

function* processing(): Plan {
  const model = "imagen-4.0-upscale-preview";
  for (const remote of [false, true]) {
    const settings = {
      mode: "upscale",
      sampleCount: 1,
      upscaleConfig: {
        upscaleFactor: "x2",
        enhanceInputImage: remote,
        imagePreservationFactor: 0.8,
      },
      ...(remote ? { storageUri: prefix } : {}),
      outputOptions,
      includeRaiReason: true,
    };
    // Sources checked 2026-12-18 · img.imagen.operations
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "upscale-" + remote,
      model,
      { image: remote ? gcs(input + "small.png") : raw },
      settings,
      predicted([remote ? gcs(prefix + "large.png") : bytes(png(1, 2048))]),
      operations,
    );
  }
  const source = {
    personImage: { image: gcs(input + "model.png") },
    productImages: [{ image: product }],
  };
  // Sources checked 2026-12-18 · img.imagen.operations
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "try-on",
    "virtual-try-on-001",
    source,
    { sampleCount: 1, outputOptions },
    predicted([processed]),
    operations,
  );
  // Sources checked 2026-12-18 · img.imagen.operations
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "try-on-config",
    "virtual-try-on-001",
    source,
    {
      sampleCount: 1,
      baseSteps: 32,
      storageUri: prefix,
      enhancePrompt: false,
      personGeneration: "ALLOW_ADULT",
      addWatermark: false,
      seed: 13,
      safetySetting: "BLOCK_MEDIUM_AND_ABOVE",
      outputOptions: jpg,
    },
    predicted([gcs(prefix + "jacket.jpg", "image/jpeg")]),
    operations,
  );
  // Sources checked 2026-12-18 · img.imagen.operations
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "try-on-prompt",
    "virtual-try-on-001",
    { ...source, prompt: "Show a jacket." },
    { sampleCount: 1 },
    googleError("Virtual Try-On does not accept a prompt."),
    operations,
  );
  // Sources checked 2026-12-18 · img.imagen.operations
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield sample(
    "upscale-four",
    model,
    { image: raw },
    {
      sampleCount: 1,
      mode: "upscale",
      upscaleConfig: { upscaleFactor: "x4" },
      outputOptions,
    },
    predicted([bytes(png(1, 4096))]),
    operations,
  );
  yield* processingThreshold();
}

function* processingThreshold(): Plan {
  const segment = "image-segmentation-001";
  for (const binaryColorThreshold of [-1, 0, 0.5, 254.5, 255])
    // Sources checked 2026-12-18 · img.imagen.operations
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "threshold-" + binaryColorThreshold,
      segment,
      { image: raw },
      { mode: "FOREGROUND", binaryColorThreshold },
      binaryColorThreshold === 0 || binaryColorThreshold === 255
        ? googleError("Threshold must be strictly inside the range.")
        : predicted([mask]),
      operations,
    );
  for (const mode of [
    "FOREGROUND",
    "BACKGROUND",
    "PROMPT",
    "SEMANTIC",
    "INTERACTIVE",
    "foreground",
  ]) {
    const source = {
      image: raw,
      ...(["SEMANTIC", "PROMPT"].includes(mode) ? { prompt: "flag" } : {}),
      ...(mode === "INTERACTIVE" ? { scribble: { image: mask } } : {}),
    };
    // Sources checked 2026-12-18 · img.imagen.operations
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    yield sample(
      "segment-" + mode,
      segment,
      source,
      {
        mode,
        maxPredictions: 2,
        confidenceThreshold: 0.75,
        maskDilation: 0.05,
        binaryColorThreshold: 128,
      },
      predicted([
        {
          ...mask,
          labels: [
            { label: "flag", score: 0.92 },
            { label: "fabric", score: 0.81 },
          ],
        },
      ]),
      operations,
      mode === "foreground"
        ? "Lowercase value from the official SDK example. The typed enum uses uppercase."
        : origin,
    );
  }
}

export function* imagen(): Plan {
  yield* generation();
  yield* edit();
  yield* processing();
}
