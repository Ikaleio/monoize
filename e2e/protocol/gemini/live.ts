import {
  close,
  closed,
  live,
  ping,
  prefix,
  quiet,
  request,
  signal,
  specimen,
  stream,
  ws,
  type Gate,
  type Obj,
  type Observation,
  type Pair,
  type Step,
} from "../contract";
import { dialogue, route, same, type Plan } from "../examples";
import { inline, jpeg, pcm } from "../fixtures/media";
import { exchange } from "../output";
import { held } from "../sockets/common";
import {
  assistant,
  follow,
  instruction,
  question,
  start,
  text,
  tool,
  visitor,
} from "./common";

export const primary = "gemini-live-1";
const alternate = "gemini-4-live";
const transcribe = "gemini-transcribe-live-1";
const translate = "gemini-4-live-translate";
const url =
  "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const base = "gem.live.session";
const updates = "gem.live.update";
const media = "gem.live.media";
const tools = "gem.live.functions";
const none = { control: "no-output" } as const;
const once = { control: "terminal-only" } as const;
const audio = { responseModalities: ["AUDIO"] };
const config = (
  model: string,
  generationConfig: Obj = {},
  extra: Obj = {},
) => ({
  setup: {
    model: "models/" + model,
    generationConfig: { ...audio, ...generationConfig },
    ...extra,
  },
});
const approved = { setupComplete: {} };
const server = (serverContent: Obj) => ({ serverContent });
const realtime = (realtimeInput: Obj) => ({ realtimeInput });
const interactive = (turns: Obj[], turnComplete: boolean) => ({
  clientContent: { turns, turnComplete },
});
const mode = (thinkingLevel: string) => ({ thinkingConfig: { thinkingLevel } });
const utterance = realtime({ text: question });
const microphone = (rate = 16000, hz = 370) =>
  realtime({
    audio: {
      mimeType: "audio/pcm;rate=" + rate,
      data: pcm(rate, rate / 5, hz),
    },
  });
const stop = realtime({ audioStreamEnd: true });
const camera = realtime({
  video: { data: jpeg, mimeType: "image/jpeg" },
  mediaResolution: { level: "MEDIA_RESOLUTION_LOW" },
});
const speechStart = realtime({ activityStart: {} });
const speechEnd = realtime({ activityEnd: {} });
const toolSet = (behavior?: string) => [
  { functionDeclarations: [{ ...tool, ...(behavior ? { behavior } : {}) }] },
];
const totals = {
  usageMetadata: {
    promptTokenCount: 128,
    cachedContentTokenCount: 22,
    responseTokenCount: 8,
    thoughtsTokenCount: 12,
    toolUsePromptTokenCount: 9,
    totalTokenCount: 157,
    promptTokensDetails: [
      { modality: "TEXT", tokenCount: 90 },
      { modality: "AUDIO", tokenCount: 38 },
    ],
    responseTokensDetails: [{ modality: "AUDIO", tokenCount: 8 }],
    toolUsePromptTokensDetails: [{ modality: "TEXT", tokenCount: 9 }],
    cacheTokensDetails: [{ modality: "TEXT", tokenCount: 22 }],
  },
};
const finished = [
  server({ generationComplete: true }),
  server({ turnComplete: true }),
];
const spoken = (data: string) =>
  server({ modelTurn: assistant(inline("audio/pcm;rate=24000", data)) });
const heard = (text: string, languageCode = "en") =>
  server({ inputTranscription: { text, languageCode } });
const spokenText = (text: string, languageCode = "en") =>
  server({ outputTranscription: { text, languageCode } });
const resumption = (newHandle: string) => ({
  sessionResumptionUpdate: { newHandle, resumable: !!newHandle },
});

export function sounds(hz = 283) {
  const a = pcm(24000, 2400, hz);
  const b = pcm(24000, 2400, hz + 70);
  return { a, b, gate: live(signal(a, "audio"), signal(b, "audio")) };
}

