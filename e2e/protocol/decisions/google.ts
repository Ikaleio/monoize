import { json, request, type Obj, type Reply } from "../contract";
import { route, same, single, type Plan } from "../examples";
import {
  aac,
  b64,
  clip,
  flac,
  jpeg,
  m4a,
  movies,
  mp3,
  ogg,
  paddedPDF,
  paddedPNG,
  pages,
  pcm,
  png,
  still,
  wave,
  webm,
  webp,
} from "../fixtures/media";

export const googleDecision = "gemini-decision-2";
export const decisionPath = "/v1beta/decisions";
const previous = "gemini-decision-1";
const generations = [previous, googleDecision];
const keys = "dec.gemini.keys";
const confidence = "dec.gemini.calibration";
const constraints = "dec.gemini.limits";
const media = "dec.gemini.media";
const formats = "dec.gemini.formats";
const extra = "dec.gemini.annotations";
const tokens = "dec.gemini.usage";
const unsupported = "dec.gemini.restrictions";
const north = "North pier. The 7 AM ferry is cancelled.";
const question = { type: "noul", instructions: "Is service suspended?" };
const answer = { type: "noul", noul: 0.08, confidence: 0.92 };
const text = (text: string) => ({ type: "text", text });
const choice = {
  type: "choice",
  instructions: [text("Choose a"), text(" pier.")],
  criteria: { west: "", east: "" },
};
const score = {
  type: "score",
  instructions: text("Rate disruption."),
  criteria: ["Low", "Medium", "High"],
};
const rating = {
  type: "score",
  legend: { "0": "Low", "1": "Medium", "2": "High" },
  probabilities: { "0": 0.02, "1": 0.16, "2": 0.82 },
  score: 1.8,
};
export const decisionUsage = (
  count = 100,
  breakdown: Obj[] = [{ modality: "text", tokens: count }],
) => ({
  total_input_tokens: count,
  input_tokens_by_modality: breakdown,
  total_output_tokens: 0,
  total_tokens: count,
});
const make = (
  input: unknown,
  questions: Obj = { closed: question },
  model = googleDecision,
) => ({
  model,
  input,
  questions,
});
const ok = (answers: Obj = { closed: answer }, usage: Obj = decisionUsage()) =>
  json({ answers, usage });
const bad = (message: string, code = "invalid_argument") =>
  json({ error: { code, message } }, 400);
const sample = (
  id: string,
  tags: string,
  body: Obj,
  offered: Reply,
  note?: string,
) =>
  single(
    "decision/google/" + id,
    tags,
    route("gemini", String(body.model)),
    same(request(decisionPath, body, { auth: "x-goog-api-key" }), offered),
    note,
  );

function* questions(): Plan {
  for (const model of generations) {
    const latest = model === googleDecision;
    const root = model + "/";
    const query = (questions: Obj, input: unknown = north) =>
      make(input, questions, model);
    const criteria = {
      true_description: "Service stopped.",
      false_description: "Minor delay only.",
    };
    const mixed = {
      closed: { ...question, criteria },
      pier: choice,
      level: score,
      open: {
        type: "noul",
        instructions: [text("Board"), text("ing allowed?")],
        criteria: { true_description: "Yes" },
      },
    };
    const ranked = { ...rating, confidence: latest ? 0.67 : 0.82 };
    const result = {
      level: ranked,
      open: { type: "noul", noul: 0.5, confidence: 0.5 },
      pier: {
        type: "choice",
        choice: "east",
        probabilities: { west: 0.5, east: 0.5 },
        confidence: 0.5,
      },
      closed: {
        type: "noul",
        noul: latest ? 1 : 0.99,
        confidence: latest ? 1 : 0.99,
      },
    };
    for (const [id, input] of Object.entries({
      string: north,
      block: text(north),
      adjacent: [
        text("No"),
        text("rth pier.\n"),
        text("The 7 AM ferry is cancelled."),
      ],
      encoded: [
        text('{"route":"North","debits":[2,2],"active":false}'),
        text("\n"),
        text(north),
      ],
    }))
      // Sources checked 2026-12-18 · dec.gemini.keys dec.gemini.calibration
      // https://aistudio.google.com/api-reference/decisions/create-decision
      // https://aistudio.google.com/docs/decisions-api
      yield sample(
        root + id,
        keys + " " + confidence,
        query(mixed, input),
        ok(result),
        "The API joins adjacent text without separators. The UTF-8 tie-breaker selects east despite west appearing first.",
      );
    const probabilities = latest
      ? [
          [0, 1],
          [0.000005, 0.999995],
          [0.999999, 0.999999],
          [1, 1],
        ]
      : [
          [0.01, 0.99],
          [0.5, 0.5],
          [0.99, 0.99],
        ];
    for (const [noul, score] of probabilities)
      // Sources checked 2026-12-18 · dec.gemini.calibration
      // https://aistudio.google.com/docs/decisions-api
      // https://aistudio.google.com/api-reference/decisions/create-decision
      yield sample(
        root + "probability-" + noul,
        confidence,
        query({
          check: {
            ...question,
            criteria: { false_description: "Minor delay only." },
          },
        }),
        ok({ check: { type: "noul", noul, confidence: score } }),
      );
    yield* questionsSpread(latest, root, query);
    // Sources checked 2026-12-18 · dec.gemini.usage
    // https://aistudio.google.com/api-reference/decisions/create-decision
    yield sample(
      root + "no-usage",
      tokens,
      query({ level: score }),
      json({ answers: { level: ranked } }),
    );
  }
  yield* questionsKeys();
}

