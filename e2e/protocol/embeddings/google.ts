import { json, request, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import {
  inline,
  jpeg,
  movies,
  mp3,
  pages,
  png,
  wave,
  webp,
} from "../fixtures/media";
import {
  current,
  document,
  multilingual,
  old,
  phrase,
  prefix,
  vector,
  word,
} from "./common";

const retired = "emb.google.legacy";
const one = "emb.google.single";
const task = "emb.google.task";
const config = "emb.google.config";
const multimodal = "emb.google.media";
const edge = "emb.google.limits";
const many = "emb.google.batch";
const legacy = "embedding-gecko-001";
const profiles = ["v1", "v1beta"] as const;
const media = (type: string, tokenCount: number) => ({
  modality: type,
  tokenCount,
});
const content = (parts: Obj[]) => ({ parts });
export const text = (text: string) => ({ text });
export const uri = (model: string, suffix: string, version = "v1beta") =>
  "/" + version + "/models/" + model + ":" + suffix;
export const embed = (model: string, parts: Obj[], extra: Obj = {}) => ({
  model: "models/" + model,
  content: content(parts),
  ...extra,
});
export const reduced = (outputDimensionality: number, fields: Obj = {}) => ({
  embedContentConfig: { outputDimensionality, ...fields },
});
export const stats = (
  promptTokenCount: number,
  promptTokenDetails?: Obj[],
) => ({
  promptTokenCount,
  ...(promptTokenDetails ? { promptTokenDetails } : {}),
});
export const values = (model: string, size: number, index = 0) =>
  model === old && size < 3072
    ? vector(size, index).map((x) => x / 2)
    : vector(size, index);
export const embedding = (model: string, d = 128, index = 0) => ({
  values: values(model, d, index),
});
export const valueReply = (model: string, d = 128, promptTokenCount = 17) =>
  json({
    embedding: embedding(model, d),
    usageMetadata: stats(promptTokenCount),
  });
export const googleRequest = (
  model: string,
  value: Obj,
  grouped = false,
  version = "v1beta",
) =>
  request(
    uri(model, grouped ? "batchEmbedContents" : "embedContent", version),
    value,
    { auth: "x-goog-api-key" },
  );

function sample(
  name: string,
  tags: string,
  model: string,
  input: Obj,
  output = valueReply(model),
  note?: string,
  ...[version = "v1beta", endpoint = "embedContent"]: [
    version?: string,
    endpoint?: string,
  ]
) {
  return single(
    prefix("google/" + name),
    tags,
    route("gemini", model),
    same(
      request(uri(model, endpoint, version), input, { auth: "x-goog-api-key" }),
      output,
    ),
    note,
  );
}

function* older(): Plan {
  const note =
    "The v1beta Discovery schema retains this legacy route. The sample does not assert current service availability.";
  const make = (name: string, body: Obj, response: Reply, batch = true) =>
    sample(
      "legacy/" + name,
      retired,
      legacy,
      body,
      response,
      note,
      "v1beta",
      batch ? "batchEmbedText" : "embedText",
    );
  const entry = (text: string) => ({ model: "models/" + legacy, text });
  // Sources checked 2026-12-18 · emb.google.legacy
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield make(
    "single",
    entry(word),
    json({ embedding: { value: vector(768) } }),
    false,
  );
  // Sources checked 2026-12-18 · emb.google.legacy
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield make(
    "no-model",
    { text: word },
    json({ embedding: { value: vector(768) } }),
    false,
  );
  for (const n of [1, 3, 100]) {
    const texts = Array.from({ length: n }, (_, i) => "Sailing " + i);
    const response = json({
      embeddings: texts.map((_, i) => ({ value: vector(768, i) })),
    });
    // Sources checked 2026-12-18 · emb.google.legacy
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield make("flat-" + n, { texts }, response);
    // Sources checked 2026-12-18 · emb.google.legacy
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield make("requests-" + n, { requests: texts.map(entry) }, response);
  }
  // Sources checked 2026-12-18 · emb.google.legacy
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield make(
    "too-many",
    { texts: Array<string>(101).fill(word) },
    googleError("Maximum 100 texts."),
  );
  // Sources checked 2026-12-18 · emb.google.legacy
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield make(
    "both",
    { texts: [word], requests: [entry(phrase)] },
    googleError("Specify texts or requests."),
  );
}

function* singleInputs(): Plan {
  for (const version of profiles)
    for (const model of [old, current]) {
      const root = version + "/" + model + "/";
      yield* singleInputsAll(version, model, root);
      for (const dimension of [128, 129, 256, 768, 1536, 3071, 3072]) {
        const input = embed(model, [text(word)], reduced(dimension));
        // Sources checked 2026-12-18 · emb.google.limits emb.google.config
        // https://aistudio.google.com/docs/models/gemini-embedding-001
        // https://aistudio.google.com/docs/models/gemini-embedding-2
        // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
        yield sample(
          root + "dimension-" + dimension,
          edge + " " + config,
          model,
          input,
          valueReply(model, dimension, 4),
          model === old
            ? "Preserve truncated 001 output without normalizing it."
            : undefined,
          version,
        );
      }
      for (const dimension of [-1, 0, 127, 3073, 128.5]) {
        // Sources checked 2026-12-18 · emb.google.limits
        // https://aistudio.google.com/docs/models/gemini-embedding-001
        // https://aistudio.google.com/docs/models/gemini-embedding-2
        yield sample(
          root + "invalid-" + dimension,
          edge,
          model,
          embed(model, [text(word)], reduced(dimension)),
          googleError("Unsupported output dimensionality."),
          undefined,
          version,
        );
      }
      // Sources checked 2026-12-18 · emb.google.single
      // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield sample(
        root + "different-model",
        one,
        model,
        embed(model === old ? current : old, [text(word)]),
        googleError("Path and nested model disagree."),
        undefined,
        version,
      );
    }
  const earlier = "embedding-001";
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    "earlier-model",
    one,
    earlier,
    embed(earlier, [text(word)], { taskType: "RETRIEVAL_QUERY" }),
    googleError("Task type is unavailable for this older model."),
  );
}