function session(socket = "talk", restricted = false, clientKey: 0 | 1 = 0) {
  const message = (body: Obj) =>
    request(url + (restricted ? "Constrained" : ""), body, {
      socket,
      clientKey,
      auth: restricted ? "access_token" : "key",
    });
  const pair = (body: Obj, frames: Obj[] = [], gate: Observation = none) =>
    same(message(body), ws(...frames), gate);
  const setup = (model: string, generationConfig: Obj = {}, extra: Obj = {}) =>
    pair(config(model, generationConfig, extra), [approved]);
  const speak = (
    body: Obj,
    early: Obj[] = [],
    late = finished as Obj[],
    frequency = 283,
    between: Obj[] = [],
  ) => {
    const { a, b, gate } = sounds(frequency);
    return pair(
      body,
      [...early, spoken(a), ...between, spoken(b), ...late],
      gate,
    );
  };
  return { pair, setup, speak, socket };
}

const main = session();
const target = (model: string) => route("gemini", model);
const chain = (
  name: string,
  tags: string,
  model: string,
  pairs: Pair[],
  note?: string,
) => dialogue("gemini/live/" + name, tags, "ws", target(model), pairs, note);
const scenario = (
  name: string,
  tags: string,
  model: string,
  steps: Step[],
  note?: string,
) => specimen("gemini/live/" + name, tags, "ws", target(model), steps, note);
const closeBoth = (socket: string, code = 1000, reason = "") => [
  close("provider", socket, code, reason),
  closed("client", socket, code, reason),
];
const transcript = {
  inputAudioTranscription: {},
  outputAudioTranscription: {},
};

function* conversations(): Plan {
  for (const model of [primary, alternate, "gemini-3.8-live"]) {
    for (const restricted of [false, true]) {
      const chat = session("live", restricted);
      const voice = {
        voiceConfig: { prebuiltVoiceConfig: { voiceName: "Kore" } },
      };
      // Sources checked 2026-12-18 · gem.live.session gem.live.media
      // https://aistudio.google.com/api-reference/live
      yield chain(
        "two-turns-" + model + "-" + restricted,
        base + " " + media,
        model,
        [
          chat.setup(
            model,
            { speechConfig: voice },
            { systemInstruction: instruction, ...transcript },
          ),
          chat.speak(utterance, [], [spokenText("North pier."), ...finished]),
          chat.speak(
            interactive([follow], true),
            [],
            [spokenText("At nine."), ...finished],
            514,
          ),
        ],
      );
    }
  }
  const history = [start, assistant(text("North pier."))];
  for (const model of [
    "gemini-3.8-live",
    "gemini-3.1-flash-live-preview",
    alternate,
  ]) {
    // Sources checked 2026-12-18 · gem.live.session gem.live.update
    // https://aistudio.google.com/api-reference/live
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield chain("history-" + model, base + " " + updates, model, [
      main.setup(
        model,
        {},
        model === alternate
          ? {}
          : { historyConfig: { initialHistoryInClientContent: true } },
      ),
      ...(model === alternate
        ? [
            main.pair(interactive(history, false)),
            main.speak(interactive([follow], true)),
          ]
        : [
            main.pair(interactive(history, true)),
            main.speak(realtime({ text: "When does it return?" })),
          ]),
    ]);
  }
  // Sources checked 2026-12-18 · gem.live.session
  // https://aistudio.google.com/api-reference/live
  yield chain("incremental", base, primary, [
    main.setup(
      primary,
      {},
      {
        labels: { safety_identifier: "passenger42" },
        systemInstruction: instruction,
      },
    ),
    main.pair(interactive([visitor(text("Pier 4:"))], false)),
    main.speak(interactive([start], true)),
  ]);
  // Sources checked 2026-12-18 · gem.live.media
  // https://aistudio.google.com/api-reference/live
  yield chain(
    "legacy-emotion",
    media,
    "gemini-2.5-flash-native-audio-preview-12-2025",
    [
      main.setup(
        "gemini-2.5-flash-native-audio-preview-12-2025",
        { enableAffectiveDialog: true },
        { proactivity: { proactiveAudio: true } },
      ),
      main.speak(realtime({ mediaChunks: [microphone().realtimeInput.audio] })),
    ],
    "Older native audio profile with the legacy mediaChunks field.",
  );
  for (const model of [primary, alternate]) {
    for (const turnCoverage of [
      "TURN_INCLUDES_AUDIO_ACTIVITY_AND_ALL_VIDEO",
      "TURN_INCLUDES_ALL_INPUT",
    ]) {
      const proactive = {
        proactivity: { proactiveAudio: true, proactiveVideo: true },
        realtimeInputConfig: { turnCoverage },
      };
      // Sources checked 2026-12-18 · gem.live.media
      // https://aistudio.google.com/api-reference/live
      yield chain("video-" + model + "-" + turnCoverage, media, model, [
        main.setup(
          model,
          { mediaResolution: "MEDIA_RESOLUTION_LOW" },
          proactive,
        ),
        main.pair(microphone()),
        main.speak(camera),
        main.pair(stop),
      ]);
    }
  }
  yield* conversationsVad();
}

