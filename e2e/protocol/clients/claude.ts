import { both, live, signal, type Headers, type Obj } from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  nativeGeneration,
  route,
  variants,
} from "../examples";
import {
  type Block,
  type MessageOptions,
  legacyVersion,
  textBlock,
  thoughtBlock,
  toolBlock,
} from "../fixtures/messages";
import {
  assistantTurn,
  bill,
  content,
  lastOpus,
  plain,
  rawSignature,
  redacted,
  sse,
  thought,
  toolResult,
  user,
  words,
} from "../messages/common";

export const oauth = "oauth-2025-04-20";
const head =
  "claude-code-20250219,oauth-2025-04-20,interleaved-thinking-2025-05-14,context-management-2025-06-27,prompt-caching-scope-2026-01-05";
const tail =
  "thinking-binding-controls-2026-08-01,extended-cache-ttl-2025-04-11,cache-diagnosis-2026-04-07";
const common = "tool-provenance-2026-10-26,thinking-token-count-2026-05-13";
export const observed318 = [
  head,
  "per-turn-control-2026-07-01,mid-conversation-tool-changes-2026-07-01",
  common,
  "mid-conversation-system-clear-at-2026-08-21,effort-2025-11-24",
  tail,
].join(",");
export const observed322 = [head, common, tail].join(",");
export const essential = "claude-code-20250219," + oauth;
export const session = "8e0749da-ff82-4d3b-be4b-c27260d0fcb7";
export const promptId = "5b48dc82-99f8-49de-a664-3aa94ebca073";
export const previousId = "msg_01CcEarlier";
export const query = "/v1/messages?beta=true";

export function clientId(n: number) {
  return "72dc9941-d4a8-414b-8c23-" + String(n).padStart(12, "0");
}

/** All identifiers, proof-shaped data and account fields are synthetic. See spec/clients.md. */
export function api(
  version: string,
  betas: string,
  more: Headers = {},
  path = query,
  index = 1,
  encoding?: "gzip",
): Interface {
  return {
    family: "messages",
    path,
    auth: "bearer",
    encoding,
    headers: {
      accept: "application/json",
      "anthropic-version": legacyVersion,
      "anthropic-beta": betas,
      "anthropic-dangerous-direct-browser-access": "true",
      "user-agent": "claude-cli/" + version + " (external, sdk-cli)",
      "x-app": "cli",
      "x-claude-code-session-id": session,
      "x-client-request-id": clientId(index),
      "x-stainless-arch": "arm64",
      "x-stainless-lang": "js",
      "x-stainless-os": "MacOS",
      "x-stainless-package-version": "0.128.0",
      "x-stainless-retry-count": "0",
      "x-stainless-runtime": "node",
      "x-stainless-runtime-version": "v26.12.1",
      "x-stainless-timeout": "600",
      ...more,
    },
  };
}

export function metadata(extra: Obj = {}) {
  return {
    user_id: JSON.stringify({
      device_id: "ae".repeat(32),
      account_uuid: "7dffb6dc-6ebf-482e-827c-0d1e5f7ace0c",
      session_id: session,
      ...extra,
    }),
  };
}

export const scoped = { type: "ephemeral", ttl: "1h", scope: "global" };
export const local = { type: "ephemeral", ttl: "1h" };

export function instructions(version: string) {
  return [
    {
      type: "text",
      text:
        "x-anthropic-billing-header: cc_version=" +
        version +
        ".abc; cc_entrypoint=sdk-cli; cch=00000; cc_prompt_id=" +
        promptId +
        ";",
    },
    { type: "text", text: "You are a synthetic coding assistant." },
    {
      type: "text",
      text: "Read the provided example.\nPreserve blanks.  \n",
      cache_control: scoped,
    },
    {
      type: "text",
      text: "Local project convention.  Use the sample timetable.",
      cache_control: local,
    },
  ];
}

export const fields = {
  model: lastOpus,
  max_tokens: 128000,
  metadata: metadata(),
  thinking: { type: "adaptive", display: "omitted" },
  output_config: { effort: "medium" },
};
const history = [
  {
    role: "user",
    content: [
      {
        type: "text",
        text: "Report one timetable entry.",
        cache_control: local,
      },
    ],
  },
];
export const ccRequest = (extra: Obj = {}, version = "2.1.318") => ({
  ...fields,
  system: instructions(version),
  tools: [],
  messages: history,
  context_management: {
    edits: [{ type: "clear_thinking_20251015", keep: "all" }],
  },
  diagnostics: { previous_message_id: null },
  ...extra,
});
export const read = {
  name: "Read",
  description: "Read a named example.",
  input_schema: {
    type: "object",
    properties: { file_path: { type: "string" } },
    required: ["file_path"],
    additionalProperties: false,
  },
};
export const readUse = {
  type: "tool_use",
  name: read.name,
  id: "toolu_01ccRead",
  input: { file_path: "time.txt" },
};
export const readResult = {
  type: "tool_result",
  tool_use_id: readUse.id,
  content: "North 09:35",
};