function* singleInputsAll(
  version: "v1" | "v1beta",
  model: string,
  root: string,
): Plan {
  const controls = reduced(128);
  const query = embed(model, [text(multilingual)], controls);
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "all",
    one,
    model,
    query,
    valueReply(model),
    undefined,
    version,
  );
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "path",
    one,
    model,
    { content: content([text(word)]) },
    valueReply(model, 3072),
    undefined,
    version,
  );
  const short = {
    content: { role: "user", parts: [text(word)] },
    output_dimensionality: 768,
  };
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "snake",
    one,
    model,
    short,
    valueReply(model, 768),
    undefined,
    version,
  );
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "camel",
    one,
    model,
    { content: short.content, outputDimensionality: 768 },
    valueReply(model, 768),
    undefined,
    version,
  );
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "opaque-shape",
    one,
    model,
    query,
    json({
      embedding: {
        ...embedding(model),
        shape: [1, 1, 1, 128],
      },
      usageMetadata: stats(14, [media("TEXT", 14)]),
    }),
    "Tensor metadata follows the optional ContentEmbedding.shape field.",
    version,
  );
  // Sources checked 2026-12-18 · emb.google.single
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield sample(
    root + "minimal-response",
    one,
    model,
    query,
    json({ embedding: embedding(model) }),
    undefined,
    version,
  );
}

