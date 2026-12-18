import {
  type Gate,
  close,
  closed,
  json,
  prefix,
  quiet,
  request,
  specimen,
  ws,
  type Obj,
  type Observation,
  type Pair,
  type Step,
} from "../contract";
import { dialogue, route, same, type Plan } from "../examples";
import { jpeg, pcm } from "../fixtures/media";
import { exchange } from "../output";
import { held } from "../sockets/common";
import { question } from "./common";
import { google } from "./jobs";
import { primary, sounds } from "./live";

const api = "/v1beta/interactions";
const path = api + "/live";
const duplex = "gemini-live-duplex-1";
const id = "v1_live_418";
const key = "gem.live.interaction";
const cycle = "gem.live.lifecycle";
const dx = "gem.live.duplex";
const sdk = "gem.live.sdk";
const event = (event_type: string, value: Obj = {}) => ({
  event_type,
  ...value,
});
const step = (type: string, text: string) => ({
  type,
  content: [{ type: "text", text }],
});
const initial = {
  input: [
    step("user_input", "Where is the boat?"),
    step("model_output", "North pier."),
  ],
  input_mode: "silent",
};
const tool = {
  type: "function",
  name: "time",
  description: "Look up a scheduled time.",
  parameters: {
    type: "object",
    properties: { pier: { type: "string" } },
    required: ["pier"],
  },
};
const search = { type: "google_search" };
const audio_config = { input_stream: "audio/pcm;rate=16000" };
const speech_config = [{ voice: "Fola", language: "en-US" }];
const base = (model: string, extra: Obj = {}) => ({
  model,
  store: false,
  tools: [tool, search],
  system_instruction: "Greet first. Help with public departure times.",
  generation_config: { thinking_level: "medium", audio_config, speech_config },
  ...extra,
});
const created = event("interaction.created", { interaction_id: id });
const connect = event("interaction.connect", { id });
const connected = event("interaction.connected");
const status = (status: string, usage?: Obj) =>
  event("interaction.status_update", {
    interaction_id: id,
    status,
    ...(usage ? { usage } : {}),
  });
const update = (values: Obj) => event("interaction.update", values);
const input = event("input", { content: [{ type: "text", text: question }] });
const microphone = (data = pcm(16000, 1600, 310)) =>
  event("input.audio.append", { data });
const silence = microphone(Buffer.alloc(3200).toString("base64"));
const video = (stream_id = "screen") =>
  event("input.video.append", {
    stream_id,
    mime_type: "image/jpeg",
    data: jpeg,
  });
const start = (stream_id: string) =>
  event("output.audio.start", { stream_id, mime_type: "audio/pcm;rate=24000" });
const append = (stream_id: string, data: string) =>
  event("output.audio.append", { stream_id, data });
const stop = (stream_id: string) => event("output.audio.stop", { stream_id });
const transcript = (
  source: string,
  transcript_id: string,
  text: string,
  stream_id?: string,
) => [
  event("output.transcript.start", {
    source,
    transcript_id,
    ...(stream_id ? { stream_id } : {}),
  }),
  event("output.transcript.delta", {
    transcript_id,
    transcription_type: "interim",
    text: text.slice(0, 3),
  }),
  event("output.transcript.delta", {
    transcript_id,
    transcription_type: "final",
    text,
  }),
  event("output.transcript.stop", { transcript_id }),
];
const error = (code: string, message: string) =>
  event("error", { error: { code, message } });
const call = event("function_call", {
  name: "time",
  call_id: "time42",
  arguments: { pier: "N" },
});
const result = (is_error: boolean) =>
  event("function_result", {
    name: "time",
    call_id: "time42",
    is_error,
    result: is_error ? { message: "No listing." } : { time: "09:35" },
  });
const complete = event("interaction.complete");
const completed = event("interaction.completed", { status: "completed" });
const cancel = event("interaction.cancel");
const cancelled = event("interaction.cancelled");
const detach = event("interaction.disconnect");
const drain = event("interaction.requires_reconnection");
const none = { control: "no-output" } as const;
const usage = {
  total_input_tokens: 36,
  total_output_tokens: 8,
  total_thought_tokens: 21,
  total_tokens: 65,
};
const duration = {
  total_audio_seconds: 3,
  total_audio_video_seconds: 2,
  total_standby_seconds: 0,
};

