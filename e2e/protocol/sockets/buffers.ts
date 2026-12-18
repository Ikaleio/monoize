import {
  check,
  close,
  closed,
  inspect,
  offer,
  prefix,
  quiet,
  send,
  stream,
  ws,
  type Obj,
  type Pair,
  type Step,
} from "../contract";
import { type Plan, same } from "../examples";
import { m4a, mp3, ogg, pcm, uri, wave, webm } from "../fixtures/media";
import { exchange } from "../output";
import { ask, lookup, text, timeTool, user } from "../responses/common";
import {
  type Channel,
  chain,
  events,
  failure,
  held,
  main,
  make,
  message,
  multiplex,
  problem,
  scoped,
  socketCase,
  standard,
} from "./common";

const life = "ws.buffer.lifecycle";
const scope = "ws.buffer.scope";
const format = "ws.buffer.format";
const size = "ws.buffer.limits";
const uncertain = "ws.buffer.uncertain";
const named = { lane: "sounds" };
const second = { lane: "other" };
const defaultTTL = 1_798_000_410;
const chunkSize = 256 * 1024;
const controlSize = 512 * 1024;
const sampleType = (sample_rate: number) => ({
  type: "audio/pcm",
  sample_rate,
});
const raw = sampleType(24000);
const reference = (buffer_id: string) => ({
  type: "content_part_buffer_reference",
  buffer_id,
});
const question = (id: string) => ({
  store: false,
  input: [user([reference(id), text("Describe this short recording.")])],
});
const consume = (id: string, ch: Channel = {}, index = 0) =>
  make("read" + id, ch, question(id), index + 33);
const newBuffer = (buffer_id: string, format: Obj) => ({
  type: "content_part_buffer.create",
  buffer_id,
  content: { type: "input_audio", format },
});
const append = (buffer_id: string, data: string) => ({
  type: "content_part_buffer.append",
  buffer_id,
  data,
});
const remove = (buffer_id: string) => ({
  type: "content_part_buffer.delete",
  buffer_id,
});
const error = (
  buffer_id: string,
  param: string,
  reason: string,
  expires_at?: number,
) =>
  problem(null, param, reason, 400, {
    details: { buffer_id, ...(expires_at === undefined ? {} : { expires_at }) },
  });

function control(body: Obj, reply: Obj, ch: Channel = {}): Pair {
  const wire = message(scoped(body, ch.lane), ch);
  return same(wire, events([reply], ch.lane), {
    control: reply.type === "error" ? "rejected" : "no-output",
  });
}

function open(
  id: string,
  ch: Channel = {},
  format: Obj = raw,
  expires_at = defaultTTL,
): Pair {
  const request = newBuffer(id, format);
  return control(
    request,
    {
      type: "content_part_buffer.created",
      buffer_id: id,
      content: request.content,
      expires_at,
    },
    ch,
  );
}

function add(
  id: string,
  data: string,
  ch: Channel = {},
  expires_at = defaultTTL + 8,
): Pair {
  return control(
    append(id, data),
    { type: "content_part_buffer.appended", buffer_id: id, expires_at },
    ch,
  );
}

function deleted(id: string, ch: Channel = {}) {
  return control(
    remove(id),
    { type: "content_part_buffer.deleted", buffer_id: id },
    ch,
  );
}

function missing(id: string, ch: Channel = {}, expires_at?: number) {
  return failure(
    ask(question(id)),
    error(id, "input", "No available buffer on this lane.", expires_at),
    ch,
  );
}

function splitAudio(id: string, audio: string, ch: Channel) {
  const source = Buffer.from(audio, "base64");
  const offset = 62;
  return [
    add(id, source.subarray(0, offset).toString("base64"), ch, defaultTTL + 1),
    add(id, source.subarray(offset).toString("base64"), ch, defaultTTL + 9),
  ];
}

