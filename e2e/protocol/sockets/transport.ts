import {
  json,
  live,
  signal,
  stream,
  ws,
  type Mode,
  type Pair,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  dialogue,
  generationReply,
  generationRequest,
  responsesTarget,
} from "../examples";
import { matches, oneOf, optional } from "../match";
import { openaiError } from "../fixtures/errors";
import {
  astra,
  assistant,
  customItem,
  functionItem,
  item,
  numbered,
  outputMessage,
  reasoningItem,
  refusal,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  answer,
  ask,
  developer,
  exampleParts,
  follow,
  input,
  instruction,
  result,
  timeTool,
  timed,
  user,
} from "../responses/common";
import { encrypted, reasoningUsage, stateless } from "../responses/reasoning";
import { picture, recording } from "../responses/media";
import { type Channel, api, problem } from "./common";

export const streamInput = ["sse", "ws"] as const;
export const prefer = responsesTarget(astra, "ws", {
  transport: "prefer_ws",
  continuation: true,
  auto_prefix: false,
});
const overHTTP = responsesTarget(astra, "sse");
const lane = { lane: "named" };
const httpTag = "ws.bridge.http";
const socketTag = "ws.bridge.socket";
const collectTag = "ws.bridge.json";

/** Both legs describe the same native events. Only the framing and explicitly authored request fields change. */
export function transport(
  down: Mode,
  up: "ws" | "sse",
  downWire: Generation,
  upWire = downWire,
  downstream: Interface = responsesAPI,
  upstream: Interface = responsesAPI,
): Pair {
  return {
    client: generationRequest(down, downstream, downWire),
    upstream: generationRequest(up, upstream, upWire),
    offered: generationReply(up, upstream, upWire),
    expected: generationReply(down, downstream, downWire),
    observation: down === "json" ? { control: "collect" } : upWire.gate,
  };
}

export function toSocket(
  mode: Mode,
  client: Generation,
  provider = client,
  ch: Channel = {},
  origin: Channel = {},
) {
  return transport(mode, "ws", client, provider, api(ch), api(origin));
}

export function toHTTP(
  client: Generation,
  provider = client,
  ch: Channel = {},
) {
  return transport("ws", "sse", client, provider, api(ch));
}

function* directions(): Plan {
  const first = outputMessage(["The answer", " follows."], "msg_preamble", {
    phase: "commentary",
  });
  const fn = functionItem("fc_remote", "call_remote", timeTool.name, [
    '{"port":"nor',
    'th"}',
  ]);
  const started = responses(
    input(
      [developer(), user(), encrypted, answer("msg_earlier"), user(follow)],
      {
        tools: [timeTool],
        instructions: instruction,
        ...stateless,
      },
    ),
    [first, fn],
    live(signal("nor", "arguments", 1), signal("th", "arguments", 1)),
    { id: "resp_remote", usage: reasoningUsage },
  );
  yield* directionsBridgeHttp(started);
}