function channel(socket: string, limited = false) {
  const send = (value: Obj, replies: Obj[] = [], gate: Observation = none) =>
    same(
      request(path, value, {
        socket,
        auth: limited ? "auth_token" : "x-goog-api-key",
        ...(limited
          ? { absentHeaders: ["x-goog-api-key", "authorization"] }
          : { headers: { "api-revision": "2026-05-20" } }),
      }),
      ws(...replies),
      gate,
    );
  const create = (model: string, extra?: Obj) =>
    send(event("interaction.create", base(model, extra)), [created]);
  const attach = () => send(connect, [connected]);
  const speak = (
    body: Obj,
    early: Obj[] = [],
    late: Obj[] = [],
    hz = 540,
    stream = "audio-1",
  ) => {
    const { a, b, gate } = sounds(hz);
    return send(
      body,
      [
        ...early,
        start(stream),
        append(stream, a),
        append(stream, b),
        stop(stream),
        ...late,
      ],
      proof(gate, stream),
    );
  };
  return { send, create, attach, speak, socket };
}

function proof(gate: ReturnType<typeof sounds>["gate"], audioStream: string) {
  return {
    first: { ...gate.first, audioStream },
    later: { ...gate.later, audioStream },
  };
}
const cli = channel("live");
const finish = (s: string) => [
  close("provider", s, 1000, ""),
  closed("client", s, 1000, ""),
];
const target = route("gemini", primary);
const plan = (name: string, tag: string, pairs: Pair[], note?: string) =>
  dialogue("gemini/live-ix/" + name, tag, "ws", target, pairs, note);
const scenario = (
  name: string,
  tag: string,
  model: string,
  steps: Step[],
  note?: string,
) =>
  specimen(
    "gemini/live-ix/" + name,
    tag,
    "ws",
    route("gemini", model),
    steps,
    note,
  );
const prepare = (model: string, options: Obj = {}) =>
  same(
    google(api, base(model, options)),
    json({
      id,
      model,
      status: "idle",
      object: "interaction",
      steps: [],
      created: "2026-12-11T06:10:23Z",
      updated: "2026-12-11T06:10:23Z",
    }),
  );

function* lifecycle(): Plan {
  yield* lifecycleManual();
  const a = sounds(531);
  const b = sounds(418);
  // Sources checked 2026-12-18 · gem.live.interaction
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield plan(
    "two-segments",
    key,
    [
      cli.create(primary),
      cli.speak(
        input,
        [status("in_progress")],
        [status("in_progress")],
        531,
        "wait",
      ),
      cli.speak(silence, [], [status("idle")], 418, "time"),
      cli.send(complete, [completed]),
    ],
    "An audio stop precedes the second segment. Only idle ends this turn.",
  );
  yield* lifecycleBatch(a);
  const back = channel("return");
  // Sources checked 2026-12-18 · gem.live.lifecycle
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield scenario(
    "reconnect",
    cycle,
    primary,
    [
      ...exchange("created", cli.create(primary)),
      ...exchange(
        "before",
        cli.send(
          input,
          [
            start("ongoing"),
            append("ongoing", a.a),
            append("ongoing", a.b),
            drain,
          ],
          proof(a.gate, "ongoing"),
        ),
      ),
      ...finish(cli.socket),
      ...exchange("resume", back.attach()),
      ...exchange(
        "after",
        back.send(
          silence,
          [
            append("ongoing", b.a),
            append("ongoing", b.b),
            stop("ongoing"),
            status("idle"),
          ],
          proof(b.gate, "ongoing"),
        ),
      ),
      ...exchange("end", back.send(complete, [completed])),
      ...finish(back.socket),
    ],
    "The warm connection resumes the same PCM stream without a second start.",
  );
  // Sources checked 2026-12-18 · gem.live.lifecycle
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield scenario("detach", cycle, primary, [
    ...exchange("setup", cli.create(primary)),
    ...exchange("initial", cli.speak(microphone(), [], [status("idle")])),
    ...exchange("disconnect", cli.send(detach)),
    ...finish(cli.socket),
    ...exchange("resume", back.attach()),
    ...exchange("reply", back.speak(input, [], [status("idle")])),
    ...exchange("abort", back.send(cancel, [cancelled])),
  ]);
  // Sources checked 2026-12-18 · gem.live.sdk
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield plan("standby", sdk, [
    cli.create(primary),
    cli.speak(
      input,
      [],
      [status("idle"), event("media.standby", { reason: "idle_timeout" })],
    ),
    cli.speak(
      microphone(),
      [event("media.active", { reason: "speech_detected" })],
      [status("idle")],
      292,
      "again",
    ),
    cli.send(complete, [completed]),
  ]);
  // Sources checked 2026-12-18 · gem.live.interaction
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield plan("stored-rejected", key, [
    cli.send(event("interaction.create", base(primary, { store: true })), [
      error("INVALID_ARGUMENT", "Live sessions require store=false."),
    ]),
  ]);
}

