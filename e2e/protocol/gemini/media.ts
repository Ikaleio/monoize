import { live, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  b64,
  clip,
  inline,
  jpeg,
  mp3,
  pages,
  png,
  still,
  wave,
  webp,
} from "../fixtures/media";
import {
  assistant,
  body,
  carbon,
  config,
  count,
  custom,
  flash,
  follow,
  hydrogen,
  invalid,
  lite,
  neon,
  signed,
  simple,
  six,
  text,
} from "./common";

const tag = "gem.media";
const doc = "gem.document";
const processing = "gem.media.agentic";
export const remote = (mimeType: string, name: string) => ({
  fileData: {
    mimeType,
    fileUri: "https://generativelanguage.googleapis.com/v1beta/files/" + name,
  },
});
const pdf = inline("application/pdf", pages(4));
export const video = remote("video/mp4", "clip012");
export const spreadsheet = remote(
  "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  "book23",
);
export const board = inline("image/png", png(2, 512));
export const res = (level: string) => ({
  mediaResolution: { level: "MEDIA_RESOLUTION_" + level },
});
export const layers = {
  videoMetadata: {
    startOffset: "2.125s",
    endOffset: "9.750s",
    fps: 2.5,
    contentLayers: ["FRAMES", "AUDIO", "TRANSCRIPT"],
  },
};
export const sheet = {
  ...spreadsheet,
  spreadsheetMetadata: {
    sheetIndex: 2,
    visibleCells: "B4:D8",
    contentLayers: ["DATA", "FORMULAS", "VISUAL"],
  },
};
export const document = {
  ...pdf,
  documentMetadata: {
    startPage: 2,
    endPage: 3,
    contentLayers: ["PAGE_IMAGE", "PAGE_TEXT"],
  },
};

function* references(): Plan {
  const remoteURL = {
    fileData: {
      fileUri: "https://example.invalid/document.pdf?t=a%2Fb&x=1",
      mimeType: "application/pdf",
    },
  };
  const external = {
    fileData: {
      fileUri: "gs://example-fixture/board.png",
      mimeType: "image/png",
    },
  };
  const youtube = {
    fileData: { fileUri: "https://www.youtube.com/watch?v=fixture0001" },
  };
  const sources: Record<string, Obj> = {
    jpeg: inline("image/jpeg", jpeg),
    webp: inline("image/webp", webp),
    png: board,
    wav: inline("audio/wav", wave()),
    mp3: inline("audio/mpeg", mp3),
    video: inline("video/mp4", clip),
    heic: remote("image/heic", "ph31"),
    heif: remote("image/heif", "ph32"),
    uploaded: remote("application/pdf", "sampledoc"),
    remoteURL,
    registered: remote("image/png", "registered-gcs42"),
    youtube,
  };
  for (const [name, source] of Object.entries(sources))
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "media/" + name,
      tag,
      body({}, hydrogen, [
        text("Inspect this."),
        source,
        text("What is visible?"),
      ]),
    );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* simple(
    "media/raw-storage",
    tag,
    body({}, hydrogen, [external, text("Describe.")]),
    {},
    "Compatibility origin only. Registration normally produces a Files URI.",
  );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* simple(
    "media/display-names",
    tag,
    body({}, hydrogen, [
      {
        inlineData: { ...board.inlineData, displayName: "北岸.png" },
        ...res("LOW"),
      },
      {
        fileData: { ...video.fileData, displayName: "ferry.mp4" },
        ...res("MEDIUM"),
      },
      {
        ...remote("audio/wav", "voice29"),
        audioMetadata: { startOffset: "0.500s", endOffset: "4.000000001s" },
      },
      text("Compare."),
      {
        ...inline("audio/wav", wave()),
        audioMetadata: { startOffset: "0s", endOffset: "0.100s" },
      },
    ]),
  );
  yield* referencesMediaGlobal();
}

function* referencesMediaGlobal(): Plan {
  for (const level of ["LOW", "MEDIUM", "HIGH"]) {
    const generationConfig = { mediaResolution: "MEDIA_RESOLUTION_" + level };
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "media/global-" + level,
      tag,
      body({ generationConfig }, hydrogen, [
        board,
        remote("image/jpeg", "photo1"),
        pdf,
        text("Compare all three."),
      ]),
    );
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "media/override-" + level,
      tag,
      body({ generationConfig }, hydrogen, [
        { ...board, ...res("ULTRA_HIGH") },
        { ...board, ...res("LOW") },
        text("Compare text."),
        board,
      ]),
    );
  }
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* invalid(
    "media/global-ultra",
    tag,
    config({ mediaResolution: "MEDIA_RESOLUTION_ULTRA_HIGH" }),
    "Set ultra-high resolution only on a media part.",
  );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* invalid(
    "media/competing-source",
    tag,
    body({}, hydrogen, [
      { ...board, ...remote("image/png", "asset") },
      text("Check one."),
    ]),
    "Choose one representation for a part.",
  );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* simple(
    "media/nonvideo-mode",
    tag,
    body({}, hydrogen, [
      { ...board, mediaProcessing: "AUTO" },
      text("Describe the still picture."),
    ]),
    {},
    "Non-video input ignores mediaProcessing. The field remains on the wire.",
  );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* simple(
    "media/animated",
    tag,
    body({}, hydrogen, [inline("image/gif", still), text("One still frame.")]),
    {},
    "GIF input compatibility probe.",
  );
}

