import {
  json,
  request,
  type Headers,
  type Obj,
  type Pair,
  type Request,
} from "../contract";
import { dialogue, route, same, single, type Plan } from "../examples";
import { claudeError } from "../fixtures/errors";
import { rejected } from "../fixtures/failure";
import { currentVersion, legacyVersion } from "../fixtures/messages";
import surface from "../spec/surface.json";
import {
  beta,
  bill,
  body,
  current,
  errorDetails,
  format,
  lastOpus,
  oldSonnet,
  opus,
  plain,
  sonnet,
  system,
  tool,
  toolHistory,
  user,
} from "./common";
import { document, file, image } from "./media";

const errors: Record<number, string> = {
  400: "invalid_request_error",
  401: "authentication_error",
  402: "billing_error",
  403: "permission_error",
  404: "not_found_error",
  409: "conflict_error",
  413: "request_too_large",
  429: "rate_limit_error",
  500: "api_error",
  503: "overloaded_error",
  504: "timeout_error",
  529: "overloaded_error",
};
const profile = { "anthropic-version": currentVersion };
const countPath = "/v1/messages/count_tokens";
const batchPath = "/v1/messages/batches";

function* statusCodes(): Plan {
  for (const [code, type] of Object.entries(errors)) {
    const status = Number(code);
    const headers: Headers =
      status === 429
        ? { "retry-after": "7", "anthropic-ratelimit-requests-remaining": "0" }
        : status === 500
          ? { "x-should-retry": "false" }
          : status === 529
            ? { "retry-after": "2" }
            : {};
    // Sources checked 2026-12-18 · msg.errors
    // https://platform.claude.com/docs/en/api/errors
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* rejected(
      "messages/errors/status-" + code,
      "msg.errors",
      current,
      body(),
      {
        type,
        status,
        headers,
        message: "Provider diagnostic " + code,
      },
    );
  }

  // Transport fixtures for every documented error code. The provider chooses the failure independently.
  for (const channel of ["messages", "messages.beta"] as const) {
    const api = channel.endsWith("beta")
      ? beta("files-api-2025-04-14", { path: "/v1/messages?beta=true" })
      : current;
    for (const [code, status] of Object.entries(surface[channel].errors)) {
      const details = errorDetails(code, [
        "messages.0.content.1",
        "messages.2.content.1.content.0",
      ]);
      // Sources checked 2026-12-18 · msg.errors
      // https://platform.claude.com/docs/en/api/errors
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* rejected(
        "messages/errors/" + channel + "/" + code,
        "msg.errors",
        api,
        body(),
        {
          status,
          type: errors[status],
          message: "Request failed (" + code + ")",
          extra: { details },
          headers:
            code === "ramp_limit_exceeded" ? { "retry-after": "9" } : undefined,
        },
        {
          note: "Error envelope only. This does not test which account, request or server state triggers the code.",
        },
      );
    }
  }
}

function invalidHistory(): Record<string, Obj> {
  const block = {
    type: "text",
    text: "Departure.",
    citations: [
      {
        type: "char_location",
        document_index: 0,
        document_title: "List",
        cited_text: "Departure",
        start_char_index: 0,
        end_char_index: 9,
      },
    ],
  };
  const input = (part: Obj) => ({
    messages: [{ role: "user", content: [part] }],
  });
  return {
    assistantDoc: {
      messages: [user, { role: "assistant", content: [document] }, user],
    },
    userCitation: input(block),
    nestedCitation: input({
      type: "search_result",
      title: "List",
      source: "https://harbor.invalid/list",
      content: [block],
    }),
  };
}