function* questionsSpread(
  latest: boolean,
  root: string,
  query: (
    questions: Obj,
    input?: unknown,
  ) => { model: string; input: unknown; questions: Obj },
): Plan {
  const levels = ["0", "1", "2", "3", "4", "5"];
  for (const [name, mass, certainty] of [
    ["near", [0, 0, 0.5, 0.5, 0, 0], 0.84],
    ["far", [0.5, 0, 0, 0, 0, 0.5], 0.05],
  ] as const)
    // Sources checked 2026-12-18 · dec.gemini.calibration
    // https://aistudio.google.com/docs/decisions-api
    // https://aistudio.google.com/api-reference/decisions/create-decision
    yield sample(
      root + "spread-" + name,
      confidence,
      query({ effect: { ...score, criteria: levels } }),
      ok({
        effect: {
          type: "score",
          score: 2.5,
          probabilities: { ...mass },
          legend: { ...levels },
          confidence: latest ? certainty : 0.5,
        },
      }),
      "Synthetic Decision 2 confidences exercise the documented relative ordering. Keep the supplied values.",
    );
  for (const n of [0, 1, 1000, 1001]) {
    const ids = Array.from({ length: n }, (_, i) => "Id_" + i);
    const q = Object.fromEntries(
      ids.map((id, i) => [
        id,
        (n - 1 - i) % 2
          ? question
          : {
              ...question,
              instructions: "Is service delayed at gate " + i + "?",
            },
      ]),
    );
    const answers = Object.fromEntries(
      ids
        .toReversed()
        .map((id, i) => [
          id,
          i % 2 ? answer : { type: "noul", noul: 0.25, confidence: 0.75 },
        ]),
    );
    // Sources checked 2026-12-18 · dec.gemini.keys dec.gemini.limits
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      root + "batch-" + n,
      keys + " " + constraints,
      query(q),
      n && n <= 1000
        ? ok(answers, decisionUsage(n * 13 + 10))
        : bad("Expected 1 to 1000 questions."),
    );
  }
  for (const n of [1, 2, 255, 256]) {
    const labels = Array.from({ length: n }, (_, i) => "Pier " + i);
    const criteria = Object.fromEntries(labels.map((label) => [label, ""]));
    const mass = labels.map((_, i) => (i === n - 1 ? 1 : 0));
    const valid = n >= 2 && n <= 255;
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      root + "choices-" + n,
      constraints,
      query({ location: { ...choice, criteria } }),
      valid
        ? ok({
            location: {
              type: "choice",
              choice: labels[n - 1],
              confidence: 1,
              probabilities: Object.fromEntries(
                labels.map((label, i) => [label, mass[i]]),
              ),
            },
          })
        : bad("Choice option count exceeds bounds."),
    );
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      root + "levels-" + n,
      constraints,
      query({ level: { ...score, criteria: labels } }),
      valid
        ? ok({
            level: {
              type: "score",
              score: n - 1,
              probabilities: { ...mass },
              legend: { ...labels },
              confidence: 1,
            },
          })
        : bad("Score level count exceeds bounds."),
    );
  }
}