function* documents(): Plan {
  for (const [name, documentMetadata] of Object.entries({
    defaults: {},
    last: { startPage: 3 },
    first: { endPage: 2 },
    clamp: { startPage: 2, endPage: 9 },
    empty: { startPage: 5 },
    firstOnly: { startPage: 1, endPage: 1 },
    image: { contentLayers: ["PAGE_IMAGE"] },
    text: { contentLayers: ["PAGE_TEXT"] },
    both: document.documentMetadata,
    defaultLayers: { contentLayers: [] },
  }))
    // Sources checked 2026-12-18 · gem.document
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/docs/document-processing?generate-content=true
    yield* simple(
      "documents/pages-" + name,
      doc,
      body({}, hydrogen, [
        { ...pdf, documentMetadata, ...res("HIGH") },
        text("Find the page number."),
      ]),
    );
  for (const [tag, mime] of Object.entries({
    doc: "application/msword",
    ppt: "application/vnd.ms-powerpoint",
    dotx: "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    word: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    slides:
      "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    odt: "application/vnd.oasis.opendocument.text",
    odp: "application/vnd.oasis.opendocument.presentation",
  }))
    // Sources checked 2026-12-18 · gem.document
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/docs/document-processing?generate-content=true
    yield* simple(
      "documents/" + tag,
      doc,
      body({}, neon, [
        {
          ...remote(mime, "document21"),
          documentMetadata: { startPage: 1, contentLayers: ["PAGE_TEXT"] },
        },
        text("Read the title."),
      ]),
    );
  for (const [name, spreadsheetMetadata] of Object.entries({
    defaults: {},
    entire: { sheetIndex: 1 },
    region: { visibleCells: "A1:G40" },
    value: { visibleCells: "B5", contentLayers: ["DATA"] },
    formula: { sheetIndex: 1, contentLayers: ["FORMULAS"] },
    image: { contentLayers: ["VISUAL"] },
    all: sheet.spreadsheetMetadata,
    defaultLayers: { contentLayers: [] },
  })) {
    // Sources checked 2026-12-18 · gem.document
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/docs/document-processing?generate-content=true
    yield* simple(
      "documents/sheet-" + name,
      doc,
      body({}, flash, [
        { ...spreadsheet, spreadsheetMetadata },
        text("Which route is first?"),
      ]),
    );
  }
  for (const model of [hydrogen, flash, "gemini-2.5-flash-lite"])
    for (const [label, data] of Object.entries({
      xlsx: spreadsheet,
      xls: remote("application/vnd.ms-excel", "legacy7"),
    }))
      // Sources checked 2026-12-18 · gem.document
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      // https://aistudio.google.com/docs/document-processing?generate-content=true
      yield* simple(
        "documents/default-" + label + "-" + model,
        doc,
        body({}, model, [data, text("Review this workbook.")]),
      );
  // Sources checked 2026-12-18 · gem.document
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  // https://aistudio.google.com/docs/document-processing?generate-content=true
  yield* simple(
    "documents/ods",
    doc,
    body({}, carbon, [
      {
        ...remote("application/vnd.oasis.opendocument.spreadsheet", "ods1"),
        spreadsheetMetadata: { visibleCells: "B2:D9" },
      },
      text("Read the value."),
    ]),
  );
  for (const [name, source] of Object.entries({
    zero: { ...pdf, documentMetadata: { startPage: 0 } },
    reversed: { ...pdf, documentMetadata: { startPage: 3, endPage: 2 } },
    sheetZero: { ...spreadsheet, spreadsheetMetadata: { sheetIndex: 0 } },
    tooMany: { ...spreadsheet, spreadsheetMetadata: { sheetIndex: 3 } },
    invalidRange: {
      ...spreadsheet,
      spreadsheetMetadata: { visibleCells: "B2:" },
    },
  }))
    // Sources checked 2026-12-18 · gem.document
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/docs/document-processing?generate-content=true
    yield* invalid(
      "documents/invalid-" + name,
      doc,
      body({}, hydrogen, [source, text("Find time.")]),
      "Invalid page or sheet selection. The synthetic workbook has two sheets.",
    );
}

