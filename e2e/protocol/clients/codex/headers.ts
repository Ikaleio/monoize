import { live, signal, type Headers, type Obj } from "../../contract";
import { type Generation, type Plan, dialogue } from "../../examples";
import {
  type Item,
  customItem,
  functionItem,
  outputMessage,
  reasoningItem,
  responses,
} from "../../fixtures/responses";
import { text, timed } from "../../responses/common";
import { codexModes, codexTarget } from "../codex-target";
import {
  answer,
  ascii,
  backend,
  basic,
  budget,
  current,
  excluded,
  excludedFields,
  identity,
  info,
  initial,
  instant,
  model,
  ordinary,
  pair,
  parent,
  preview,
  previousTurn,
  profile,
  proof,
  reading,
  received,
  reference,
  requestBody,
  secondTurn,
  sessionHeaders,
  state,
  traceparent,
  tracestate,
  userPrompt,
  windowId,
  type ClientOptions,
} from "./common";

const headersTag = "cx.headers.session";
const meta = "cx.metadata";
const reply = "cx.headers.reply";
const wire = "cx.http.wire";
const ws = "cx.ws.wire";
const notChild = ["x-codex-parent-thread-id", "x-openai-subagent"];

export function clientSnapshot(
  payload: Obj,
  extra: Headers = {},
  fields: Headers = {},
  compatibility?: Obj,
): ClientOptions {
  const { tool_namespaces_info: _tools, ...header } = payload;
  return {
    headers: {
      ...sessionHeaders,
      [info]: ascii(compatibility ?? header),
      ...extra,
    },
    metadata: { ...current, [info]: ascii(payload), ...fields },
  };
}

function* wireProfiles(): Plan {
  for (const compression of [false, true])
    for (const direct of [false, true]) {
      const config: ClientOptions = {
        direct,
        compression,
        absent: [...notChild, "x-codex-turn-state"],
      };
      const body = requestBody("sse", {}, config);
      const response = backend(body, [answer], proof, {
        replyHeaders: { ...received, "x-codex-turn-state": state },
        fragment: true,
      });
      const name =
        (compression ? "zstd" : "json") + (direct ? "-oauth" : "-base");
      // Sources checked 2026-12-18 · cx.http.wire cx.headers.session cx.headers.reply
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
      yield dialogue(
        "codex/http/" + name,
        wire + " " + headersTag + " " + reply,
        "sse",
        codexTarget(model, "sse", "sse"),
        [pair("sse", response, config)],
        "Both the OAuth path and a client-configured /v1 base lead to the Codex provider path.",
      );
    }
  yield* wireProfilesCxWire();
  const key = "fixture/custom-cache";
  // Sources checked 2026-12-18 · cx.headers.session
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "headers/custom-key",
    headersTag,
    { prompt_cache_key: key },
    {
      headers: { ...sessionHeaders, "x-openai-internal-codex-residency": "us" },
    },
  );
  // Sources checked 2026-12-18 · cx.headers.session
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* profile("headers/omit-key", headersTag, (mode) => {
    const body = requestBody(mode);
    delete body.prompt_cache_key;
    return backend(body);
  });
  const routing = "fixture-derived-route";
  // Sources checked 2026-12-18 · cx.headers.session cx.metadata
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  yield* basic(
    "headers/session-override",
    headersTag + " " + meta,
    { prompt_cache_key: routing },
    { headers: { ...sessionHeaders, "session-id": routing } },
    "The prompt key and session header use the override. The canonical session in turn metadata remains unchanged.",
  );
}

