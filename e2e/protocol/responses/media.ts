import { both, live, request, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  nativeGeneration,
  responsesTarget,
  same,
  single,
  variants,
} from "../examples";
import { encrypted } from "./reasoning";
import { openaiError } from "../fixtures/errors";
import { rejected } from "../fixtures/failure";
import {
  b64,
  gif2,
  jpeg,
  m4a,
  mp3,
  ogg,
  pcm,
  pdfURI,
  png,
  pngURI,
  still,
  uri,
  wave,
  webm,
  webp,
} from "../fixtures/media";
import {
  astra,
  basicResponses,
  item,
  outputMessage,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  exampleParts,
  input,
  invalid,
  lookup,
  model62,
  result,
  sample,
  simple,
  text,
  timed,
  timeTool,
  user,
  withoutConversation,
} from "./common";

export const picture = {
  type: "input_image",
  image_url: pngURI(png(3, 256)),
  detail: "high",
};
export const recording = {
  type: "input_audio",
  audio_url: uri("audio/mpeg", mp3),
};
export const toolMedia = [
  text("The attached sample."),
  picture,
  { type: "input_file", file_id: "file-purpose" },
  recording,
];

function* images(): Plan {
  const assets: Record<string, Obj> = {
    png: picture,
    jpeg: { image_url: uri("image/jpeg", jpeg) },
    gif: { image_url: uri("image/gif", still) },
    webp: { image_url: uri("image/webp", webp) },
    remote: { image_url: "https://example.invalid/board.png?a=1&b=2" },
    uploaded: { file_id: "file-map", image_url: null },
  };
  for (const [tag, image] of Object.entries(assets)) {
    for (const detail of ["low", "auto", "high", "original"]) {
      // Sources checked 2026-12-18 · resp.media resp.include
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* simple(
        "image/" + tag + "-" + detail,
        "resp.media resp.include",
        input(
          [
            user([
              text("Read the sample."),
              { type: "input_image", ...image, detail },
              text("Give the time."),
            ]),
          ],
          { include: ["message.input_image.image_url"] },
        ),
      );
    }
  }
  // Sources checked 2026-12-18 · resp.media
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "image/default-detail",
    "resp.media",
    input([
      user([
        { type: "input_image", image_url: picture.image_url },
        text("Use default detail."),
      ]),
    ]),
  );
  // Sources checked 2026-12-18 · resp.media
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "image/animated-gif",
    "resp.media",
    input([
      user([
        {
          type: "input_image",
          image_url: uri("image/gif", gif2),
          detail: "auto",
        },
      ]),
    ]),
    "input[0].content[0]",
    "This input requires a non-animated image.",
  );
  const files = {
    pdf: { filename: "船班.pdf", file_data: pdfURI },
    file: { file_id: "file-ab123" },
    remote: { file_url: "https://example.invalid/routes/today.pdf" },
  };
  for (const [tag, file] of Object.entries(files)) {
    for (const detail of ["low", "auto", "high"]) {
      // Sources checked 2026-12-18 · resp.media
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* simple(
        "file/" + tag + "-" + detail,
        "resp.media",
        input([
          user([
            { type: "input_file", ...file, detail },
            text("Read the schedule."),
            picture,
          ]),
        ]),
      );
    }
  }
  for (const [kind, filename, mime, payload] of [
    ["csv", "board.csv", "text/csv", "route,time\nnorth,09:35\n"],
    ["source", "board.py", "text/x-python", 'time = "09:35"\n'],
    ["text", "board.txt", "text/plain", "North 09:35\r\n"],
  ])
    // Sources checked 2026-12-18 · resp.media
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "file/" + kind,
      "resp.media",
      input([
        user([
          text("Find the date."),
          { type: "input_file", filename, file_data: uri(mime, b64(payload)) },
        ]),
      ]),
    );
  yield* imagesCompression();
}

