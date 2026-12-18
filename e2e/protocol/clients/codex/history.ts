import { live, signal, type Obj } from "../../contract";
import { type Plan, dialogue } from "../../examples";
import { png, pngURI, uri, wave } from "../../fixtures/media";
import {
  customItem,
  functionItem,
  item,
  outputMessage,
  reasoningItem,
} from "../../fixtures/responses";
import { text } from "../../responses/common";
import { codexTarget, type CodexMode } from "../codex-target";
import {
  another,
  answer,
  backend,
  basic,
  current,
  dev,
  initial,
  internal,
  model,
  ordinary,
  pair,
  profile,
  proof,
  reference,
  requestBody,
  sessionHeaders,
  turnId,
  userPrompt,
  type ClientOptions,
} from "./common";
import { clientSnapshot } from "./headers";

const messages = "cx.history.messages";
const opaque = "cx.history.encrypted";
const media = "cx.history.media";
const tools = "cx.history.tools";
const provenance = "cx.provenance";
const include = ["reasoning.encrypted_content", "output.encrypted_content"];
const clockAt = { turn_id: turnId, create_time: 1_798_000_118.123456 };
export const chat = (
  role: string,
  id: string,
  content: Obj[],
  extra: Obj = {},
) => ({
  type: "message",
  role,
  id,
  content,
  ...extra,
});
const plain = {
  type: "output_text",
  text: "North at 09:35.",
  annotations: [],
  logprobs: [],
};
const cited = {
  ...plain,
  annotations: [
    {
      type: "url_citation",
      url: "https://example.invalid/north",
      title: "North",
      start_index: 0,
      end_index: 5,
    },
  ],
  logprobs: [
    {
      token: "North",
      bytes: [78, 111, 114, 116, 104],
      logprob: -0.27,
      top_logprobs: [],
    },
  ],
};
const commentary = chat("assistant", "msg_comment", [cited], {
  status: "completed",
  phase: "commentary",
  encrypted_content: "cipher_comment",
  [internal]: clockAt,
});
const partial = chat("assistant", "msg_part", [plain], {
  status: "completed",
  phase: "partial_answer",
  encrypted_content: "cipher_partial",
  [internal]: { ...clockAt, create_time: 1_798_000_118.617 },
});
const final = chat("assistant", "msg_final", [plain], {
  phase: "final_answer",
  status: "completed",
  encrypted_content: "cipher_final",
  [internal]: { ...clockAt, create_time: 1_798_000_119.44 },
});
const conclusion = {
  type: "reasoning",
  id: "rs_saved",
  summary: [{ type: "summary_text", text: "Use the board." }],
  content: null,
  encrypted_content: "cipher_reasoning",
  [internal]: clockAt,
};
export const call = {
  id: "fc_lookup",
  type: "function_call",
  call_id: "call_table",
  name: ordinary.name,
  arguments: '{"port": "north"}',
  status: "completed",
  encrypted_content: "cipher_lookup",
};
export const record = {
  id: "fco_lookup",
  type: "function_call_output",
  call_id: call.call_id,
  output: "09:35",
};
const protectedPart = {
  type: "encrypted_content",
  encrypted_content: "cipher_output",
};
export const free = {
  type: "custom",
  name: "edit_board",
  description: "Write one CSV entry.",
  format: {
    type: "grammar",
    syntax: "lark",
    definition: 'start: WORD "," NUMBER\nWORD: /[A-Za-z]+/\nNUMBER: /[0-9]+/',
  },
};
const raw = {
  type: "custom_tool_call",
  name: free.name,
  id: "ctc_text",
  call_id: "call_text",
  status: "completed",
  input: "north,575",
  encrypted_content: "cipher_custom",
};
const rawResult = {
  type: "custom_tool_call_output",
  id: "ctco_reply",
  call_id: raw.call_id,
  name: free.name,
  output: "Saved",
};
const search = {
  type: "tool_search",
  execution: "client",
  description: "Find the example tool.",
  parameters: {
    type: "object",
    properties: { query: { type: "string" }, limit: { type: "number" } },
    required: ["query"],
    additionalProperties: false,
  },
};
export const ns = {
  type: "namespace",
  name: "mcp__harbor",
  description: "Look up port information.",
  tools: [{ ...ordinary, defer_loading: true }],
};
const web = {
  type: "web_search",
  external_web_access: true,
  indexed_web_access: true,
  search_content_types: ["text", "image"],
  filters: { allowed_domains: ["example.invalid"] },
  search_context_size: "medium",
  user_location: {
    type: "approximate",
    country: "US",
    city: "Seattle",
    region: "WA",
    timezone: "America/Los_Angeles",
  },
};

