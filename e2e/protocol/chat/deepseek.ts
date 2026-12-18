import { both, data, live, signal, stream } from "../contract";
import {
  type Plan,
  generationRequest,
  providerRequest,
  route,
  same,
  variants,
} from "../examples";
import { chat } from "../fixtures/chat";
import { rejected } from "../fixtures/failure";
import { imageURI } from "../fixtures/media";
import {
  answer,
  messageInput,
  messages,
  textBlock,
  thoughtBlock,
} from "../fixtures/messages";
import {
  assistant,
  item,
  outputText,
  respond,
  responseInput,
  responses,
} from "../fixtures/responses";
import { badVendor, params, service, tool, vendorQuestion } from "./vendors";
import {
  serverUsage,
  model,
  selected,
  read,
  prior,
  dsChat,
  webChat,
  readCall,
  deep,
  counts,
  profile,
  off,
  msgUsage,
  dsMessages,
  msgMeta,
  dsResponses,
  respCommon,
  active,
  finalText,
  msgAPI,
  lookup,
  signature,
  respAPI,
  pro,
  web,
} from "./deepseek-common";
import {
  reasoning,
  metadata,
  vision,
  midGeneration,
  extraProfiles,
} from "./deepseek-reasoning";
import { webCases, webVariants, parallelWeb } from "./deepseek-web";

function* safety(): Plan {
  const safety_check = { level: "high" };
  const watch = "chat.deepseek.safety";
  const details = { type: "refusal", category: null, explanation: null };
  yield* safetyBlockedRead(safety_check, watch);
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* badVendor(
    "deepseek/safety/input",
    watch,
    vendorQuestion(model, { safety_check }),
    "Content Exists Risk",
    "messages",
    profile,
  );
  const usage = { ...msgUsage, output_tokens_details: { safety_tokens: 7 } };
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsMessages(
    "safety",
    watch,
    messages(
      messageInput("Use the refusal fixture.", { safety_check }, model),
      [textBlock([])],
      { control: "no-output" },
      {
        ...msgMeta,
        usage,
        deltaUsage: usage,
        stop: "refusal",
        complete: { stop_details: details },
        delta: { stop_details: details },
      },
    ),
  );
  const input = responseInput(
    "Use the refusal fixture.",
    { safety_check },
    model,
  );
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsResponses(
    "safety",
    watch,
    responses(
      input,
      [],
      { control: "no-output" },
      {
        common: respCommon,
        status: "incomplete",
        incomplete: "content_filter",
        usage: {
          input_tokens: 289,
          input_tokens_details: { cached_tokens: 256 },
          output_tokens: 34,
          total_tokens: 323,
          output_tokens_details: { safety_tokens: 7, reasoning_tokens: 0 },
        },
      },
    ),
  );
}

function* safetyBlockedRead(
  safety_check: { level: string },
  watch: string,
): Plan {
  const reviewed = {
    ...serverUsage,
    completion_tokens_details: { reasoning_tokens: 12, safety_tokens: 7 },
  };
  const base = vendorQuestion(
    model,
    { thinking: selected, safety_check, tools: [read] },
    prior.content,
  );
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsChat(
    "safety/blocked-read",
    watch,
    webChat(base, readCall, reviewed, true, true),
  );
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsChat(
    "safety/low",
    watch,
    deep(chat(vendorQuestion(model, { safety_check: { level: "low" } }))),
  );
  const blocked = "Blocked image at messages.0.content.0";
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsChat(
    "safety/image",
    watch,
    deep(
      chat(
        vendorQuestion(model, { safety_check }, [
          { type: "image_url", image_url: { url: imageURI } },
        ]),
        [],
        {
          message: { role: "assistant", content: "", refusal: blocked },
          deltas: [],
          finalDelta: { refusal: blocked },
          finish: "content_filter",
          gate: { control: "terminal-only" },
        },
      ),
      { ...counts, completion_tokens_details: { safety_tokens: 6 } },
    ),
    {
      ...profile,
      note: "The image refusal appears only in the final delta. It cannot establish incremental output.",
    },
  );
  for (const [name, args] of Object.entries({
    invalid: { safety_check: { level: "medium" } },
    forced: {
      safety_check,
      tools: [tool],
      tool_choice: "required",
      thinking: off,
    },
  }))
    // Sources checked 2026-12-18 · chat.deepseek.safety
    // https://api-docs.deepseek.com/guides/safety/
    yield* badVendor(
      "deepseek/safety/" + name,
      watch,
      vendorQuestion(model, args),
      "Invalid safety configuration.",
      name,
      profile,
    );
}