function* imagesCompression(): Plan {
  const screenshots = [
    picture,
    { ...picture, detail: "original", image_url: pngURI(png(1, 320)) },
  ];
  const history = [user(), lookup("frames"), result("frames", screenshots)];
  for (const context_compression of ["enabled", "disabled", "auto"]) {
    const image = { context_compression };
    const body = input(history, { image, tools: [timeTool], store: false });
    // Sources checked 2026-12-18 · resp.media
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple("compression/" + context_compression, "resp.media", body, {
      common: {
        image:
          context_compression === "auto"
            ? { context_compression: "disabled" }
            : image,
      },
    });
  }
  // Sources checked 2026-12-18 · resp.media
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "compression/unavailable",
    "resp.media",
    input(
      [user([picture])],
      { image: { context_compression: "enabled" } },
      basicResponses,
    ),
    "image.context_compression",
    "This model does not support image context compression.",
  );
  for (const context_compression of ["enabled", "disabled"]) {
    const image = { context_compression };
    const prior = respond(
      input(history, {
        tools: [timeTool],
        image: { context_compression: "auto" },
        store: false,
      }),
      exampleParts,
      { id: "resp_ws_media", common: { image } },
      "msg_ws_media",
    );
    const replay = respond(
      input(
        [
          ...history,
          outputMessage(exampleParts, "msg_ws_media").full,
          user("Summarize these results."),
        ],
        {
          tools: [timeTool],
          image,
          store: false,
        },
      ),
      ["First pier", " and second pier"],
      { created: 1_798_000_125, completed: 1_798_000_129, common: { image } },
    );
    // Sources checked 2026-12-18 · resp.media resp.compression.replay
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://developers.openai.com/api/docs/guides/prompt-caching
    yield* variants(
      "responses/compression/replay-" + context_compression,
      "resp.media resp.compression.replay",
      both,
      responsesTarget(astra, "ws"),
      (mode) => [
        nativeGeneration("ws", responsesAPI, prior),
        nativeGeneration(mode, responsesAPI, replay),
      ],
      "An HTTP summary replays tool images from a WebSocket turn with the resolved compression setting.",
    );
    // Sources checked 2026-12-18 · resp.compression.replay
    // https://developers.openai.com/api/docs/guides/prompt-caching
    yield* variants(
      "responses/compression/socket-" + context_compression,
      "resp.compression.replay",
      ["ws"] as const,
      responsesTarget(astra, "ws"),
      (mode) => [
        nativeGeneration(mode, responsesAPI, prior),
        nativeGeneration(mode, responsesAPI, replay),
      ],
    );
  }
}