function* history(): Plan {
  const first = {
    ...userPrompt,
    [internal]: { ...clockAt, content_item_kinds: ["user.text"] },
  };
  const block = [...initial, conclusion, commentary, partial, final, another];
  // Sources checked 2026-12-18 · cx.history.messages cx.history.encrypted
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/phases", messages + " " + opaque, {
    input: [dev, first, ...block.slice(2)],
    include,
  });
  // Sources checked 2026-12-18 · cx.history.messages
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic(
    "history/omitted-ids",
    messages,
    {
      input: [
        dev,
        { type: "message", role: "user", content: [text("Question")] },
        { type: "message", role: "assistant", content: [plain] },
        another,
      ],
    },
    {},
    "The CLI retains prefixed response IDs. Invalid local IDs are absent on its wire.",
  );
  // Sources checked 2026-12-18 · cx.history.messages
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/no-phase", messages, {
    input: [dev, userPrompt, chat("assistant", "msg_0", [plain]), another],
  });
  const msg = outputMessage(["North", " at 09:35."], "msg_final", {
    phase: "final_answer",
    encrypted_content: "cipher_final",
    [internal]: { ...clockAt, content_token_count: 37 },
  });
  // Sources checked 2026-12-18 · cx.provenance cx.history.messages
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/item_metadata.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs#L1080-L1130
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* profile(
    "history/producer-count",
    provenance + " " + messages,
    (mode) =>
      backend(requestBody(mode, { include }), [msg], live("North", "09:35")),
  );
  // Sources checked 2026-12-18 · cx.provenance cx.history.messages
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/item_metadata.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs#L1080-L1130
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic(
    "history/replay-no-producer-count",
    provenance + " " + messages,
    { input: [...initial, final, another], include },
    {},
    "The CLI does not serialize a producer-only token count into replay. The gateway does not remove it on its behalf.",
  );
  for (const [label, value] of Object.entries({
    empty: { summary: [], content: null, encrypted_content: null },
    summarized: {
      summary: [{ type: "summary_text", text: "Use the schedule." }],
      content: null,
    },
    raw: { content: [{ type: "reasoning_text", text: "Synthetic content." }] },
    mixed: {
      content: [
        { type: "reasoning_text", text: "Check." },
        { type: "text", text: "Board." },
      ],
    },
  }))
    // Sources checked 2026-12-18 · cx.history.encrypted
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield* basic("history/reasoning-" + label, opaque, {
      input: [
        ...initial,
        { ...conclusion, ...value },
        commentary,
        call,
        record,
        final,
        another,
      ],
      include,
    });
  yield* historyOpaque();
}

