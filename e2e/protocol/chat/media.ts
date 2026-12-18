import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  chat,
  chatCases,
  chatChunk,
  chatInput,
  choice,
} from "../fixtures/chat";
import { badChat } from "../fixtures/failure";
import {
  aac,
  flac,
  imageURI,
  mp3,
  ogg,
  pcm,
  pdfURI,
  wave,
} from "../fixtures/media";
import { astra } from "../fixtures/responses";

function* parts(): Plan {
  for (const detail of ["auto", "low", "high", "original"]) {
    const body = chatInput(
      [
        { type: "text", text: "Which sign is earlier?" },
        { type: "image_url", image_url: { url: imageURI, detail } },
        { type: "text", text: "Compare with" },
        {
          type: "image_url",
          image_url: {
            url: "https://example.invalid/landing.jpeg?ref=%2F8%20%26a",
            detail,
          },
        },
      ],
      {},
      detail === "original" ? astra : "gpt-4.1",
    );
    // Sources checked 2026-12-18 · chat.parts chat.usage
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/image/" + detail,
      "chat.parts chat.usage",
      chat(body, ["The first", " sign."], {
        usage: {
          prompt_tokens: 158,
          completion_tokens: 9,
          total_tokens: 167,
          prompt_tokens_details: {
            text_tokens: 22,
            image_tokens: 136,
            cached_tokens: 0,
          },
        },
      }),
    );
  }
  const file = {
    type: "file",
    file: { filename: "时间 表.pdf", file_data: pdfURI },
  };
  const stored = { type: "file", file: { file_id: "file-sailing3" } };
  // Sources checked 2026-12-18 · chat.parts
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/files",
    "chat.parts",
    chat(chatInput([file, { type: "text", text: "Compare." }, stored])),
  );
  // Sources checked 2026-12-18 · chat.parts chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/file-exclusive",
    "chat.parts chat.errors",
    chatInput([{ type: "file", file: { ...file.file, ...stored.file } }]),
    "messages[0].content[0].file",
    "Select a single file source.",
  );
}

const audioModel = "gpt-audio-1.5";
const voiceNames = [
  "alloy",
  "ash",
  "ballad",
  "coral",
  "echo",
  "fable",
  "nova",
  "onyx",
  "sage",
  "shimmer",
  "marin",
  "cedar",
  "verse",
];

function* audio(): Plan {
  const formats = {
    pcm16: pcm(24000, 2400, 313),
    mp3,
    wav: wave(),
    aac,
    flac,
    opus: ogg,
  };
  for (const [input, data] of Object.entries({ wav: wave(), mp3 })) {
    const body = chatInput(
      [
        { type: "text", text: "Name this sound." },
        { type: "input_audio", input_audio: { format: input, data } },
      ],
      { modalities: ["text"] },
      audioModel,
    );
    // Sources checked 2026-12-18 · chat.audio chat.parts
    // https://developers.openai.com/api/docs/guides/audio-chat-completions
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/audio/input-" + input,
      "chat.audio chat.parts",
      chat(body, ["Steady", " tone."]),
    );
  }

  for (const [format, data] of Object.entries(formats)) {
    const voices =
      format === "pcm16"
        ? [...voiceNames, { id: "voice_custom01" }]
        : ["alloy"];
    for (const voice of voices) {
      yield* audioPrior(format, data, voice);
    }
  }
  // Sources checked 2026-12-18 · chat.audio chat.errors
  // https://developers.openai.com/api/docs/guides/audio-chat-completions
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/audio/missing-options",
    "chat.audio chat.errors",
    chatInput("Speak.", { modalities: ["text", "audio"] }, audioModel),
    "audio",
    "Audio options are required.",
  );
  // Sources checked 2026-12-18 · chat.audio chat.errors
  // https://developers.openai.com/api/docs/guides/audio-chat-completions
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/audio/unsupported-input",
    "chat.audio chat.errors",
    chatInput(
      [{ type: "input_audio", input_audio: { format: "flac", data: flac } }],
      {},
      audioModel,
    ),
    "messages[0].content[0].input_audio.format",
    "Expected wav or mp3.",
  );
}

function* audioPrior(
  format: string,
  data: string,
  voice: string | { id: string },
): Plan {
  const body = {
    model: audioModel,
    modalities: ["text", "audio"],
    audio: { format, voice },
    messages: [
      { role: "user", content: "Play a tone." },
      { role: "assistant", content: null, audio: { id: "audio_prior" } },
      { role: "user", content: "Repeat once." },
    ],
  };
  const usage = {
    prompt_tokens: 91,
    completion_tokens: 62,
    total_tokens: 153,
    prompt_tokens_details: {
      text_tokens: 31,
      audio_tokens: 60,
      cached_tokens: 0,
    },
    completion_tokens_details: {
      audio_tokens: 59,
      text_tokens: 3,
      reasoning_tokens: 0,
    },
  };
  const bytes = Buffer.from(data, "base64");
  const split = Math.floor(bytes.length / 4) * 2;
  const a = bytes.subarray(0, split).toString("base64");
  const b = bytes.subarray(split).toString("base64");
  const id = "audio_wire105";
  const expires_at = 1_798_003_720;
  const chunk = (audio: Obj) =>
    chatChunk(audioModel, [choice({ audio })], { usage: null });
  const gate = live(signal(a, "audio"), signal(b, "audio"));
  const value = chat(body, [], {
    usage,
    gate,
    message: {
      role: "assistant",
      content: null,
      refusal: null,
      audio: { id, expires_at, data, transcript: "Single tone." },
    },
    deltas: [],
  });
  value.events = [
    chatChunk(audioModel, [choice({ role: "assistant" })], { usage: null }),
    chunk({ id }),
    chunk({ transcript: "Single" }),
    chunk({ data: a }),
    chunk({ transcript: " tone." }),
    chunk({ data: b }),
    chatChunk(audioModel, [choice({}, "stop")], { usage: null }),
    chatChunk(
      audioModel,
      [{ index: 0, delta: { audio: { expires_at } }, logprobs: null }],
      { usage: null },
    ),
    chatChunk(audioModel, [], { usage }),
  ];
  // Sources checked 2026-12-18 · chat.audio chat.roles chat.usage
  // https://developers.openai.com/api/docs/guides/audio-chat-completions
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/audio/" + format + "-" + (typeof voice === "string" ? voice : "id"),
    "chat.audio chat.roles chat.usage",
    value,
    {},
    undefined,
    format === "pcm16"
      ? undefined
      : "Format from the Chat request schema. Streaming codec availability can vary by model.",
  );
  if (format === "pcm16" && voice === "alloy") {
    const mixed = {
      ...body,
      messages: [
        {
          role: "user",
          content: [
            { type: "text", text: "Play this sound." },
            {
              type: "input_audio",
              input_audio: { format: "wav", data: wave() },
            },
          ],
        },
      ],
    };
    // Sources checked 2026-12-18 · chat.audio chat.usage
    // https://developers.openai.com/api/docs/guides/audio-chat-completions
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases("chat/audio/both-directions", "chat.audio chat.usage", {
      ...value,
      body: mixed,
    });
    // Sources checked 2026-12-18 · chat.audio
    // https://developers.openai.com/api/docs/guides/audio-chat-completions
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases("chat/audio/transcript-gate", "chat.audio", {
      ...value,
      body: mixed,
      gate: live("Single", "tone"),
    });
  }
}

export function* chatMedia(): Plan {
  yield* parts();
  yield* audio();
}