function* audio(): Plan {
  const reference = { type: "input_audio", file_id: "file-interview" };
  const samples: Record<string, Obj> = { reference, automatic: recording };
  for (const [kind, encoded] of Object.entries({
    wav: wave(),
    mpeg: mp3,
    mp4: m4a,
    ogg,
    webm,
  })) {
    const type = "audio/" + kind;
    const format = { type };
    samples[kind] = {
      type: "input_audio",
      audio_url: uri(type, encoded),
      format,
    };
    samples["file-" + kind] = {
      ...reference,
      file_id: "file-recording-" + kind,
      format,
    };
  }
  for (const sample_rate of [8000, 16000, 24000, 44100, 48000]) {
    const format = { type: "audio/pcm", sample_rate };
    samples["pcm-" + sample_rate] = {
      type: "input_audio",
      format,
      audio_url: uri(format.type, pcm(sample_rate)),
    };
    samples["pcm-file-" + sample_rate] = {
      ...reference,
      file_id: "file-pcm" + sample_rate,
      format,
    };
  }
  for (const [kind, sample] of Object.entries(samples)) {
    // Sources checked 2026-12-18 · resp.audio
    // https://developers.openai.com/api/docs/guides/audio-understanding
    yield* simple(
      "audio/" + kind,
      "resp.audio",
      input([user([sample, text("Describe the recording.")])]),
    );
    // Sources checked 2026-12-18 · resp.audio
    // https://developers.openai.com/api/docs/guides/audio-understanding
    yield* simple(
      "audio/tool-" + kind,
      "resp.audio",
      input(
        [
          user(),
          lookup("recording"),
          result("recording", [text("Sample follows."), sample, picture]),
        ],
        {
          tools: [timeTool],
          store: false,
        },
      ),
    );
  }
  yield* audioCtcSound(reference);
  for (const [tag, detail, extra] of [
    ["duration", "Recording exceeds 20 minutes.", {}],
    ["upload", "File exceeds 100 MiB.", {}],
    [
      "aggregate",
      "Decoded audio exceeds 64 MiB with prior recordings.",
      { previous_response_id: "resp_first_recording" },
    ],
  ] as const) {
    // Sources checked 2026-12-18 · resp.audio
    // https://developers.openai.com/api/docs/guides/audio-understanding
    yield* rejected(
      "responses/audio/limit-" + tag,
      "resp.audio",
      responsesAPI,
      input([user([{ ...reference, file_id: "file-" + tag }])], extra),
      { code: "audio_too_large", message: detail, param: "input" },
      {
        note: "Only the provider knows the properties of this synthetic file ID or stored recording.",
      },
    );
  }
}

function* audioCtcSound(reference: { type: string; file_id: string }): Plan {
  const tool = { type: "custom", name: "get_recording" };
  const call = {
    type: "custom_tool_call",
    id: "ctc_sound",
    call_id: "ct_sound",
    name: tool.name,
    input: "north",
  };
  const back = {
    type: "custom_tool_call_output",
    call_id: call.call_id,
    output: [...toolMedia, reference],
  };
  // Sources checked 2026-12-18 · resp.audio
  // https://developers.openai.com/api/docs/guides/audio-understanding
  yield* simple(
    "audio/custom",
    "resp.audio",
    input([user(), call, back], { tools: [tool] }),
  );
  const mistakes: Record<string, Obj> = {
    both: { ...reference, ...recording },
    missing: { type: "input_audio" },
    remote: {
      type: "input_audio",
      audio_url: "https://example.invalid/audio.wav",
    },
    wrong: { ...recording, format: { type: "audio/wav" } },
    sampleRate: {
      ...recording,
      format: { type: "audio/mpeg", sample_rate: 16000 },
    },
    undeclared: { type: "input_audio", audio_url: uri("audio/pcm", pcm()) },
    missingRate: {
      type: "input_audio",
      audio_url: uri("audio/pcm", pcm()),
      format: { type: "audio/pcm" },
    },
  };
  for (const sample_rate of [7999, 16000.5, 48001]) {
    mistakes["rate-" + sample_rate] = {
      type: "input_audio",
      audio_url: uri("audio/pcm", pcm()),
      format: { type: "audio/pcm", sample_rate },
    };
  }
  for (const [name, audio] of Object.entries(mistakes)) {
    // Sources checked 2026-12-18 · resp.audio
    // https://developers.openai.com/api/docs/guides/audio-understanding
    yield* invalid(
      "audio/invalid-" + name,
      "resp.audio",
      input([user([audio])]),
      "input[0].content[0]",
      "Invalid audio source or format.",
    );
    // Sources checked 2026-12-18 · resp.audio
    // https://developers.openai.com/api/docs/guides/audio-understanding
    yield* invalid(
      "audio/bad-result-" + name,
      "resp.audio",
      input([user(), call, { ...back, output: [audio] }], { tools: [tool] }),
      "input[2].output[0]",
      "Invalid audio source or format.",
    );
  }
  // Sources checked 2026-12-18 · resp.audio
  // https://developers.openai.com/api/docs/guides/audio-understanding
  yield* invalid(
    "audio/earlier-model",
    "resp.audio",
    input([user([recording])], {}, model62),
    "input[0].content[0]",
    "Audio input requires GPT-6.3 Astra.",
  );
  // Sources checked 2026-12-18 · resp.audio
  // https://developers.openai.com/api/docs/guides/audio-understanding
  yield* invalid(
    "audio/earlier-tool",
    "resp.audio",
    input(
      [user(), lookup("old-recording"), result("old-recording", [recording])],
      { tools: [timeTool] },
      model62,
    ),
    "input[2].output[0]",
    "This model does not handle tool audio.",
  );
}