export const mainHeaders = {
  "x-claude-code-prompt-id": promptId,
  "x-claude-code-request-class": "main",
  "x-claude-code-sandy-plover": "[]",
};

export function boundText(
  input: Obj,
  options: MessageOptions = {},
  pieces = words,
) {
  return plain(
    input,
    { ...options, common: { input_transformations: [], ...options.common } },
    pieces,
  );
}

function observed(old: boolean) {
  const version = old ? "2.1.322" : "2.1.318";
  const { output_config: _effort, ...prior } = ccRequest({}, version);
  const input = old
    ? {
        ...prior,
        model: "claude-sonnet-4-5",
        max_tokens: 32000,
        thinking: { type: "enabled", display: "omitted", budget_tokens: 31999 },
      }
    : ccRequest();
  const estimated = thoughtBlock([""], rawSignature);
  estimated.changes[0].estimated_tokens = null;
  const wire = content(
    input,
    [estimated, textBlock(words)],
    live("next ferry", "09:35"),
    {
      common: { input_transformations: [] },
      usage: bill(209, 197, {
        output_tokens_details: { thinking_tokens: 165 },
        cache_read_input_tokens: 8192,
      }),
      deltaUsage: {
        output_tokens: 197,
        output_tokens_details: { thinking_tokens: 165 },
      },
      replyHeaders: { "request-id": "req_01observed" },
    },
  );
  wire.events.splice(1, 0, { type: "ping" });
  return sse(
    "cc/oauth-" + version,
    "cc.oauth cc.attribution cc.metadata cc.sandy " +
      (old ? "cc.legacy" : "cc.adaptive"),
    wire,
    api(version, old ? observed322 : observed318, mainHeaders),
    "Release-specific OAuth request shape with synthetic text, metadata and opaque IDs. The response exercises the client parser.",
  );
}

function* hintCases(): Plan {
  const sub = { "x-claude-code-agent-id": "agent_001carriage" };
  const nested = { ...sub, "x-claude-code-parent-agent-id": "agent_002track" };
  const prompts: Record<string, Headers> = {
    main: mainHeaders,
    auxiliary: { "x-claude-code-request-class": "auxiliary" },
    workflow: {
      ...sub,
      "x-claude-code-request-class": "workflow",
      "x-claude-code-prompt-id": promptId,
    },
    side: { ...nested, "x-claude-code-request-class": "auxiliary" },
  };
  for (const type of [
    "Explore",
    "Plan",
    "general-purpose",
    "custom",
    "teammate",
    "fork",
  ]) {
    prompts["sub-" + type] = {
      ...nested,
      "x-claude-code-agent-type": type,
      "x-claude-code-request-class": "subagent",
      "x-claude-code-prompt-id": promptId,
    };
  }
  for (const trigger of ["manual", "auto", "reactive"]) {
    prompts["compact-" + trigger] = {
      "x-claude-code-request-class": "compaction",
      "x-cc-compaction-request": trigger,
      "x-claude-code-compaction": trigger,
    };
    prompts["after-" + trigger] = {
      ...mainHeaders,
      "x-cc-context-compacted": trigger,
      "x-claude-code-context-compacted": trigger,
    };
  }
  for (const [tag, headers] of Object.entries(prompts)) {
    const key = tag.startsWith("sub-")
      ? { parent_session_id: clientId(31) }
      : {};
    const input = ccRequest({ metadata: metadata(key) });
    const wire = boundText(input);
    const cc = api("2.1.318", observed318, headers);
    // Sources checked 2026-12-18 · cc.hints cc.metadata
    // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
    // Claude Code 2.1.316 macOS arm64 · bundled 172.js (module starts at executable byte 254130531), 512.js byte 1543268.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* variants(
      "cc/hints/" + tag,
      "cc.hints cc.metadata",
      ["sse"] as const,
      route("messages", lastOpus),
      (mode) => {
        const pair = nativeGeneration(mode, cc, wire);
        const absentHeaders = [
          "x-claude-code-parent-agent-id",
          "x-claude-code-agent-type",
          "x-claude-code-agent-id",
          "x-claude-code-prompt-id",
          "x-claude-code-compaction",
          "x-claude-code-context-compacted",
          "x-claude-code-prev-tool-durations",
        ].filter((name) => !(name in headers));
        return { ...pair, upstream: { ...pair.upstream, absentHeaders } };
      },
    );
  }
  for (const [tag, extra] of Object.entries({
    entry: { cc_entrypoint: "sdk-cli" },
    checking: { cc_entrypoint: "sdk-cli", fallback_check: 1 },
  })) {
    const input = ccRequest({ metadata: metadata(extra) }, "2.1.352");
    // Sources checked 2026-12-18 · cc.metadata
    // Claude Code 2.1.352 profile · gateway guide, metadata.user_id and cc_entrypoint (2.1.346+).
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.352
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* sse(
      "cc/metadata-" + tag,
      "cc.metadata",
      plain(input),
      api("2.1.352", essential, {
        "x-claude-code-request-class": tag === "entry" ? "main" : "auxiliary",
      }),
      "Gateway entrypoint metadata from 2.1.346 or later. Do not add it to older OAuth requests.",
    );
  }
}