function* compatibility(): Plan {
  const stops = Array.from(
    { length: 16 },
    (_, n) => String(n).padStart(2, "0") + "边".repeat(170),
  );
  for (const auth of ["bearer", "x-api-key"] as const)
    for (const thinking of [
      off,
      { type: "adaptive" },
      { type: "enabled", budget_tokens: 2450 },
    ]) {
      const body = {
        model,
        thinking,
        messages: [active],
        stop_sequences: stops,
        metadata: { user_id: "user_881" },
        ...(thinking.type !== "disabled"
          ? { output_config: { effort: "high" } }
          : { temperature: 1.6 }),
      };
      const usage = {
        ...msgUsage,
        output_tokens_details: { thinking_tokens: 13 },
      };
      const example =
        thinking.type === "disabled"
          ? answer(body, finalText, msgMeta)
          : messages(
              body,
              [
                thoughtBlock(["Compare", " the times."], "c2lnLWxvb2t1cA=="),
                textBlock(finalText),
              ],
              live(signal("Compare", "reasoning"), "北站"),
              { ...msgMeta, usage, deltaUsage: usage },
            );
      // Sources checked 2026-12-18 · ds.messages
      // https://api-docs.deepseek.com/guides/anthropic_api/
      yield* dsMessages(auth + "-" + thinking.type, "ds.messages", example, {
        ...msgAPI,
        auth,
      });
    }
  for (const [tag, parameters] of Object.entries({
    tooManyStops: { stop_sequences: [...stops, "extra"] },
    tooLongStop: { stop_sequences: [stops[0] + "a"] },
    choice: {
      tools: [lookup],
      thinking: selected,
      tool_choice: { type: "tool", name: service },
    },
  }))
    // Sources checked 2026-12-18 · ds.messages
    // https://api-docs.deepseek.com/guides/anthropic_api/
    yield* rejected(
      "chat/deepseek/messages/reject-" + tag,
      "ds.messages",
      msgAPI,
      messageInput(active.content, parameters, model),
      { message: "Invalid request configuration." },
      { target: { base: "/anthropic" } },
    );
  yield* compatibilityEffort();
}

function* compatibilityEffort(): Plan {
  for (const effort of [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "ultra",
    "max",
    null,
  ]) {
    const body = {
      model,
      messages: [active],
      thinking: selected,
      output_config: { effort },
    };
    const usage = {
      ...msgUsage,
      output_tokens_details: { thinking_tokens: 10 },
    };
    // Sources checked 2026-12-18 · ds.messages
    // https://api-docs.deepseek.com/guides/anthropic_api/
    yield* dsMessages(
      "effort-" + String(effort),
      "ds.messages",
      messages(
        body,
        [thoughtBlock(["Read the table."], signature), textBlock(finalText)],
        live("北站", "09:35"),
        {
          ...msgMeta,
          usage,
          deltaUsage: usage,
        },
      ),
    );
  }
  // Sources checked 2026-12-18 · ds.wait
  // https://api-docs.deepseek.com/guides/anthropic_api/
  yield* variants(
    "chat/deepseek/messages/wait",
    "ds.wait",
    ["sse"] as const,
    route("messages", model, { base: "/anthropic" }),
    (mode) => {
      const client = generationRequest(mode, msgAPI, {
        body: messageInput("Wait.", {}, model),
      });
      return same(
        client,
        stream("sse", [
          data({ error: { message: "Timed out before generation." } }),
        ]),
        { control: "rejected" },
        providerRequest(client, msgAPI),
      );
    },
  );
  yield* compatibilityOpaqueControls();
}

function* compatibilityOpaqueControls(): Plan {
  const basic = responseInput(
    [
      active,
      {
        type: "reasoning",
        summary: [],
        content: [{ type: "reasoning_text", text: "Select a service." }],
      },
      {
        type: "function_call",
        call_id: "fc1",
        name: service,
        arguments: '{"city":"Taipei"}',
      },
      {
        type: "function_call_output",
        call_id: "fc1",
        output: [{ type: "input_image", image_url: imageURI }],
      },
      {
        type: "custom_tool_call",
        name: "apply_patch",
        call_id: "ct1",
        input: "Update the timetable.",
      },
      {
        type: "custom_tool_call_output",
        call_id: "ct1",
        output: [{ type: "input_text", text: "ok" }],
      },
      active,
    ],
    {
      tools: [
        { type: "function", name: service, parameters: params },
        { type: "custom", name: "apply_patch" },
      ],
      previous_response_id: "resp_ignored",
      store: true,
      parallel_tool_calls: false,
      reasoning: { effort: "high", summary: "auto" },
      text: { verbosity: "low" },
      metadata: { test: "native" },
    },
    model,
  );
  const id = "rs_deep";
  const parts = ["Check", " the time."];
  const full = { type: "reasoning_text", text: parts.join("") };
  const head = { type: "reasoning", id, summary: [] };
  const keys = { item_id: id, content_index: 0 };
  // Sources checked 2026-12-18 · ds.responses chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/responses_api/
  // https://api-docs.deepseek.com/guides/vision/
  yield* dsResponses(
    "opaque-controls",
    "ds.responses chat.deepseek.vision",
    responses(
      basic,
      [
        item({ ...head, content: [full] }, { ...head, content: [] }, [
          {
            type: "response.content_part.added",
            ...keys,
            part: { type: "reasoning_text", text: "" },
          },
          ...parts.map((delta) => ({
            type: "response.reasoning_text.delta",
            ...keys,
            delta,
          })),
          { type: "response.reasoning_text.done", ...keys, text: full.text },
          { type: "response.content_part.done", ...keys, part: full },
        ]),
        assistant("msg_deep", [outputText(finalText)]),
      ],
      live(signal("Check", "reasoning"), "北站"),
      {
        common: { ...respCommon, metadata: null },
        usage: {
          input_tokens: 289,
          output_tokens: 34,
          total_tokens: 323,
          input_tokens_details: { cached_tokens: 256 },
          output_tokens_details: { reasoning_tokens: 14 },
        },
      },
    ),
  );
  // Sources checked 2026-12-18 · ds.responses
  // https://api-docs.deepseek.com/guides/responses_api/
  yield* rejected(
    "chat/deepseek/responses/other-custom",
    "ds.responses",
    respAPI,
    responseInput(
      active.content,
      { tools: [{ type: "custom", name: "other" }] },
      model,
    ),
    { message: "Unsupported custom tool.", param: "tools[0].name" },
    { modes: both, target: { dialect: "deepseek" } },
  );
}