function* instructions(): Plan {
  for (const taskType of [
    "TASK_TYPE_UNSPECIFIED",
    "RETRIEVAL_QUERY",
    "RETRIEVAL_DOCUMENT",
    "SEMANTIC_SIMILARITY",
    "CLASSIFICATION",
    "CLUSTERING",
    "QUESTION_ANSWERING",
    "FACT_VERIFICATION",
    "CODE_RETRIEVAL_QUERY",
  ]) {
    const title =
      taskType === "RETRIEVAL_DOCUMENT"
        ? { title: "Public ferry timetable" }
        : {};
    for (const [format, options] of Object.entries({
      flat: { taskType, outputDimensionality: 128, ...title },
      nested: reduced(128, { taskType, ...title }),
      wire: {
        embed_content_config: {
          task_type: taskType,
          output_dimensionality: 128,
          ...title,
        },
      },
    })) {
      const contents =
        taskType === "CODE_RETRIEVAL_QUERY"
          ? "Find the schedule parser."
          : word;
      const note =
        taskType === "TASK_TYPE_UNSPECIFIED"
          ? "Explicit enum default retained as a wire compatibility case."
          : undefined;
      // Sources checked 2026-12-18 · emb.google.task emb.google.config
      // https://aistudio.google.com/docs/embeddings
      // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
      yield sample(
        "task/" + taskType + "-" + format,
        task + " " + config,
        old,
        embed(old, [text(contents)], options),
        valueReply(old),
        note,
      );
      if (taskType !== "TASK_TYPE_UNSPECIFIED")
        // Sources checked 2026-12-18 · emb.google.task
        // https://aistudio.google.com/docs/embeddings
        yield sample(
          "task/reject-" + taskType + "-" + format,
          task,
          current,
          embed(current, [text(contents)], options),
          googleError("Use a task instruction in text for Gemini Embedding 2."),
        );
    }
  }
  yield* instructionsTaskTitle();
}

function* instructionsTaskTitle(): Plan {
  for (const [name, options] of Object.entries({
    top: { title: "Harbor", taskType: "RETRIEVAL_QUERY" },
    nested: reduced(128, { title: "Harbor", taskType: "CLASSIFICATION" }),
  }))
    // Sources checked 2026-12-18 · emb.google.task
    // https://aistudio.google.com/docs/embeddings
    yield sample(
      "task/title-" + name,
      task,
      old,
      embed(old, [text(word)], options),
      googleError("A title requires RETRIEVAL_DOCUMENT."),
    );
  // Sources checked 2026-12-18 · emb.google.task
  // https://aistudio.google.com/docs/embeddings
  yield sample(
    "task/document-no-title",
    task,
    old,
    embed(
      old,
      [text(phrase)],
      reduced(128, { taskType: "RETRIEVAL_DOCUMENT" }),
    ),
  );
  for (const instruction of [
    "search result",
    "question answering",
    "fact checking",
    "code retrieval",
    "classification",
    "clustering",
    "sentence similarity",
  ]) {
    const prompt = "task: " + instruction + " | query: " + phrase;
    // Sources checked 2026-12-18 · emb.google.task
    // https://aistudio.google.com/docs/embeddings
    yield sample(
      "task2/" + instruction.replaceAll(" ", "-"),
      task,
      current,
      embed(current, [text(prompt)], reduced(128)),
    );
  }
  for (const title of ["none", "Pier"])
    // Sources checked 2026-12-18 · emb.google.task
    // https://aistudio.google.com/docs/embeddings
    yield sample(
      "task2/document-" + title,
      task,
      current,
      embed(
        current,
        [text("title: " + title + " | text: " + word)],
        reduced(128),
      ),
    );
  const multiple = [text(word), text(phrase)];
  // Sources checked 2026-12-18 · emb.google.task
  // https://aistudio.google.com/docs/embeddings
  yield sample(
    "task/multiple-text-parts",
    task,
    old,
    embed(old, multiple, { taskType: "SEMANTIC_SIMILARITY" }),
    valueReply(old, 3072),
    "The wire method returns one ContentEmbedding. Independent input strings use batchEmbedContents.",
  );
}

const remote = (mimeType: string, name: string) => ({
  fileData: {
    mimeType,
    fileUri: "https://generativelanguage.googleapis.com/v1beta/files/" + name,
  },
});
const audio = inline("audio/wav", wave());
const picture = inline("image/png", png(7, 512));
const video = inline("video/mp4", movies.h264);
const sheet = inline("application/pdf", pages(2));
const aggregate = (parts: Obj[], fields: Obj = {}) =>
  embed(current, parts, reduced(128, fields));
