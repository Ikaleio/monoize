import { json, type Obj } from "../contract";
import { generationRequest, route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import { geminiAPI } from "../fixtures/gemini";
import { b64, inline, mp3, pcm, wave } from "../fixtures/media";
import {
  assistant,
  body,
  count,
  functions,
  instruction,
  onlyStreams,
  text,
  visitor,
} from "./common";
import { board, remote } from "./media";

const model = "lyria-4";
const tag = "gem.music";
const original = visitor(
  text("Compose an original instrumental about ferry crossings."),
);
const prompt = (extra: Obj = {}, id = model) =>
  body({ contents: [original], ...extra }, id);
const instrumental = inline("audio/wav", wave(48000, 2, 3 * 48000));
const answer = (id: string, parts: Obj[]) => ({
  responseId: "score-4",
  modelVersion: id,
  candidates: [
    { content: assistant(...parts), finishReason: "STOP", index: 0 },
  ],
  usageMetadata: count(240, id === model ? 0 : 96),
});
const unary = (q: Obj) => generationRequest("json", geminiAPI, { body: q });
const audio = {
  ...inline("audio/mpeg", mp3),
  thoughtSignature: b64("original-arrangement"),
};
const replacement = {
  ...inline("audio/wav", wave(48000, 2)),
  thoughtSignature: b64("new-ending"),
};
const outline = text("Intro · strings");
const ending = text("Coda · bell");
const parts = [outline, audio, ending];
const style = {
  generationConfig: { responseFormat: { audio: { mimeType: "AUDIO_WAV" } } },
};
const note =
  "The miniature tones stand in for song data. No fixture represents an actual song.";
const song = (id: string, q: Obj, parts: Obj[]) =>
  single(
    "gemini/music/" + id,
    tag,
    route("gemini", String(q.model)),
    same(unary(q), json(answer(String(q.model), parts))),
    note,
  );

export function* music(): Plan {
  // Sources checked 2026-12-18 · gem.music
  // https://aistudio.google.com/docs/music-generation?generate-content=true
  yield song("mp3", prompt(), parts);
  // Sources checked 2026-12-18 · gem.music
  // https://aistudio.google.com/docs/music-generation?generate-content=true
  yield song("wav", prompt(style), [outline, replacement, ending]);
  // Sources checked 2026-12-18 · gem.music
  // https://aistudio.google.com/docs/music-generation?generate-content=true
  yield song(
    "reference",
    prompt({
      contents: [visitor(text("Use this instrumental palette."), instrumental)],
    }),
    parts,
  );
  // Sources checked 2026-12-18 · gem.music
  // https://aistudio.google.com/docs/music-generation?generate-content=true
  yield song(
    "arrange",
    prompt({
      contents: [
        visitor(remote("audio/mpeg", "sketch"), text("Add a new bridge.")),
      ],
    }),
    parts,
  );
  for (const [label, edit] of Object.entries({
    replace: "Replace the middle eight bars.",
    extend: "Extend the outro.",
    prepend: "Add an introduction.",
    insert: "Insert a rest after the second phrase.",
    stem: "Keep the bass. Replace the flute.",
    lyrics: "Add an original harbor refrain.",
  }))
    // Sources checked 2026-12-18 · gem.music
    // https://aistudio.google.com/docs/music-generation?generate-content=true
    yield song(
      "edit-" + label,
      prompt({
        ...style,
        contents: [original, assistant(...parts), visitor(text(edit))],
      }),
      [outline, replacement],
    );
  const opaque = {
    ...audio,
    thoughtSignature: Buffer.alloc(3750000, 0xe5).toString("base64"),
  };
  // Sources checked 2026-12-18 · gem.music
  // https://aistudio.google.com/docs/music-generation?generate-content=true
  yield song(
    "long-signature",
    prompt({
      contents: [
        original,
        assistant(opaque),
        visitor(text("Extend the intro.")),
      ],
    }),
    parts,
  );
  for (const id of ["lyria-3.5", "lyria-3-clip-preview"]) {
    // Sources checked 2026-12-18 · gem.music
    // https://aistudio.google.com/docs/music-generation?generate-content=true
    yield song(
      "legacy-" + id,
      prompt(
        { contents: [visitor(board, text("A playful ferry theme."))] },
        id,
      ),
      [outline, inline("audio/mpeg", mp3)],
    );
  }
  yield* musicReject();
}

function* musicReject(): Plan {
  for (const [name, extra] of Object.entries({
    system: { systemInstruction: instruction },
    picture: { contents: [visitor(board, text("Write a song."))] },
    pcm: { contents: [visitor(inline("audio/l16", pcm()), text("Arrange."))] },
    short: {
      contents: [visitor(inline("audio/wav", wave()), text("Arrange."))],
    },
    multiple: {
      contents: [
        visitor(instrumental, remote("audio/wav", "other"), text("Arrange.")),
      ],
    },
    thinking: {
      generationConfig: { thinkingConfig: { thinkingLevel: "LOW" } },
    },
    tools: { tools: functions },
    search: { tools: [{ googleSearch: {} }] },
    priority: { serviceTier: "priority" },
    flex: { serviceTier: "flex" },
    cache: { cachedContent: "cachedContents/track" },
  }))
    // Sources checked 2026-12-18 · gem.music
    // https://aistudio.google.com/docs/music-generation?generate-content=true
    yield single(
      "gemini/music/reject-" + name,
      tag,
      route("gemini", model),
      same(
        unary(prompt(extra)),
        googleError("Unsupported song input.", "INVALID_ARGUMENT", 400),
      ),
    );
  const blocked = (name: string, fields: Obj) => {
    const result = {
      modelVersion: model,
      responseId: "filtered",
      usageMetadata: count(66, 0),
      ...fields,
    };
    return [
      single(
        "gemini/music/" + name,
        tag,
        route("gemini", model),
        same(unary(prompt()), json(result)),
      ),
      ...onlyStreams("music/" + name, "gem.music.buffered", {
        body: prompt(),
        result,
        events: [result],
        gate: { control: "no-output" },
      }),
    ];
  };
  for (const reason of ["PROHIBITED_CONTENT", "SAFETY", "BLOCKLIST", "OTHER"])
    // Sources checked 2026-12-18 · gem.music gem.music.buffered
    // https://aistudio.google.com/docs/music-generation?generate-content=true
    // https://aistudio.google.com/docs/music-generation?generate-content=true#limitations
    yield* blocked("prompt-" + reason, {
      promptFeedback: { blockReason: reason },
    });
  for (const reason of ["RECITATION", "PROHIBITED_CONTENT", "SAFETY"])
    // Sources checked 2026-12-18 · gem.music gem.music.buffered
    // https://aistudio.google.com/docs/music-generation?generate-content=true
    // https://aistudio.google.com/docs/music-generation?generate-content=true#limitations
    yield* blocked("output-" + reason, {
      candidates: [{ index: 0, finishReason: reason }],
    });
  const result = answer(model, parts);
  // Sources checked 2026-12-18 · gem.music.buffered
  // https://aistudio.google.com/docs/music-generation?generate-content=true#limitations
  yield* onlyStreams(
    "music/buffered",
    "gem.music.buffered",
    {
      body: prompt(),
      result,
      events: [result],
      gate: { control: "terminal-only" },
    },
    "Lyria 4 returns the entire song on completion even on streamGenerateContent. This control cannot establish incremental delivery.",
  );
}