function* lifecycleBatch(a: { a: string; b: string; gate: Gate }): Plan {
  const echo = [
    event("step.start", { index: 0, step: { type: "user_input" } }),
    event("step.delta", {
      index: 0,
      delta: { type: "audio", data: a.a, mime_type: "audio/l16" },
    }),
    event("step.stop", { index: 0 }),
  ];
  // Sources checked 2026-12-18 · gem.live.batch
  // https://unpkg.com/@google/genai@3.11.1/dist/node/index.mjs
  yield plan("batch", "gem.live.batch", [
    cli.create(primary),
    cli.send(
      { events: [video(), microphone()] },
      [
        {
          events: [status("in_progress"), start("track"), append("track", a.a)],
        },
        { events: [append("track", a.b), stop("track"), status("idle")] },
      ],
      proof(a.gate, "track"),
    ),
    cli.send(cancel, [cancelled]),
  ]);
  // Sources checked 2026-12-18 · gem.live.interaction
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield plan(
    "input-echo",
    key,
    [
      cli.create(primary),
      cli.speak(microphone(a.a), echo, [status("idle")], 531, "model-audio"),
    ],
    "The echoed input contains exactly the witness bytes. Only the designated model audio track can release the hold.",
  );
  const first = held(
    "first",
    cli.send(
      input,
      [
        start("audio"),
        append("audio", a.a),
        append("audio", a.b),
        event("output.interrupted"),
      ],
      proof(a.gate, "audio"),
    ),
  );
  // Sources checked 2026-12-18 · gem.live.interaction
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield scenario("interrupt", key, primary, [
    ...exchange("setup", cli.create(primary)),
    ...first.start,
    ...exchange("interrupt", cli.send(microphone())),
    ...first.finish,
    ...exchange("next", cli.speak(silence, [], [status("idle")], 384, "reply")),
    ...exchange("end", cli.send(complete, [completed])),
  ]);
  for (const failed of [false, true]) {
    // Sources checked 2026-12-18 · gem.live.lifecycle
    // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
    yield plan("async-" + failed, cycle, [
      prepare(primary),
      cli.attach(),
      cli.speak(input, [status("in_progress")], [call]),
      cli.speak(result(failed), [], [status("idle")], 572, "answer"),
      cli.send(complete, [completed]),
    ]);
  }
  const limited = channel("browser", true);
  // Sources checked 2026-12-18 · gem.live.lifecycle gem.live.sdk
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield plan("ephemeral", cycle + " " + sdk, [
    prepare(primary),
    limited.attach(),
    limited.send(update({ system_instruction: "Be concise." }), [
      error("PERMISSION_DENIED", "API key required."),
    ]),
    limited.speak(microphone(), [], [status("idle")]),
    limited.send(cancel, [cancelled]),
  ]);
}

function* lifecycleManual(): Plan {
  const manual = {
    generation_config: {
      thinking_level: "low",
      speech_config,
      audio_config: {
        ...audio_config,
        vad_mode: "manual",
      },
    },
  };
  // Sources checked 2026-12-18 · gem.live.interaction gem.live.sdk
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  // https://www.npmjs.com/package/@google/genai/v/3.11.1
  yield plan(
    "manual",
    key + " " + sdk,
    [
      cli.create(primary, manual),
      cli.send(event("input.audio.activity_start")),
      cli.send(microphone()),
      cli.send(video()),
      cli.send(video("camera")),
      cli.send(microphone(pcm(16000, 1600, 460))),
      cli.speak(
        event("input.audio.activity_end"),
        [status("in_progress"), ...transcript("user", "request", question)],
        [
          ...transcript("model", "answer", "North pier.", "audio-1"),
          event("usage_update", { usage }),
          status("idle"),
        ],
      ),
      cli.send(event("input.audio.stop")),
      cli.send(complete, [completed]),
    ],
    "The documented usage_update carries synthetic token deltas. User transcripts cannot prove audio delivery.",
  );
  // Sources checked 2026-12-18 · gem.live.interaction
  // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
  yield plan("input", key, [
    cli.create(primary, initial),
    cli.send(update({ system_instruction: "Answer in one sentence." })),
    cli.speak(input, [status("in_progress")], [status("idle")]),
    cli.send(update({ tools: [] })),
    cli.speak(input, [], [status("idle")], 391, "audio-2"),
    cli.send(cancel, [cancelled]),
  ]);
}