function* questionsKeys(): Plan {
  for (const key of ["q", "A_-0".repeat(16), "__proto__"])
    // Sources checked 2026-12-18 · dec.gemini.keys
    // https://aistudio.google.com/api-reference/decisions/create-decision
    yield sample(
      "keys/" + key,
      keys,
      make(north, { [key]: question }),
      ok({ [key]: answer }),
    );
  for (const [id, label] of Object.entries({
    ascii: "a".repeat(128),
    wide: "🚢".repeat(128),
    spaces: "Gate  A",
  }))
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "options/" + id,
      constraints,
      make(north, {
        q: { ...choice, criteria: { [label]: "First", alt: "" } },
      }),
      ok({
        q: {
          type: "choice",
          choice: label,
          confidence: 0.75,
          probabilities: { alt: 0.25, [label]: 0.75 },
        },
      }),
    );
  // Sources checked 2026-12-18 · dec.gemini.calibration
  // https://aistudio.google.com/docs/decisions-api
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield sample(
    "utf8-tie",
    confidence,
    make(north, { q: { ...choice, criteria: { "🚢": "", Ａ: "" } } }),
    ok({
      q: {
        type: "choice",
        choice: "Ａ",
        probabilities: { "🚢": 0.5, Ａ: 0.5 },
        confidence: 0.5,
      },
    }),
    "UTF-8 order puts the full-width letter before the boat. UTF-16 code unit order reverses them.",
  );
  // Sources checked 2026-12-18 · dec.gemini.usage
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield sample(
    "usage",
    tokens,
    make(north),
    ok(
      { closed: answer },
      {
        ...decisionUsage(),
        initial_input_tokens: 100,
        total_output_tokens: 0,
        total_cached_tokens: 0,
        cached_tokens_by_modality: [],
        output_tokens_by_modality: [],
        total_tool_use_tokens: 0,
        tool_use_tokens_by_modality: [],
        total_thought_tokens: 0,
        grounding_tool_count: [
          { type: "google_search", count: 0 },
          { type: "google_maps", count: 0 },
        ],
      },
    ),
  );
}

const url = (name: string) =>
  "https://example.invalid/data/" + name + "?signed=a%2Bb&rev=2";
const remote = (type: string, mime_type: string, uri: string) => ({
  type,
  uri,
  mime_type,
});
const inline = (type: string, mime_type: string, data: string) => ({
  type,
  mime_type,
  data,
});
const uri = (id: string) =>
  "https://generativelanguage.googleapis.com/v1beta/files/" + id;
const picture = inline("image", "image/png", png(1, 512));
const audio = inline("audio", "audio/wav", wave(16000, 1, 32000));
const pdf = inline("document", "application/pdf", pages(4));
const video = inline("video", "video/mp4", movies.h264);
function mediaUsage(part: Obj) {
  const processing = part.processing as
    | {
        page_options?: { content_layers?: string[] };
        content_layers?: string[];
      }
    | undefined;
  const layers = processing?.page_options?.content_layers;
  if (
    part.type === "document" &&
    (part.mime_type === "text/csv" ||
      (layers && !layers.includes("page_image")))
  )
    return decisionUsage(423);
  if (part.type === "document" && part.mime_type === "application/pdf") {
    const pages = layers?.length === 1 ? 1 : part.resolution ? 2 : 4;
    const image =
      pages *
      (part.resolution === "low"
        ? 266
        : part.resolution === "high"
          ? 945
          : 520);
    const text = layers?.length === 1 ? 51 : 51 + pages * 17;
    return decisionUsage(text + image, [
      { modality: "text", tokens: text },
      { modality: "image", tokens: image },
    ]);
  }
  const audio =
    part.type === "audio"
      ? 372
      : part.type === "video" && processing?.content_layers?.includes("audio")
        ? 72
        : 0;
  const text =
    part.type === "document" && (!layers || layers.includes("page_text"))
      ? 123
      : 51;
  const image = 423 - audio - text;
  return decisionUsage(423, [
    { modality: "text", tokens: text },
    ...(image ? [{ modality: "image", tokens: image }] : []),
    ...(audio ? [{ modality: "audio", tokens: audio }] : []),
  ]);
}
const mediaCase = (
  id: string,
  part: Obj,
  note?: string,
  model = googleDecision,
) =>
  sample(
    "media/" + id,
    media + " " + tokens + " " + formats,
    make([text(north), part], { closed: question }, model),
    ok({ closed: answer }, mediaUsage(part)),
    note,
  );