function* conversationsVad(): Plan {
  for (const [key, activityHandling] of [
    ["interrupt", "START_OF_ACTIVITY_INTERRUPTS"],
    ["continue", "NO_INTERRUPTION"],
  ]) {
    const automaticActivityDetection = {
      disabled: false,
      startOfSpeechSensitivity: "START_SENSITIVITY_HIGH",
      endOfSpeechSensitivity: "END_SENSITIVITY_LOW",
      prefixPaddingMs: 125,
      silenceDurationMs: 530,
    };
    const realtimeInputConfig = {
      automaticActivityDetection,
      activityHandling,
      turnCoverage: "TURN_INCLUDES_ONLY_ACTIVITY",
    };
    const startEvent = {
      voiceActivity: { type: "ACTIVITY_START", audioOffset: "0.016s" },
    };
    const endEvent = {
      voiceActivity: { type: "ACTIVITY_END", audioOffset: "0.392s" },
    };
    // Sources checked 2026-12-18 · gem.live.media
    // https://aistudio.google.com/api-reference/live
    yield chain("vad-" + key, media, primary, [
      main.setup(primary, {}, { ...transcript, realtimeInputConfig }),
      main.pair(microphone(), [startEvent]),
      main.pair(microphone(16000, 380)),
      main.speak(
        stop,
        [endEvent, heard("North pier?")],
        [spokenText("Yes."), ...finished],
      ),
    ]);
  }
  const manual = {
    realtimeInputConfig: { automaticActivityDetection: { disabled: true } },
  };
  // Sources checked 2026-12-18 · gem.live.media
  // https://aistudio.google.com/api-reference/live
  yield chain("manual-vad", media, primary, [
    main.setup(primary, {}, manual),
    main.pair(speechStart),
    main.pair(microphone()),
    main.pair(camera),
    main.speak(speechEnd),
  ]);
  const { a, b, gate } = sounds();
  const raw = (body: Obj) => ({
    binary: true as const,
    data: Buffer.from(JSON.stringify(body)).toString("base64"),
  });
  const binary = stream("ws", [spoken(a), spoken(b), ...finished].map(raw));
  // Sources checked 2026-12-18 · gem.live.binary
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  // https://aistudio.google.com/api-reference/live
  yield chain("binary", "gem.live.binary", primary, [
    main.setup(primary),
    same(main.pair(utterance).client, binary, gate),
  ]);
  const binaryClient = request(url, undefined, {
    socket: main.socket,
    auth: "key",
    bytes: Buffer.from(JSON.stringify(utterance)).toString("base64"),
  });
  // Sources checked 2026-12-18 · gem.live.binary
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  // https://aistudio.google.com/api-reference/live
  yield chain("binary-client", "gem.live.binary", primary, [
    main.setup(primary),
    same(binaryClient, binary, gate),
  ]);
  const spokenPart = main.pair(
    utterance,
    [
      spoken(a),
      spoken(b),
      server({ interrupted: true }),
      server({ turnComplete: true }),
    ],
    gate,
  );
  const phase = held("question", spokenPart);
  // Sources checked 2026-12-18 · gem.live.session gem.live.media
  // https://aistudio.google.com/api-reference/live
  yield scenario(
    "barge-in",
    base + " " + media,
    primary,
    [
      ...exchange("init", main.setup(primary, {}, manual)),
      ...phase.start,
      ...exchange("barge", main.pair(speechStart)),
      ...phase.finish,
      ...exchange("speech", main.pair(microphone())),
      ...exchange("reply", main.speak(speechEnd, [], finished, 522)),
    ],
    "Barge in while the first spoken turn is still open. An interrupted turn has no generationComplete.",
  );
}

