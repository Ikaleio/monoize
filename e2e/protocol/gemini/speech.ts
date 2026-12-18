import {
  type Specimen,
  type Target,
  json,
  live,
  signal,
  type Obj,
} from "../contract";
import { generationRequest, route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import { gemini, geminiAPI } from "../fixtures/gemini";
import { inline, mp3, pcm, wave } from "../fixtures/media";
import {
  assistant,
  body,
  count,
  invalid,
  sample,
  text,
  visitor,
} from "./common";
import { board, remote } from "./media";

const asr = "gemini-transcribe-1";
const speech = "gem.speech";
const tag = "gem.transcribe";
const word = (word: string, startOffset: string, endOffset: string) => ({
  word,
  startOffset,
  endOffset,
});
const transcript = (value: string, languageCode: string, extra: Obj = {}) => ({
  text: value,
  audioTranscription: { text: value, languageCode, ...extra },
});
const sentence = "The pier opens at nine.";
const recording = remote("audio/mp3", "timetable");
const transcribe = (audioTranscriptionConfig: Obj, audio: Obj = recording) =>
  body(
    {
      contents: [{ parts: [audio] }],
      generationConfig: { audioTranscriptionConfig },
    },
    asr,
  );
const say = (value: string, language = "en") => transcript(value, language);

function* transcription(): Plan {
  const name = (id: string) => "gemini/transcribe/" + id;
  const destination = route("gemini", asr);
  const unary = (q: Obj) => generationRequest("json", geminiAPI, { body: q });
  const answer = (id: string, q: Obj, parts: Obj[], note?: string) =>
    single(
      name(id),
      tag,
      destination,
      same(
        unary(q),
        json({
          responseId: "asrTurn-4",
          modelVersion: asr,
          candidates: [
            { index: 0, finishReason: "STOP", content: assistant(...parts) },
          ],
          usageMetadata: count(823, 13),
        }),
      ),
      note,
    );
  const vocabulary = Array.from({ length: 1000 }, (_, i) => "Ferry" + i);
  for (const [id, settings] of Object.entries({
    defaults: {},
    verbatim: {
      mode: "VERBATIM",
      languageCodes: [],
      wordTimestamp: false,
      diarization: false,
    },
    language: { languageCodes: ["en-US"] },
    auto: { languageAuto: {} },
    hints: { languageHints: { languageCodes: ["en-GB", "zh-CN"] } },
    adaptation: { adaptationPhrases: ["Ferry 82", "North pier"] },
    vocabulary: { customVocabulary: ["Monoize", "疏浚", "M‑4"] },
    maximum: { customVocabulary: vocabulary },
    smart: { mode: "SMART" },
    edit: { mode: "SMART", sourceText: "The pier opens at ten." },
    boundary: { mode: "SMART", sourceText: "航".repeat(21845) + "!" },
  }))
    // Sources checked 2026-12-18 · gem.transcribe
    // https://aistudio.google.com/docs/transcribe?generate-content=true
    yield answer(id, transcribe(settings), [say(sentence)]);
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer(
    "inline",
    transcribe({ languageCodes: ["en-GB"] }, inline("audio/wav", wave())),
    [say("Yes.")],
  );
  yield* transcriptionExternal(answer);
  for (const [key, settings] of Object.entries({
    smartWords: { mode: "SMART", wordTimestamp: true },
    smartSpeakers: { mode: "SMART", diarization: true },
    implicit: { sourceText: "Previous" },
    verbatim: { sourceText: sentence, mode: "VERBATIM" },
    bytes: { mode: "SMART", sourceText: "航".repeat(21845) + "!!" },
    vocabulary: { customVocabulary: [...vocabulary, "Pier"] },
  }))
    // Sources checked 2026-12-18 · gem.transcribe
    // https://aistudio.google.com/docs/transcribe?generate-content=true
    yield single(
      name("invalid-" + key),
      tag,
      destination,
      same(
        unary(transcribe(settings)),
        googleError(
          "Incompatible transcription configuration.",
          "INVALID_ARGUMENT",
          400,
        ),
      ),
    );
}

function* transcriptionExternal(
  answer: (id: string, q: Obj, parts: Obj[], note?: string) => Specimen,
): Plan {
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer(
    "external",
    transcribe(
      {},
      {
        fileData: {
          mimeType: "audio/mpeg",
          fileUri: "https://example.invalid/audio.mp3?version=actual%2F2",
        },
      },
    ),
    [say(sentence)],
  );
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer("clear", transcribe({ mode: "SMART", sourceText: sentence }), [
    { audioTranscription: { languageCode: "en" } },
  ]);
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer("switch", transcribe({ languageCodes: [] }), [
    say("Next"),
    say("北岸", "zh"),
    say("pier"),
  ]);
  const first = [
    word("North", "0.010s", "0.350s"),
    word("pier", "0.355s", "0.761s"),
  ];
  const next = [word("九点", "0.761s", "1.125000001s")];
  for (const wordTimestamp of [false, true])
    for (const diarization of [false, true]) {
      const extra = (i: number) => ({
        ...(diarization ? { speakerLabel: "spk:" + i } : {}),
        ...(wordTimestamp ? { words: i ? next : first } : {}),
      });
      // Sources checked 2026-12-18 · gem.transcribe
      // https://aistudio.google.com/docs/transcribe?generate-content=true
      yield answer(
        "details-" + wordTimestamp + "-" + diarization,
        transcribe({
          mode: "VERBATIM",
          wordTimestamp,
          diarization,
          languageCodes: ["en-US", "zh-CN"],
        }),
        [
          transcript("North pier", "en", extra(0)),
          transcript("九点", "zh", extra(1)),
        ],
      );
    }
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer(
    "eight-speakers",
    transcribe({ diarization: true }),
    Array.from({ length: 8 }, (_, i) =>
      transcript("Pier " + i, "en", { speakerLabel: "spk:" + i }),
    ),
  );
  // Sources checked 2026-12-18 · gem.transcribe
  // https://aistudio.google.com/docs/transcribe?generate-content=true
  yield answer(
    "reference-without-text",
    transcribe({ wordTimestamp: true, diarization: true }),
    [
      {
        audioTranscription: {
          languageCode: "en",
          speakerLabel: "spk:0",
          words: first,
          text: "North pier",
        },
      },
    ],
    "The REST sample omits the outer text. Keep this alternative separate from the documented dual text fields.",
  );
}

const voices = ["gemini-3.8-flash-tts", "gemini-3.8-flash-lite-tts"];
const defaultVoice = { voice: "Kore" };
const prompt = [
  text("At 9:35 <short pause> the ferry leaves.", {
    speechMetadata: { style: "calm and clear" },
  }),
];
const speak = (
  model: string,
  speechConfig: Obj,
  audio?: Obj,
  parts: Obj[] = prompt,
) =>
  body(
    {
      generationConfig: {
        responseModalities: ["AUDIO"],
        speechConfig,
        ...(audio ? { responseFormat: { audio } } : {}),
      },
      contents: [visitor(...parts)],
    },
    model,
  );
const law = (a: boolean, second: boolean) => {
  const tones = a
    ? ["d5f5e5f555756575", "d5ebe7556b67"]
    : ["ffb6a7b67f362736", "ffb2a07f3220"];
  return Buffer.from(tones[second ? 1 : 0].repeat(100), "hex").toString(
    "base64",
  );
};
const combine = (a: string, b: string) =>
  Buffer.concat([Buffer.from(a, "base64"), Buffer.from(b, "base64")]).toString(
    "base64",
  );
function pair(q: Obj, encoding = "default", rate = 24000) {
  const g711 = encoding === "AUDIO_ALAW" || encoding === "AUDIO_MULAW";
  const a = g711 ? law(encoding === "AUDIO_ALAW", false) : pcm(rate);
  const b = g711
    ? law(encoding === "AUDIO_ALAW", true)
    : pcm(rate, rate / 10, 480);
  const type = g711
    ? encoding === "AUDIO_ALAW"
      ? "audio/alaw"
      : "audio/basic"
    : "audio/L16;codec=pcm;rate=" + rate;
  const full =
    encoding === "default"
      ? inline("audio/wav", wave(rate))
      : inline(type, combine(a, b));
  return gemini(
    q,
    [full],
    [[inline(type, a)], [inline(type, b)]],
    live(signal(a, "audio"), signal(b, "audio")),
    {
      fragment: true,
      usage: count(32, 9, 0, 0, {
        candidatesTokensDetails: [{ modality: "AUDIO", tokenCount: 9 }],
      }),
    },
  );
}

function* synthesis(): Plan {
  const voice = (voiceName: string) => ({ prebuiltVoiceConfig: { voiceName } });
  const speaker = (speaker: string, voiceConfig: Obj) => ({
    speaker,
    voiceConfig,
  });
  const named = [speaker("A", voice("Puck")), speaker("B", voice("Kore"))];
  const multi = { speakerVoiceConfigs: named };
  const script = [
    text("At which pier?", {
      speechMetadata: { speaker: "A", style: "curious" },
    }),
    text("The north pier.", {
      speechMetadata: { speaker: "B", style: "clear" },
    }),
    text("Thanks!", { speechMetadata: { speaker: "A" } }),
  ];
  for (const model of [
    "gemini-3.1-flash-tts-preview",
    "gemini-2.5-pro-preview-tts",
  ]) {
    for (const [label, config, words] of [
      [
        "single",
        { voiceConfig: voice("Kore") },
        "Say warmly: At 9:35 the ferry leaves.",
      ],
      [
        "two",
        { multiSpeakerVoiceConfig: multi },
        "Read this exchange.\nA: Which pier?\nB: The north pier.",
      ],
    ] as const)
      // Sources checked 2026-12-18 · gem.speech
      // https://aistudio.google.com/docs/speech-generation?generate-content=true
      yield* sample(
        "speech/" + model + "/" + label,
        speech,
        pair(speak(model, config, undefined, [text(words)]), "AUDIO_L16"),
      );
  }
  for (const model of voices) {
    const target = route("gemini", model);
    const id = "speech/" + model + "/";
    for (const [label, voiceConfig] of Object.entries({
      builtin: defaultVoice,
      legacy: voice("Puck"),
      stored: { voice: "voice_ferry23" },
      stateless: { voice: "voicekey_ferry24" },
    }))
      // Sources checked 2026-12-18 · gem.speech
      // https://aistudio.google.com/docs/speech-generation?generate-content=true
      yield* sample(
        id + label,
        speech,
        pair(speak(model, { voiceConfig, languageCode: "en-GB" })),
      );
    yield* synthesisNormalization(multi, script, model, target, id);
    const multiSpeakerVoiceConfig = { multiSpeakerVoiceConfig: multi };
    for (const [key, q] of Object.entries({
      mixed: speak(
        model,
        { voiceConfig: defaultVoice, ...multiSpeakerVoiceConfig },
        undefined,
        script,
      ),
      custom: speak(
        model,
        {
          multiSpeakerVoiceConfig: {
            speakerVoiceConfigs: [
              named[0],
              speaker("B", { voice: "voice_ferry23" }),
            ],
          },
        },
        undefined,
        script,
      ),
      many: speak(
        model,
        {
          multiSpeakerVoiceConfig: {
            speakerVoiceConfigs: [...named, speaker("C", voice("Orus"))],
          },
        },
        undefined,
        [...script, text("Later.", { speechMetadata: { speaker: "C" } })],
      ),
      media: speak(model, { voiceConfig: defaultVoice }, undefined, [
        ...prompt,
        board,
      ]),
      text: body(
        { generationConfig: { responseModalities: ["TEXT"] } },
        model,
        prompt,
      ),
    }))
      // Sources checked 2026-12-18 · gem.speech
      // https://aistudio.google.com/docs/speech-generation?generate-content=true
      yield* invalid(
        id + "invalid-" + key,
        speech,
        q,
        "The input or voice selection is incompatible with speech synthesis.",
      );
  }
}

function* synthesisNormalization(
  multi: { speakerVoiceConfigs: { speaker: string; voiceConfig: Obj }[] },
  script: { text: string }[],
  model: string,
  target: Target,
  id: string,
): Plan {
  for (const textNormalization of ["AUTO", "ENABLED", "DISABLED"]) {
    // Sources checked 2026-12-18 · gem.speech
    // https://aistudio.google.com/docs/speech-generation?generate-content=true
    yield* sample(
      id + "normalization-" + textNormalization,
      speech,
      pair(speak(model, { voiceConfig: defaultVoice, textNormalization })),
    );
  }
  // Sources checked 2026-12-18 · gem.speech
  // https://aistudio.google.com/docs/speech-generation?generate-content=true
  yield* sample(
    id + "dialogue",
    speech,
    pair(speak(model, { multiSpeakerVoiceConfig: multi }, undefined, script)),
  );
  for (const [type, rates] of Object.entries({
    AUDIO_L16: [8000, 16000, 24000],
    AUDIO_ALAW: [8000],
    AUDIO_MULAW: [8000],
  })) {
    for (const sampleRate of rates) {
      const q = speak(
        model,
        { voiceConfig: defaultVoice },
        { mimeType: type, sampleRate, delivery: "INLINE" },
      );
      // Sources checked 2026-12-18 · gem.speech
      // https://aistudio.google.com/docs/speech-generation?generate-content=true
      yield* sample(
        id + type + "-" + sampleRate,
        speech,
        pair(q, type, sampleRate),
      );
    }
  }
  for (const [mimeType, fields, audio] of [
    ["AUDIO_WAV", { sampleRate: 24000 }, inline("audio/wav", wave(24000))],
    ["AUDIO_MP3", { bitRate: 64000 }, inline("audio/mpeg", mp3)],
    [
      "AUDIO_OGG_OPUS",
      { bitRate: 48000, delivery: "URI" },
      remote("audio/ogg", "voiceclip"),
    ],
  ] as const) {
    const query = speak(
      model,
      { voiceConfig: defaultVoice },
      { mimeType, ...fields },
    );
    const message = generationRequest("json", geminiAPI, { body: query });
    // Sources checked 2026-12-18 · gem.speech
    // https://aistudio.google.com/docs/speech-generation?generate-content=true
    yield single(
      "gemini/" + id + mimeType,
      speech,
      target,
      same(
        message,
        json({
          responseId: "clip42",
          modelVersion: model,
          usageMetadata: count(24, 5),
          candidates: [
            { index: 0, finishReason: "STOP", content: assistant(audio) },
          ],
        }),
      ),
      "Unary output control. Compressed output and URI delivery use the broader Discovery profile.",
    );
  }
}

export function* geminiSpeech(): Plan {
  yield* transcription();
  yield* synthesis();
}