const broader =
  "The shared reference admits this shape. This mock accepts it without asserting support on a live Decision model.";

function* multimodal(): Plan {
  for (const model of generations) {
    for (const part of [picture, pdf, audio, video])
      // Sources checked 2026-12-18 · dec.gemini.media
      // https://aistudio.google.com/api-reference/decisions/create-decision
      yield sample(
        "single/" + model + "-" + part.type,
        media,
        make(part, { closed: question }, model),
        ok({ closed: answer }, mediaUsage(part)),
      );
    for (const resolution of ["low", "medium", "high", "ultra_high"]) {
      // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
      // https://aistudio.google.com/api-reference/decisions/create-decision
      // https://aistudio.google.com/docs/decisions-api
      yield mediaCase(
        "image/" + model + "-" + resolution,
        { ...picture, resolution },
        undefined,
        model,
      );
      if (resolution === "ultra_high") continue;
      // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
      // https://aistudio.google.com/api-reference/decisions/create-decision
      // https://aistudio.google.com/docs/decisions-api
      yield mediaCase(
        "pdf/" + model + "-" + resolution,
        {
          ...pdf,
          resolution,
          processing: {
            type: "static",
            page_options: {
              start_page: 2,
              end_page: 3,
              content_layers: ["page_text", "page_image"],
            },
          },
        },
        undefined,
        model,
      );
      // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
      // https://aistudio.google.com/api-reference/decisions/create-decision
      // https://aistudio.google.com/docs/decisions-api
      yield mediaCase(
        "video/" + model + "-" + resolution,
        {
          ...video,
          resolution,
          name: "North approach",
          processing: {
            type: "static",
            start_offset: "0.5s",
            end_offset: "5.75s",
            fps: 1.5,
            content_layers: ["frames"],
          },
        },
        undefined,
        model,
      );
    }
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "audio/" + model,
      {
        ...audio,
        channels: 1,
        sample_rate: 16000,
        processing: {
          type: "static",
          start_offset: "0.25s",
          end_offset: "1.5s",
        },
      },
      undefined,
      model,
    );
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage
    // https://aistudio.google.com/api-reference/decisions/create-decision
    yield sample(
      "media/all-" + model,
      media + " " + tokens,
      make(
        [
          text("Check "),
          text("the bulletin."),
          pdf,
          picture,
          audio,
          inline("video", "video/mp4", clip),
          text(north),
        ],
        { closed: question },
        model,
      ),
      ok(
        { closed: answer },
        decisionUsage(3520, [
          { modality: "text", tokens: 220 },
          { modality: "image", tokens: 3250 },
          { modality: "audio", tokens: 50 },
        ]),
      ),
    );
  }
  yield* multimodalInline();
}

function* multimodalInline(): Plan {
  for (const [mime, data] of Object.entries({
    png: picture.data,
    jpeg,
    webp,
    gif: still,
  }))
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase("inline/" + mime, inline("image", "image/" + mime, data));
  for (const suffix of ["heic", "heif", "bmp", "tiff"])
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "image-uri/" + suffix,
      remote("image", "image/" + suffix, url("north." + suffix)),
    );
  for (const [mime, data] of Object.entries({
    wav: audio.data,
    mp3,
    mpeg: mp3,
    aac,
    ogg,
    m4a,
    flac,
    webm,
  }))
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase("inline/audio-" + mime, {
      ...inline("audio", "audio/" + mime, data),
      processing: "static",
    });
  const bigEndian = Buffer.from(pcm(16000), "base64")
    .swap16()
    .toString("base64");
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase("inline/l16", {
    ...inline("audio", "audio/l16", bigEndian),
    sample_rate: 16000,
    channels: 1,
  });
  for (const suffix of ["opus", "mulaw", "alaw", "aiff"])
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "audio-uri/" + suffix,
      remote("audio", "audio/" + suffix, uri("sample-" + suffix)),
    );
  for (const suffix of [
    "mp4",
    "mpeg",
    "mpg",
    "mov",
    "avi",
    "webm",
    "wmv",
    "x-flv",
    "3gpp",
  ])
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "video-uri/" + suffix,
      remote("video", "video/" + suffix, url("north." + suffix)),
      suffix === "mpg" ? broader : undefined,
    );
  for (const processing of ["auto", "static", "agentic"])
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "sampling/" + processing,
      { ...remote("video", "video/mp4", uri("approach")), processing },
      broader,
    );
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase("files-photo", remote("image", "image/jpeg", uri("sailing")));
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase(
    "signed-sound",
    remote("audio", "audio/wav", url("station.wav")),
  );
  yield* multimodalSignedPdf();
}

