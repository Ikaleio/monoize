import {
  json,
  live,
  specimen,
  ws,
  type Obj,
  type Pair,
  type Target,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  dialogue,
  generationRequest,
  noUpstream,
  responsesTarget,
} from "../examples";
import {
  codexAPI,
  codexModes,
  codexPath,
  codexTarget,
  type CodexMode,
} from "../clients/codex-target";
import {
  astra,
  functionItem,
  item,
  outputMessage,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import { matches, oneOf, optional } from "../match";
import { ask, input, result, text, timeTool, timed } from "../responses/common";
import { clockSettings } from "../responses/persistent";
import { encrypted, reasoningUsage } from "../responses/reasoning";
import { chain, held, socketCase } from "./common";
import { transport } from "./transport";

const modes = codexModes;
const privateTag = "bridge.codex.http";
const crossTag = "bridge.codex.standard";
const session = "0194a973-b85f-7197-af5d-dfae16c90c96";
const threadId = "0194a973-b85f-7197-af5d-dfae16c90c97";
const clientHeaders = {
  originator: "codex_cli_rs",
  "session-id": session,
  "thread-id": threadId,
};
const clientMetadata = {
  session_id: session,
  thread_id: threadId,
  turn_id: "turn1",
  "x-codex-window-id": "window-fixture",
  "x-codex-turn-metadata": '{"turn_id":"turn1"}',
};
const controls = {
  tools: [timeTool],
  tool_choice: "auto",
  parallel_tool_calls: true,
  reasoning: { effort: "high" },
  store: false,
  include: ["reasoning.encrypted_content"],
  text: { verbosity: "low" },
  prompt_cache_key: session,
};
const dev = {
  type: "message",
  role: "developer",
  content: [text("Report the time at the north pier.")],
};
const question = {
  type: "message",
  role: "user",
  content: [text("Find the next departure.")],
};
const history = [dev, question];
const call = functionItem("fc_dialect", "call_lookup", "departure", [
  '{"port":"nor',
  'th"}',
]);
const preview = outputMessage(["Reading", " the sample."], "msg_preamble", {
  phase: "commentary",
});
const gate = live("Reading", "sample.");
const keys = {
  reasoning: controls.reasoning,
  text: controls.text,
  prompt_cache_key: session,
};
const standard = input(history, controls);
const privateBody = {
  ...standard,
  stream: true,
  client_metadata: clientMetadata,
};
const exposed = { ...controls, model: astra, stream: true, input: history };
const content = [item(encrypted), preview, call];

const turn = (body: Obj) =>
  responses(body, content, gate, {
    id: "resp_bridge",
    common: keys,
    usage: reasoningUsage,
  });
function destination(
  mode: CodexMode,
  native = false,
  socket = "upstream",
): Interface {
  return { ...codexAPI(mode, native ? clientHeaders : {}, true), socket };
}
function client(mode: CodexMode): Interface {
  return { ...codexAPI(mode, clientHeaders), socket: "client" };
}

function* codexTransport(): Plan {
  for (const down of modes) {
    const up = down === "ws" ? "sse" : "ws";
    const target = codexTarget(astra, down, up);
    const tag =
      privateTag + (down === "ws" ? " ws.bridge.http" : " ws.bridge.socket");
    const body = {
      ...privateBody,
      request_country: "JP",
      prompt_cache_options: { ttl: "30m" },
    };
    const local = turn(body);
    const remote = turn(body);
    const first = transport(
      down,
      up,
      local,
      remote,
      client(down),
      destination(up, true),
    );
    if (up === "sse") first.upstream.absentHeaders = ["openai-beta"];
    // Sources checked 2026-12-18 · bridge.codex.http ws.bridge.http ws.bridge.socket
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield dialogue("ws/bridge/codex/" + down, tag, down, target, [first]);
    const terminal = respond(
      { ...body, reasoning: { effort: "disabled" } },
      ["Saved", " between contexts."],
      {
        id: "resp_private",
        common: { ...keys, reasoning: { effort: "disabled" } },
      },
    );
    const extension = {
      type: "response.metadata",
      response_id: "resp_private",
      headers: { "x-codex-turn-state": "state_next" },
    };
    const wire: Generation = {
      ...terminal,
      events: [
        terminal.events[0],
        extension,
        ...terminal.events
          .slice(1)
          .map(({ sequence_number: _n, ...rest }) => rest),
      ],
    };
    const preserve = transport(
      down,
      up,
      wire,
      wire,
      client(down),
      destination(up, true),
    );
    if (up === "sse") preserve.upstream.absentHeaders = ["openai-beta"];
    // Sources checked 2026-12-18 · bridge.codex.http ws.bridge.http ws.bridge.socket
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield dialogue("ws/bridge/codex-preserve/" + down, tag, down, target, [
      preserve,
    ]);
  }
  yield* codexTransportRespReturned();
}

function* codexTransportRespReturned(): Plan {
  const from = client("ws");
  const to = destination("sse", true);
  const target = codexTarget(astra, "ws", "sse");
  const returned = { "x-codex-turn-state": "opaque-route" };
  const marked = turn(privateBody);
  marked.events.splice(1, 0, {
    type: "response.metadata",
    response_id: "resp_bridge",
    headers: returned,
  });
  const initial = transport(
    "ws",
    "sse",
    marked,
    { ...marked, replyHeaders: returned },
    from,
    to,
  );
  const change = { ...clientMetadata, ...returned };
  const delta = [result("lookup")];
  const clientBody = {
    ...privateBody,
    client_metadata: change,
    previous_response_id: "resp_bridge",
    input: delta,
  };
  const upstreamBody = {
    ...privateBody,
    client_metadata: clientMetadata,
    input: [...history, encrypted, preview.full, call.full, ...delta],
  };
  const answer = (body: Obj, parent: string | null) =>
    timed(
      respond(
        body,
        ["North", " at 09:35."],
        {
          id: "resp_returned",
          common: { ...keys, previous_response_id: parent },
        },
        "msg_final",
      ),
      1,
    );
  const second = transport(
    "ws",
    "sse",
    answer(clientBody, "resp_bridge"),
    answer(upstreamBody, null),
    from,
    {
      ...to,
      headers: { ...clientHeaders, ...returned },
    },
  );
  for (const pair of [initial, second])
    pair.upstream.absentHeaders = ["openai-beta"];
  // Sources checked 2026-12-18 · bridge.codex.http bridge.stored
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield dialogue(
    "ws/bridge/codex-replay",
    privateTag + " bridge.stored",
    "ws",
    target,
    [initial, second],
  );
  const http = client("sse");
  const socket = destination("ws", true);
  const reverse = transport("sse", "ws", marked, marked, http, socket);
  const next = transport(
    "sse",
    "ws",
    answer(upstreamBody, null),
    answer({ ...upstreamBody, client_metadata: change }, null),
    { ...http, headers: { ...clientHeaders, ...returned } },
    socket,
  );
  // Sources checked 2026-12-18 · bridge.codex.http
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield dialogue(
    "ws/bridge/codex-state-to-ws",
    privateTag,
    "sse",
    codexTarget(astra, "sse", "ws"),
    [reverse, next],
  );
}

function translate(
  down: CodexMode,
  up: CodexMode,
  toCodex: boolean,
  lane = "caller",
  socket = "outgoing",
): { pair: Pair; target: Target } {
  const publicDown: Interface = {
    ...responsesAPI,
    ...(down === "ws" ? { lane, socket: "one" } : {}),
  };
  const publicUp: Interface = { ...responsesAPI, socket };
  const origin = toCodex ? destination(up, false, socket) : publicUp;
  const source = toCodex
    ? publicDown
    : {
        ...client(down),
        headers: {
          ...client(down).headers,
          "chatgpt-account-id": "synthetic-selector",
          "x-codex-turn-state": "no-leak",
          "x-codex-exclude": "tools",
          "x-codex-exclude-stream-fields": "delta.sequence_number",
        },
      };
  const publicWire = turn(standard);
  const privateWire = turn(toCodex ? exposed : privateBody);
  if (toCodex) {
    const result = {
      ...privateWire.result,
      end_turn: false,
      usage: { ...reasoningUsage, codex_rollout_budget_units: 0.35 },
    };
    privateWire.result = result;
    privateWire.events = [
      privateWire.events[0],
      {
        type: "response.metadata",
        response_id: "resp_bridge",
        headers: { "x-codex-turn-state": "server_private" },
      },
      ...privateWire.events.slice(1, -1),
      { ...privateWire.events.at(-1)!, response: result },
    ];
  }
  const pair = transport(
    down,
    up,
    toCodex ? publicWire : privateWire,
    toCodex ? privateWire : publicWire,
    source,
    origin,
  );
  if (!toCodex)
    pair.upstream.absentHeaders = [
      "openai-beta",
      "session-id",
      "thread-id",
      "originator",
      "chatgpt-account-id",
      "x-codex-turn-state",
      "x-codex-exclude",
      "x-codex-exclude-stream-fields",
    ];
  const target = toCodex
    ? codexTarget(astra, down, up)
    : responsesTarget(astra, up, {
        transport:
          up === "ws" ? (down === "ws" ? "follow" : "prefer_ws") : "http",
      });
  return { pair, target };
}

function* conversion(): Plan {
  for (const down of modes)
    for (const up of modes)
      for (const codex of [true, false]) {
        const tag = codex
          ? "standard-" + down + "-to-codex-" + up
          : "codex-" + down + "-to-standard-" + up;
        const { pair, target } = translate(down, up, codex);
        const covers =
          down === "ws" && up === "ws"
            ? crossTag + " ws.bridge.dialects"
            : crossTag;
        // Sources checked 2026-12-18 · bridge.codex.standard ws.bridge.dialects
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L407-L510
        // https://developers.openai.com/api/reference/resources/responses/methods/create
        // https://developers.openai.com/api/reference/resources/responses/websocket-events
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
        yield dialogue(
          "ws/bridge/" + tag,
          covers,
          down,
          target,
          [pair],
          "The input and output items are shared. Keep socket negotiation, origin headers and client metadata within their dialect.",
        );
      }
  const a = translate("ws", "ws", true, "north", "privateA");
  const down = { ...responsesAPI, lane: "south", socket: "one" };
  const up = destination("ws", false, "privateB");
  const south = (body: Obj) =>
    respond(
      body,
      ["Other", " job."],
      { common: keys, id: "resp_private_b" },
      "msg_other",
    );
  const b = transport("ws", "ws", south(standard), south(exposed), down, up);
  const one = held("first", a.pair);
  const two = held("second", b);
  // Sources checked 2026-12-18 · ws.bridge.dialects live.interleave
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "bridge/multiplex-to-codex",
    "ws.bridge.dialects live.interleave",
    a.target,
    [...one.start, ...two.start, ...two.finish, ...one.finish],
    "Two downstream lanes require independent private sockets because the Codex create envelope has no lane field.",
  );
}