export function videoSource(execution: "client" | "server") {
  const source =
    execution === "client"
      ? { video_id: "local_board" }
      : { file_id: "file-aviary" };
  const reference = { type: "input_video_reference", execution, ...source };
  const tools = [{ type: "video_read", execution }];
  const history = [user([reference, text("What changes after one second?")])];
  const meta = {
    type: "video_metadata_call",
    execution,
    id: "vmc_board",
    call_id: "call_meta",
    ...source,
  };
  const details = {
    width: 1920,
    height: 1080,
    duration_seconds: 12.25,
    source_fps: 29.97,
    has_audio: true,
  };
  const metaResult = {
    type: "video_metadata_call_output",
    execution,
    call_id: meta.call_id,
    ...(execution === "server" ? { id: "vmco_board" } : {}),
    output: details,
  };
  const options = {
    fps: 2,
    size: { width: 256, height: 144 },
    crop: { width: 1280, height: 720, x: 70, y: 36 },
  };
  const call = {
    type: "video_read_call",
    status: "completed",
    execution,
    id: "vrc_board",
    call_id: "call_board",
    ...source,
    start_seconds: 1,
    end_seconds: 3,
    modalities: ["frames", "audio"],
    frames: options,
    compression: 0.05,
  };
  const frames = [1, 1.5, 2, 2.5].map((timestamp_seconds, i) => ({
    timestamp_seconds,
    ...(execution === "client" ? { image_url: pngURI(png(i, 256, 144)) } : {}),
  }));
  const audio = {
    start_seconds: 1,
    ...(execution === "client"
      ? { audio_url: uri("audio/wav", wave(16000, 1, 32000)) }
      : {}),
  };
  const output = {
    type: "video_read_call_output",
    execution,
    call_id: call.call_id,
    status: "completed",
    ...(execution === "server" ? { id: "vrco_board" } : {}),
    output: { audio, frames },
  };
  const optionsForCall = {
    tools,
    include: ["reasoning.encrypted_content"],
    store: false,
  };
  return {
    history,
    tools,
    reference,
    meta,
    metaResult,
    call,
    output,
    frames,
    audio,
    optionsForCall,
  };
}