function* multimodalSignedPdf(): Plan {
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase(
    "signed-pdf",
    remote("document", "application/pdf", url("station.pdf")),
  );
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase("youtube", {
    ...remote(
      "video",
      "video/mp4",
      "https://www.youtube.com/watch?v=9hE5-98ZeCg",
    ),
    processing: {
      type: "static",
      start_offset: "1s",
      end_offset: "3s",
      fps: 2,
      content_layers: ["frames", "audio", "transcript"],
    },
  });
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase("pdf-uri", {
    ...remote("document", "application/pdf", uri("tickets")),
    processing: "static",
  });
  for (const layer of ["page_image", "page_text"])
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase("pdf/" + layer, {
      ...pdf,
      processing: {
        type: "static",
        page_options: { start_page: 1, end_page: 1, content_layers: [layer] },
      },
    });
  const office = {
    odp: "vnd.oasis.opendocument.presentation",
    pptx: "vnd.openxmlformats-officedocument.presentationml.presentation",
    ppt: "vnd.ms-powerpoint",
    docx: "vnd.openxmlformats-officedocument.wordprocessingml.document",
    doc: "msword",
    dotx: "vnd.openxmlformats-officedocument.wordprocessingml.template",
    odt: "vnd.oasis.opendocument.text",
    xlsx: "vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    xls: "vnd.ms-excel",
    ods: "vnd.oasis.opendocument.spreadsheet",
  };
  for (const [extension, mime] of Object.entries(office))
    // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield mediaCase(
      "document/" + extension,
      {
        ...remote(
          "document",
          "application/" + mime,
          uri("report-" + extension),
        ),
        ...(["xlsx", "xls", "ods"].includes(extension)
          ? {
              processing: {
                type: "static",
                spreadsheet_options: {
                  visible_cells: "A1:D12",
                  sheet_index: 2,
                  content_layers: ["visual", "data", "formulas"],
                },
              },
            }
          : {}),
      },
      broader,
    );
  const csv = inline("document", "text/csv", b64("pier,status\nnorth,off\n"));
  // Sources checked 2026-12-18 · dec.gemini.media dec.gemini.usage dec.gemini.formats
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield mediaCase("document/csv", csv, broader);
  // Sources checked 2026-12-18 · dec.gemini.formats
  // https://aistudio.google.com/docs/decisions-api
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield sample(
    "guide/pdf-only",
    formats,
    make(csv),
    bad("Only PDF documents are supported."),
    "The Decision guide restricts documents to PDF. This mock enforces that narrower model contract.",
  );
}

function* annotations(): Plan {
  const span = { start_index: 0, end_index: 5 };
  const citation = {
    type: "url_citation",
    title: "Pier",
    url: url("note"),
    image_url: url("map.png"),
  };
  const block = {
    ...text("North"),
    annotations: [
      {
        type: "file_citation",
        ...span,
        document_uri: uri("report"),
        file_name: "Pier.pdf",
        source: "Bulletin",
        custom_metadata: { revision: "2" },
        page_number: 1,
        media_id: "pier",
      },
      {
        type: "place_citation",
        ...span,
        place_id: "places/pier-1",
        name: "North",
        url: url("place"),
        review_snippets: [
          { title: "Review", url: url("review"), review_id: "r-17" },
        ],
      },
      { type: "speech_metadata", ...span, speaker: "operator", style: "plain" },
      { ...citation, ...span },
      {
        type: "word_info",
        ...span,
        text: "North",
        start_offset: "0s",
        end_offset: "0.3s",
        speaker: "operator",
        language_code: "en-US",
      },
    ],
  };
  const blocks = [
    block,
    {
      ...text("北岸"),
      annotations: [{ ...citation, start_index: 0, end_index: 6 }],
    },
    {
      ...picture,
      annotations: [
        { type: "image_metadata", reference_type: "base_image" },
        citation,
      ],
    },
    {
      ...picture,
      data: png("binary", 512),
      annotations: [{ type: "image_metadata", reference_type: "mask" }],
    },
  ];
  // Sources checked 2026-12-18 · dec.gemini.annotations
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield sample(
    "annotations/input",
    extra,
    make(blocks),
    ok(
      { closed: answer },
      decisionUsage(609, [
        { modality: "text", tokens: 93 },
        { modality: "image", tokens: 516 },
      ]),
    ),
    broader,
  );
  // Sources checked 2026-12-18 · dec.gemini.annotations
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield sample(
    "annotations/prompt",
    extra,
    make(north, {
      closed: { ...question, instructions: [block, text(" closed?")] },
    }),
    ok(),
    broader,
  );
}