function* historyOpaque(): Plan {
  const protectedCall = {
    ...call,
    arguments: '{"port":"opaque_value"}',
    encrypted_function_args: ["port"],
  };
  for (const [label, values] of Object.entries({
    selected: [protectedCall, { ...record, output: [protectedPart] }],
    none: [
      { ...call, encrypted_function_args: [] },
      { ...record, output: [text("Public part."), protectedPart] },
    ],
    missing: [call, record],
    custom: [raw, { ...rawResult, output: [protectedPart] }],
  }))
    // Sources checked 2026-12-18 · cx.history.encrypted cx.history.tools
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
    yield* basic("history/opaque-" + label, opaque + " " + tools, {
      input: [...initial, conclusion, commentary, ...values, final, another],
      include,
      tools: [ordinary, free],
    });
  const restored = [
    ...initial,
    conclusion,
    commentary,
    protectedCall,
    record,
    final,
    another,
  ];
  // Sources checked 2026-12-18 · cx.history.encrypted
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic(
    "history/replay-disabled",
    opaque,
    { input: restored, include: ["reasoning.encrypted_content"] },
    {},
    "Previously retained ciphertext is replayable even when the new request does not ask for output ciphertext.",
  );
  const messagesByAgent = [
    {
      type: "agent_message",
      id: "amsg_a",
      author: "/root/board",
      recipient: "/root",
      content: [protectedPart],
    },
    {
      type: "agent_message",
      id: "amsg_b",
      author: "/root",
      recipient: "/root/board",
      content: [text("Done.")],
    },
    {
      type: "agent_message",
      id: "amsg_c",
      author: "/root/board",
      recipient: "/root",
      content: [
        text("Entry"),
        { ...protectedPart, encrypted_content: "cipher_child" },
      ],
      [internal]: clockAt,
    },
  ];
  // Sources checked 2026-12-18 · cx.history.encrypted cx.history.messages
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/agent-messages", opaque + " " + messages, {
    input: [...initial, ...messagesByAgent, another],
    include,
  });
  // Sources checked 2026-12-18 · cx.history.encrypted
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* profile("history/generated-encrypted", opaque, (mode) => {
    const thought = reasoningItem("rs_encrypt", [["Read", " the timetable."]], {
      encrypted_content: "cipher_complete",
      content: null,
    });
    const protectedItem = functionItem(
      "fc_new",
      "call_secure",
      ordinary.name,
      ['{"port":"enc', 'rypted"}'],
      {
        encrypted_function_args: ["port"],
        encrypted_content: "cipher_private",
      },
    );
    return backend(
      requestBody(mode, {
        include,
        reasoning: { effort: "high", summary: "auto" },
      }),
      [thought, protectedItem],
      live(signal("Read", "reasoning"), signal("timetable", "reasoning")),
      { complete: { end_turn: false } },
    );
  });
}

function* invocation(): Plan {
  const found = {
    type: "tool_search_call",
    execution: "client",
    id: "ts_find",
    call_id: "call_find",
    status: "completed",
    arguments: { query: "harbor", limit: 3 },
    encrypted_content: "cipher_search",
  };
  const loaded = {
    type: "tool_search_output",
    execution: "client",
    id: "tso_find",
    call_id: found.call_id,
    status: "completed",
    tools: [ns],
  };
  const localCall = { ...call, namespace: ns.name };
  const localResult = { ...record, name: ordinary.name, namespace: ns.name };
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/deferred", tools, {
    tools: [search, ns],
    input: [...initial, found, loaded, localCall, localResult, final, another],
  });
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/no-match", tools, {
    tools: [search, ns],
    input: [...initial, found, { ...loaded, tools: [] }, final, another],
  });
  const immediate = {
    ...ns,
    tools: [{ ...ordinary, defer_loading: false }, free],
  };
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/namespace", tools, {
    tools: [immediate],
    input: [
      ...initial,
      { ...raw, namespace: ns.name },
      rawResult,
      localCall,
      localResult,
    ],
  });
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("history/deferred-custom", tools, {
    tools: [search, { ...free, defer_loading: true }],
  });
  yield* invocationCustomDelta();
  const bare = {
    type: "function_call_output",
    output: "09:35",
    name: ordinary.name,
    namespace: ns.name,
  };
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic(
    "history/name-only-output",
    tools,
    { input: [...initial, localCall, bare], tools: [immediate] },
    {},
    "A compatibility probe for the optional call ID in the CLI's input union.",
  );
}

function* invocationCustomDelta(): Plan {
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* profile("history/custom-delta", tools, (mode) =>
    backend(
      requestBody(mode, { tools: [free] }),
      [
        customItem(raw.id, raw.call_id, free.name, ["north,", "575"], {
          status: "completed",
          encrypted_content: "cipher_custom",
        }),
      ],
      live(signal("north", "arguments"), signal("575", "arguments")),
      { complete: { end_turn: false } },
    ),
  );
  const action = {
    type: "exec",
    command: ["printf", "North"],
    env: { LANG: "C" },
    timeout_ms: 1000,
    user: null,
    working_directory: "/example",
  };
  const local = {
    type: "local_shell_call",
    call_id: "call_old",
    id: "lsc_saved",
    status: "completed",
    encrypted_content: "cipher_exec",
    action,
  };
  // Sources checked 2026-12-18 · cx.history.tools
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic(
    "history/local-shell",
    tools,
    {
      input: [
        ...initial,
        local,
        { ...record, call_id: local.call_id, output: "North" },
        another,
      ],
    },
    {},
    "The client can deserialize previous local shell items. It need not advertise the legacy tool.",
  );
  const actions = [
    { type: "search", query: "north" },
    { type: "search", queries: ["north pier", "return pier"] },
    { type: "open_page", url: "https://example.invalid/" },
    { type: "find_in_page", url: "https://example.invalid/", pattern: "board" },
  ];
  const rows = actions.map((action, i) => ({
    type: "web_search_call",
    action,
    status: "completed",
    id: "ws_" + i,
    encrypted_content: "cipher_web_" + i,
  }));
  const { indexed_web_access: _flag, ...liveWeb } = web;
  for (const [tag, tool] of Object.entries({
    live: liveWeb,
    cached: { ...liveWeb, external_web_access: false },
    indexed: web,
  })) {
    // Sources checked 2026-12-18 · cx.history.tools
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield* basic("history/web-" + tag, tools, {
      input: [...initial, ...rows, final, another],
      tools: [tool],
    });
  }
}