function* hostedVideo(): Plan {
  const {
    history,
    optionsForCall,
    meta,
    metaResult,
    call,
    output,
    frames,
    audio,
  } = videoSource("server");
  const body = input(history, optionsForCall);
  for (const [label, media] of Object.entries({
    complete: { frames, audio },
    silent: { frames },
    sound: { audio },
    error: "Select a shorter interval.",
  })) {
    const record =
      label === "silent"
        ? { ...metaResult, output: { ...metaResult.output, has_audio: false } }
        : metaResult;
    const returned = { ...output, output: media };
    const wire = responses(
      body,
      [
        item(meta),
        item(record),
        item(call, { ...call, status: "in_progress" }),
        item(returned, {
          type: returned.type,
          execution: "server",
          call_id: call.call_id,
          id: returned.id,
          status: "in_progress",
        }),
        outputMessage(exampleParts, "msg_board"),
      ],
      live("Pier four", "09:35"),
    );
    // Sources checked 2026-12-18 · resp.video.server
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* sample("video/server-" + label, "resp.video.server", wire);
    const storedFrames = frames.map(({ timestamp_seconds }, i) => ({
      timestamp_seconds,
      image_url: pngURI(png(i, 256, 144)),
    }));
    const storedAudio = {
      start_seconds: 1.000125,
      audio_url: uri("audio/pcm", pcm(24000, 47997)),
    };
    const replay: Obj | string =
      typeof media === "string"
        ? media
        : {
            ...("audio" in media ? { audio: storedAudio } : {}),
            ...("frames" in media ? { frames: storedFrames } : {}),
          };
    if (label === "complete") {
      // Sources checked 2026-12-18 · resp.video.server
      // https://developers.openai.com/api/docs/guides/tools-video-understanding
      yield* sample(
        "video/server-data",
        "resp.video.server",
        responses(
          body,
          [
            item(meta),
            item(record),
            item(call),
            item({ ...returned, output: replay }),
            outputMessage(exampleParts, "msg_board"),
          ],
          live("Pier", "09:35"),
        ),
      );
    }
    // Sources checked 2026-12-18 · resp.video.server
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* simple(
      "video/server-replay-" + label,
      "resp.video.server",
      input(
        [
          ...history,
          meta,
          record,
          call,
          { ...returned, output: replay },
          outputMessage(exampleParts, "msg_board").full,
          user("What else changed?"),
        ],
        optionsForCall,
      ),
      undefined,
      "The replay source supplied data URLs. The separate hosted result example uses timestamps only.",
    );
  }
  const error = { ...metaResult, output: "The clip cannot be read." };
  // Sources checked 2026-12-18 · resp.video.server
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* sample(
    "video/server-metadata-error",
    "resp.video.server",
    responses(
      body,
      [
        item(meta),
        item(error),
        outputMessage(["No metadata", " is available."]),
      ],
      live("metadata", "available"),
    ),
  );
}

function* clientVideo(): Plan {
  const {
    history,
    meta,
    metaResult,
    call,
    output,
    frames,
    audio,
    optionsForCall,
  } = videoSource("client");
  const base = [...history, meta, metaResult];
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/client-media",
    "resp.video.client",
    input([...base, call, output], optionsForCall),
  );
  const silentMeta = {
    ...metaResult,
    output: { ...metaResult.output, has_audio: false },
  };
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/silent",
    "resp.video.client",
    input(
      [...history, meta, silentMeta, call, { ...output, output: { frames } }],
      optionsForCall,
    ),
  );
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/unavailable",
    "resp.video.client",
    input(
      [
        ...base,
        call,
        { ...output, output: "Try an interval shorter than one second." },
      ],
      optionsForCall,
    ),
  );
  const segment = {
    ...call,
    id: "vrc_sound",
    call_id: "call_sound",
    modalities: ["audio"],
    frames: null,
    start_seconds: 1,
    end_seconds: 1.1,
    compression: null,
  };
  const sampleAudio = { ...audio, audio_url: uri("audio/mp4", m4a) };
  const second = {
    ...output,
    call_id: segment.call_id,
    output: { audio: sampleAudio },
  };
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/two-reads",
    "resp.video.client",
    input([...base, call, segment, output, second], optionsForCall),
  );
  const oneFrame = {
    ...call,
    start_seconds: 1.5,
    end_seconds: 2,
    compression: 0,
    modalities: ["frames"],
  };
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/frame-only",
    "resp.video.client",
    input(
      [...base, oneFrame, { ...output, output: { frames: [frames[1]] } }],
      optionsForCall,
    ),
  );
  yield* storedVideoSequence();
  yield* invalidVideoResults();
}
function* storedVideoSequence(): Plan {
  const { history, meta, metaResult, call, output, tools } =
    videoSource("client");
  const textA = outputMessage(["Checking", " clip metadata."], "msg_step_one", {
    phase: "commentary",
  });
  const textB = outputMessage(
    ["Looking at", " the first segment."],
    "msg_step_two",
    { phase: "commentary" },
  );
  const requestMetadata = responses(
    input(history, { tools, store: true }),
    [textA, item(meta)],
    live("Checking", "metadata"),
    { id: "resp_meta" },
  );
  const requestVideo = responses(
    input([metaResult], {
      tools,
      store: true,
      previous_response_id: "resp_meta",
    }),
    [textB, item(call, { ...call, status: "in_progress" })],
    live("Looking", "segment"),
    { id: "resp_read", common: { previous_response_id: "resp_meta" } },
  );
  const requestSummary = respond(
    input([output], { tools, store: true, previous_response_id: "resp_read" }),
    ["The board", " changes color."],
    { id: "resp_clip", common: { previous_response_id: "resp_read" } },
  );
  yield* clientVideoClientStored(requestMetadata, requestVideo, requestSummary);
}
function* invalidVideoResults(): Plan {
  const {
    history,
    meta,
    metaResult,
    call,
    output,
    frames,
    audio,
    optionsForCall,
  } = videoSource("client");
  const base = [...history, meta, metaResult];
  const malformed = buildClientVideoMalformed(frames, audio);
  for (const [tag, data] of Object.entries(malformed)) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/invalid-output-" + tag,
      "resp.video.client",
      input([...base, call, { ...output, output: data }], optionsForCall),
      "input[4].output",
      "Invalid video read result.",
    );
  }
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* invalid(
    "video/wrong-id",
    "resp.video.client",
    input(
      [...base, call, { ...output, call_id: meta.call_id }],
      optionsForCall,
    ),
    "input[4].call_id",
    "Unknown video read.",
  );
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* invalid(
    "video/unsupported-status",
    "resp.video.client",
    input(
      [...base, call, { ...output, output: "No media.", status: "failed" }],
      optionsForCall,
    ),
    "input[4].status",
    "A returned error string still requires completed status.",
  );
}