function* hintsForTools(): Plan {
  const encoded =
    "Read=8;Write%20note=0;Read=1;catalog%3Bv2%3D%25%2C%E8%88%B9=712";
  const limit = Array.from({ length: 32 }, (_, i) => "Read=" + i).join(";");
  const sample = ccRequest({
    tools: [read],
    messages: [user, assistantTurn([readUse]), toolResult([readResult])],
  });
  for (const [tag, value] of Object.entries({
    escaped: encoded,
    limit,
    repeated: "Read=17;Read=11",
  })) {
    // Sources checked 2026-12-18 · cc.hints
    // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
    // Claude Code 2.1.316 macOS arm64 · bundled 172.js (module starts at executable byte 254130531), 512.js byte 1543268.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* sse(
      "cc/durations-" + tag,
      "cc.hints",
      boundText(sample),
      api("2.1.318", observed318, {
        ...mainHeaders,
        "x-claude-code-prev-tool-durations": value,
      }),
    );
  }
  const overflow = [
    { name: "unreadable-tools-used-before-summary" },
    ...Array.from({ length: 63 }, (_, n) => ({
      name: "mcp__clock__sample_" + n,
    })),
  ];
  const plovers = {
    omit: undefined,
    empty: "[]",
    one: '[{"name":"Read"}]',
    unicode: '[{"name":"Read"},{"name":"mcp__\\u5317\\u5cb8"}]',
    full: JSON.stringify(overflow),
    escaped: '[{"name":"mcp__time__a\\\\b"}]',
    longest: JSON.stringify([{ name: "a".repeat(256) }]),
  };
  for (const [tag, value] of Object.entries(plovers)) {
    const apiHeaders = {
      "x-claude-code-request-class": "main",
      ...(value !== undefined ? { "x-claude-code-sandy-plover": value } : {}),
    };
    // Sources checked 2026-12-18 · cc.sandy
    // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
    // Claude Code 2.1.316 macOS arm64 · bundled 243.js bytes 251299 (ny) and 251802 (df).
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* variants(
      "cc/sandy/" + tag,
      "cc.sandy",
      ["sse"] as const,
      route("messages", lastOpus),
      (mode) => {
        const pair = nativeGeneration(
          mode,
          api("2.1.318", observed318, apiHeaders),
          boundText(sample),
        );
        return value !== undefined
          ? pair
          : {
              ...pair,
              upstream: {
                ...pair.upstream,
                absentHeaders: ["x-claude-code-sandy-plover"],
              },
            };
      },
    );
  }
}

function* extension(): Plan {
  const body = ccRequest(
    {
      wire_extension: { nested: [null, "", false], signature: "opaque" },
      tool_provenance: { source: "fixture" },
      tool_call_token: "not-a-credential",
    },
    "2.1.352",
  );
  const names = "tool-provenance-2026-10-26,tool-call-token-2026-12-09";
  // Sources checked 2026-12-18 · cc.extensions
  // Claude Code 2.1.352 macOS arm64 · literals at file bytes 79914270 and 79919123. Values are synthetic.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.352
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* sse(
    "cc/extensions",
    "cc.extensions",
    plain(body),
    api("2.1.352", essential + "," + names, {
      ...mainHeaders,
      "anthropic-fixture-extension": "x1",
      "x-claude-code-upload-lane": "fixture",
      "x-claude-code-upload-ahead": "opaque",
      "x-claude-code-auxiliary-type": "fixture",
    }),
    "[INFERENCE] Only these private names are established by release literals. The fixture values probe extension retention.",
  );
  const transient = ccRequest({
    tools: [read],
    messages: [
      user,
      assistantTurn([thought, redacted, readUse]),
      toolResult([readResult]),
      {
        role: "system",
        content: [{ type: "text", text: "This turn only." }],
        clear_at: "next_user_message",
      },
    ],
  });
  // Sources checked 2026-12-18 · cc.adaptive cc.tools
  // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // Claude Code 2.1.316 macOS arm64 · bundled 149.js byte 155455 (clear_at).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* sse(
    "cc/temporary-system",
    "cc.adaptive cc.tools",
    boundText(transient),
    api("2.1.318", observed318, mainHeaders),
  );
  yield* extensionMidEffort();
  const tools = [{ ...read, type: "custom" }];
  const change = {
    type: "tool_addition",
    tool: {
      type: "tool_definition",
      definition: { ...read, name: "ReadNext" },
    },
  };
  const changed = ccRequest(
    { tools, messages: [user, { role: "system", content: [change] }] },
    "2.1.352",
  );
  // Sources checked 2026-12-18 · cc.tools
  // Claude Code 2.1.352 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.352
  // Claude Code 2.1.316 macOS arm64 · bundled 149.js byte 154667 (inline tools).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* sse(
    "cc/inlined-definition",
    "cc.tools",
    plain(changed),
    api("2.1.352", essential + ",inline-tools-2026-09-15", mainHeaders),
  );
}