function* attachments(): Plan {
  const embedded = { type: "input_image", image_url: pngURI(png(1, 256)) };
  const imageFile = { type: "input_image", file_id: "file-cx-image" };
  const audio = { type: "input_audio", audio_url: uri("audio/wav", wave()) };
  const recording = { type: "input_audio", file_id: "file-cx-audio" };
  for (const detail of ["auto", "low", "high", "original", undefined]) {
    const part = detail ? { ...embedded, detail } : embedded;
    const request = {
      ...userPrompt,
      content: [text("Review."), part, audio, imageFile, recording],
    };
    // Sources checked 2026-12-18 · cx.history.media
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield* basic("media/inputs-" + detail, media, { input: [dev, request] });
    // Sources checked 2026-12-18 · cx.history.media
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield* basic("media/return-" + detail, media, {
      input: [
        ...initial,
        call,
        {
          ...record,
          output: [text("Attachment"), part, audio, recording, imageFile],
        },
      ],
    });
  }
  // Sources checked 2026-12-18 · cx.history.media
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("media/custom", media, {
    input: [
      ...initial,
      raw,
      { ...rawResult, output: [recording, text("Result"), imageFile] },
    ],
    tools: [free],
  });
  const generated = {
    type: "image_generation_call",
    id: "ig_cx_pic",
    status: "completed",
    result: png(2, 256),
    encrypted_content: "cipher_image",
    revised_prompt: "A route sign.",
  };
  // Sources checked 2026-12-18 · cx.history.media
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* basic("media/replay-generated", media, {
    input: [...initial, generated, final, another],
    include,
  });
  // Sources checked 2026-12-18 · cx.history.media
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* profile("media/generated", media, (mode) =>
    backend(requestBody(mode), [item(generated), answer], proof),
  );
}

const liteFlag = "x-openai-internal-codex-responses-lite";
const virtualLite = "ws_request_header_x_openai_internal_codex_responses_lite";
export function liteClient(mode: CodexMode, base: ClientOptions = {}) {
  const config = {
    ...base,
    headers: {
      ...(base.headers ?? sessionHeaders),
      ...(mode === "sse" ? { [liteFlag]: "true" } : {}),
    },
    metadata: {
      ...(base.metadata ?? current),
      ...(mode === "ws" ? { [virtualLite]: "true" } : {}),
    },
  };
  return config;
}
export const grouped = {
  type: "namespace",
  name: "functions",
  description: "",
  tools: [
    ordinary,
    free,
    { ...ordinary, name: "wait", description: "Wait for the sample." },
  ],
};
export const additional = {
  type: "additional_tools",
  role: "developer",
  id: "at_group",
  tools: [grouped, ns, search],
};
const origin = (type: string, extra: Obj = {}) => ({
  provenance: { type, ...extra },
});
const base = {
  ...dev,
  [internal]: {
    content_item_kinds: ["model.base_instructions"],
    content_item_metadata: [origin("harness", { hook: false })],
  },
};
const user = {
  ...userPrompt,
  [internal]: {
    ...clockAt,
    content_item_kinds: ["user.text"],
    content_item_metadata: [origin("user")],
  },
};
const project = chat("user", "msg_project", [text("Project conventions.")], {
  [internal]: {
    content_item_kinds: ["agents_md.instructions"],
    content_item_metadata: [origin("agents_md")],
  },
});
const guidance = chat(
  "developer",
  "msg_custom_instructions",
  [
    text("Primary instructions."),
    text("Additional constraints."),
    text("Skill usage."),
    text("Hook result."),
    text("Unknown origin."),
    text("Clock result."),
    text("Remote tool note."),
    text("Tool context."),
  ],
  {
    [internal]: {
      ...clockAt,
      content_item_kinds: [
        "generic.developer_instructions",
        "managed_config.developer_instructions",
        "skills.catalog",
        "hooks.additional_context",
        "unknown",
        "current_time.reminder",
        "tool.note",
        "tool.note",
      ],
      content_item_metadata: [
        origin("developer_instructions", {
          from_additional_requirements: false,
        }),
        origin("developer_instructions", {
          from_additional_requirements: true,
        }),
        origin("skills"),
        origin("harness", { hook: true }),
        origin("unknown"),
        origin("tool", { namespace: "clock" }),
        origin("tool", { namespace: ns.name }),
        origin("tool"),
      ],
    },
  },
);