function buildClientVideoMalformed(
  frames: { image_url?: string | undefined; timestamp_seconds: number }[],
  audio: { audio_url?: string | undefined; start_seconds: number },
) {
  const malformed: Record<string, Obj> = {
    reversed: { frames: [...frames].reverse(), audio },
    duplicate: { frames: [frames[0], frames[0]], audio },
    pastEnd: {
      frames: [...frames, { ...frames[3], timestamp_seconds: 3 }],
      audio,
    },
    empty: { frames: [], audio },
    missingFrames: { audio },
    remote: {
      frames: [
        { ...frames[0], image_url: "https://example.invalid/frame.png" },
      ],
      audio,
    },
    tooShort: {
      frames,
      audio: {
        start_seconds: 1,
        audio_url: uri("audio/wav", wave(16000, 1, 199)),
      },
    },
    mp3: {
      frames,
      audio: { start_seconds: 1, audio_url: recording.audio_url },
    },
  };
  return malformed;
}

function* clientVideoClientStored(
  requestMetadata: Generation,
  requestVideo: Generation,
  requestSummary: Generation,
): Plan {
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* variants(
    "responses/video/client-stored",
    "resp.video.client",
    both,
    responsesTarget(astra, "json"),
    (mode) =>
      [requestMetadata, requestVideo, requestSummary].map((wire, i) =>
        nativeGeneration(mode, responsesAPI, timed(wire, i)),
      ),
  );
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* variants(
    "responses/video/client-socket",
    "resp.video.client",
    ["ws"] as const,
    responsesTarget(astra, "ws", { continuation: true }),
    (mode) =>
      [requestMetadata, requestVideo, requestSummary].map((wire, i) =>
        nativeGeneration(mode, responsesAPI, {
          ...timed(wire, i),
          body: { ...wire.body, store: false },
        }),
      ),
  );
}