function* deferred(): Plan {
  const name = "find_tools";
  const search = { name, input_schema: params };
  const id = "toolu_01";
  const reference = { type: "tool_reference", tool_name: service };
  const use = {
    role: "assistant",
    content: [{ type: "tool_use", id, name, input: { city: "Taipei" } }],
  };
  const result = {
    role: "user",
    content: [{ type: "tool_result", tool_use_id: id, content: [reference] }],
  };
  const add = {
    role: "system",
    content: [
      {
        type: "tool_addition",
        tool: { type: "tool_reference", name: service },
      },
    ],
  };
  const cap = "ds.deferred";
  for (const target of [model, pro]) {
    const tools = [search, { ...lookup, defer_loading: true }];
    for (const [tag, history] of Object.entries({
      results: [active, use, result],
      system: [active, { role: "assistant", content: "Ready." }, add, active],
    })) {
      // Sources checked 2026-12-18 · ds.deferred
      // https://api-docs.deepseek.com/guides/tool_calls/#deferred-tool-loading
      yield* dsMessages(
        "defer-" + target + "-" + tag,
        cap,
        answer(
          {
            model: target,
            messages: history,
            tools,
            thinking: off,
          },
          finalText,
          msgMeta,
        ),
      );
    }
    // Sources checked 2026-12-18 · ds.deferred
    // https://api-docs.deepseek.com/guides/tool_calls/#deferred-tool-loading
    yield* dsResponses(
      "load-" + target,
      cap,
      respond(
        responseInput(
          [
            active,
            {
              type: "tool_search_call",
              execution: "client",
              call_id: "call_scan",
              arguments: { city: "Taipei" },
            },
            {
              type: "tool_search_output",
              execution: "client",
              call_id: "call_scan",
              tools: [{ type: "function", name: service, parameters: params }],
            },
            {
              type: "function_call",
              name: service,
              call_id: "call_dep",
              arguments: '{"city":"Taipei"}',
            },
            {
              type: "function_call_output",
              call_id: "call_dep",
              output: "09:35",
            },
          ],
          {
            tools: [
              {
                type: "tool_search",
                execution: "client",
                description: "Find a city tool.",
                parameters: params,
              },
            ],
            reasoning: { effort: "none" },
          },
          target,
        ),
        finalText,
        { common: respCommon },
      ),
    );
  }
  yield* deferredResponsesDeferred(cap);
  // Sources checked 2026-12-18 · ds.deferred
  // https://api-docs.deepseek.com/guides/tool_calls/#deferred-tool-loading
  yield* rejected(
    "chat/deepseek/messages/deferred-unknown",
    cap,
    msgAPI,
    { model, messages: [active, use, result], tools: [search] },
    { message: "Unknown tool reference." },
    { target: { base: "/anthropic" } },
  );
}

function* deferredResponsesDeferred(cap: string): Plan {
  for (const [tag, tools] of Object.entries({
    server: [{ type: "tool_search", execution: "server" }],
    web: [
      web,
      { type: "tool_search", execution: "client", parameters: params },
    ],
  }))
    // Sources checked 2026-12-18 · ds.deferred
    // https://api-docs.deepseek.com/guides/tool_calls/#deferred-tool-loading
    yield* rejected(
      "chat/deepseek/responses/deferred-" + tag,
      cap,
      respAPI,
      responseInput(active.content, { tools }, model),
      { message: "Incompatible tool search." },
      { modes: both, target: { dialect: "deepseek" } },
    );
}

export function* deepseek(): Plan {
  yield* reasoning();
  yield* metadata();
  yield* webCases();
  yield* vision();
  yield* webVariants();
  yield* safety();
  yield* compatibility();
  yield* deferred();
  yield* midGeneration();
  yield* extraProfiles();
  yield* parallelWeb();
}