export const navigation = [
  {
    thoughtSignature: b64("timeline-probe-request"),
    toolCall: { toolType: "MEDIA_PROCESSING" },
  },
  {
    thoughtSignature: b64("timeline-probe-result"),
    toolResponse: { toolType: "MEDIA_PROCESSING" },
  },
];
function* videoInputs(): Plan {
  const fpsValues = [0.125, 1, 5.5, 24];
  for (const fps of fpsValues)
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "video/fps-" + fps,
      tag,
      body({}, hydrogen, [
        {
          ...video,
          mediaProcessing: "STATIC",
          videoMetadata: { ...layers.videoMetadata, fps },
        },
        text("Read a frame."),
      ]),
    );
  for (const fps of [0, -1, 24.25])
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* invalid(
      "video/invalid-" + fps,
      tag,
      body({}, hydrogen, [
        { ...video, videoMetadata: { fps } },
        text("Inspect."),
      ]),
      "Frame rate must be in (0,24].",
    );
  for (const [kind, layers] of Object.entries({
    frames: ["FRAMES"],
    audio: ["AUDIO"],
    speech: ["TRANSCRIPT"],
    both: ["TRANSCRIPT", "FRAMES"],
    none: [],
    all: ["FRAMES", "AUDIO", "TRANSCRIPT"],
  }))
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "video/layers-" + kind,
      tag,
      body({}, hydrogen, [
        { ...video, videoMetadata: { contentLayers: layers } },
        text("Report the time."),
      ]),
    );
  for (const model of [carbon, neon, hydrogen, flash, six, lite]) {
    const source = { ...video, mediaProcessing: "AGENTIC", ...res("LOW") };
    for (const includeThoughts of [false, true]) {
      const thought = text("Check the next segment.", { thought: true });
      const caption = [text("North"), text(" at 09:35.", signed)];
      const next = navigation.map((p, n) => ({
        ...p,
        thoughtSignature: b64("second-navigation-" + n),
      }));
      const trajectory = includeThoughts
        ? [...navigation, thought, ...next]
        : navigation;
      const query = body(
        {
          generationConfig: {
            thinkingConfig: { includeThoughts, thinkingLevel: "HIGH" },
          },
        },
        model,
        [source, text("What time appears on the frame?")],
      );
      // Sources checked 2026-12-18 · gem.media.agentic
      // https://aistudio.google.com/docs/video-understanding?generate-content=true
      yield* custom(
        "video/navigation-" + model + "-" + includeThoughts,
        processing,
        query,
        [...trajectory, ...caption],
        [...trajectory.map((v) => [v]), [caption[0]], [caption[1]]],
        live("North", "09:35"),
        { usage: count(1381, 7, 235, 512) },
      );
      // Sources checked 2026-12-18 · gem.media.agentic
      // https://aistudio.google.com/docs/video-understanding?generate-content=true
      yield* simple(
        "video/replay-" + model + "-" + includeThoughts,
        processing,
        {
          ...query,
          contents: [
            ...query.contents,
            assistant(...trajectory, ...caption),
            follow,
          ],
        },
      );
    }
  }
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* simple(
    "video/both-modes",
    tag,
    body({}, hydrogen, [
      { ...video, mediaProcessing: "STATIC", ...layers },
      { ...remote("video/mp4", "clip13"), mediaProcessing: "AUTO" },
      text("Compare."),
      {
        ...remote("video/mp4", "clip14"),
        mediaProcessing: "AGENTIC",
        ...res("HIGH"),
      },
    ]),
  );
}

function* clipping(): Plan {
  const wav = inline("audio/wav", wave());
  for (const [name, metadata] of Object.entries({
    defaultStart: { endOffset: "0.050s" },
    defaultEnd: { startOffset: "0.050s" },
    clamp: { startOffset: "0.020s", endOffset: "999s" },
  })) {
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "media/audio-" + name,
      tag,
      body({}, hydrogen, [
        { ...wav, audioMetadata: metadata },
        text("Listen."),
      ]),
    );
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* simple(
      "media/video-" + name,
      tag,
      body({}, hydrogen, [
        { ...video, mediaProcessing: "STATIC", videoMetadata: metadata },
        text("Inspect."),
      ]),
    );
  }
  for (const [name, audioMetadata] of Object.entries({
    reversed: { startOffset: "0.060s", endOffset: "0.030s" },
    equal: { startOffset: "0.020s", endOffset: "0.020s" },
    late: { startOffset: "0.101s" },
  }))
    // Sources checked 2026-12-18 · gem.media
    // https://aistudio.google.com/docs/media-resolution?generate-content=true
    // https://aistudio.google.com/docs/file-input-methods?generate-content=true
    yield* invalid(
      "media/audio-invalid-" + name,
      tag,
      body({}, hydrogen, [{ ...wav, audioMetadata }, text("Listen.")]),
      "Audio interval invalid for the 100 ms audio.",
    );
  // Sources checked 2026-12-18 · gem.media
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* invalid(
    "media/video-past-end",
    tag,
    body({}, hydrogen, [
      {
        ...video,
        mediaProcessing: "STATIC",
        videoMetadata: { startOffset: "90s" },
      },
      text("Look."),
    ]),
    "The synthetic file is 20 seconds long.",
  );
}

export function* mediaCases(): Plan {
  yield* clipping();
  yield* references();
  yield* documents();
  yield* videoInputs();
}