function mediaInput(
  name: string,
  parts: Obj[],
  counts: [string, number][],
  fields: Obj = {},
  note?: string,
) {
  const usageMetadata = stats(
    counts.reduce((n, entry) => n + entry[1], 0),
    counts.map(([kind, tokens]) => media(kind, tokens)),
  );
  return sample(
    "media/" + name,
    multimodal + " " + config,
    current,
    aggregate(parts, fields),
    json({ embedding: embedding(current), usageMetadata }),
    note,
  );
}

function* mediaInputs(): Plan {
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput("many-text", document.map(text), [["TEXT", 26]]);
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput(
    "text-image",
    [text(word), picture, text(phrase)],
    [
      ["TEXT", 11],
      ["IMAGE", 258],
    ],
  );
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput(
    "image-text",
    [picture, text(word), picture],
    [
      ["IMAGE", 516],
      ["TEXT", 3],
    ],
  );
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput(
    "multiple",
    [text(word), picture, audio, text("Compare"), sheet, text("Note"), video],
    [
      ["TEXT", 11],
      ["IMAGE", 258],
      ["AUDIO", 3],
      ["DOCUMENT", 556],
      ["VIDEO", 4128],
    ],
  );
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput("jpeg", [inline("image/jpeg", jpeg)], [["IMAGE", 258]]);
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput("mp3", [inline("audio/mpeg", mp3)], [["AUDIO", 9]]);
  yield* mediaInputsWav();
  // Sources checked 2026-12-18 · emb.google.limits
  // https://aistudio.google.com/docs/models/gemini-embedding-001
  // https://aistudio.google.com/docs/models/gemini-embedding-2
  yield sample(
    "media/pdf-seven",
    edge,
    current,
    aggregate([inline("application/pdf", pages(7))]),
    googleError("PDFs are limited to six pages."),
  );
  // Sources checked 2026-12-18 · emb.google.limits
  // https://aistudio.google.com/docs/models/gemini-embedding-001
  // https://aistudio.google.com/docs/models/gemini-embedding-2
  yield sample(
    "media/pdf-second",
    edge,
    current,
    aggregate([sheet, sheet]),
    googleError("Use at most one PDF."),
  );
  // Sources checked 2026-12-18 · emb.google.config
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield sample(
    "media/disable-ocr",
    config,
    current,
    aggregate([sheet], { documentOcr: false }),
    googleError("Document OCR cannot be disabled on this endpoint."),
  );
  for (const [name, part] of Object.entries({
    webp: inline("image/webp", webp),
    jpegMissing: { inlineData: { mimeType: "image/jpeg" } },
    both: { ...picture, ...remote("image/png", "photo") },
    unknown: inline("application/octet-stream", mp3),
  }))
    // Sources checked 2026-12-18 · emb.google.media
    // https://aistudio.google.com/docs/embeddings
    yield sample(
      "media/invalid-" + name,
      multimodal,
      current,
      aggregate([part]),
      googleError("Invalid embedding media part."),
    );
  const snake = {
    model: "models/" + current,
    content: {
      parts: [
        { inline_data: { data: jpeg, mime_type: "image/jpeg" } },
        text(phrase),
      ],
    },
    output_dimensionality: 128,
  };
  // Sources checked 2026-12-18 · emb.google.media
  // https://aistudio.google.com/docs/embeddings
  yield sample(
    "media/snake-case",
    multimodal,
    current,
    snake,
    valueReply(current, 128, 266),
  );
}