function* videoErrors(): Plan {
  for (const execution of ["client", "server"] as const) {
    const other = execution === "client" ? "server" : "client";
    const { history, tools, reference } = videoSource(execution);
    const covers = "resp.video." + execution;
    const cases: Record<string, Obj> = {
      twice: { tools: [...tools, ...tools] },
      none: { tools: [] },
      mismatch: { tools: [{ type: "video_read", execution: other }] },
      invalidId: {
        input: [user([{ ...reference, video_id: "clip", file_id: "file-a" }])],
      },
      conversation: { conversation: "conv_c" },
    };
    if (execution === "server") cases.handoff = { tools: [...tools, timeTool] };
    for (const [tag, extra] of Object.entries(cases)) {
      // Sources checked 2026-12-18 · resp.video.client resp.video.server
      // https://developers.openai.com/api/docs/guides/tools-video-understanding
      for (const spec of invalid(
        "video/" + execution + "-" + tag,
        covers,
        input(history, { tools, ...extra }),
        Object.keys(extra)[0],
        "Unsupported video execution combination.",
      ))
        yield tag === "conversation" ? withoutConversation(spec) : spec;
    }
    // Sources checked 2026-12-18 · resp.video.client resp.video.server
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/previous-model-" + execution,
      covers,
      input(history, { tools }, model62),
      "model",
      "Video reads require GPT-6.3 Astra.",
    );
    // Sources checked 2026-12-18 · resp.count
    // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
    yield single(
      "responses/video/count-" + execution,
      covers + " resp.count",
      responsesTarget(astra, "json"),
      same(
        request("/v1/responses/input_tokens", input(history, { tools })),
        openaiError("json", "Counting video input is unsupported.", "input"),
      ),
    );
    for (const [tag, extra] of Object.entries({
      store: { store: true },
      id: { previous_response_id: "resp_vid", store: false },
    })) {
      // Sources checked 2026-12-18 · resp.background
      // https://developers.openai.com/api/docs/guides/background
      yield single(
        "responses/video/background-" + tag + "-" + execution,
        covers + " resp.background",
        responsesTarget(astra, "json"),
        same(
          request(
            "/v1/responses",
            input(history, { tools, ...extra, background: true }),
          ),
          openaiError(
            "json",
            "Use inline history with store false.",
            "background",
          ),
        ),
      );
    }
  }
}

export function* responseMedia(): Plan {
  yield* images();
  yield* audio();
  yield* hostedVideo();
  yield* clientVideo();
  yield* videoLimits();
  yield* videoErrors();
}