export function liteBody(
  mode: CodexMode,
  input: Obj[],
  config: ClientOptions = {},
  extra: Obj = {},
) {
  const body = requestBody(
    mode,
    {
      input,
      parallel_tool_calls: false,
      reasoning: { context: "all_turns", effort: "high" },
    },
    liteClient(mode, config),
  );
  delete body.tools;
  return { ...body, ...extra };
}

function* lite(): Plan {
  const cap = "cx.lite";
  const capBoth = cap + " " + provenance;
  const notice = liteNoticeSetup();
  for (const mode of ["ws", "sse"] as const) {
    const config = liteClient(mode);
    for (const [name, items] of Object.entries({
      grouped: [additional, base, user],
      empty: [base, user],
      metadata: [additional, base, guidance, project, user],
      standalone: [notice, base, guidance, user],
    })) {
      const body = liteBody(mode, items);
      // Sources checked 2026-12-18 · cx.lite cx.provenance cx.metadata.ws
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/item_metadata.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs#L1080-L1130
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
      yield dialogue(
        "codex/lite/" + name + "/" + mode,
        capBoth + (mode === "ws" ? " cx.metadata.ws" : ""),
        mode,
        codexTarget(model, mode, mode),
        [pair(mode, backend(body), config)],
        "The Lite provider receives namespaced definitions ahead of the instruction item. The sample schemas are synthetic.",
      );
    }
    const pic = { type: "input_image", image_url: pngURI(png(1, 256)) };
    const pictured = liteBody(mode, [
      additional,
      base,
      {
        ...user,
        content: [pic],
        [internal]: {
          content_item_kinds: ["user.image"],
          content_item_metadata: [origin("user")],
        },
      },
      call,
      { ...record, output: [pic] },
      raw,
      { ...rawResult, output: [pic] },
    ]);
    // Sources checked 2026-12-18 · cx.lite cx.history.media
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield dialogue(
      "codex/lite/media-" + mode,
      cap + " " + media,
      mode,
      codexTarget(model, mode, mode),
      [pair(mode, backend(pictured), config)],
    );
    const inner = {
      ...call,
      namespace: ns.name,
      encrypted_function_args: ["port"],
    };
    const replay = liteBody(
      mode,
      [
        { ...additional, id: "at_only_group", tools: [grouped] },
        base,
        user,
        inner,
        { ...record, output: [protectedPart] },
        another,
      ],
      config,
      { tools: [ns] },
    );
    // Sources checked 2026-12-18 · cx.lite cx.history.encrypted
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield dialogue(
      "codex/lite/deferred-replay/" + mode,
      cap + " " + opaque,
      mode,
      codexTarget(model, mode, mode),
      [pair(mode, backend(replay), config)],
      "An encrypted historical call requires a matching deferred tool on this frame.",
    );
  }
  const classic = {
    ...dev,
    [internal]: { content_item_kinds: ["model.base_instructions"] },
  };
  // Sources checked 2026-12-18 · cx.lite cx.provenance
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/item_metadata.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs#L1080-L1130
  yield* basic(
    "lite/off",
    capBoth,
    {
      input: [classic, userPrompt],
      tools: [ordinary, free, ns, search],
      reasoning: { effort: "high" },
    },
    { absent: [liteFlag] },
    "On the ordinary path, content_item_kinds survives without content_item_metadata.",
  );
}