function* wireProfilesCxWire(): Plan {
  for (const direct of [false, true]) {
    const config: ClientOptions = {
      direct,
      headers: {
        ...sessionHeaders,
        "x-responsesapi-include-timing-metrics": "true",
      },
      metadata: {
        ...current,
        ws_request_header_traceparent: traceparent,
        ws_request_header_tracestate: tracestate,
      },
      absent: [...notChild, "x-codex-turn-state"],
    };
    const first = backend(requestBody("ws", {}, config), [answer], proof, {
      id: "resp_cx_wire",
      replyHeaders: {
        ...received,
        "x-codex-turn-state": state,
        "x-codex-websocket-max-message-bytes": "5242880",
      },
    });
    const second: ClientOptions = {
      ...config,
      timestamp: instant * 1000 + 5200,
      metadata: {
        ...current,
        turn_id: secondTurn,
        [info]: ascii({
          ...reference,
          turn_id: secondTurn,
          turn_started_at_unix_ms: instant * 1000 + 5000,
        }),
      },
    };
    const next = backend(
      requestBody(
        "ws",
        {
          previous_response_id: "resp_cx_wire",
          input: [
            { ...userPrompt, id: "msg_2", content: [text("Return trip?")] },
          ],
        },
        second,
      ),
      [
        outputMessage(["Return", " at 18:10."], "msg_next", {
          phase: "final_answer",
        }),
      ],
      live("Return", "18:10"),
      { id: "resp_cx_wire2", created: instant + 5.25, completed: instant + 7 },
    );
    // Sources checked 2026-12-18 · cx.ws.wire cx.headers.session cx.headers.reply cx.metadata.ws
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    yield dialogue(
      "codex/ws/" + (direct ? "oauth" : "base"),
      ws + " " + headersTag + " " + reply + " cx.metadata.ws",
      "ws",
      codexTarget(model, "ws", "ws"),
      [pair("ws", first, config), pair("ws", next, second)],
      "The upgrade uses first-turn headers. The second frame belongs to a new turn without the prior turn-state token.",
    );
  }
}

function* exclusions(): Plan {
  const custom = {
    type: "custom",
    name: "route",
    description: "Write the route.",
    format: {
      type: "grammar",
      syntax: "lark",
      definition: 'start: "North" " " "pier"',
    },
  };
  const reason = reasoningItem("rs_wire", [["Read", " the file."]], {
    encrypted_content: "gAAAAABfc2VlX29ubHlfZG9uZQ==",
    status: "completed",
  });
  reason.added.encrypted_content = "gAAAAA";
  const free = customItem("ctc_wire", "call_free", custom.name, [
    "North",
    " pier",
  ]);
  for (const [key, policy] of Object.entries({
    default: excluded,
    empty: "",
    deltas: "delta.sequence_number",
    encrypted: "reasoning.added.encrypted_content",
  })) {
    const config = {
      headers: { ...sessionHeaders, "x-codex-exclude-stream-fields": policy },
    };
    // Sources checked 2026-12-18 · cx.headers.exclude
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    yield* profile(
      "exclude/" + key,
      "cx.headers.exclude",
      (mode) => {
        const body = requestBody(mode, {
          tools: [custom],
          reasoning: { effort: "high", summary: "auto" },
        });
        const change = responses(
          body,
          [
            reason,
            outputMessage(["I found", " a route."], "msg_route", {
              phase: "commentary",
            }),
            free,
          ],
          live(signal("North", "arguments"), signal("pier", "arguments")),
          { usage: budget, complete: { end_turn: false } },
        );
        return excludedFields(change, policy);
      },
      config,
    );
  }
  // Sources checked 2026-12-18 · cx.headers.exclude cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile(
    "exclude/retain-attribution",
    "cx.headers.exclude cx.events.terminal",
    (mode) => {
      const usage = {
        ...budget,
        attribution: { example_class: "direct", units: "0.50" },
      };
      return excludedFields(
        responses(requestBody(mode), [answer], proof, {
          usage,
          complete: { end_turn: true },
        }),
        excluded,
        "tools",
      );
    },
    { headers: { ...sessionHeaders, "x-codex-exclude": "tools" } },
    "Attribution is an opaque server extension. The CLI negotiates whether to exclude it.",
  );
}