function* changes(): Plan {
  for (const model of [primary, alternate]) {
    for (const thinkingLevel of ["MINIMAL", "LOW", "MEDIUM", "HIGH"]) {
      const update = (contextUpdate: Obj) => main.pair({ contextUpdate });
      const systemInstruction = { parts: [text("Use 24-hour times.")] };
      const replacement = [
        {
          functionDeclarations: [
            { name: "arrival", description: "Read an arrival." },
          ],
        },
      ];
      const nonblocking = toolSet("NON_BLOCKING");
      const stages = (ms: number) =>
        main.speak(
          utterance,
          [],
          [
            server({ generationComplete: true }),
            server({ turnComplete: true, interactionStatus: "IDLE" }),
          ],
          ms,
        );
      // Sources checked 2026-12-18 · gem.live.update
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield chain("update-" + model + "-" + thinkingLevel, updates, model, [
        main.setup(model, mode(thinkingLevel), {
          tools: nonblocking,
          systemInstruction: instruction,
        }),
        update({ systemInstruction }),
        stages(233),
        update({ tools: { tools: replacement } }),
        stages(313),
        update({ systemInstruction: instruction, tools: { tools: [] } }),
        stages(462),
      ]);
    }
  }
  const history = interactive(
    [start, assistant(text("Earlier answer."))],
    false,
  );
  for (const [name, input] of Object.entries({
    history: config(
      primary,
      {},
      { historyConfig: { initialHistoryInClientContent: true } },
    ),
    proactive: config(primary, {}, { proactivity: { proactiveAudio: false } }),
    schema: config(primary, {
      responseMimeType: "application/json",
      responseSchema: { type: "OBJECT" },
    }),
    blocking: config(primary, mode("HIGH"), { tools: toolSet("BLOCKING") }),
    model: history,
  })) {
    const msg = "Invalid " + name + " for this live session.";
    // Sources checked 2026-12-18 · gem.live.update
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield scenario(
      "invalid-" + name,
      updates,
      primary,
      [
        ...(name === "model" ? exchange("setup", main.setup(primary)) : []),
        ...exchange("invalid", main.pair(input)),
        ...closeBoth(main.socket, 1007, msg),
      ],
      "Synthetic provider rejection. Preserve both the close code and reason.",
    );
  }
}

function* sessions(): Plan {
  const tag = "gem.live.resume";
  const contextWindowCompression = {
    triggerTokens: "24000",
    slidingWindow: { targetTokens: "12000" },
  };
  const first = session("roomA");
  const second = session("roomB");
  const handle = "resumption-1:opaque=";
  // Sources checked 2026-12-18 · gem.live.resume
  // https://aistudio.google.com/api-reference/live
  yield scenario("go-away", tag, primary, [
    ...exchange(
      "setup",
      first.setup(
        primary,
        {},
        { contextWindowCompression, sessionResumption: {} },
      ),
    ),
    ...exchange(
      "original",
      first.speak(
        utterance,
        [resumption("")],
        [
          ...finished,
          resumption("earlier"),
          resumption(handle),
          { goAway: { timeLeft: "12.500s" } },
        ],
      ),
    ),
    ...closeBoth(first.socket),
    ...exchange(
      "resume",
      second.setup(primary, mode("LOW"), {
        contextWindowCompression,
        sessionResumption: { handle },
      }),
    ),
    ...exchange(
      "resumed",
      second.speak(
        interactive([follow], true),
        [],
        [
          server({ turnComplete: true, interactionStatus: "IDLE" }),
          resumption("next"),
        ],
        385,
      ),
    ),
  ]);
  const other = session("guest", false, 1);
  const a = held(
    "one",
    first.speak(utterance, [], [...finished, resumption("handle-A")], 310),
  );
  const b = held(
    "two",
    other.speak(utterance, [], [...finished, resumption("handle-B")], 330),
  );
  // Sources checked 2026-12-18 · gem.live.resume live.content
  // https://aistudio.google.com/api-reference/live
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://aistudio.google.com/api-reference/generate-content
  yield scenario("independent", tag + " live.content", primary, [
    ...exchange("init-a", first.setup(primary, {}, { sessionResumption: {} })),
    ...exchange("init-b", other.setup(primary, {}, { sessionResumption: {} })),
    ...a.start,
    ...b.start,
    ...b.finish,
    ...a.finish,
    ...closeBoth(first.socket),
    ...closeBoth(other.socket),
    ...exchange(
      "back-a",
      second.setup(primary, {}, { sessionResumption: { handle: "handle-A" } }),
    ),
    ...exchange(
      "followup",
      second.speak(interactive([follow], true), [], finished, 507),
    ),
  ]);
  yield* sessionsDeadline(tag);
}