function* formats(): Plan {
  for (const [kind, data] of Object.entries({
    wav: wave(),
    mpeg: mp3,
    mp4: m4a,
    ogg,
    webm,
  })) {
    const declaration = { type: "audio/" + kind };
    const ch = kind === "wav" ? {} : named;
    // Sources checked 2026-12-18 · ws.buffer.lifecycle ws.buffer.format
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "audio/" + kind,
      life + " " + format,
      ch === named ? multiplex() : standard(),
      [
        open("rec", ch, declaration),
        ...splitAudio("rec", data, ch),
        consume("rec", ch),
        missing("rec", ch),
      ],
      "Each append is a separately encoded byte range. Decoded chunks together form one complete file.",
    );
    // Sources checked 2026-12-18 · ws.buffer.format
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/container-rate-" + kind, format, standard(), [
      control(
        newBuffer("rate", { ...declaration, sample_rate: 24000 }),
        error(
          "rate",
          "content.format.sample_rate",
          "Container audio does not accept a sample rate.",
        ),
      ),
    ]);
  }
  for (const rate of [8000, 16000, 24000, 44100, 48000]) {
    // Sources checked 2026-12-18 · ws.buffer.lifecycle ws.buffer.format
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/pcm-" + rate, life + " " + format, multiplex(), [
      open("raw", named, sampleType(rate)),
      ...splitAudio("raw", pcm(rate), named),
      consume("raw", named),
      missing("raw", named),
    ]);
  }
  for (const [tag, value] of Object.entries({
    low: sampleType(7999),
    high: sampleType(48001),
    fractional: sampleType(16000.5),
    absent: { type: "audio/pcm" },
    unknown: { type: "audio/flac" },
  }))
    // Sources checked 2026-12-18 · ws.buffer.format
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/format-" + tag, format, standard(), [
      control(
        newBuffer("record", value),
        error("record", "content.format", "Unsupported audio format."),
      ),
    ]);
  for (const [tag, value] of Object.entries({
    empty: "",
    url: uri("audio/pcm", pcm()),
    malformed: "not standard base64 ?",
    base64url: "--__",
  }))
    // Sources checked 2026-12-18 · ws.buffer.format
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/append-" + tag, format, standard(), [
      open("b"),
      control(
        append("b", value),
        error("b", "data", "Supply standard base64 audio bytes."),
      ),
    ]);
}

function* binding(): Plan {
  const input = [user([reference("a"), text("Compare with"), reference("b")])];
  // Sources checked 2026-12-18 · ws.buffer.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("audio/two-clips", life, standard(), [
    open("a"),
    open("b"),
    add("b", pcm(24000, 3200, 490)),
    add("a", pcm()),
    make("mixture", {}, { input }),
    missing("a"),
    missing("b"),
  ]);
  const frame = { ...reference("a"), format: raw };
  const unsupported = {
    direct: [reference("a")],
    assistant: [{ role: "assistant", content: [reference("a")] }],
    extra: [user([frame])],
    typed: [user([{ ...reference("a"), id: "file-1" }])],
    tool: [
      user(),
      lookup("test"),
      {
        type: "function_call_output",
        call_id: "call_test",
        output: [reference("a")],
      },
    ],
  };
  for (const [tag, input] of Object.entries(unsupported)) {
    // Sources checked 2026-12-18 · ws.buffer.scope
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "audio/location-" + tag,
      scope,
      standard(),
      [
        open("a"),
        add("a", pcm()),
        failure(
          ask({ input, ...(tag === "tool" ? { tools: [timeTool] } : {}) }),
          error("a", "input", "Invalid content reference.", defaultTTL + 8),
        ),
        consume("a"),
      ],
      "Validation fails before acceptance. The corrected request can still consume the buffer.",
    );
  }
  // Sources checked 2026-12-18 · ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("audio/removed", scope, standard(), [
    open("x"),
    add("x", pcm()),
    deleted("x"),
    missing("x"),
    open("x"),
    add("x", pcm()),
    consume("x"),
  ]);
  // Sources checked 2026-12-18 · ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain(
    "audio/expiry",
    scope,
    multiplex(),
    [
      open("x", named),
      add("x", pcm(), named, defaultTTL + 255),
      missing("x", named),
      control(
        remove("x"),
        error("x", "buffer_id", "The buffer has expired."),
        named,
      ),
    ],
    "The origin advances its synthetic clock past the renewed expiry. It tests error propagation without a five-minute delay.",
  );
  yield* bindingWrongLane();
}