function* incompatible(): Plan {
  const refused = {
    type: "invalid_request_error",
    message: matches(
      "[Pp]ersist|[Cc]lock|[Dd]eadline|[Ee]ffort|disabled|持久|截止",
    ),
    param: optional(oneOf(null, matches(".+"))),
    code: optional(oneOf(null, matches(".+"))),
  };
  for (const mode of modes)
    for (const codex of [false, true]) {
      const target = codex
        ? codexTarget(astra, mode, mode)
        : responsesTarget(astra, mode);
      const body = codex
        ? ask({ ...clockSettings, store: false })
        : {
            ...privateBody,
            client_metadata: {
              ...clientMetadata,
              "x-codex-turn-metadata": JSON.stringify({
                turn_id: "turn1",
                reasoning_effort: "persistent",
              }),
            },
            reasoning: { effort: "disabled" },
            input: [
              {
                ...dev,
                content: [
                  text(
                    "<developer_instructions>Finish before 2026-12-18 14:03:00 UTC.</developer_instructions>",
                  ),
                ],
              },
              question,
            ],
          };
      const request = generationRequest(
        mode,
        codex ? responsesAPI : client(mode),
        { body },
      );
      const expected =
        mode === "ws"
          ? ws({ type: "error", status: 400, error: refused })
          : json({ error: refused }, 400);
      // Sources checked 2026-12-18 · bridge.unsupported
      // https://developers.openai.com/api/docs/guides/persistent-reasoning
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
      yield specimen(
        "ws/bridge/no-silent-persistent-" +
          (codex ? "hosted" : "private") +
          "-" +
          mode,
        "bridge.unsupported",
        mode,
        target,
        noUpstream("incompatible", request, expected),
        "This strict profile requires an explicit error when client-owned timing and the hosted clock cannot be preserved.",
      );
    }
  const ch = { ...destination("ws", false), path: codexPath };
  const provider = turn(exposed);
  const privateInput = {
    ...standard,
    input: [
      ...history,
      {
        type: "function_call",
        id: "fc_task",
        call_id: "call_task",
        name: timeTool.name,
        arguments: '{"port":"north"}',
      },
      result("task"),
    ],
  };
  const publicWire = { ...provider, body: privateInput };
  const upstreamWire = {
    ...provider,
    body: { ...exposed, input: privateInput.input },
  };
  const pair = transport(
    "ws",
    "ws",
    publicWire,
    upstreamWire,
    responsesAPI,
    ch,
  );
  // Sources checked 2026-12-18 · ws.bridge.dialects
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "bridge/common-fields",
    "ws.bridge.dialects",
    codexTarget(astra, "ws", "ws"),
    [pair],
  );
}

export function* dialects(): Plan {
  yield* codexTransport();
  yield* conversion();
  yield* incompatible();
}