function* sessionsDeadline(tag: string): Plan {
  // Sources checked 2026-12-18 · gem.live.resume
  // https://aistudio.google.com/api-reference/live
  yield scenario("deadline", tag, alternate, [
    ...exchange("setup", main.setup(alternate)),
    ...exchange(
      "audio",
      main.speak(
        utterance,
        [],
        [...finished, { goAway: { timeLeft: "0.010s" } }],
      ),
    ),
    ...closeBoth(main.socket, 1011, "Session duration exceeded."),
  ]);
  // Sources checked 2026-12-18 · gem.live.resume
  // https://aistudio.google.com/api-reference/live
  yield scenario(
    "inactivity",
    tag,
    primary,
    [
      ...exchange("setup", main.setup(primary)),
      ping("client", main.socket),
      ...closeBoth(
        main.socket,
        1008,
        "Session closed due to client inactivity.",
      ),
    ],
    "The origin simulates its inactivity deadline after a ping. No GoAway precedes this close.",
  );
  // Sources checked 2026-12-18 · gem.live.session
  // https://aistudio.google.com/api-reference/live
  yield scenario("caller-close", base, primary, [
    ...exchange("setup", main.setup(primary)),
    ...exchange("turn", main.speak(utterance)),
    close("client", main.socket, 1000, "Done"),
    closed("client", main.socket, 1000),
    closed("provider", main.socket, 1000),
  ]);
}

const call = (id: string, port: string) => ({
  name: tool.name,
  args: { port },
  id,
});
const invoke = (id: string, port = "North") => ({
  toolCall: { functionCalls: [call(id, port)] },
});
const response = (id: string, response: Obj, extra: Obj = {}) => ({
  id,
  name: tool.name,
  response,
  ...extra,
});
const respond = (...functionResponses: Obj[]) => ({
  toolResponse: { functionResponses },
});
const lookup = invoke("port42");
const completed = respond(response("port42", { time: "09:35" }));
const asked =
  "A complete function call fits in one event. Check live audio on the answer after its result.";

function* functionCalls(): Plan {
  const setup = (behavior?: string) =>
    main.setup(primary, mode("MINIMAL"), { tools: toolSet(behavior) });
  const initial = main.pair(utterance, [lookup], once);
  // Sources checked 2026-12-18 · gem.live.functions
  // https://aistudio.google.com/docs/live-api/tools
  yield chain(
    "blocking",
    tools,
    primary,
    [
      setup("BLOCKING"),
      initial,
      main.speak(completed, [], [finished[0], { ...finished[1], ...totals }]),
    ],
    asked,
  );
  const calls = [call("port42", "North"), call("port54", "South")];
  // Sources checked 2026-12-18 · gem.live.functions
  // https://aistudio.google.com/docs/live-api/tools
  yield chain(
    "parallel",
    tools,
    primary,
    [
      setup("BLOCKING"),
      main.pair(utterance, [{ toolCall: { functionCalls: calls } }], once),
      main.speak(
        respond(
          response("port54", { error: "Closed" }),
          response("port42", { time: "09:35" }),
        ),
      ),
    ],
    asked,
  );
  const interrupt = realtime({ text: "Stop the search. Which route?" });
  // Sources checked 2026-12-18 · gem.live.functions
  // https://aistudio.google.com/docs/live-api/tools
  yield chain(
    "tool-cancellation",
    tools,
    primary,
    [
      main.setup(primary, mode("MINIMAL"), {
        tools: toolSet("BLOCKING"),
        realtimeInputConfig: { automaticActivityDetection: { disabled: true } },
      }),
      initial,
      main.pair(speechStart, [
        { toolCallCancellation: { ids: ["port42"] } },
        server({ interrupted: true }),
        server({ turnComplete: true }),
      ]),
      main.pair(interrupt),
      main.speak(speechEnd),
    ],
    "The provider cancels a single blocking call. The replacement request produces incremental audio.",
  );
  for (const scheduling of ["SILENT", "WHEN_IDLE", "INTERRUPT"]) {
    const continuing = respond(
      response(
        "port42",
        { checkpoint: 1 },
        { willContinue: true, scheduling: "SILENT" },
      ),
    );
    const item = respond(
      response(
        "port42",
        { time: "09:35" },
        { scheduling, willContinue: false },
      ),
    );
    const sequence =
      scheduling === "SILENT"
        ? [main.pair(item), main.speak(interactive([follow], true))]
        : [main.speak(item, [], finished, 487)];
    // Sources checked 2026-12-18 · gem.live.functions
    // https://aistudio.google.com/docs/live-api/tools
    yield chain("async-" + scheduling, tools, primary, [
      setup("NON_BLOCKING"),
      main.speak(utterance, [lookup]),
      main.pair(continuing),
      ...sequence,
    ]);
  }
  yield* functionCallsDuringAudio(setup);
}