function* extensionMidEffort(): Plan {
  const entry = { type: "tool_reference", name: "mcp__schedule__list" };
  const dynamic = { ...read, name: entry.name, defer_loading: true };
  const additive = { type: "tool_addition", tool: entry };
  const input = ccRequest({
    tools: [read, dynamic],
    messages: [
      user,
      { role: "system", content: [additive] },
      assistantTurn([{ type: "text", text: "Ready." }]),
      { role: "system", content: [], output_config: { effort: "high" } },
      { role: "user", content: "Read again." },
    ],
  });
  // Sources checked 2026-12-18 · cc.adaptive cc.tools
  // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // Claude Code 2.1.316 macOS arm64 · bundled 149.js bytes 154500 and 154603 (turn control and tool changes).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* sse(
    "cc/mid-effort",
    "cc.adaptive cc.tools",
    boundText(input),
    api("2.1.318", observed318, mainHeaders),
  );
  const result = {
    ...readResult,
    content: [{ type: "tool_reference", tool_name: dynamic.name }],
  };
  const config = ccRequest({
    tools: [
      { ...read, strict: true },
      { ...dynamic, eager_input_streaming: true },
    ],
    messages: [user, assistantTurn([thought, readUse]), toolResult([result])],
    thinking: {
      type: "adaptive",
      block_binding: { prefix_mismatch_behavior: "drop_block" },
      display: "updates",
    },
    output_config: {
      effort: "high",
      task_budget: { type: "tokens", total: 58000, remaining: 47181 },
    },
  });
  const use = toolBlock(
    "toolu_02cc",
    dynamic.name,
    { file_path: "schedule-2026.txt" },
    ['{"file_path":"schedule', '-2026.txt"}'],
    { caller: { type: "direct" } },
  );
  const blocks: Block[] = [
    thoughtBlock(["Searching the sample."], "cHJvZ3Jlc3M="),
    use,
  ];
  blocks[0].changes[0].estimated_tokens = null;
  // Sources checked 2026-12-18 · cc.tools cc.adaptive
  // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // Claude Code 2.1.316 macOS arm64 · bundled 149.js bytes 153410–153462, 153550 and 155223 (search, budget and display).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* sse(
    "cc/discovered",
    "cc.tools cc.adaptive",
    content(
      config,
      blocks,
      live(
        signal("schedule", "arguments", 1),
        signal("2026.txt", "arguments", 1),
      ),
      {
        stop: "tool_use",
        common: { input_transformations: [] },
      },
    ),
    api(
      "2.1.318",
      observed318 +
        ",thinking-display-updates-2026-08-18,task-budgets-2026-03-13",
      mainHeaders,
    ),
  );
}

export function ccBoth(
  id: string,
  covers: string,
  sample: Generation,
  channel: Interface,
  note?: string,
) {
  return variants(
    "cc/" + id,
    covers,
    both,
    route("messages", String(sample.body.model)),
    (mode) =>
      nativeGeneration(
        mode,
        channel,
        mode === "json"
          ? { ...sample, body: { ...sample.body, stream: false } }
          : sample,
      ),
    note,
  );
}

export function* claudeWire(): Plan {
  // Sources checked 2026-12-18 · cc.oauth cc.attribution cc.metadata cc.sandy cc.adaptive
  // Claude Code 2.1.318 · archived OAuth request shape, POST /v1/messages?beta=true. Synthetic reply.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // https://code.claude.com/docs/en/llm-gateway-protocol
  // Claude Code 2.1.316 macOS arm64 · modules 205 and 243, file bytes 255551086 and 255784955.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  yield* observed(false);
  // Sources checked 2026-12-18 · cc.oauth cc.attribution cc.metadata cc.sandy cc.legacy
  // Claude Code 2.1.322 · archived OAuth request shape, POST /v1/messages?beta=true. Synthetic reply.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.322
  // https://code.claude.com/docs/en/llm-gateway-protocol
  // Claude Code 2.1.316 macOS arm64 · modules 205 and 243, file bytes 255551086 and 255784955.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  yield* observed(true);
  yield* hintCases();
  yield* hintsForTools();
  yield* extension();
}