function* mediaInputsWav(): Plan {
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput("wav", [audio], [["AUDIO", 3]]);
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput(
    "files",
    [remote("image/jpeg", "photo"), remote("audio/mpeg", "clip"), text(word)],
    [
      ["IMAGE", 258],
      ["AUDIO", 96],
      ["TEXT", 4],
    ],
  );
  // Sources checked 2026-12-18 · emb.google.media emb.google.config
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
  yield mediaInput(
    "six",
    Array.from({ length: 6 }, (_, i) => inline("image/png", png(8 + i, 512))),
    [["IMAGE", 1548]],
  );
  // Sources checked 2026-12-18 · emb.google.media emb.google.limits
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/docs/models/gemini-embedding-001
  // https://aistudio.google.com/docs/models/gemini-embedding-2
  yield sample(
    "media/seven",
    multimodal + " " + edge,
    current,
    aggregate(Array(7).fill(picture)),
    googleError("At most six images per request."),
  );
  for (const [key, mime, data] of [
    ["mp4", "video/mp4", movies.h264],
    ["h265", "video/quicktime", movies.hevc],
    ["av1", "video/mp4", movies.av1],
    ["vp9", "video/mp4", movies.vp9],
    ["33", "video/mp4", movies.longer],
    ["120", "video/mp4", movies.maximum],
  ]) {
    const large = ["mp4", "33", "120"].includes(key);
    // Sources checked 2026-12-18 · emb.google.media emb.google.config
    // https://aistudio.google.com/docs/embeddings
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield mediaInput(
      "video-" + key,
      [inline(mime, data)],
      [["VIDEO", large ? 4128 : 129]],
      {},
      "The provider's aggregate usage is synthetic. The proxy must not turn frames into separate vectors.",
    );
  }
  // Sources checked 2026-12-18 · emb.google.media emb.google.limits
  // https://aistudio.google.com/docs/embeddings
  // https://aistudio.google.com/docs/models/gemini-embedding-001
  // https://aistudio.google.com/docs/models/gemini-embedding-2
  yield sample(
    "media/video-121",
    multimodal + " " + edge,
    current,
    aggregate([inline("video/mp4", movies.over)]),
    googleError("Video exceeds 120 seconds."),
  );
  for (const audioTrackExtraction of [false, true]) {
    // Sources checked 2026-12-18 · emb.google.media emb.google.config
    // https://aistudio.google.com/docs/embeddings
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield mediaInput(
      "track-" + audioTrackExtraction,
      [video],
      [["VIDEO", 4128]],
      { audioTrackExtraction },
      "Discovery option retention only. This model profile does not return audio usage for the video track.",
    );
  }
  for (const seconds of [180, 181]) {
    const clip = inline("audio/wav", wave(16000, 1, 16000 * seconds));
    if (seconds === 180)
      // Sources checked 2026-12-18 · emb.google.media emb.google.config
      // https://aistudio.google.com/docs/embeddings
      // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
      yield mediaInput("audio-180", [clip], [["AUDIO", 5760]]);
    else
      // Sources checked 2026-12-18 · emb.google.media emb.google.limits
      // https://aistudio.google.com/docs/embeddings
      // https://aistudio.google.com/docs/models/gemini-embedding-001
      // https://aistudio.google.com/docs/models/gemini-embedding-2
      yield sample(
        "media/audio-181",
        multimodal + " " + edge,
        current,
        aggregate([clip]),
        googleError("Audio exceeds 180 seconds."),
      );
  }
  for (const n of [1, 6])
    // Sources checked 2026-12-18 · emb.google.media emb.google.config
    // https://aistudio.google.com/docs/embeddings
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield mediaInput(
      "pdf-" + n,
      [inline("application/pdf", pages(n))],
      [["DOCUMENT", n * 278]],
    );
}