function countingRequest() {
  const input = {
    model: opus,
    system: [{ type: "text", text: system }],
    tools: [tool],
    tool_choice: { type: "auto" },
    messages: [
      ...toolHistory,
      { role: "assistant", content: "Checked." },
      {
        role: "user",
        content: [document, image, { type: "text", text: "Next?" }],
      },
    ],
    thinking: { type: "adaptive" },
    output_config: { effort: "high", format },
    cache_control: { type: "ephemeral" },
    speed: "standard",
  };
  return input;
}
function countOperations() {
  const input = countingRequest();
  return [
    {
      tag: "basic",
      value: { model: sonnet, messages: [user] },
      reply: 18,
      headers: profile,
    },
    { tag: "history", value: input, reply: 1139, headers: profile },
    {
      tag: "advisor",
      value: {
        model: sonnet,
        messages: [user],
        tools: [{ type: "advisor_20260301", name: "advisor", model: opus }],
      },
      reply: 1352,
      headers: { ...profile, "anthropic-beta": "advisor-tool-2026-03-01" },
    },
    {
      tag: "legacy",
      value: { model: sonnet, messages: [user], output_format: format },
      reply: 45,
      headers: {
        "anthropic-version": legacyVersion,
        "anthropic-beta": "structured-outputs-2025-11-13",
      },
    },
    {
      tag: "edits",
      value: {
        model: sonnet,
        tools: [tool],
        messages: [
          ...toolHistory.slice(0, 2),
          {
            role: "user",
            content: [
              {
                type: "tool_result",
                tool_use_id: "toolu_01north",
                content: "Schedule ".repeat(45000),
              },
            ],
          },
          { role: "assistant", content: "Checked." },
          user,
        ],
        context_management: {
          edits: [
            {
              type: "clear_thinking_20251015",
              keep: { type: "thinking_turns", value: 1 },
            },
            {
              type: "clear_tool_uses_20250919",
              trigger: { type: "input_tokens", value: 38000 },
              keep: { type: "tool_uses", value: 0 },
            },
          ],
        },
      },
      reply: 25000,
      headers: {
        ...profile,
        "anthropic-beta": "context-management-2025-06-27",
      },
    },
    {
      tag: "billing",
      value: {
        model: lastOpus,
        messages: [user],
        billing_policy: { type: "billing_policy", bill_to: "self" },
      },
      reply: 15,
      headers: {
        ...profile,
        "anthropic-beta": "user-profiles-billing-2026-10-01",
      },
    },
    {
      tag: "empty-citations",
      value: {
        model: sonnet,
        messages: [
          {
            role: "user",
            content: [{ type: "text", text: "Read.", citations: [] }],
          },
        ],
      },
      headers: profile,
      reply: 31,
    },
    {
      tag: "summarize",
      value: {
        model: opus,
        messages: [user],
        compaction: { type: "summarize" },
      },
      reply: 117,
      headers: { ...profile, "anthropic-beta": "compact-2026-09-04" },
    },
  ];
}
function* counting(): Plan {
  const operations = countOperations();
  for (const { tag, value, reply, headers } of operations) {
    const path = countPath + ("anthropic-beta" in headers ? "?beta=true" : "");
    const query = request(path, value, { headers: headers as Headers });
    // Sources checked 2026-12-18 · msg.count
    // https://platform.claude.com/docs/en/api/messages/count_tokens
    // https://platform.claude.com/docs/en/api/beta/messages/count_tokens
    yield single(
      "messages/count/" + tag,
      "msg.count",
      route("messages", value.model),
      same(
        query,
        json(
          {
            input_tokens: reply,
            ...("anthropic-beta" in headers
              ? {
                  context_management:
                    tag === "edits" ? { original_input_tokens: 70000 } : null,
                }
              : {}),
          },
          200,
          { "request-id": "req_count1" },
        ),
      ),
    );
  }
  yield* countingCountNo();
}