function* limits(): Plan {
  for (const [id, key] of Object.entries({
    dot: "a.b",
    unicode: "北岸",
    spaces: "a b",
    long: "q".repeat(65),
    empty: "",
  }))
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "invalid/question-" + id,
      constraints,
      make(north, { [key]: question }),
      bad("Invalid question key."),
    );
  for (const [id, key] of Object.entries({
    empty: "",
    tab: "two\twords",
    control: "a\u0001b",
    leading: " x",
    trailing: "x ",
    nbsp: "x\u00a0y",
    over: "a".repeat(129),
    bytes: "🚢".repeat(129),
  }))
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "invalid/choice-" + id,
      constraints,
      make(north, { q: { ...choice, criteria: { [key]: "", alt: "" } } }),
      bad("Invalid choice option key."),
    );
  yield* limitsQuestionField();
  for (const depth of [100, 101]) {
    let deep: unknown = false;
    for (let i = 0; i < depth - 4; i++) deep = { a: deep };
    // Sources checked 2026-12-18 · dec.gemini.restrictions
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "depth-" + depth,
      unsupported,
      make({
        ...text(north),
        annotations: [{ type: "file_citation", custom_metadata: deep }],
      }),
      depth === 100 ? ok() : bad("Maximum JSON nesting depth is 100."),
      "The mock counts the outer object as depth one.",
    );
  }
  // Sources checked 2026-12-18 · dec.gemini.limits
  // https://aistudio.google.com/docs/decisions-api
  yield sample(
    "context",
    constraints,
    make("123 ".repeat(270000)),
    bad("Input exceeds 262144 tokens."),
  );
  for (const code of [
    "safety",
    "prohibited_content",
    "blocklist",
    "image_safety",
    "content_blocked",
    "other",
  ]) {
    const body = make(code === "image_safety" ? picture : north);
    if (code !== "other")
      // Sources checked 2026-12-18 · dec.gemini.restrictions
      // https://aistudio.google.com/docs/decisions-api
      yield sample(
        "blocked/http-" + code,
        unsupported,
        body,
        bad("Request blocked.", code),
      );
    if (code !== "content_blocked")
      // Sources checked 2026-12-18 · dec.gemini.restrictions
      // https://aistudio.google.com/docs/decisions-api
      yield sample(
        "blocked/feedback-" + code,
        unsupported,
        body,
        json({
          answers: {},
          prompt_feedback: {
            block_reason: code,
            block_reason_message: "Request blocked.",
          },
        }),
      );
  }
}