function* limits(): Plan {
  for (const [model, limit] of [
    [current, 8192],
    [old, 2048],
  ] as const) {
    const note =
      "The mock assigns the stated token count to this synthetic text. No offline tokenizer is assumed for this Google model.";
    const full = text("A ".repeat(limit));
    const extra = text("A ".repeat(limit) + "X");
    const q = (part: Obj, autoTruncate?: boolean) =>
      embed(
        model,
        [part],
        reduced(128, autoTruncate === undefined ? {} : { autoTruncate }),
      );
    // Sources checked 2026-12-18 · emb.google.limits
    // https://aistudio.google.com/docs/models/gemini-embedding-001
    // https://aistudio.google.com/docs/models/gemini-embedding-2
    yield sample(
      "limit/" + model + "-exact",
      edge,
      model,
      q(full, false),
      valueReply(model, 128, limit),
      note,
    );
    // Sources checked 2026-12-18 · emb.google.limits emb.google.config
    // https://aistudio.google.com/docs/models/gemini-embedding-001
    // https://aistudio.google.com/docs/models/gemini-embedding-2
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield sample(
      "limit/" + model + "-truncate",
      edge + " " + config,
      model,
      q(extra, true),
      valueReply(model, 128, limit),
      note,
    );
    // Sources checked 2026-12-18 · emb.google.limits emb.google.config
    // https://aistudio.google.com/docs/models/gemini-embedding-001
    // https://aistudio.google.com/docs/models/gemini-embedding-2
    // https://aistudio.google.com/api-reference/embeddings/embed-content?api-version=v1
    yield sample(
      "limit/" + model + "-reject",
      edge + " " + config,
      model,
      q(extra, false),
      googleError("Input is too long."),
      note,
    );
  }
  // Sources checked 2026-12-18 · emb.google.limits
  // https://aistudio.google.com/docs/models/gemini-embedding-001
  // https://aistudio.google.com/docs/models/gemini-embedding-2
  yield sample(
    "limit/combined",
    edge,
    current,
    aggregate([text("Heading ".repeat(7842)), sheet]),
    valueReply(current, 128, 8192),
    "The provider truncates a document and long text to the shared token budget.",
  );
}

function* batches(): Plan {
  for (const version of profiles)
    for (const model of [old, current]) {
      const requests = document.map((value) =>
        embed(model, [text(value)], reduced(128)),
      );
      const output = {
        embeddings: [0, 1, 2, 0].map((i) => embedding(model, 128, i)),
        usageMetadata: stats(29, [media("TEXT", 29)]),
      };
      const batched = (name: string, entries: Obj[], reply: Reply) =>
        sample(
          "batch/" + version + "-" + model + "-" + name,
          many,
          model,
          { requests: entries },
          reply,
          undefined,
          version,
          "batchEmbedContents",
        );
      // Sources checked 2026-12-18 · emb.google.batch
      // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
      yield batched("ordered", requests, json(output));
      // Sources checked 2026-12-18 · emb.google.batch
      // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
      yield batched(
        "singleton",
        [requests[0]],
        json({ embeddings: [embedding(model)] }),
      );
      // Sources checked 2026-12-18 · emb.google.batch
      // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
      yield batched(
        "mismatch",
        [...requests, embed(model === old ? current : old, [text(word)])],
        googleError("Nested model mismatch."),
      );
      // Sources checked 2026-12-18 · emb.google.batch
      // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
      yield batched("empty", [], googleError("Batch input is required."));
    }
  const requests = [
    aggregate([picture, text(phrase)]),
    aggregate([sheet]),
    aggregate([audio, text(word)]),
  ];
  // Sources checked 2026-12-18 · emb.google.batch emb.google.media
  // https://aistudio.google.com/api-reference/embeddings/batch-embed-contents?api-version=v1
  // https://aistudio.google.com/docs/embeddings
  yield sample(
    "batch/multimodal",
    many + " " + multimodal,
    current,
    { requests },
    json({
      embeddings: requests.map((_, i) => embedding(current, 128, i)),
      usageMetadata: stats(828, [
        media("TEXT", 11),
        media("IMAGE", 258),
        media("DOCUMENT", 556),
        media("AUDIO", 3),
      ]),
    }),
    undefined,
    "v1beta",
    "batchEmbedContents",
  );
}

export function* googleEmbeddings(): Plan {
  yield* older();
  yield* singleInputs();
  yield* instructions();
  yield* mediaInputs();
  yield* limits();
  yield* batches();
}