function* directionsBridgeHttp(started: Generation): Plan {
  const rich = responses(
    input(
      [
        user([
          picture,
          recording,
          { type: "input_text", text: "Describe the board." },
        ]),
      ],
      {
        ...stateless,
        reasoning: { summary: "auto" },
      },
    ),
    [
      reasoningItem("rs_now", [["Compare", " both."]], {
        encrypted_content: "gAAAAABfdHJhbnNwb3J0",
      }),
      outputMessage(exampleParts, "msg_media", { phase: "final_answer" }),
    ],
    live(signal("Compare", "reasoning"), signal("Pier four", "text")),
    { usage: reasoningUsage },
  );
  const refused = responses(
    ask(),
    [assistant("msg_no", [refusal(["I cannot", " confirm."])])],
    live(signal("cannot", "refusal"), signal("confirm", "refusal")),
  );
  const raw = customItem("ctc_sample", "call_s", "note", [
    "day one",
    "\nday two",
  ]);
  const custom = responses(
    ask({ tools: [{ type: "custom", name: "note" }] }),
    [raw],
    live(signal("one", "arguments"), signal("two", "arguments")),
  );
  const partial = outputMessage(
    ["Partial answer", " before stop"],
    "msg_half",
    { status: "incomplete" },
  );
  const gate = live("Partial", "before stop");
  const failed = responses(ask(), [partial], gate, {
    status: "failed",
    error: { code: "server_error", message: "Lost." },
  });
  const truncated = responses(ask(), [partial], gate, {
    status: "incomplete",
    incomplete: "content_filter",
  });
  const extensions = respond(
    ask({
      metadata: { key: "value" },
      prompt_cache_key: "route-key",
      storage_routing: { routing_key: "store-key" },
    }),
    ["Body", " intact."],
    {
      common: { prompt_cache_key: "route-key" },
      complete: { provider_details: { nested: [0, false, null] } },
      streamOptions: { include_obfuscation: false },
      fragment: true,
    },
  );
  for (const [key, wire] of Object.entries({
    started,
    rich,
    refused,
    custom,
    failed,
    truncated,
    extensions,
  })) {
    // Sources checked 2026-12-18 · ws.bridge.http
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield dialogue("ws/bridge/http/" + key, httpTag, "ws", overHTTP, [
      toHTTP(wire, wire, lane),
    ]);
    const down = { ...wire, body: { ...wire.body, background: false } };
    // Sources checked 2026-12-18 · ws.bridge.socket
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield dialogue("ws/bridge/socket/" + key, socketTag, "sse", prefer, [
      toSocket("sse", down, wire),
    ]);
    const jsonOnly = {
      ...wire,
      body: { ...wire.body, stream: false },
      streamOptions: undefined,
    };
    const noOptions = { ...wire, streamOptions: undefined };
    // Sources checked 2026-12-18 · ws.bridge.json
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield dialogue(
      "ws/bridge/nonstream/" + key,
      collectTag,
      "json",
      prefer,
      [toSocket("json", jsonOnly, noOptions)],
      "Only the nonstreaming caller receives a collected result. The mock emits individual socket events.",
    );
  }
}

function* state(): Plan {
  const first = functionItem("fc_out", "call_out", timeTool.name, [
    '{"port":"nor',
    'th"}',
  ]);
  const history = [developer(), user()];
  const root = { tools: [timeTool], instructions: instruction };
  const suffix = [result("out"), user("Name the pier.")];
  const gate = live(signal("nor", "arguments"), signal("th", "arguments"));
  for (const store of [true, false]) {
    const options = {
      ...root,
      store,
      include: ["reasoning.encrypted_content"],
    };
    const original = responses(
      input(history, options),
      [item(encrypted), first],
      gate,
      { id: "resp_tool" },
    );
    const next = {
      tools: [timeTool],
      store,
      include: ["reasoning.encrypted_content"],
      instructions: "One sentence.",
    };
    const downstream = timed(
      respond(
        input(suffix, { ...next, previous_response_id: "resp_tool" }),
        exampleParts,
        { id: "resp_lookup", common: { previous_response_id: "resp_tool" } },
        "msg_updated",
      ),
      1,
    );
    const upstream = store
      ? downstream
      : timed(
          respond(
            input([...history, encrypted, first.full, ...suffix], next),
            exampleParts,
            { id: "resp_lookup", common: { previous_response_id: null } },
            "msg_updated",
          ),
          1,
        );
    // Sources checked 2026-12-18 · ws.bridge.http bridge.stored
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield dialogue(
      "ws/bridge/continuation-" + store,
      httpTag + " bridge.stored",
      "ws",
      overHTTP,
      [toHTTP(original, original, lane), toHTTP(downstream, upstream, lane)],
      store
        ? "The stored parent may cross the transport boundary."
        : "There is no remote stored parent. Restore the full prior input and output for the HTTP provider.",
    );
    if (store)
      // Sources checked 2026-12-18 · ws.bridge.socket bridge.stored
      // https://developers.openai.com/api/reference/resources/responses/websocket-events
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      // https://developers.openai.com/api/docs/guides/websocket-mode
      yield dialogue(
        "ws/bridge/stored-http-client",
        socketTag + " bridge.stored",
        "sse",
        prefer,
        [toSocket("sse", original), toSocket("sse", downstream)],
      );
  }
}