function liteNoticeSetup() {
  const webNs = {
    type: "namespace",
    name: "web",
    description: "Search example sources.",
    tools: [
      {
        type: "function",
        name: "run",
        description: "Look up a page.",
        strict: false,
        parameters: {
          type: "object",
          properties: { q: { type: "string" } },
          required: ["q"],
          additionalProperties: false,
        },
      },
    ],
  };
  const imageNs = {
    type: "namespace",
    name: "image_gen",
    description: "Use the example image tool.",
    tools: [
      {
        type: "function",
        name: "imagegen",
        strict: false,
        description: "Request one picture.",
        parameters: {
          type: "object",
          properties: { prompt: { type: "string" } },
          required: ["prompt"],
          additionalProperties: false,
        },
      },
    ],
  };
  const notice = {
    type: "additional_tools",
    role: "developer",
    id: "at_with_servers",
    tools: [webNs, grouped, imageNs, ns, search],
  };
  return notice;
}

function* compaction(): Plan {
  const tag = "cx.compaction";
  const compact = {
    type: "compaction",
    id: "cmp_saved",
    encrypted_content: "cipher_for_compaction",
  };
  const context = {
    type: "context_compaction",
    id: "cc_cx",
    encrypted_content: "cipher_context_compaction",
  };
  const trigger = { type: "compaction_trigger" };
  const old = [...initial, conclusion, commentary, call, record, final];
  for (const [key, change] of Object.entries({
    manual: {
      trigger: "manual",
      reason: "user_requested",
      phase: "standalone_turn",
    },
    prepare: { trigger: "auto", reason: "model_downshift", phase: "pre_turn" },
    active: { trigger: "auto", reason: "context_limit", phase: "mid_turn" },
    settings: {
      trigger: "auto",
      reason: "comp_hash_changed",
      phase: "pre_turn",
    },
    later: { trigger: "auto", reason: "context_limit", phase: "post_turn" },
  })) {
    const compaction = {
      ...change,
      implementation: "responses_compaction_v2",
      strategy: "memento",
    };
    const config = clientSnapshot(
      {
        ...reference,
        request_kind: "compaction",
        compaction,
        root_turn_id: turnId,
      },
      {},
      { root_turn_id: turnId },
    );
    // Sources checked 2026-12-18 · cx.compaction cx.metadata
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/compact_remote_v2_attempt.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
    yield* profile(
      "compact/" + key,
      tag + " cx.metadata",
      (mode) => {
        const body = requestBody(mode, { input: [...old, trigger] }, config);
        return backend(body, [item(compact)], { control: "terminal-only" });
      },
      config,
      "A remote compaction emits one opaque result. The following ordinary turn has its own output gate.",
    );
    if (key === "manual")
      for (const mode of ["ws", "sse"] as const) {
        const compressed = liteBody(
          mode,
          [additional, base, user, final, trigger],
          config,
        );
        // Sources checked 2026-12-18 · cx.compaction cx.lite
        // Codex CLI 0.178.0 · OAuth client and wire types.
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/compact_remote_v2_attempt.rs
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
        yield dialogue(
          "codex/compact/lite/" + mode,
          tag + " cx.lite",
          mode,
          codexTarget(model, mode, mode),
          [
            pair(
              mode,
              backend(compressed, [item(compact)], {
                control: "terminal-only",
              }),
              liteClient(mode, config),
            ),
          ],
          "The Lite compaction request preserves the Lite transport contract and produces one encrypted item.",
        );
      }
  }
  for (const [tag, entry] of Object.entries({
    automatic: compact,
    historical: { ...compact, type: "compaction_summary" },
    context,
    unencrypted: { type: "context_compaction", id: "cc_older" },
  }))
    // Sources checked 2026-12-18 · cx.compaction
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/compact_remote_v2_attempt.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
    yield* basic(
      "compact/replay-" + tag,
      "cx.compaction",
      { input: [dev, entry, another] },
      {},
      tag === "historical"
        ? "Legacy alias accepted during deserialization. The current CLI serializes compaction."
        : undefined,
    );
  // Sources checked 2026-12-18 · cx.compaction
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/compact_remote_v2_attempt.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  yield* profile("compact/with-output", tag, (mode) =>
    backend(requestBody(mode), [item(context), answer], proof),
  );
}

export function* codexHistory(): Plan {
  yield* history();
  yield* invocation();
  yield* attachments();
  yield* lite();
  yield* compaction();
}