function* contexts(): Plan {
  yield* contextsMetadata();
  const { workspaces, payload, declaration } = contextsWorkspacesSetup();
  const search = {
    type: "tool_search",
    execution: "client",
    description: "Find a schedule tool.",
    parameters: {
      type: "object",
      properties: { query: { type: "string" } },
      required: ["query"],
      additionalProperties: false,
    },
  };
  const { tool_namespaces_info: _inventory, ...withoutTools } = payload;
  // Sources checked 2026-12-18 · cx.metadata cx.headers.session
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "metadata/workspace-ordinary",
    meta + " " + headersTag,
    { tools: [ordinary, declaration, search] },
    clientSnapshot(withoutTools),
  );
  for (const mode of codexModes) {
    const config =
      mode === "ws"
        ? clientSnapshot(
            payload,
            {},
            {
              ws_request_header_x_openai_internal_codex_responses_lite: "true",
            },
          )
        : clientSnapshot(payload, {
            "x-openai-internal-codex-responses-lite": "true",
          });
    const grouped = {
      type: "namespace",
      name: "functions",
      description: "",
      tools: [ordinary],
    };
    const prefix = {
      type: "additional_tools",
      id: "at_board",
      role: "developer",
      tools: [grouped, declaration, search],
    };
    const body = requestBody(
      mode,
      {
        parallel_tool_calls: false,
        reasoning: { effort: "high", context: "all_turns" },
        input: [prefix, ...initial],
      },
      config,
    );
    delete body.tools;
    // Sources checked 2026-12-18 · cx.metadata cx.lite cx.headers.session
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
    yield dialogue(
      "codex/metadata/workspace-lite/" + mode,
      meta + " cx.lite " + headersTag,
      mode,
      codexTarget(model, mode, mode),
      [pair(mode, backend(body), config)],
      "Lite inventory appears only inside the turn metadata string. The compatibility header omits it.",
    );
  }
  yield* contextsHeadersChild();
  const memoryId = "019b1036-a321-7894-9fa8-bd5444809db5";
  const memory = clientSnapshot(
    {
      request_kind: "memory",
      turn_id: memoryId,
      root_turn_id: memoryId,
      thread_source: "memory_consolidation",
      turn_trigger: "memory_consolidation",
      sandbox_mode: "read-only",
      workspaces,
    },
    {
      "x-openai-memgen-request": "true",
      "x-openai-subagent": "memory_consolidation",
    },
    {
      turn_id: memoryId,
      root_turn_id: memoryId,
      "x-openai-subagent": "memory_consolidation",
    },
  );
  // Sources checked 2026-12-18 · cx.metadata cx.headers.session
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "metadata/memory",
    meta + " " + headersTag,
    {},
    memory,
    "The memory-kind metadata payload omits thread identity while common top-level compatibility fields remain.",
  );
  yield* contextsMetadataReviewer();
}

function contextsWorkspacesSetup() {
  const project = {
    associated_remote_urls: {
      origin: "https://example.invalid/demo/repository",
    },
    latest_git_commit_hash: "89ab".repeat(10),
    has_changes: false,
  };
  const tools = {
    functions: {
      name: "functions",
      functions: {
        departure: {
          name: "departure",
          direct: true,
          code_mode_name: null,
          deferred: false,
          source: { kind: "harness" },
        },
      },
    },
    mcp__example: {
      name: "mcp__example",
      functions: {
        get_board: {
          name: "get_board",
          direct: true,
          code_mode_name: "mcp__example__get_board",
          deferred: true,
          source: { kind: "mcp", server_name: "example" },
        },
      },
    },
  };
  const workspaces = {
    "/examples/東京": project,
    "/examples/港口": { has_changes: true },
    "/examples/new": {},
  };
  const payload = {
    ...reference,
    workspaces,
    tool_namespaces_info: tools,
    sandbox: "seatbelt",
    sandbox_mode: "workspace-write",
    auto_review_enabled: true,
    node_repl_auto_review_required: false,
    node_repl_disabled: false,
    analytics_enabled: false,
    history_ingest_requested: true,
    turn_trigger: "user",
    codex_security_surface: "sdk",
    extension_sample: 'quoted "value" and 港',
  };
  const declaration = {
    type: "namespace",
    name: "mcp__example",
    description: "Tools for this sample.",
    tools: [{ ...ordinary, name: "get_board", defer_loading: true }],
  };
  return { workspaces, payload, declaration };
}

function* contextsMetadata(): Plan {
  for (const history_initialization of [
    "new",
    "cleared",
    "cold_resume",
    "warm_fork",
    "cold_fork",
    "supplied_history",
  ]) {
    const fork = history_initialization.endsWith("fork")
      ? {
          forked_from_thread_id: parent,
          forked_from_ordinal_exclusive: 51,
        }
      : {};
    const payload = { ...reference, history_initialization, ...fork };
    // Sources checked 2026-12-18 · cx.metadata
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
    yield* basic(
      "metadata/" + history_initialization,
      meta,
      {},
      clientSnapshot(payload),
    );
  }
}