function* countingCountNo(): Plan {
  const external = (part: Obj) => ({
    messages: [{ role: "user", content: [part] }],
  });
  for (const [tag, extra] of Object.entries({
    ...invalidHistory(),
    externalFile: external(file),
    externalImage: external({ type: "image", source: file.source }),
    imageURL: external({
      type: "image",
      source: { type: "url", url: "https://harbor.invalid/image.jpg" },
    }),
    remotePDF: external({
      ...document,
      source: { type: "url", url: "https://harbor.invalid/file.pdf" },
    }),
    search: { tools: [{ type: "web_search_20250305", name: "web_search" }] },
    fetch: { tools: [{ type: "web_fetch_20250910", name: "web_fetch" }] },
    code: {
      tools: [{ type: "code_execution_20250825", name: "code_execution" }],
    },
    tools: {
      tools: [
        {
          type: "tool_search_tool_bm25_20251119",
          name: "tool_search_tool_bm25",
        },
        { ...tool, defer_loading: true },
      ],
    },
    mcp: {
      mcp_servers: [
        { type: "url", name: "rail", url: "https://rail.invalid/mcp" },
      ],
      tools: [{ type: "mcp_toolset", mcp_server_name: "rail" }],
    },
  })) {
    const headers =
      tag === "mcp"
        ? { ...profile, "anthropic-beta": "mcp-client-2025-11-20" }
        : profile;
    // Sources checked 2026-12-18 · msg.count
    // https://platform.claude.com/docs/en/api/messages/count_tokens
    // https://platform.claude.com/docs/en/api/beta/messages/count_tokens
    yield single(
      "messages/count/no-" + tag,
      "msg.count",
      route("messages", sonnet),
      same(
        request(
          countPath,
          { model: sonnet, messages: [user], ...extra },
          { headers },
        ),
        claudeError("Input not accepted by count_tokens."),
      ),
    );
  }
  for (const field of ["top_k", "temperature", "top_p"]) {
    const query = request(
      countPath,
      { model: sonnet, messages: [user], [field]: 1 },
      { headers: profile },
    );
    // Sources checked 2026-12-18 · msg.count
    // https://platform.claude.com/docs/en/api/messages/count_tokens
    // https://platform.claude.com/docs/en/api/beta/messages/count_tokens
    yield single(
      "messages/count/reject-" + field,
      "msg.count",
      route("messages", sonnet),
      same(query, claudeError("Remove " + field + ".")),
    );
  }
  for (const channel of ["messages.count", "messages.count.beta"] as const) {
    const isBeta = channel.endsWith("beta");
    for (const [code, status] of Object.entries(surface[channel].errors)) {
      const api = isBeta ? beta("files-api-2025-04-14") : current;
      const req = request(
        countPath + (isBeta ? "?beta=true" : ""),
        { model: sonnet, messages: [user] },
        {
          headers: api.headers,
          auth: api.auth,
        },
      );
      const failure = claudeError(
        "Count diagnostic (" + code + ")",
        errors[status],
        status,
        {},
        { details: errorDetails(code) },
      );
      // Sources checked 2026-12-18 · msg.count
      // https://platform.claude.com/docs/en/api/messages/count_tokens
      // https://platform.claude.com/docs/en/api/beta/messages/count_tokens
      yield single(
        "messages/count/" + channel + "/" + code,
        "msg.count",
        route("messages", sonnet),
        same(req, failure),
        "Wire fidelity of a provider-declared counting failure.",
      );
    }
  }
}