function* limitsQuestionField(): Plan {
  for (const [id, q] of Object.entries({
    missingNoul: { type: "noul" },
    missingChoice: { type: "choice", criteria: choice.criteria },
    missingScore: { type: "score", criteria: score.criteria },
    emptyNoul: { ...question, instructions: [] },
    emptyChoice: { ...choice, instructions: [] },
    emptyScore: { ...score, instructions: [] },
    choiceValue: { ...choice, criteria: { west: null, east: "" } },
    scoreValue: { ...score, criteria: ["ok", null] },
    scoreStructure: { ...score, criteria: ["ok", { description: "bad" }] },
    descriptions: { ...question, criteria: { true_description: true } },
    image: { ...question, instructions: [text("See"), picture] },
    doc: { ...question, instructions: pdf },
    audio: { ...question, instructions: audio },
    video: { ...question, instructions: video },
    object: { ...question, instructions: { task: "Evaluate" } },
    criterion: { ...score, criteria: ["", "OK"] },
    missing: { type: "choice", instructions: "Choose." },
    type: { type: "predicate", instructions: "Open?" },
  }))
    // Sources checked 2026-12-18 · dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "invalid/question-field-" + id,
      constraints,
      make(north, { q }),
      bad("Invalid question field."),
    );
  for (const [id, input] of Object.entries({
    empty: "",
    blocks: [],
    json: { tickets: [1, 2] },
    history: [{ role: "user", content: north }],
    tool: { type: "function_call", name: "lookup", arguments: {} },
    thought: { type: "thought", text: "Consider." },
    output: { type: "function_result", call_id: "c", result: "OK" },
    gs: remote("image", "image/png", "gs://fixture/north.png"),
    mime: { ...picture, mime_type: "application/octet-stream" },
    bytes: { ...picture, mime_type: "image/jpeg" },
    mismatch: { ...audio, mime_type: "image/png" },
    missingMime: { type: "image", data: picture.data },
    base64: { ...picture, data: "bad-base64!" },
    http: remote("image", "image/png", "http://example.invalid/photo.png"),
    offsetEnd: { ...audio, processing: { type: "static", end_offset: "0s" } },
    videoEnd: {
      ...video,
      processing: { type: "static", start_offset: "3s", end_offset: "2s" },
    },
    pageZero: {
      ...pdf,
      processing: { type: "static", page_options: { start_page: 0 } },
    },
    both: { ...picture, uri: url("other.png") },
    source: { type: "image", mime_type: "image/png" },
    ultraPDF: { ...pdf, resolution: "ultra_high" },
    ultraVideo: { ...video, resolution: "ultra_high" },
    audioResolution: { ...audio, resolution: "low" },
    offset: {
      ...audio,
      processing: { type: "static", start_offset: "1s", end_offset: "1s" },
    },
    start: {
      ...video,
      processing: { type: "static", start_offset: "-1s", end_offset: "2s" },
    },
    pages: {
      ...pdf,
      processing: {
        type: "static",
        page_options: { start_page: 3, end_page: 1 },
      },
    },
  }))
    // Sources checked 2026-12-18 · dec.gemini.restrictions dec.gemini.limits
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "invalid/input-" + id,
      unsupported + " " + constraints,
      make(input),
      bad("Invalid Decision input " + id + "."),
    );
  for (const [id, body] of Object.entries({
    model: { model: "gemini-2.5-flash" },
    cache: { cached_content: "cachedContents/demo" },
    priority: { service_tier: "priority" },
    flex: { service_tier: "flex" },
    stream: { stream: true },
  }))
    // Sources checked 2026-12-18 · dec.gemini.restrictions
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "unsupported/" + id,
      unsupported,
      { ...make(north), ...body },
      bad("Unsupported request option " + id + "."),
    );
}

export function* googleDecisions(): Plan {
  yield* questions();
  yield* multimodal();
  yield* annotations();
  yield* limits();
  const sizes = "dec.gemini.sizes";
  for (const delta of [0, 1]) {
    const note =
      "Use decimal MB of decoded inline data in this profile. The guide does not define a binary unit.";
    const doc = inline(
      "document",
      "application/pdf",
      paddedPDF(50000000 + delta),
    );
    // Sources checked 2026-12-18 · dec.gemini.sizes
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "bounds/pdf-" + delta,
      sizes,
      make(doc),
      delta
        ? bad("Inline PDF over 50 MB.")
        : ok({ closed: answer }, mediaUsage(doc)),
      note,
    );
    const picture = inline("image", "image/png", paddedPNG(10000000));
    const group = [
      ...Array(9).fill(picture),
      inline("image", "image/png", paddedPNG(10000000 + delta, 2)),
    ];
    // Sources checked 2026-12-18 · dec.gemini.sizes
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "bounds/inline-" + delta,
      sizes,
      make(group),
      delta
        ? bad("Inline data over 100 MB.")
        : ok(
            { closed: answer },
            decisionUsage(2650, [
              { modality: "text", tokens: 70 },
              { modality: "image", tokens: 2580 },
            ]),
          ),
      note,
    );
    const external = remote(
      "image",
      "image/png",
      url("asset-" + (15000000 + delta) + ".png"),
    );
    // Sources checked 2026-12-18 · dec.gemini.sizes
    // https://aistudio.google.com/docs/decisions-api
    yield sample(
      "bounds/https-" + delta,
      sizes,
      make(external),
      delta
        ? bad("Remote media over 15 MB.")
        : ok({ closed: answer }, mediaUsage(external)),
      "The provider simulates the declared remote file length. The fixture never downloads this URI.",
    );
  }
}