function* errors(): Plan {
  const base = ask({ store: false });
  for (const [status, type, code] of [
    [400, "invalid_request_error", "invalid_value"],
    [429, "rate_limit_error", "rate_limit_exceeded"],
    [503, "server_error", "overloaded"],
  ] as const) {
    const message = "Provider rejected this request.";
    const param = status === 400 ? "input" : null;
    const headers = {
      "x-request-id": "req_bridge_error",
      ...(status === 429 ? { "retry-after": "2" } : {}),
    };
    const clientError = openaiError(
      "json",
      message,
      param,
      code,
      status,
      type,
      headers,
    );
    const socketError = problem(code, param, message, status, {
      type,
      headers,
    });
    const wire = respond(base);
    const forward = toHTTP(wire, wire, lane);
    // Sources checked 2026-12-18 · ws.bridge.http
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield dialogue("ws/bridge/http-error-" + status, httpTag, "ws", overHTTP, [
      {
        ...forward,
        offered: clientError,
        expected: ws({ ...socketError, stream_id: lane.lane }),
        observation: { control: "rejected" },
      },
    ]);
    for (const mode of ["json", "sse"] as const) {
      const reverse = toSocket(mode, wire);
      // Sources checked 2026-12-18 · ws.bridge.json ws.bridge.socket
      // https://developers.openai.com/api/reference/resources/responses/websocket-events
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield dialogue(
        "ws/bridge/socket-error-" + mode + "-" + status,
        mode === "json" ? collectTag : socketTag,
        mode,
        prefer,
        [
          {
            ...reverse,
            offered: ws(socketError),
            expected: clientError,
            observation: { control: mode === "json" ? "collect" : "rejected" },
          },
        ],
      );
    }
  }
  const visible = respond(base, ["Already", " delivered"]);
  yield* errorsSocketFailure(visible);
}

function* errorsSocketFailure(visible: Generation): Plan {
  const prefix = visible.events.slice(
    0,
    visible.events.findIndex(
      (event) => event.type === "response.output_text.done",
    ),
  );
  const error = {
    code: "server_error",
    message: "No continuation.",
    param: null,
  };
  const http = {
    ...visible,
    events: numbered([...prefix, { type: "error", ...error }]),
  };
  const socket = {
    ...visible,
    events: numbered([
      ...prefix,
      problem(error.code, error.param, error.message, 500),
    ]),
  };
  // Sources checked 2026-12-18 · ws.bridge.socket live.failure
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    "ws/bridge/post-delta-socket-failure",
    socketTag + " live.failure",
    "sse",
    prefer,
    [toSocket("sse", http, socket)],
  );
  // Sources checked 2026-12-18 · ws.bridge.http live.failure
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    "ws/bridge/post-delta-http-failure",
    httpTag + " live.failure",
    "ws",
    overHTTP,
    [
      toHTTP(
        {
          ...visible,
          events: numbered([
            ...prefix,
            { type: "error", error: { ...error, type: "server_error" } },
          ]),
        },
        http,
        lane,
      ),
    ],
  );
  const jsonClient = toSocket("json", visible);
  // Sources checked 2026-12-18 · ws.bridge.json
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield dialogue(
    "ws/bridge/uncommitted-json",
    collectTag,
    "json",
    prefer,
    [
      {
        ...jsonClient,
        offered: stream(
          "ws",
          generationReply("ws", responsesAPI, { ...visible, events: prefix })
            .feed!.frames,
          {
            disconnect: true,
          },
        ),
        expected: json(
          {
            error: {
              type: oneOf("server_error", "upstream_error"),
              code: optional(oneOf(matches(".+"), null)),
              param: optional(null),
              message: matches(".+"),
            },
          },
          502,
        ),
        observation: { control: "collect" },
      },
    ],
    "Explicit gateway diagnostic for a truncated provider response. Partial text cannot become a successful JSON response.",
  );
}

export function* transportCases(): Plan {
  yield* directions();
  yield* state();
  yield* errors();
}