function* functionCallsDuringAudio(setup: (behavior?: string) => Pair): Plan {
  const a = held(
    "working",
    main.speak(
      utterance,
      [lookup],
      [server({ interrupted: true }), server({ turnComplete: true })],
    ),
  );
  // Sources checked 2026-12-18 · gem.live.functions
  // https://aistudio.google.com/docs/live-api/tools
  yield scenario("async-during-audio", tools, primary, [
    ...exchange("setup", setup("NON_BLOCKING")),
    ...a.start,
    prefix(a.key, a.visible),
    ...exchange(
      "result",
      main.pair(
        respond(
          response("port42", { time: "09:35" }, { scheduling: "INTERRUPT" }),
        ),
      ),
    ),
    ...a.finish,
    ...exchange(
      "next",
      main.speak(interactive([follow], true), [], finished, 530),
    ),
  ]);
  const final = respond(
    response("port42", {}, { willContinue: false, scheduling: "SILENT" }),
  );
  // Sources checked 2026-12-18 · gem.live.functions
  // https://aistudio.google.com/docs/live-api/tools
  yield scenario("async-default", tools, primary, [
    ...exchange("setup", setup()),
    ...exchange("work", main.speak(utterance, [lookup])),
    ...exchange(
      "result",
      main.pair(
        respond(
          response(
            "port42",
            { board: 4 },
            { willContinue: true, scheduling: "SILENT" },
          ),
        ),
      ),
    ),
    ...exchange("done", main.pair(final)),
    quiet("client", main.socket),
    ...exchange(
      "reply",
      main.speak(realtime({ text: "Repeat the time." }), [], finished, 511),
    ),
  ]);
  for (const model of [primary, alternate])
    for (const thinkingLevel of ["LOW", "MEDIUM", "HIGH"]) {
      const turn = (interactionStatus: string) => [
        server({ generationComplete: true }),
        server({ turnComplete: true, interactionStatus }),
      ];
      // Sources checked 2026-12-18 · gem.live.functions gem.live.session
      // https://aistudio.google.com/docs/live-api/tools
      // https://aistudio.google.com/api-reference/live
      yield chain(
        "reasoning-" + model + "-" + thinkingLevel,
        tools + " " + base,
        model,
        [
          main.setup(model, mode(thinkingLevel), {
            tools: toolSet("NON_BLOCKING"),
            ...transcript,
          }),
          main.speak(
            utterance,
            [],
            [spokenText("Checking."), ...turn("IN_PROGRESS"), lookup],
          ),
          main.speak(
            completed,
            [],
            [
              spokenText("At nine."),
              ...turn("IDLE").map((frame, n) =>
                n === 1 ? { ...frame, ...totals } : frame,
              ),
            ],
            429,
          ),
        ],
      );
    }
}

const interim = (text: string, extra: Obj = {}) =>
  server({ interimInputTranscription: { text, ...extra } });
const transcriptGate = (first: string, later: string): Gate =>
  live(signal(first, "transcript"), signal(later, "transcript"));