function batchContext() {
  const target = route("messages", sonnet, { models: { [opus]: opus } });
  const id = "msgbatch_01InternalExample7";
  const instance = batchPath + "/" + id;
  const headers = { ...profile, "anthropic-workspace-id": "wrkspc_01fixture" };
  const requestAt = (
    path: string,
    body?: Obj,
    method: Request["method"] = "GET",
  ) => request(path, body, { method, headers });
  const { job, requests, start, list, content, success, failed } =
    batchesJobSetupCases(id, requestAt);
  const finish = {
    ...job,
    processing_status: "ended",
    results_url: "{{origin}}" + instance + "/results",
  };
  const cancelAt = "2026-12-18T01:00:43.000000Z";
  const cancelled = {
    ...job,
    processing_status: "canceling",
    cancel_initiated_at: cancelAt,
  };
  return {
    id,
    target,
    instance,
    headers,
    requestAt,
    job,
    requests,
    start,
    list,
    content,
    success,
    failed,
    finish,
    cancelAt,
    cancelled,
  };
}
function* batches(): Plan {
  const {
    id,
    target,
    instance,
    requestAt,
    job,
    start,
    list,
    success,
    failed,
    finish,
    cancelAt,
    cancelled,
  } = batchContext();
  for (const cancel of [false, true]) {
    const final = {
      ...finish,
      ended_at: cancel ? "2026-12-18T01:01:02.000000Z" : job.expires_at,
      cancel_initiated_at: cancel ? cancelAt : null,
      request_counts: {
        processing: 0,
        succeeded: 1,
        errored: 1,
        canceled: cancel ? 1 : 0,
        expired: cancel ? 0 : 1,
      },
    };
    const last = {
      custom_id: "three",
      result: { type: cancel ? "canceled" : "expired" },
    };
    const raw = [last, success, failed]
      .map((entry) => JSON.stringify(entry) + "\n")
      .join("");
    const steps: Pair[] = [
      start,
      same(requestAt(batchPath + "?limit=1&after_id=msgbatch_old"), json(list)),
      same(requestAt(instance), json(job)),
      ...(cancel
        ? [
            same(
              requestAt(instance + "/cancel", undefined, "POST"),
              json(cancelled),
            ),
          ]
        : []),
      same(requestAt(instance), json(final)),
      same(requestAt(instance + "/results"), {
        headers: { "content-type": "application/x-jsonl" },
        raw,
      }),
      same(
        requestAt(instance, undefined, "DELETE"),
        json({ id, message_batch_id: id, type: "message_batch_deleted" }),
      ),
    ];
    // Sources checked 2026-12-18 · msg.batch
    // https://platform.claude.com/docs/en/build-with-claude/batch-processing
    yield dialogue(
      "messages/batch/" + (cancel ? "cancel" : "expire"),
      "msg.batch",
      "json",
      target,
      steps,
    );
  }
  yield* batchErrors();
  yield* batchLimits();
}
function* batchErrors(): Plan {
  const { target, instance, requestAt, job, requests, finish, cancelAt } =
    batchContext();
  const rows = batchesRowsSetup();
  const failedRows = rows.map(({ custom_id }) => ({
    custom_id,
    result: {
      type: "errored",
      error: {
        type: "error",
        error: {
          type: "invalid_request_error",
          message: "Unsupported batch parameter " + custom_id,
        },
        request_id: "req_batch_" + custom_id,
      },
    },
  }));
  const posted = {
    ...job,
    request_counts: { ...job.request_counts, processing: rows.length },
  };
  const completed = {
    ...finish,
    ended_at: cancelAt,
    request_counts: {
      ...job.request_counts,
      processing: 0,
      errored: rows.length,
    },
  };
  // Sources checked 2026-12-18 · msg.batch
  // https://platform.claude.com/docs/en/build-with-claude/batch-processing
  yield dialogue("messages/batch/item-errors", "msg.batch", "json", target, [
    same(requestAt(batchPath, { requests: rows }, "POST"), json(posted)),
    same(requestAt(instance), json(completed)),
    same(requestAt(instance + "/results"), {
      headers: { "content-type": "application/x-jsonl" },
      raw: failedRows
        .reverse()
        .map((e) => JSON.stringify(e) + "\n")
        .join(""),
    }),
  ]);
  // Sources checked 2026-12-18 · msg.batch
  // https://platform.claude.com/docs/en/build-with-claude/batch-processing
  yield single(
    "messages/batch/duplicate",
    "msg.batch",
    target,
    same(
      requestAt(batchPath, { requests: [requests[0], requests[0]] }, "POST"),
      claudeError("Duplicate custom_id."),
    ),
  );
}
function* batchLimits(): Plan {
  const {
    target,
    instance,
    headers,
    requestAt,
    job,
    requests,
    content,
    finish,
    cancelAt,
  } = batchContext();
  const longHeaders = {
    ...headers,
    "anthropic-beta": "output-300k-2026-03-24",
  };
  for (const max_tokens of [300000, 300001]) {
    const row = { custom_id: "extended", params: body({ max_tokens }) };
    const start = request(
      batchPath + "?beta=true",
      { requests: [row] },
      { headers: longHeaders },
    );
    const rejected = max_tokens > 300000;
    const outcome = rejected
      ? {
          type: "errored",
          error: {
            type: "error",
            error: {
              type: "invalid_request_error",
              message: "Maximum batch output is 300000 tokens.",
            },
            request_id: "req_extended",
          },
        }
      : { type: "succeeded", message: content };
    // Sources checked 2026-12-18 · msg.batch
    // https://platform.claude.com/docs/en/build-with-claude/batch-processing
    yield dialogue(
      "messages/batch/output-" + max_tokens,
      "msg.batch",
      "json",
      target,
      [
        same(
          start,
          json({
            ...job,
            request_counts: { ...job.request_counts, processing: 1 },
          }),
        ),
        same(
          requestAt(instance),
          json({
            ...finish,
            ended_at: cancelAt,
            request_counts: {
              ...job.request_counts,
              processing: 0,
              errored: Number(rejected),
              succeeded: Number(!rejected),
            },
          }),
        ),
        same(requestAt(instance + "/results"), {
          headers: { "content-type": "application/x-jsonl" },
          raw:
            JSON.stringify({ custom_id: row.custom_id, result: outcome }) +
            "\n",
        }),
      ],
    );
  }
  const historical = {
    ...requests[0],
    params: body({ temperature: 0.4 }, oldSonnet),
  };
  // Sources checked 2026-12-18 · msg.batch
  // https://platform.claude.com/docs/en/build-with-claude/batch-processing
  yield single(
    "messages/batch/historical-sampling",
    "msg.batch",
    route("messages", oldSonnet),
    same(
      request(
        batchPath,
        { requests: [historical] },
        { headers: { "anthropic-version": legacyVersion } },
      ),
      json({
        ...job,
        request_counts: { ...job.request_counts, processing: 1 },
      }),
    ),
    "Historical Sonnet 4.5 batch.",
  );
}

