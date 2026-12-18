import {
  both,
  live,
  specimen,
  type Mode,
  type Obj,
  type Pair,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  generationRequest,
  nativeGeneration,
  route,
  same,
  variants,
} from "../examples";
import { claudeError } from "../fixtures/errors";
import { textBlock, toolBlock, wholeBlock } from "../fixtures/messages";
import { exchange } from "../output";
import {
  assistantTurn,
  beta,
  body,
  call,
  content,
  lastOpus,
  next,
  opus,
  phrase,
  plain,
  system,
  tool,
  toolGate,
  toolInput,
  toolResult,
  user,
  words,
} from "./common";
import {
  compactBill,
  compactBlock,
  past,
  summaryItem,
  thresholdBeta,
  untriggered,
} from "./compaction";
import { mcpServer, mcpSet } from "./execution";
import { fallbackBeta, handoff, primary } from "./fallback";
import {
  searchCall,
  searchResult,
  searchTool,
  startSearch,
  webUsage,
} from "./server";

const threadBeta = "message-threads-2026-08-12";
const threadAPI = beta(threadBeta);
const target = route("messages", lastOpus);
const begin = { type: "create" };
const resume = (previous_message_id: string) => ({
  type: "continue",
  previous_message_id,
});
const one = "msg_01ThreadOne";
const two = "msg_02ThreadTwo";
const three = "msg_03ThreadThree";
const settings = {
  thinking: { type: "adaptive" },
  output_config: { effort: "medium" },
  tool_choice: { type: "auto" },
};
const create = body(
  { ...settings, system, tools: [tool], thread: begin },
  lastOpus,
);
const second = body(
  {
    ...settings,
    thread: resume(one),
    messages: [next],
    max_tokens: 811,
    service_tier: "standard_only",
    stop_sequences: ["STOP"],
    metadata: { user_id: "test-u1" },
  },
  lastOpus,
);
const firstText = ["North pier", " at 09:35."];
const firstTurn = assistantTurn([{ type: "text", text: firstText.join("") }]);
const full = { ...create, messages: [user, firstTurn, next] };
const opened = () => plain(create, { id: one }, firstText);
const continued = () =>
  plain(second, { id: two }, ["Return trip", " at 17:50."]);
const thread = "msg.thread";
const recovery = "msg.thread.recover";
const tools = "msg.thread.tools";
const pause = "msg.thread.pause";

function error(
  mode: Mode,
  input: Obj,
  code: string,
  api: Interface = threadAPI,
  extra: Obj = {},
): Pair {
  const status = code === "thread_not_found" ? 404 : 400;
  const type = status === 404 ? "not_found_error" : "invalid_request_error";
  const description =
    code === "thread_fingerprint_mismatch"
      ? "Thread settings differ from output_config."
      : "Thread: " + code;
  return same(
    generationRequest(mode, api, { body: input }),
    claudeError(
      description,
      type,
      status,
      {},
      { details: { error_code: code, ...extra } },
    ),
    mode === "json" ? undefined : { control: "rejected" },
  );
}

function turn(mode: Mode, sample: Generation, api: Interface = threadAPI) {
  return nativeGeneration(mode, api, sample);
}

function* chains(): Plan {
  // Sources checked 2026-12-18 · msg.thread
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants("messages/thread/latest", thread, both, target, (mode) => [
    turn(mode, opened()),
    turn(mode, continued()),
    turn(
      mode,
      plain(
        body(
          {
            ...settings,
            thread: resume(two),
            messages: [{ role: "user", content: "Gate?" }],
          },
          lastOpus,
        ),
        { id: three },
        ["Gate", " 21."],
      ),
    ),
  ]);
  // Sources checked 2026-12-18 · msg.thread
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/switch-stream",
    thread,
    both,
    target,
    (mode) => [
      turn(mode, opened()),
      turn(mode === "sse" ? "json" : "sse", continued()),
    ],
  );
  // Sources checked 2026-12-18 · msg.thread msg.thread.tools
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/tool-result",
    thread + " " + tools,
    both,
    target,
    (mode) => {
      const callReply = toolBlock(call.id, call.name, call.input, toolInput);
      return [
        turn(
          mode,
          content(create, [callReply], toolGate, { id: one, stop: "tool_use" }),
        ),
        turn(
          mode,
          plain(
            body(
              {
                ...settings,
                thread: resume(one),
                messages: [toolResult()],
                diagnostics: { previous_message_id: one },
              },
              lastOpus,
            ),
            {
              id: two,
              common: {
                diagnostics: {
                  cache_miss_reason: { type: "previous_message_not_found" },
                },
              },
            },
          ),
        ),
      ];
    },
  );
  yield* chainsTokenRefresh();
}