function* videoLimits(): Plan {
  const cap = "resp.video.client";
  const {
    history,
    meta,
    metaResult,
    call,
    output,
    optionsForCall,
    frames,
    audio,
  } = videoSource("client");
  const base = [...history, meta, metaResult];
  const unit = {
    ...call,
    modalities: ["audio"],
    frames: null,
    end_seconds: 1.0125,
    compression: 1,
  };
  const exactly = {
    audio_url: uri("audio/wav", wave(16000, 1, 200)),
    start_seconds: 1,
  };
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/twelve-ms-plus-half",
    cap,
    input(
      [
        ...history,
        encrypted,
        meta,
        metaResult,
        unit,
        { ...output, output: { audio: exactly } },
      ],
      optionsForCall,
    ),
  );
  const square = {
    ...call,
    modalities: ["frames"],
    start_seconds: 12,
    end_seconds: 13,
    frames: {
      fps: 2,
      size: { width: 1024, height: 1024 },
      crop: { width: 1024, height: 1024, x: 0, y: 0 },
    },
  };
  const last = { timestamp_seconds: 12, image_url: uri("image/jpeg", jpeg) };
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* simple(
    "video/source-duration",
    cap,
    input(
      [...base, square, { ...output, output: { frames: [last] } }],
      optionsForCall,
    ),
    undefined,
    "The recording ends at 12.25. The requested interval extends past the end of the source.",
  );
  // Sources checked 2026-12-18 · resp.video.client
  // https://developers.openai.com/api/docs/guides/tools-video-understanding
  yield* invalid(
    "video/late-audio",
    cap,
    input(
      [
        ...base,
        call,
        {
          ...output,
          output: { frames, audio: { ...audio, start_seconds: 1.000125 } },
        },
      ],
      optionsForCall,
    ),
    "input[4].output.audio.start_seconds",
    "Client audio must start at the requested position.",
  );
  yield* videoIdentifiers();
  yield* videoHistoryLimits();
}
function* videoIdentifiers(): Plan {
  const cap = "resp.video.client";
  const { reference, tools } = videoSource("client");
  for (const id of ["A", "港".repeat(21) + "A"]) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* simple(
      "video/identifier-" + id.length,
      cap,
      input([user([{ ...reference, video_id: id }, text("Describe it.")])], {
        tools,
      }),
    );
  }
  for (const id of ["", "港".repeat(21) + "AB"]) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/identifier-rejected-" + id.length,
      cap,
      input([user([{ ...reference, video_id: id }])], { tools }),
      "input[0].content[0].video_id",
      "Provide one to 64 UTF-8 bytes.",
    );
  }
}
function* videoHistoryLimits(): Plan {
  const cap = "resp.video.client";
  const { history, meta, metaResult, call, output, optionsForCall } =
    videoSource("client");
  const base = [...history, meta, metaResult];
  const unit = {
    ...call,
    modalities: ["audio"],
    frames: null,
    end_seconds: 1.0125,
    compression: 1,
  };
  const exactly = {
    audio_url: uri("audio/wav", wave(16000, 1, 200)),
    start_seconds: 1,
  };
  for (const n of [1, 2000]) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* simple(
      "video/diagnosis-" + n,
      cap,
      input(
        [...base, call, { ...output, output: "x".repeat(n) }],
        optionsForCall,
      ),
    );
  }
  for (const n of [0, 2001]) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/invalid-diagnosis-" + n,
      cap,
      input(
        [...base, call, { ...output, output: "x".repeat(n) }],
        optionsForCall,
      ),
      "input[4].output",
      "A diagnostic must contain 1 to 2000 characters.",
    );
  }
  const { source_fps: _rate, ...noFps } = metaResult.output;
  for (const [tag, record] of Object.entries({
    rate: noFps,
    frequency: { ...noFps, source_fps: 0 },
    duration: { ...metaResult.output, duration_seconds: 0 },
    width: { ...metaResult.output, width: 0 },
    height: { ...metaResult.output, height: 0 },
  }))
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/bad-metadata-" + tag,
      cap,
      input(
        [...history, meta, { ...metaResult, output: record }],
        optionsForCall,
      ),
      "input[2].output",
      "Invalid source video metadata.",
    );
  for (const [tag, bad] of Object.entries({
    status: { status: "in_progress" },
    incomplete: { status: "incomplete" },
    compression: { compression: 1.01 },
    start: { start_seconds: -1 },
    end: { end_seconds: 0 },
    fps: { frames: { fps: 0 } },
    crop: { frames: { ...call.frames, crop: { ...call.frames.crop, x: -1 } } },
    size: {
      frames: { ...call.frames, size: { ...call.frames.size, width: 0 } },
    },
  }))
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/invalid-call-" + tag,
      cap,
      input([...base, { ...call, ...bad }, output], optionsForCall),
      "input[3]",
      "Invalid video read in history.",
    );
  const sound = { ...unit, id: "vrc_extra", call_id: "call_extra" };
  const second = {
    ...output,
    call_id: sound.call_id,
    output: { audio: exactly },
  };
  for (const [tag, tail] of Object.entries({
    reversed: [second, output],
    duplicate: [output, output],
  })) {
    // Sources checked 2026-12-18 · resp.video.client
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* invalid(
      "video/results-" + tag,
      cap,
      input([...base, call, sound, ...tail], optionsForCall),
      "input",
      "Supply each requested result exactly once in call order.",
    );
  }
}