function batchesJobSetupCases(
  id: string,
  requestAt: (path: string, body?: Obj, method?: Request["method"]) => Request,
) {
  const { job, requests } = batchesJobSetup(id);
  const start = same(requestAt(batchPath, { requests }, "POST"), json(job));
  const list = { data: [job], has_more: true, first_id: id, last_id: id };
  const content = plain(requests[0].params, {
    id: "msg_batchA",
    usage: bill(66, 19, { service_tier: "batch" }),
  }).result;
  const success = {
    custom_id: "one-101",
    result: { type: "succeeded", message: content },
  };
  const failed = {
    custom_id: "two_013",
    result: {
      type: "errored",
      error: {
        type: "error",
        error: { type: "api_error", message: "Item failed." },
        request_id: "req_bad",
      },
    },
  };
  return { job, requests, start, list, content, success, failed };
}

function batchesJobSetup(id: string) {
  const stamp = "2026-12-18T01:00:00.000000Z";
  const job = {
    id,
    type: "message_batch",
    processing_status: "in_progress",
    results_url: null,
    cancel_initiated_at: null,
    created_at: stamp,
    expires_at: "2026-12-19T01:00:00.000000Z",
    archived_at: null,
    ended_at: null,
    request_counts: {
      processing: 3,
      succeeded: 0,
      errored: 0,
      canceled: 0,
      expired: 0,
    },
  };
  const requests = [
    { custom_id: "one-101", params: body() },
    { custom_id: "two_013", params: body({ tools: [tool] }, opus) },
    { custom_id: "three", params: body({ max_tokens: 8 }) },
  ];
  return { job, requests };
}

function batchesRowsSetup() {
  const invalid = {
    ...invalidHistory(),
    streaming: { stream: true },
    zero: { max_tokens: 0 },
    thread: { thread: { type: "create" } },
    fallback: { fallbacks: "default" },
    speed: { speed: "fast" },
    standard: { speed: "standard" },
    wait: { tools: [{ type: "wait_20261101", name: "wait" }] },
    status: {
      tools: [tool],
      messages: [
        ...toolHistory.slice(0, 2),
        {
          role: "user",
          content: [
            {
              type: "tool_result",
              tool_use_id: "toolu_01north",
              status: "running",
            },
          ],
        },
      ],
    },
    billing: {
      billing_policy: { type: "billing_policy", bill_to: "user_profile" },
    },
    top_k: { top_k: 5 },
    top_p: { top_p: 1 },
    temperature: { temperature: 1 },
  };
  const rows = Object.entries(invalid).map(([custom_id, extra]) => ({
    custom_id,
    params: body(extra),
  }));
  return rows;
}

export function* operations(): Plan {
  yield* statusCodes();
  yield* counting();
  yield* batches();
}