function* transcription(): Plan {
  const tag = "gem.live.transcribe";
  const setup = (inputAudioTranscription: Obj, realtimeInputConfig: Obj = {}) =>
    main.setup(
      transcribe,
      { responseModalities: ["TEXT"] },
      { inputAudioTranscription, realtimeInputConfig },
    );
  for (const rate of [8000, 16000]) {
    const pre = setup(
      {
        mode: "VERBATIM",
        languageCodes: [],
        customVocabulary: ["Monoize", "渡轮"],
      },
      { interimTranscriptTimestampEnabled: true },
    );
    const partial = main.pair(
      microphone(rate),
      [
        interim("North", { startOffset: "0s", endOffset: "0.09s" }),
        interim("North pier", { startOffset: "0s", endOffset: "0.2s" }),
      ],
      transcriptGate("North", "pier"),
    );
    // Sources checked 2026-12-18 · gem.live.transcribe gem.live.update
    // https://aistudio.google.com/docs/live-api/live-transcribe
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield chain(
      "transcribe-" + rate,
      tag + " " + updates,
      transcribe,
      [
        pre,
        partial,
        main.pair(stop, [heard("North pier.", "en-US")], once),
        main.pair(
          microphone(rate, 530),
          [interim("下"), interim("下一站")],
          transcriptGate("下", "一站"),
        ),
        main.pair(stop, [heard("下一站。", "zh-CN")], once),
      ],
      "Each end signal finalizes one utterance. The two interim transcripts before that signal prove incremental ASR.",
    );
  }
  const smart = setup(
    { mode: "SMART", sourceText: "Pier one.", languageCodes: ["en-US"] },
    { automaticActivityDetection: { disabled: true } },
  );
  const edit = (frequency: number, a: string, b: string, value?: string) => [
    main.pair(speechStart),
    main.pair(
      microphone(16000, frequency),
      [interim(a), interim(a + " " + b)],
      transcriptGate(a, b),
    ),
    main.pair(
      speechEnd,
      [
        value
          ? heard(value, "en-US")
          : server({ inputTranscription: { languageCode: "en-US" } }),
      ],
      value ? once : none,
    ),
  ];
  // Sources checked 2026-12-18 · gem.live.transcribe
  // https://aistudio.google.com/docs/live-api/live-transcribe
  yield chain(
    "smart-edits",
    tag,
    transcribe,
    [
      smart,
      ...edit(220, "Change", "one to four", "Pier four."),
      ...edit(270, "Add", "the time", "Pier four. At nine."),
      ...edit(350, "Clear", "everything"),
    ],
    "Interim speech is literal. Each single final edit replaces the complete document. Clearing omits text.",
  );
  for (const key of ["wordTimestamp", "diarization"])
    // Sources checked 2026-12-18 · gem.live.transcribe
    // https://aistudio.google.com/docs/live-api/live-transcribe
    yield scenario("transcribe-invalid-" + key, tag, transcribe, [
      ...exchange(
        "invalid",
        main.pair(
          config(
            transcribe,
            { responseModalities: ["TEXT"] },
            { inputAudioTranscription: { [key]: true } },
          ),
        ),
      ),
      ...closeBoth(main.socket, 1007, "Unsupported transcription mode."),
    ]);
}

function* translation(): Plan {
  const tag = "gem.live.translate";
  for (const echoTargetLanguage of [false, true]) {
    const options = {
      translationConfig: { targetLanguageCode: "pl", echoTargetLanguage },
    };
    // Sources checked 2026-12-18 · gem.live.translate gem.live.media
    // https://aistudio.google.com/docs/live-api/live-translate
    // https://aistudio.google.com/api-reference/live
    yield chain(
      "translate-" + echoTargetLanguage,
      tag + " " + media,
      translate,
      [
        main.setup(translate, options, transcript),
        main.speak(
          microphone(),
          [heard("North pier.", "en")],
          [spokenText("Północne molo.", "pl")],
          441,
        ),
        main.pair(stop),
        echoTargetLanguage
          ? main.speak(
              microphone(16000, 630),
              [heard("Dzień dobry.", "pl")],
              [spokenText("Dzień dobry.", "pl")],
              335,
            )
          : main.pair(
              microphone(16000, 630),
              [heard("Dzień dobry.", "pl")],
              once,
            ),
        main.pair(stop, [{ goAway: { timeLeft: "50s" } }]),
      ],
      "The first translation must include real PCM before the end. A target-language input may produce only a single input transcript.",
    );
  }
  // Sources checked 2026-12-18 · gem.live.translate
  // https://aistudio.google.com/docs/live-api/live-translate
  yield scenario("translate-text-rejected", tag, translate, [
    ...exchange(
      "setup",
      main.setup(translate, {
        translationConfig: { targetLanguageCode: "pl" },
      }),
    ),
    ...exchange("unsupported", main.pair(utterance)),
    ...closeBoth(main.socket, 1007, "Audio input required."),
  ]);
}

export function* liveSessions(): Plan {
  yield* conversations();
  yield* changes();
  yield* sessions();
  yield* functionCalls();
  yield* transcription();
  yield* translation();
}