function* bindingWrongLane(): Plan {
  // Sources checked 2026-12-18 · ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("audio/wrong-lane", scope, multiplex(), [
    open("x", named),
    add("x", pcm(), named),
    missing("x", second),
    control(
      append("x", pcm()),
      error("x", "buffer_id", "No buffer in this lane."),
      second,
    ),
    consume("x", named),
    missing("x", named),
  ]);
  // Sources checked 2026-12-18 · ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("audio/same-name", scope, multiplex(), [
    open("shared", named),
    open("shared", second),
    add("shared", pcm(), named),
    add("shared", pcm(24000, 3200, 500), second),
    make("second", second, question("shared")),
    make("first", named, question("shared")),
    missing("shared", second),
    missing("shared", named),
  ]);
  const other = { socket: "other", lane: "sounds" };
  // Sources checked 2026-12-18 · ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase("audio/socket-local", scope, multiplex(), [
    ...exchange("open", open("x", named)),
    ...exchange("bytes", add("x", pcm(), named)),
    ...exchange("miss", missing("x", other)),
    close("client", main),
    closed("client", main),
    ...exchange("old", missing("x", { socket: "after", lane: named.lane })),
  ]);
  const pending = consume("once", named);
  const work = held("read", pending);
  const reuse = open("once", named, raw, defaultTTL + 175);
  const acknowledgments = reuse.offered.feed!.frames;
  // Sources checked 2026-12-18 · ws.buffer.scope ws.buffer.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "audio/consume-at-acceptance",
    scope + " " + life,
    multiplex(),
    [
      ...exchange("prepare", open("once", named)),
      ...exchange("add", add("once", pcm(), named)),
      ...work.start,
      send("reuse", reuse.client),
      inspect("reuse", reuse.upstream),
      offer("reuse", reuse.offered),
      prefix("read", [...work.visible, ...acknowledgments]),
      check("reuse", ws(), "no-output"),
      offer("read", work.tail, "tail"),
      check(
        "read",
        stream("ws", [
          ...work.visible,
          ...acknowledgments,
          ...work.tail.feed!.frames,
        ]),
      ),
      ...exchange("delete", deleted("once", named)),
      ...exchange("again", missing("once", named)),
    ],
    "The server can reuse an identifier once the previous buffer has been consumed. The first response is still active.",
  );
}

function* disconnects(): Plan {
  const ch = { socket: "reopen", lane: named.lane };
  const id = "uncertain";
  const data = pcm(24000, 1800, 512);
  const client = message(scoped(append(id, data), named.lane), named);
  const noAck = same(client, stream("ws", [], { disconnect: true }), {
    control: "interrupted",
  });
  // Sources checked 2026-12-18 · ws.buffer.uncertain ws.buffer.scope
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase("audio/missing-ack", uncertain + " " + scope, multiplex(), [
    ...exchange("start", open(id, named)),
    ...exchange("chunk", noAck),
    quiet("provider", undefined, undefined, 250),
    ...exchange("missing", missing(id, ch)),
    ...exchange("new", open("fresh", ch)),
    ...exchange("restarted", add("fresh", data, ch)),
    ...exchange("onlyOnce", consume("fresh", ch)),
  ]);
  const bad = error(id, "data", "The append could not be confirmed.");
  // Sources checked 2026-12-18 · ws.buffer.uncertain
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase("audio/error-after-append", uncertain, multiplex(), [
    ...exchange("begin", open(id, named)),
    ...exchange("error", control(append(id, data), bad, named)),
    quiet("provider", undefined, undefined, 250),
  ]);
}

function* counts(): Plan {
  for (const id of ["b", "b".repeat(32)]) {
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/id-" + id.length, size, standard(), [
      open(id),
      add(id, pcm()),
      consume(id),
    ]);
  }
  for (const id of ["", "b".repeat(33)])
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/bad-id-" + id.length, size, standard(), [
      control(
        newBuffer(id, raw),
        error(id, "buffer_id", "Expected one to 32 characters."),
      ),
    ]);
  const lanes = Array.from({ length: 17 }, (_, i) =>
    i ? { lane: "audio-" + i } : {},
  );
  const live = lanes.slice(0, 16).map((ch, i) => open("clip" + i, ch));
  // Sources checked 2026-12-18 · ws.buffer.limits
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain(
    "audio/live-slots",
    size,
    multiplex(),
    [
      ...live,
      control(
        newBuffer("extra", raw),
        error("extra", "buffer_id", "No free buffer slot."),
        lanes[16],
      ),
      deleted("clip3", lanes[3]),
      open("extra", lanes[16]),
      add("extra", pcm(), lanes[16]),
      consume("extra", lanes[16]),
    ],
    "Sixteen live buffers share a connection, including one on the default lane.",
  );
  const pairs: Step[] = [];
  const active = [];
  for (let i = 0; i < 16; i++) {
    const id = "audio" + i;
    const phase = held("g" + i, consume(id, lanes[i]));
    active.push(phase);
    pairs.push(
      ...exchange("o" + i, open(id, lanes[i], raw, defaultTTL + 175)),
      ...exchange("a" + i, add(id, pcm(), lanes[i], defaultTTL + 175)),
      ...phase.start,
    );
  }
  const ch = lanes[16];
  const rejected = failure(
    ask(question("next")),
    error("next", "input", "Buffered response limit reached."),
    ch,
  );
  // Sources checked 2026-12-18 · ws.buffer.limits live.interleave
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "audio/in-flight-slots",
    size + " live.interleave",
    multiplex(),
    [
      ...pairs,
      ...exchange("open17", open("next", ch, raw, defaultTTL + 175)),
      ...exchange("add17", add("next", pcm(), ch, defaultTTL + 175)),
      ...exchange("denied", rejected),
      ...active[0].finish,
      ...exchange("accepted", consume("next", ch, 1)),
      ...active
        .slice(1)
        .reverse()
        .flatMap((a) => a.finish),
    ],
    "This origin refuses to accept another buffered response at capacity. It has not consumed the seventeenth recording.",
  );
}

