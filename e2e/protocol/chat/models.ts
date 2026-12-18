import { json, live, signal, type Obj } from "../contract";
import type { Generation, Plan } from "../examples";
import { chat, chatChunk, functionCall } from "../fixtures/chat";
import { clip, imageURI, pdfURI, uri } from "../fixtures/media";
import {
  badVendor,
  functionTurn,
  thoughts,
  tool,
  toolHistory,
  user,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";

function* kimi(): Plan {
  const cap = "chat.kimi";
  const model = "kimi-k3.1-pro";
  const dynamic = { role: "system", tools: [tool] };
  const history = [
    user,
    {
      role: "assistant",
      content: "Ready.",
      reasoning_content: "Check the station.",
    },
  ];
  // Sources checked 2026-12-18 · chat.kimi.dynamic
  // https://platform.kimi.ai/docs/api/chat
  yield* vendor(
    "kimi/dynamic",
    "chat.kimi.dynamic",
    functionTurn({ model, messages: [...history, dynamic, user] }),
  );
  // Sources checked 2026-12-18 · chat.kimi.dynamic
  // https://platform.kimi.ai/docs/api/chat
  yield* badVendor(
    "kimi/dynamic-content",
    "chat.kimi.dynamic",
    { model, messages: [...history, { ...dynamic, content: "" }, user] },
    "Omit content for tool loading.",
    "messages[2]",
  );
  yield* kimiK26(cap, model);
  for (const old of ["kimi-k2.6", "kimi-k2.7-code"])
    // Sources checked 2026-12-18 · chat.kimi.required
    // https://platform.kimi.ai/docs/api/models-overview
    yield* badVendor(
      "kimi/no-required-" + old,
      "chat.kimi.required",
      vendorQuestion(old, { tools: [tool], tool_choice: "required" }),
      "This model does not support required.",
      "tool_choice",
    );
  // Sources checked 2026-12-18 · chat.kimi
  // https://platform.kimi.ai/docs/api/chat
  yield* badVendor(
    "kimi/local-breakpoint",
    cap,
    vendorQuestion(model, {}, [
      {
        type: "text",
        text: "Repeated prefix.",
        prompt_cache_breakpoint: { mode: "explicit" },
      },
    ]),
    "Explicit breakpoints are not supported.",
    "messages[0].content[0].prompt_cache_breakpoint",
  );
  // Sources checked 2026-12-18 · chat.kimi
  // https://platform.kimi.ai/docs/api/chat
  yield* badVendor(
    "kimi/explicit",
    cap,
    vendorQuestion(model, { prompt_cache_options: { mode: "explicit" } }),
    "Only implicit mode is supported.",
    "prompt_cache_options.mode",
  );
  // Sources checked 2026-12-18 · chat.kimi
  // https://platform.kimi.ai/docs/api/chat
  yield* vendor(
    "kimi/partial",
    cap,
    chat(
      {
        model,
        messages: [
          user,
          { role: "assistant", content: "The next train", partial: true },
        ],
      },
      [" will", " depart."],
    ),
  );
  for (const style of ["inline", "reference"]) {
    const image = style === "inline" ? imageURI : "ms://file-demo-map";
    const video =
      style === "inline" ? uri("video/mp4", clip) : "ms://file-demo-cars";
    // Sources checked 2026-12-18 · chat.kimi
    // https://platform.kimi.ai/docs/api/chat
    yield* vendor(
      "kimi/media-" + style,
      cap,
      thoughts(
        vendorQuestion(model, {}, [
          { type: "text", text: "Identify the stop." },
          {
            type: "image_url",
            image_url: style === "inline" ? image : { url: image },
          },
          {
            type: "video_url",
            video_url: style === "inline" ? { url: video } : video,
          },
        ]),
      ),
    );
  }
}

function* kimiK26(cap: string, model: string): Plan {
  const before = { reasoning_content: "Compare the trains." };
  const messages = toolHistory(before);
  const cacheUsage = {
    prompt_tokens: 373,
    completion_tokens: 112,
    total_tokens: 485,
    completion_tokens_details: { reasoning_tokens: 80 },
    prompt_tokens_details: { cached_tokens: 128, cache_write_tokens: 128 },
  };
  for (const type of ["enabled", "disabled"])
    for (const keep of [null, "all"]) {
      if (type === "disabled" && keep) continue;
      const input = {
        model: "kimi-k2.6",
        messages,
        tools: [tool],
        thinking: { type, keep },
      };
      // Sources checked 2026-12-18 · chat.kimi
      // https://platform.kimi.ai/docs/api/chat
      yield* vendor(
        "kimi/k26-" + type + "-" + keep,
        cap,
        type === "enabled" ? thoughts(input) : chat(input),
      );
    }
  for (const model of ["kimi-k2.7-code", "kimi-k2.7-code-highspeed"]) {
    // Sources checked 2026-12-18 · chat.kimi
    // https://platform.kimi.ai/docs/api/chat
    yield* vendor(
      "kimi/" + model,
      cap,
      thoughts({
        model,
        messages,
        thinking: { type: "enabled" },
        tools: [tool],
      }),
    );
    // Sources checked 2026-12-18 · chat.kimi
    // https://platform.kimi.ai/docs/api/chat
    yield* badVendor(
      "kimi/no-disable-" + model,
      cap,
      vendorQuestion(model, { thinking: { type: "disabled" } }),
      "This model requires thinking.",
      "thinking.type",
    );
  }
  for (const effort of ["low", "high", "max", undefined]) {
    const body = {
      model,
      tools: [tool],
      messages,
      ...(effort ? { reasoning_effort: effort } : {}),
    };
    // Sources checked 2026-12-18 · chat.kimi
    // https://platform.kimi.ai/docs/api/chat
    yield* vendor("kimi/k31-" + (effort ?? "default"), cap, thoughts(body));
  }
  // Sources checked 2026-12-18 · chat.kimi
  // https://platform.kimi.ai/docs/api/chat
  yield* badVendor(
    "kimi/no-medium",
    cap,
    vendorQuestion(model, { reasoning_effort: "medium" }),
    "Use low, high, or max.",
    "reasoning_effort",
  );
  for (const id of [model, "kimi-k3.1-pro-highspeed", "kimi-k3"])
    for (const ttl of ["5m", "1h"]) {
      const replyHeaders = {
        "msh-usage-cache-write-tokens-5m": ttl === "5m" ? "128" : "0",
        "msh-usage-cache-write-tokens-1h": ttl === "1h" ? "128" : "0",
      };
      // Sources checked 2026-12-18 · chat.kimi chat.kimi.cache
      // https://platform.kimi.ai/docs/api/chat
      // https://platform.kimi.ai/docs/guide/context-caching
      yield* vendor(
        "kimi/cache-" + id + "-" + ttl,
        cap + " chat.kimi.cache",
        thoughts(
          vendorQuestion(
            id,
            {
              prompt_cache_options: { mode: "implicit", ttl },
            },
            "Reused departure data. ".repeat(90),
          ),
          "reasoning_content",
          { usage: cacheUsage, replyHeaders },
        ),
      );
    }
  // Sources checked 2026-12-18 · chat.kimi.required
  // https://platform.kimi.ai/docs/api/models-overview
  yield* vendor(
    "kimi/required",
    "chat.kimi.required",
    functionTurn(
      vendorQuestion(model, {
        tool_choice: "required",
        tools: [tool],
      }),
    ),
  );
}

const zai: Vendor = {
  error: (message, field, status) =>
    json(
      { error: { code: field === "messages" ? "1215" : "1214", message } },
      status,
    ),
  api: { family: "chat", upstreamPath: "/api/paas/v4/chat/completions" },
  target: { base: "/api/paas/v4" },
};
const tracking = {
  request_id: "sample_track_903",
  user_id: "fixture_user_080",
};
const requestId = { request_id: tracking.request_id };

function glmWire(wire: Generation) {
  const events = wire.events.filter((e) => (e.choices as Obj[]).length);
  return {
    ...wire,
    streamOptions: undefined,
    result: { ...wire.result, ...requestId },
    events: events.map((event, i) => {
      const { usage: _usage, ...chunk } = event;
      return {
        ...chunk,
        ...requestId,
        ...(i === events.length - 1 ? { usage: wire.result.usage } : {}),
      };
    }),
  };
}

function* glm(): Plan {
  const model = "glm-5.4";
  const cap = "chat.glm";
  for (const id of [model, "glm-5.3", "glm-5.3-flash", "glm-5.2"]) {
    for (const effort of [
      "none",
      "minimal",
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
    ]) {
      const body = vendorQuestion(id, {
        ...tracking,
        reasoning_effort: effort,
        thinking: { type: "enabled", clear_thinking: id === "glm-5.2" },
      });
      if (id !== "glm-5.2" && !["low", "high", "max"].includes(effort)) {
        // Sources checked 2026-12-18 · chat.glm
        // https://docs.z.ai/api-reference/llm/chat-completion
        yield* badVendor(
          "glm/" + id + "-reject-" + effort,
          cap,
          body,
          "Invalid reasoning effort.",
          "reasoning_effort",
          zai,
        );
      } else {
        const output =
          effort === "none" || effort === "minimal"
            ? chat(body)
            : thoughts(body);
        // Sources checked 2026-12-18 · chat.glm
        // https://docs.z.ai/api-reference/llm/chat-completion
        yield* vendor("glm/" + id + "-" + effort, cap, glmWire(output), zai);
      }
    }
  }
  for (const clear_thinking of [true, false, undefined]) {
    const wire = functionTurn({
      model,
      ...tracking,
      tools: [tool],
      tool_stream: true,
      thinking: {
        type: "enabled",
        ...(clear_thinking === undefined ? {} : { clear_thinking }),
      },
      messages: toolHistory({ reasoning_content: "Check today's service." }),
    });
    // Sources checked 2026-12-18 · chat.glm
    // https://docs.z.ai/api-reference/llm/chat-completion
    yield* vendor("glm/tools-" + String(clear_thinking), cap, glmWire(wire), {
      ...zai,
      modes: ["sse"],
    });
    const { tool_stream: _flag, ...normal } = wire.body;
    // Sources checked 2026-12-18 · chat.glm
    // https://docs.z.ai/api-reference/llm/chat-completion
    yield* vendor(
      "glm/tools-" + String(clear_thinking),
      cap,
      glmWire({ ...wire, body: normal }),
      {
        ...zai,
        modes: ["json"],
      },
    );
  }
  for (const finish of [
    "sensitive",
    "network_error",
    "model_context_window_exceeded",
    "length",
  ]) {
    // Sources checked 2026-12-18 · chat.glm
    // https://docs.z.ai/api-reference/llm/chat-completion
    yield* vendor(
      "glm/finish-" + finish,
      cap,
      glmWire(
        chat(vendorQuestion(model, tracking), ["Part of", " the response"], {
          finish,
        }),
      ),
      zai,
    );
  }
  yield* glmSearch(model, cap);
  // Sources checked 2026-12-18 · chat.glm chat.glm.errors
  // https://docs.z.ai/api-reference/llm/chat-completion
  // https://docs.z.ai/api-reference/api-code
  yield* badVendor(
    "glm/disabled",
    cap + " chat.glm.errors",
    vendorQuestion(model, { thinking: { type: "disabled" } }),
    "This model requires thinking.",
    "thinking.type",
    zai,
  );
}

function* glmSearch(model: string, cap: string): Plan {
  for (const sequence of ["before", "after"]) {
    const web_search = [
      {
        title: "Railway",
        content: "Sailing at noon",
        link: "https://rail.invalid/news",
        media: "Rail news",
        icon: "https://rail.invalid/icon.png",
        refer: "ref_1",
        publish_date: "2026-11-30",
      },
    ];
    const input = vendorQuestion(model, {
      ...tracking,
      tools: [
        {
          type: "web_search",
          web_search: {
            enable: true,
            search_engine: "search_pro_jina",
            count: 1,
            search_query: "rail news",
            search_domain_filter: "rail.invalid",
            search_recency_filter: "oneWeek",
            content_size: "medium",
            result_sequence: sequence,
            search_result: true,
            require_search: true,
          },
        },
      ],
    });
    const wire = glmWire(
      chat(input, ["Read", " ref_1."], { complete: { web_search } }),
    );
    wire.events.splice(sequence === "before" ? 0 : wire.events.length - 1, 0, {
      ...chatChunk(model, [], { web_search }),
      ...requestId,
    });
    // Sources checked 2026-12-18 · chat.glm
    // https://docs.z.ai/api-reference/llm/chat-completion
    yield* vendor("glm/search-" + sequence, cap, wire, zai);
  }
  // Sources checked 2026-12-18 · chat.glm
  // https://docs.z.ai/api-reference/llm/chat-completion
  yield* vendor(
    "glm/retrieve",
    cap,
    glmWire(
      chat(
        vendorQuestion(model, {
          ...tracking,
          tools: [
            {
              type: "retrieval",
              retrieval: {
                knowledge_id: "kb_rail",
                prompt_template:
                  "Use {{ knowledge }} to answer {{ question }}.",
              },
            },
          ],
        }),
      ),
    ),
    zai,
  );
  const file = { type: "file", file: { file_id: "file-station" } };
  const image = { type: "image_url", image_url: { url: imageURI } };
  const text = { type: "text", text: "Which platforms?" };
  // Sources checked 2026-12-18 · chat.glm
  // https://docs.z.ai/api-reference/llm/chat-completion
  yield* vendor(
    "glm/files",
    cap,
    glmWire(
      chat(
        vendorQuestion("glm-5.3-flash", tracking, [
          file,
          { type: "file", file: { file_url: "https://rail.invalid/a.txt" } },
          {
            type: "file",
            file: { file_data: pdfURI, filename: "timetable.pdf" },
          },
          text,
        ]),
      ),
    ),
    zai,
  );
  // Sources checked 2026-12-18 · chat.glm
  // https://docs.z.ai/api-reference/llm/chat-completion
  yield* vendor(
    "glm/media",
    cap,
    glmWire(chat(vendorQuestion("glm-5.3-flashx", tracking, [image, text]))),
    zai,
  );
  // Sources checked 2026-12-18 · chat.glm chat.glm.errors
  // https://docs.z.ai/api-reference/llm/chat-completion
  // https://docs.z.ai/api-reference/api-code
  yield* badVendor(
    "glm/mixed",
    cap + " chat.glm.errors",
    vendorQuestion("glm-5.3-flash", tracking, [file, image, text]),
    "File and image input cannot be combined.",
    "messages",
    zai,
  );
}

function minimaxWire(value: Generation) {
  const info = {
    input_sensitive: false,
    output_sensitive: false,
    input_sensitive_type: 0,
    output_sensitive_type: 0,
    output_sensitive_int: 0,
    base_resp: { status_code: 0, status_msg: "" },
  };
  const usage = {
    prompt_tokens: 172,
    completion_tokens: 312,
    total_tokens: 484,
    total_characters: 0,
    prompt_tokens_details: { cached_tokens: 159 },
  };
  const tail = value.events.length - 1;
  return {
    ...value,
    result: { ...value.result, ...info, usage },
    events: value.events.map((event, i) =>
      i === tail ? { ...event, ...info, usage } : event,
    ),
  };
}

function* minimax(): Plan {
  const cap = "chat.minimax";
  for (const model of [
    "MiniMax-M4",
    "MiniMax-M4-Highspeed",
    "MiniMax-M3.1-Flash",
  ]) {
    for (const reasoning_effort of ["low", "medium", "high", "xhigh", "max"]) {
      const body = vendorQuestion(model, {
        thinking: { type: "adaptive" },
        reasoning_effort,
        max_completion_tokens: 1024,
      });
      // Sources checked 2026-12-18 · chat.minimax
      // https://platform.minimax.io/docs/api-reference/text-chat-openai
      yield* vendor(
        "minimax/" + model + "-" + reasoning_effort,
        cap,
        minimaxWire(thoughts(body)),
      );
    }
    // Sources checked 2026-12-18 · chat.minimax
    // https://platform.minimax.io/docs/api-reference/text-chat-openai
    yield* badVendor(
      "minimax/no-disable-" + model,
      cap,
      vendorQuestion(model, { thinking: { type: "disabled" } }),
      "Only adaptive thinking is supported.",
      "thinking.type",
      {
        error: (message) =>
          json({ base_resp: { status_code: 2013, status_msg: message } }, 400),
        note: "Provider business code. This fixture selects HTTP 400 for an invalid parameter.",
      },
    );
  }
  // Sources checked 2026-12-18 · chat.minimax
  // https://platform.minimax.io/docs/api-reference/text-chat-openai
  yield* vendor(
    "minimax/no-thinking",
    cap,
    minimaxWire(
      chat(
        vendorQuestion("MiniMax-M3", {
          thinking: { type: "disabled" },
          service_tier: "priority",
        }),
      ),
    ),
  );
  // Sources checked 2026-12-18 · chat.minimax
  // https://platform.minimax.io/docs/api-reference/text-chat-openai
  yield* vendor(
    "minimax/hosted",
    cap,
    minimaxWire(
      thoughts(
        vendorQuestion("DeepSeek-Flash", {
          thinking: { type: "enabled" },
          reasoning_effort: "high",
        }),
      ),
    ),
  );
  // Sources checked 2026-12-18 · chat.minimax
  // https://platform.minimax.io/docs/api-reference/text-chat-openai
  yield* vendor(
    "minimax/replay",
    cap,
    minimaxWire(
      functionTurn(
        {
          model: "MiniMax-M4",
          messages: toolHistory({
            content: "",
            reasoning_content: "Look at the chart.",
          }),
          tools: [tool],
        },
        {
          message: {
            role: "assistant",
            content: "",
            name: "MiniMax AI",
            audio_content: "",
            tool_calls: [
              {
                ...functionCall("call_T2", "departure", '{"city":"Tainan"}'),
                index: 0,
              },
            ],
          },
        },
      ),
    ),
  );
  yield* minimaxEmptyThought(cap);
}

function* minimaxEmptyThought(cap: string): Plan {
  for (const [tag, media] of Object.entries({
    image: { type: "image_url", image_url: { url: imageURI } },
    video: {
      type: "video_url",
      video_url: { url: "https://example.invalid/line.mp4" },
    },
    file: { type: "video_url", video_url: { url: "mm_file://file_00122" } },
  }))
    // Sources checked 2026-12-18 · chat.minimax
    // https://platform.minimax.io/docs/api-reference/text-chat-openai
    yield* vendor(
      "minimax/" + tag,
      cap,
      minimaxWire(
        thoughts(
          vendorQuestion("MiniMax-M4", { thinking: { type: "adaptive" } }, [
            media,
            { type: "text", text: "Name the vehicle." },
          ]),
        ),
      ),
    );
  const request = vendorQuestion("MiniMax-M4");
  // Sources checked 2026-12-18 · chat.minimax
  // https://platform.minimax.io/docs/api-reference/text-chat-openai
  yield* vendor(
    "minimax/empty-thought",
    cap,
    minimaxWire(
      chat(request, ["Quick", " answer."], {
        message: {
          role: "assistant",
          name: "MiniMax AI",
          content: "Quick answer.",
          audio_content: "",
        },
        deltas: [{ content: "Quick" }, { content: " answer." }],
        gate: live(signal("Quick"), signal("answer")),
      }),
    ),
  );
  const early = minimaxWire(
    chat(request, [], {
      finish: "stop",
      deltas: [],
      gate: { control: "no-output" },
      message: {
        role: "assistant",
        name: "MiniMax AI",
        content: "",
        audio_content: "",
      },
    }),
  );
  const sensitive = {
    output_sensitive: true,
    output_sensitive_type: 1,
    output_sensitive_int: 1,
    base_resp: { status_code: 1027, status_msg: "Output restricted." },
  };
  early.result = { ...early.result, ...sensitive };
  early.events[early.events.length - 1] = {
    ...early.events.at(-1),
    ...sensitive,
  };
  // Sources checked 2026-12-18 · chat.minimax
  // https://platform.minimax.io/docs/api-reference/text-chat-openai
  yield* vendor("minimax/sensitive", cap, early);
}

export function* modelProfiles(): Plan {
  yield* kimi();
  yield* glm();
  yield* minimax();
}