function* chainsTokenRefresh(): Plan {
  const cached = { type: "ephemeral" };
  const mcp = beta(threadBeta + ",mcp-client-2025-11-20");
  const active = {
    ...settings,
    mcp_servers: [mcpServer],
    cache_control: cached,
  };
  const renewed = {
    ...active,
    mcp_servers: [{ ...mcpServer, authorization_token: "fixture-mcp-token-2" }],
  };
  const material = body(
    {
      ...active,
      thread: begin,
      system: [
        { type: "text", text: system.repeat(512), cache_control: cached },
      ],
      tools: [{ ...tool, cache_control: cached }, mcpSet],
      container: {
        skills: [{ type: "anthropic", skill_id: "xlsx", version: "20251013" }],
      },
    },
    lastOpus,
  );
  const id = "container_raising";
  const container = {
    id,
    expires_at: "2027-01-01T01:00:00Z",
    skills: [{ type: "anthropic", skill_id: "xlsx", version: "20251013" }],
  };
  const refresh = body(
    {
      ...renewed,
      thread: resume(one),
      messages: [next],
      container: { id, skills: container.skills },
    },
    lastOpus,
  );
  const withCode = {
    ...material,
    tools: [
      ...(material.tools as Obj[]),
      { type: "code_execution_20260521", name: "code_execution" },
    ],
  };
  // Sources checked 2026-12-18 · msg.thread.tools
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/token-refresh",
    tools,
    both,
    target,
    (mode) => [
      turn(
        mode,
        plain(withCode, { id: one, common: { container } }, firstText),
        mcp,
      ),
      turn(mode, plain(refresh, { id: two, common: { container } }), mcp),
    ],
  );
  const longTail = {
    role: "user",
    content: [
      { type: "text", text: "part 1", cache_control: cached },
      { type: "text", text: "part 2", cache_control: cached },
      { type: "text", text: "part 3" },
    ],
  };
  // Sources checked 2026-12-18 · msg.thread.tools
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/cache-overflow",
    tools,
    both,
    target,
    (mode) => [
      turn(
        mode,
        plain(withCode, { id: one, common: { container } }, firstText),
        mcp,
      ),
      error(
        mode,
        { ...refresh, messages: [longTail] },
        "thread_unsupported_request",
        mcp,
        {
          unsupported: ["cache_control"],
        },
      ),
    ],
  );
}

function* recoveryCases(): Plan {
  for (const code of [
    "thread_not_found",
    "thread_already_continued",
    "thread_fingerprint_mismatch",
  ]) {
    // Sources checked 2026-12-18 · msg.thread.recover
    // https://platform.claude.com/docs/en/build-with-claude/message-threads
    yield* variants(
      "messages/thread/" + code,
      recovery,
      both,
      target,
      (mode) => {
        const changed =
          code === "thread_fingerprint_mismatch"
            ? { output_config: { effort: "low" } }
            : {};
        const denied = error(mode, { ...second, ...changed }, code);
        return [
          turn(mode, opened()),
          ...(code === "thread_already_continued"
            ? [turn(mode, continued())]
            : []),
          denied,
          turn(
            mode,
            plain({ ...full, ...changed }, { id: three }, [
              "Replayed",
              " at 17:50.",
            ]),
          ),
        ];
      },
      "The client handles a server-reported miss or conflict by explicitly replaying the saved transcript.",
    );
  }
  for (const tag of ["tools", "system"]) {
    // Sources checked 2026-12-18 · msg.thread.recover
    // https://platform.claude.com/docs/en/build-with-claude/message-threads
    yield* variants(
      "messages/thread/repeated-" + tag,
      recovery,
      both,
      target,
      (mode) => [
        turn(mode, opened()),
        same(
          generationRequest(mode, threadAPI, {
            body: { ...second, [tag]: null },
          }),
          claudeError("Omit " + tag + " on continuation."),
          mode === "sse" ? { control: "rejected" } : undefined,
        ),
      ],
    );
  }
  yield* recoveryCasesThreadUnsupported();
}

function* recoveryCasesThreadUnsupported(): Plan {
  for (const name of [
    "context_management",
    "fallbacks",
    "hipaa",
    "inference_hooks",
    "new_policy",
  ]) {
    const extra =
      name === "context_management"
        ? {
            context_management: {
              edits: [{ type: "clear_tool_uses_20250919" }],
            },
          }
        : name === "fallbacks"
          ? { fallbacks: "default" }
          : {};
    const api =
      name === "context_management"
        ? beta(threadBeta + ",context-management-2025-06-27")
        : name === "fallbacks"
          ? beta(threadBeta + "," + fallbackBeta)
          : threadAPI;
    // Sources checked 2026-12-18 · msg.thread.recover
    // https://platform.claude.com/docs/en/build-with-claude/message-threads
    yield* variants(
      "messages/thread/unsupported-" + name,
      recovery,
      both,
      target,
      (mode) =>
        error(
          mode,
          { ...create, ...extra },
          "thread_unsupported_request",
          api,
          { unsupported: [name] },
        ),
    );
  }

  for (const mode of both) {
    const first = exchange("first", turn(mode, opened()));
    const pending = exchange("winner", turn(mode, continued()));
    const rival = exchange(
      "other",
      error(
        mode,
        { ...second, messages: [{ role: "user", content: "Another turn" }] },
        "thread_continue_in_flight",
      ),
    );
    const cut = pending.findIndex(
      (step) => step.op === "offer" && step.portion !== "head",
    );
    // Sources checked 2026-12-18 · msg.thread.recover
    // https://platform.claude.com/docs/en/build-with-claude/message-threads
    yield specimen(
      "messages/thread/concurrent/" + mode,
      recovery,
      mode,
      target,
      [...first, ...pending.slice(0, cut), ...rival, ...pending.slice(cut)],
      "The first continuation has already entered the provider when the second one starts.",
    );
  }
  const mode = "sse";
  const opening = exchange("first", turn(mode, opened()));
  const hold = opening.findIndex(
    (s) => s.op === "offer" && s.portion === "tail",
  );
  // Sources checked 2026-12-18 · msg.thread.recover
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield specimen(
    "messages/thread/before-stop",
    recovery,
    mode,
    target,
    [
      ...opening.slice(0, hold),
      ...exchange("early", error(mode, second, "thread_not_found")),
      ...opening.slice(hold),
      ...exchange("retry", turn(mode, continued())),
    ],
    "The message ID appears before message_stop. The early continuation can get a temporary miss.",
  );
}