function* contextsHeadersChild(): Plan {
  for (const subagent of [
    "review",
    "compact",
    "memory_consolidation",
    "collab_spawn",
    "custom_worker",
  ]) {
    const kind = subagent === "collab_spawn" ? "thread_spawn" : subagent;
    const lineage =
      subagent === "collab_spawn"
        ? {
            parent_thread_id: parent,
            parent_turn_id: previousTurn,
            root_turn_id: previousTurn,
          }
        : {};
    const frame = {
      ...reference,
      ...lineage,
      subagent_kind: kind,
      agent_name: "/root/check",
    };
    const flat: Headers = { "x-openai-subagent": subagent };
    const headers = { ...flat };
    if (subagent === "collab_spawn") {
      headers["x-codex-parent-thread-id"] = parent;
      flat["x-codex-parent-thread-id"] = parent;
      flat.parent_turn_id = previousTurn;
      flat.root_turn_id = previousTurn;
    }
    // Sources checked 2026-12-18 · cx.headers.session cx.metadata
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
    yield* basic(
      "headers/child-" + subagent,
      headersTag + " " + meta,
      {},
      clientSnapshot(frame, headers, flat),
    );
  }
  const policy = clientSnapshot(
    {
      ...reference,
      window_number: 2,
      window_id: windowId.slice(0, -1) + "2",
      context_window_id: "019b1037-2744-7dc0-8798-230c26cafcce",
    },
    { "x-codex-window-id": windowId.slice(0, -1) + "2" },
    { "x-codex-window-id": windowId.slice(0, -1) + "2" },
  );
  // Sources checked 2026-12-18 · cx.metadata
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  yield* basic("metadata/new-window", meta, {}, policy);
}

function* contextsMetadataReviewer(): Plan {
  const reviewer = clientSnapshot(
    { ...identity, guardian_recorded_items: true },
    { "x-codex-guardian": "reviewer" },
    { parent_response_id: "resp_being_reviewed" },
  );
  delete reviewer.headers!["x-codex-routing-hint"];
  reviewer.absent = ["x-codex-routing-hint"];
  // Sources checked 2026-12-18 · cx.metadata cx.headers.session
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "metadata/reviewer",
    meta + " " + headersTag,
    {},
    reviewer,
    "Review uses a parent response independent of previous_response_id. The request omits service tier and routing hint.",
  );
  const companion = {
    metadata: { ...current, guardian_credits_requested: "true" },
  };
  // Sources checked 2026-12-18 · cx.metadata
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
  yield* basic("metadata/credits", meta, {}, companion);
}

function* turnState(): Plan {
  const hold = functionItem("fc_table", "call_table", ordinary.name, [
    '{"port":"nor',
    'th"}',
  ]);
  for (const mode of codexModes) {
    const first = backend(requestBody(mode), [reading, hold], preview, {
      id: "resp_table",
      complete: { end_turn: false },
      replyHeaders: {
        ...received,
        ...(mode === "sse" ? { "x-codex-turn-state": state } : {}),
      },
      before:
        mode === "ws"
          ? [
              {
                type: "response.metadata",
                response_id: "resp_table",
                headers: { "X-Codex-Turn-State": [state] },
              },
            ]
          : [],
    });
    const result = {
      type: "function_call_output",
      id: "fco_table",
      call_id: "call_table",
      output: "09:35",
    };
    yield* turnStateRespRead(hold, mode, first, result);
  }
}