function* fullDuplex(): Plan {
  for (const thinking_level of ["low", "medium", "high"]) {
    const opening = cli.create(duplex, {
      ...initial,
      generation_config: { thinking_level, audio_config, speech_config },
    });
    const { a, b, gate } = sounds(362);
    const head = held(
      "overlap",
      cli.send(
        microphone(),
        [
          start("output"),
          append("output", a),
          call,
          append("output", b),
          ...transcript("model", "filler", "Checking.", "output"),
        ],
        proof(gate, "output"),
      ),
    );
    const completion = sounds(686);
    const tail = held(
      "result",
      cli.send(
        result(false),
        [
          append("output", completion.a),
          append("output", completion.b),
          stop("output"),
          status("idle", duration),
        ],
        proof(completion.gate, "output"),
      ),
    );
    // Sources checked 2026-12-18 · gem.live.duplex gem.live.sdk
    // https://aistudio.google.com/docs/live-api/duplex
    // https://www.npmjs.com/package/@google/genai/v/3.11.1
    // https://aistudio.google.com/docs/live-api/live-interactions#wire-events
    yield scenario(
      "duplex-" + thinking_level,
      dx + " " + sdk,
      duplex,
      [
        ...exchange("create", opening),
        ...exchange("keepalive-0", cli.send(silence)),
        ...exchange("screen", cli.send(video())),
        ...head.start,
        prefix(head.key, head.visible),
        ...exchange("keepalive-1", cli.send(silence)),
        ...exchange(
          "overlap-input",
          cli.send(microphone(pcm(16000, 1600, 511))),
        ),
        ...head.finish,
        ...exchange("keepalive-2", cli.send(silence)),
        ...tail.start,
        ...exchange("keepalive-3", cli.send(silence)),
        ...tail.finish,
        quiet("client", cli.socket, "", 25),
        ...exchange("custom", cli.send(update({ tools: [tool] }))),
        ...exchange("keepalive-4", cli.send(silence)),
        ...exchange(
          "end",
          cli.send(complete, [
            event("interaction.completed", {
              status: "completed",
              usage: duration,
            }),
          ]),
        ),
      ],
      "Send zero PCM and overlapping media on the same connection while provider speech is held. Durations are cumulative.",
    );
  }
  for (const [name, body] of Object.entries({
    text: input,
    system: update({ system_instruction: "Switch voices." }),
    search: update({ tools: [search] }),
  })) {
    // Sources checked 2026-12-18 · gem.live.duplex
    // https://aistudio.google.com/docs/live-api/duplex
    yield dialogue(
      "gemini/live-ix/duplex-block-" + name,
      dx,
      "ws",
      route("gemini", duplex),
      [
        cli.create(duplex),
        cli.speak(silence),
        cli.send(body, [
          error("INVALID_ARGUMENT", "Unsupported duplex event."),
        ]),
        cli.send(silence),
        cli.send(cancel, [event("interaction.cancelled", { usage: duration })]),
      ],
    );
  }
  for (const [name, settings] of Object.entries({
    minimal: { thinking_level: "minimal" },
    telephony: { audio_config: { input_stream: "audio/pcm;rate=8000" } },
  }))
    // Sources checked 2026-12-18 · gem.live.duplex
    // https://aistudio.google.com/docs/live-api/duplex
    yield dialogue(
      "gemini/live-ix/duplex-reject-" + name,
      dx,
      "ws",
      route("gemini", duplex),
      [
        cli.send(
          event(
            "interaction.create",
            base(duplex, { generation_config: settings }),
          ),
          [error("INVALID_ARGUMENT", "Unsupported duplex setup.")],
        ),
      ],
    );
}

export function* liveInteractions(): Plan {
  yield* lifecycle();
  yield* fullDuplex();
}