function* pauses(): Plan {
  const search = body({ tools: [searchTool], thread: begin, system }, lastOpus);
  const initial = content(
    search,
    [
      startSearch(),
      wholeBlock(searchResult),
      textBlock(["Checking", " a second list."]),
    ],
    live("Checking", "second"),
    { stop: "pause_turn", id: one, ...webUsage(1, 0) },
  );
  const resumePause = body({ thread: resume(one), messages: [] }, lastOpus);
  // Sources checked 2026-12-18 · msg.thread.pause
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants("messages/thread/pause", pause, both, target, (mode) => [
    turn(mode, initial),
    turn(mode, content(resumePause, [textBlock(words)], phrase, { id: two })),
  ]);
  const lost = {
    ...search,
    messages: [
      user,
      assistantTurn([
        searchCall,
        searchResult,
        { type: "text", text: "Checking a second list." },
      ]),
    ],
  };
  // Sources checked 2026-12-18 · msg.thread.pause msg.thread.recover
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/pause-miss",
    pause + " " + recovery,
    both,
    target,
    (mode) => [
      turn(mode, initial),
      error(mode, resumePause, "thread_not_found"),
      turn(mode, plain(lost, { id: two })),
    ],
  );
  const compact = beta(threadBeta + "," + thresholdBeta);
  const context_management = {
    edits: [
      {
        type: "compact_20260112",
        pause_after_compaction: true,
        trigger: { type: "input_tokens", value: 50000 },
      },
    ],
  };
  const initialInputs = body(
    { system, messages: past(), context_management, thread: begin },
    lastOpus,
  );
  const compressed = content(
    initialInputs,
    [compactBlock()],
    { control: "terminal-only" },
    { ...compactBill(true, lastOpus), id: one, stop: "compaction" },
  );
  const fresh = body(
    {
      system,
      messages: [assistantTurn([summaryItem])],
      context_management,
      thread: begin,
    },
    lastOpus,
  );
  // Sources checked 2026-12-18 · msg.thread.pause msg.thread.tools
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/compact",
    pause + " " + tools,
    both,
    target,
    (mode) => [
      turn(mode, compressed, compact),
      turn(mode, plain(fresh, { id: two, ...untriggered(lastOpus) }), compact),
      turn(
        mode,
        plain(
          body(
            { thread: resume(two), context_management, messages: [next] },
            lastOpus,
          ),
          { id: three, ...untriggered(lastOpus) },
          ["Another", " crossing."],
        ),
        compact,
      ),
    ],
    "A threshold pause has only an atomic summary. Resume the summary by creating a new stored thread.",
  );
  yield* pausesThreadFallback();
}

function* pausesThreadFallback(): Plan {
  const fallback = beta(threadBeta + "," + fallbackBeta);
  const first = body(
    { thread: begin, fallbacks: [{ model: opus }], system },
    primary,
  );
  const response = handoff(first, one, false);
  const served = assistantTurn([
    {
      type: "fallback",
      from: { model: primary },
      to: { model: opus },
      trigger: { type: "refusal", category: "general_harms" },
    },
    { type: "text", text: "The ferry leaves at 09:35." },
  ]);
  // Sources checked 2026-12-18 · msg.thread msg.thread.tools
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "messages/thread/fallback",
    thread + " " + tools,
    both,
    route("messages", primary, { models: { [opus]: opus } }),
    (mode) => [
      turn(mode, response, fallback),
      error(
        mode,
        body(
          {
            thread: resume(one),
            fallbacks: [{ model: opus }],
            messages: [next],
          },
          primary,
        ),
        "thread_not_found",
        fallback,
      ),
      turn(
        mode,
        plain(
          body({ system, messages: [user, served, next], thread: begin }, opus),
          { id: two },
        ),
        fallback,
      ),
      turn(
        mode,
        plain(
          body({ thread: resume(two), messages: [user] }, opus),
          { id: three },
          ["Next", " leg."],
        ),
        fallback,
      ),
    ],
  );
}

export function* threads(): Plan {
  yield* chains();
  yield* recoveryCases();
  yield* pauses();
}