function* turnStateRespRead(
  hold: Item,
  mode: "sse" | "ws",
  first: Generation,
  result: { type: string; id: string; call_id: string; output: string },
): Plan {
  const config: ClientOptions =
    mode === "ws"
      ? {
          metadata: {
            ...current,
            "x-codex-turn-state": state,
            ws_request_header_oai_client_session: "synthetic-client-session",
          },
          timestamp: instant * 1000 + 5100,
        }
      : { headers: { ...sessionHeaders, "x-codex-turn-state": state } };
  const body = requestBody(
    mode,
    mode === "ws"
      ? { previous_response_id: "resp_table", input: [result] }
      : {
          input: [
            ...(first.body.input as Obj[]),
            reading.full,
            hold.full,
            result,
          ],
        },
    config,
  );
  const second = timed(
    backend(body, [answer], proof, {
      id: "resp_read",
      replyHeaders:
        mode === "sse"
          ? { ...received, "x-request-id": "req_cx_02" }
          : undefined,
    }),
    1,
  );
  const thirdConfig: ClientOptions = {
    timestamp: instant * 1000 + 10100,
    metadata: {
      ...current,
      turn_id: secondTurn,
      [info]: ascii({
        ...reference,
        turn_id: secondTurn,
        turn_started_at_unix_ms: instant * 1000 + 9400,
      }),
    },
    absent: ["x-codex-turn-state"],
  };
  if (mode === "sse")
    thirdConfig.headers = {
      ...sessionHeaders,
      [info]: thirdConfig.metadata![info],
    };
  const nextInput = {
    ...userPrompt,
    id: "msg_new",
    content: [text("Which pier?")],
  };
  const third = timed(
    backend(
      requestBody(
        mode,
        mode === "ws"
          ? { previous_response_id: "resp_read", input: [nextInput] }
          : {
              input: [
                ...(first.body.input as Obj[]),
                reading.full,
                hold.full,
                result,
                answer.full,
                nextInput,
              ],
            },
        thirdConfig,
      ),
      [
        outputMessage(["Pier", " four."], "msg_more", {
          phase: "final_answer",
        }),
      ],
      live("Pier", "four"),
      { id: "resp_end" },
    ),
    2,
  );
  // Sources checked 2026-12-18 · cx.headers.reply cx.headers.session cx.metadata.ws cx.delta cx.http.wire
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/requests/headers.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses.rs
  yield dialogue(
    "codex/state/" + mode,
    reply +
      " " +
      headersTag +
      (mode === "ws" ? " cx.metadata.ws cx.delta" : " cx.http.wire"),
    mode,
    codexTarget(model, mode, mode),
    [
      pair(mode, first, { absent: ["x-codex-turn-state"] }),
      pair(mode, second, config),
      pair(mode, third, thirdConfig),
    ],
    "The state token is scoped to one turn. Only the socket variant carries it in client_metadata.",
  );
}

export function* codexHeaders(): Plan {
  yield* wireProfiles();
  yield* exclusions();
  yield* contexts();
  yield* turnState();
  yield* bounded();
}

function* bounded(): Plan {
  const project = (origin: string) => ({
    ...reference,
    workspaces: {
      "/example/港口": {
        associated_remote_urls: { origin },
        latest_git_commit_hash: "ca".repeat(20),
        has_changes: false,
      },
    },
  });
  const start = "https://example.invalid/";
  const padding = 8096 - ascii(project(start)).length;
  const exact = project(start + "a".repeat(padding));
  // Sources checked 2026-12-18 · cx.metadata.bounds
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L636-L707
  yield* basic(
    "metadata/eight-k",
    "cx.metadata.bounds",
    {},
    clientSnapshot(exact),
    "The projected ASCII turn metadata is exactly 8096 bytes.",
  );
  const reduced = {
    ...reference,
    workspaces: {
      "/example/港口": {
        associated_remote_urls: {
          origin: start + "o".repeat(5000),
          upstream: "git@example.invalid:board.git",
        },
        has_changes: true,
      },
    },
  };
  // Sources checked 2026-12-18 · cx.metadata.bounds
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L636-L707
  yield* basic(
    "metadata/drop-whole-remote",
    "cx.metadata.bounds",
    {},
    clientSnapshot(reduced),
    "The CLI has dropped a second long URL. Preserve the complete remaining entries.",
  );
  const { [info]: _turn, ...upgrade } = sessionHeaders;
  const preconnected = {
    headers: upgrade,
    metadata: { ...current, [info]: ascii(exact) },
    absent: [info],
  };
  // Sources checked 2026-12-18 · cx.metadata.bounds cx.metadata.ws
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L636-L707
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield dialogue(
    "codex/ws/preconnected",
    "cx.metadata.bounds cx.metadata.ws",
    "ws",
    codexTarget(model, "ws", "ws"),
    [pair("ws", backend(requestBody("ws", {}, preconnected)), preconnected)],
    "The preconnected socket has no turn metadata header. The first actual frame supplies it.",
  );
}