function* byteLimits(): Plan {
  for (const n of [chunkSize - 2, chunkSize, chunkSize + 1, chunkSize + 2]) {
    const data = Buffer.alloc(n).toString("base64");
    const tail =
      n <= chunkSize
        ? [add("chunk", data), consume("chunk")]
        : [
            control(
              append("chunk", data),
              error("chunk", "data", "More than 256 KiB in an append."),
            ),
          ];
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain("audio/chunk-bytes-" + n, size, standard(), [
      open("chunk"),
      ...tail,
    ]);
  }
  for (const n of [controlSize - 1, controlSize, controlSize + 1]) {
    const value = append("json", pcm());
    const compact = JSON.stringify(value);
    const raw = compact + " ".repeat(n - Buffer.byteLength(compact));
    const step =
      n <= controlSize
        ? add("json", String(value.data))
        : control(
            value,
            error("json", "data", "The JSON control exceeds 512 KiB."),
          );
    step.client = { ...step.client, raw };
    if (n <= controlSize) step.upstream.maxMessageBytes = controlSize;
    else step.upstream.minMessageBytes = controlSize + 1;
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "audio/control-bytes-" + n,
      size,
      standard(),
      [open("json"), step],
      "A transparent relay can forward oversized JSON whitespace. For this strict byte probe, require the oversized message to reach the provider.",
    );
  }
  yield* byteLimitsAudio();
}

function* byteLimitsAudio(): Plan {
  const chunks = new Map<number, string>();
  const silent = (n: number) => {
    if (!chunks.has(n)) chunks.set(n, Buffer.alloc(n).toString("base64"));
    return chunks.get(n)!;
  };
  const data = (id: string, bytes: number, ch: Channel, timestamp?: number) => {
    const out: Pair[] = [];
    while (bytes > 0) {
      const n = Math.min(bytes, chunkSize);
      out.push(
        add(id, silent(n), ch, timestamp ?? defaultTTL + out.length + 1),
      );
      bytes -= n;
    }
    return out;
  };
  const maximumDuration = 20 * 60 * 8000 * 2;
  const prefix = Buffer.byteLength(uri("audio/pcm", ""));
  const maximumInline = (Math.floor((50 * 1024 * 1024 - prefix) / 4) * 3) & ~1;
  for (const [name, bytes, sampleRate] of [
    ["twenty-minutes", maximumDuration, 8000],
    ["url-size", maximumInline, 24000],
  ] as const) {
    const opening = open("large", named, sampleType(sampleRate));
    const filled = data("large", bytes, named);
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "audio/" + name,
      size,
      multiplex(),
      [opening, ...filled, consume("large", named)],
      "Silent PCM at the last complete sample within the documented bound.",
    );
    // Sources checked 2026-12-18 · ws.buffer.limits
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "audio/" + name + "-over",
      size,
      multiplex(),
      [
        opening,
        ...filled,
        control(
          append("large", silent(2)),
          error("large", "data", "Clip exceeds " + name + "."),
          named,
        ),
      ],
      "The final append adds one signed 16-bit sample. Earlier chunks are independently encoded.",
    );
  }
  const left = [open("held", named), ...data("held", 32 << 20, named)];
  const right = [
    open("live", second, raw, defaultTTL + 175),
    ...data("live", 32 << 20, second, defaultTTL + 175),
  ];
  const heldResponse = held("busy", consume("held", named));
  const over = control(
    append("live", silent(2)),
    error("live", "data", "Shared audio budget exceeded."),
    second,
  );
  // Sources checked 2026-12-18 · ws.buffer.limits ws.buffer.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "audio/shared-budget",
    size + " " + life,
    multiplex(),
    [
      ...left.flatMap((p, i) => exchange("left_" + i, p)),
      ...heldResponse.start,
      ...right.flatMap((p, i) => exchange("right_" + i, p)),
      ...exchange("over", over),
      ...heldResponse.finish,
      ...exchange("ready", open("another", second, raw, defaultTTL + 176)),
      ...exchange("new", add("another", pcm(), second, defaultTTL + 177)),
      ...exchange("discarded", deleted("live", second)),
      ...exchange("answer", consume("another", second, 2)),
    ],
    "An active buffered response and a live buffer account for 32 MiB each. The failed append is never retried.",
  );
}

export function* buffers(): Plan {
  yield* formats();
  yield* binding();
  yield* disconnects();
  yield* counts();
  yield* byteLimits();
}
