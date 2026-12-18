import { live, signal } from "../contract";
import type { Plan } from "../examples";
import { callDelta, chat, functionCall } from "../fixtures/chat";
import { imageURI, pcm, png, pngURI, uri, wave } from "../fixtures/media";
import {
  badVendor,
  functionTurn,
  service,
  thoughts,
  tool,
  toolHistory,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";

const model = "qwen4-max";
const dash: Vendor = {
  api: { family: "chat", base: "/compatible-mode" },
  target: { base: "/compatible-mode" },
};
const normal = "chat.qwen.reason";
const media = "chat.qwen.media";
const tools = "chat.qwen.tools";

function* thinking(): Plan {
  for (const reasoning_effort of [
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "none",
  ]) {
    const input = vendorQuestion(model, {
      reasoning_effort,
      max_completion_tokens: 4000,
    });
    // Sources checked 2026-12-18 · chat.qwen.reason
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/effort-" + reasoning_effort,
      normal,
      reasoning_effort === "none" ? chat(input) : thoughts(input),
      dash,
    );
  }
  for (const thinking_budget of [1, 4096, 4097, 131072, 131073, 262144]) {
    const input = vendorQuestion(model, {
      thinking_budget,
      enable_thinking: true,
    });
    // Sources checked 2026-12-18 · chat.qwen.reason
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/budget-" + thinking_budget,
      normal,
      thinking_budget > 1 ? thoughts(input) : chat(input, ["North", " pier."]),
      dash,
    );
  }
  // Sources checked 2026-12-18 · chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* badVendor(
    "qwen/zero",
    normal,
    vendorQuestion(model, { enable_thinking: true, thinking_budget: 0 }),
    "The thinking budget must be positive.",
    "thinking_budget",
    dash,
  );
  // Sources checked 2026-12-18 · chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* badVendor(
    "qwen/one-control",
    normal,
    vendorQuestion(model, { thinking_budget: 4096, reasoning_effort: "low" }),
    "Specify one thinking control.",
    "reasoning_effort",
    dash,
  );
  // Sources checked 2026-12-18 · chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor(
    "qwen/no-thinking",
    normal,
    chat(
      vendorQuestion("qwen3.8-flash", {
        enable_thinking: false,
        preserve_thinking: false,
      }),
    ),
    dash,
  );
  yield* thinkingSummaryCiphertexts();
}

function* thinkingSummaryCiphertexts(): Plan {
  const first = "cXdlbi1zaWduZWQtcHJpb3Itb25l";
  const second = "cXdlbi1zaWduZWQtcHJpb3ItdHdv";
  const encrypted_content = "cXdlbi1zaWduZWQtbmV3LXRocmVl";
  const body = {
    model,
    preserve_thinking: true,
    enable_thinking: true,
    thinking_display: "summarized",
    messages: [
      { role: "user", content: "Route?" },
      {
        role: "assistant",
        reasoning_content: "Compare.",
        encrypted_content: first,
        content: "Blue",
      },
      { role: "user", content: "Previous train?" },
      {
        role: "assistant",
        reasoning_content: "Read.",
        encrypted_content: second,
        content: "08:10",
      },
      { role: "user", content: "Next?" },
    ],
  };
  // Sources checked 2026-12-18 · chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor(
    "qwen/summary-ciphertexts",
    normal,
    chat(body, [], {
      message: {
        role: "assistant",
        reasoning_content: "Select service.",
        encrypted_content,
        content: "09:35",
      },
      deltas: [
        { reasoning_content: "Select" },
        { reasoning_content: " service." },
        { encrypted_content },
        { content: "09:" },
        { content: "35" },
      ],
      gate: live(signal("Select", "reasoning"), "35"),
    }),
    dash,
  );
  const partial = {
    model: "qwen-plus",
    enable_thinking: false,
    messages: [
      { role: "user", content: "Complete the sentence." },
      { role: "assistant", content: "I will", partial: true },
    ],
  };
  // Sources checked 2026-12-18 · chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor(
    "qwen/prefix",
    normal,
    chat(partial, [" arrive", " early."]),
    dash,
  );
}

function* assisted(): Plan {
  for (const search_strategy of ["turbo", "max", "agent"]) {
    const input = vendorQuestion("qwen3.5-plus", {
      enable_search: true,
      include_tool_usage: true,
      search_options: {
        forced_search: true,
        search_strategy,
        enable_search_extension: false,
      },
    });
    // Sources checked 2026-12-18 · chat.qwen.tools
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/search-" + search_strategy,
      tools,
      chat(input, ["Travel", " north."], {
        headers: {
          "x-dashscope-datainspection": '{"input":"cip","output":"cip"}',
        },
        usage: {
          prompt_tokens: 825,
          completion_tokens: 17,
          total_tokens: 842,
          x_tools: {
            search: {
              count: search_strategy === "agent" ? 3 : 1,
              strategy: search_strategy,
            },
          },
        },
      }),
      dash,
    );
  }
  const evaluate = vendorQuestion(
    "qwen3.5-plus",
    { enable_code_interpreter: true, enable_thinking: true },
    "Calculate 23 squared.",
  );
  // Sources checked 2026-12-18 · chat.qwen.tools
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor("qwen/code", tools, thoughts(evaluate), {
    ...dash,
    modes: ["sse"],
  });
  // Sources checked 2026-12-18 · chat.qwen.tools
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* badVendor(
    "qwen/code-sync",
    tools,
    evaluate,
    "Code execution requires streaming.",
    "stream",
    {
      ...dash,
      modes: ["json"],
    },
  );
  // Sources checked 2026-12-18 · chat.qwen.tools chat.qwen.reason
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor(
    "qwen/reason-history",
    tools + " " + normal,
    functionTurn({
      model,
      messages: toolHistory({
        reasoning_content: "Look for the earlier train.",
      }),
      preserve_thinking: true,
      tools: [tool],
      parallel_tool_calls: true,
      tool_stream: true,
    }),
    dash,
  );
  yield* assistedCallQw();
  for (const platformModel of ["qwen4-35b-a3b", "kimi-k3.1-pro"]) {
    // Sources checked 2026-12-18 · chat.qwen.tools
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/explicit-" + platformModel,
      tools,
      chat(
        vendorQuestion(platformModel, {}, [
          {
            type: "text",
            text: "Reused records. ".repeat(700),
            cache_control: { type: "ephemeral", ttl: "1h" },
          },
          {
            type: "text",
            text: "Review.",
            prompt_cache_breakpoint: { mode: "explicit" },
          },
        ]),
      ),
      dash,
    );
  }
}

function* assistedCallQw(): Plan {
  const complex = {
    type: "function",
    function: {
      name: service,
      description: "Check a group of cities.",
      parameters: {
        type: "object",
        properties: { cities: { type: "array", items: { type: "string" } } },
        required: ["cities"],
      },
    },
  };
  for (const tool_stream of [false, true]) {
    const input = vendorQuestion(model, {
      enable_thinking: true,
      tool_stream,
      tools: [complex],
      parallel_tool_calls: false,
    });
    const args = ['{"cities":["Taipei",', '"Tainan"]}'];
    const delta = (tool_stream ? args : [args.join("")]).map((value, n) => ({
      tool_calls: [
        callDelta(0, value, n ? undefined : { name: service, id: "call_qw" }),
      ],
    }));
    // Sources checked 2026-12-18 · chat.qwen.tools
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/complex-" + tool_stream,
      tools,
      chat(input, [], {
        finish: "tool_calls",
        message: {
          role: "assistant",
          content: null,
          reasoning_content: "Check a route.",
          tool_calls: [functionCall("call_qw", service, args.join(""))],
        },
        deltas: [{ reasoning_content: "Check a route." }, ...delta],
        gate: tool_stream
          ? live(signal("Taipei", "arguments"), signal("Tainan", "arguments"))
          : live(signal("route", "reasoning"), signal("Tainan", "arguments")),
      }),
      dash,
    );
  }
  for (const ttl of ["5m", "1h"])
    for (const mode of ["explicit", "implicit"]) {
      const thisModel = "qwen4-max";
      const input = vendorQuestion(
        thisModel,
        { prompt_cache_options: { mode, ttl } },
        [
          {
            type: "text",
            text: "Schedule ".repeat(1100),
            ...(mode === "explicit"
              ? { prompt_cache_breakpoint: { mode } }
              : {}),
          },
          { type: "text", text: "Check the changes." },
        ],
      );
      const cache_creation = {
        ephemeral_5m_input_tokens: ttl === "5m" ? 512 : 0,
        ephemeral_1h_input_tokens: ttl === "1h" ? 512 : 0,
      };
      // Sources checked 2026-12-18 · chat.qwen.tools
      // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
      yield* vendor(
        "qwen/cache-" + ttl + "-" + mode,
        tools,
        chat(input, ["Changed", " at noon."], {
          usage: {
            prompt_tokens: 1207,
            completion_tokens: 27,
            total_tokens: 1234,
            prompt_tokens_details: {
              cached_tokens: 512,
              text_tokens: 1207,
              cache_write_tokens: 512,
              cache_creation_input_tokens: 512,
              cache_type: "ephemeral",
              cache_creation,
            },
          },
        }),
        dash,
      );
    }
}

function* modalities(): Plan {
  const input = vendorQuestion(model, { vl_high_resolution_images: true }, [
    {
      type: "image_url",
      image_url: { url: imageURI, detail: "high" },
      max_pixels: 16777216,
    },
    {
      type: "image_url",
      detail: "low",
      image_url: { url: "https://example.invalid/platform.png" },
      max_pixels: 655360,
    },
    { type: "text", text: "Compare." },
  ]);
  // Sources checked 2026-12-18 · chat.qwen.media
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* vendor(
    "qwen/images",
    media,
    chat(input, ["The first", " platform."]),
    dash,
  );
  for (const video of [
    {
      type: "video",
      video: [1, 2, 3, 4].map((style) => pngURI(png(style, 128))),
    },
    {
      type: "video_url",
      video_url: { url: "https://example.invalid/track.mp4" },
      fps: 1.5,
    },
  ]) {
    const body = vendorQuestion("qwen3.8-max", {}, [
      {
        ...video,
        min_pixels: 65536,
        max_pixels: 655360,
        total_pixels: 134217728,
      },
      { type: "text", text: "Read the last frame." },
    ]);
    // Sources checked 2026-12-18 · chat.qwen.media
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/" + video.type,
      media,
      chat(body, ["Last", " carriage."], {
        usage: {
          prompt_tokens: 522,
          completion_tokens: 15,
          total_tokens: 537,
          prompt_tokens_details: { video_tokens: 512, text_tokens: 10 },
        },
      }),
      dash,
    );
  }
  for (const channels of [1, 2, 4] as const) {
    const audio = {
      type: "input_audio",
      input_audio: {
        format: "wav",
        data: uri("audio/wav", wave(16000, channels)),
      },
    };
    // Sources checked 2026-12-18 · chat.qwen.media
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* vendor(
      "qwen/spatial-" + channels,
      media,
      chat(
        vendorQuestion(
          "qwen3.8-omni-flash",
          { use_multichannel: channels !== 1, modalities: ["text"] },
          [audio, { type: "text", text: "Name the channels." }],
        ),
        ["Audio", " tone."],
        {
          usage: {
            prompt_tokens: 37,
            completion_tokens: 9,
            total_tokens: 46,
            prompt_tokens_details: { text_tokens: 7, audio_tokens: 30 },
          },
        },
      ),
      dash,
    );
  }
  yield* modalitiesAudioQ1();
}

function* modalitiesAudioQ1(): Plan {
  for (const omni of [
    "qwen3.5-omni-plus",
    "qwen3.5-omni-flash",
    "qwen3-omni-flash",
  ]) {
    const body = vendorQuestion(omni, {
      modalities: ["text", "audio"],
      audio: {
        voice: omni === "qwen3-omni-flash" ? "Cherry" : "Tina",
        format: "wav",
      },
    });
    const a = pcm(24000, 240, 330);
    const b = pcm(24000, 240, 514);
    const meta = { id: "audio_q1", expires_at: 1_798_003_120 };
    // Sources checked 2026-12-18 · chat.qwen.stream
    // https://www.alibabacloud.com/help/en/model-studio/qwen-omni
    yield* vendor(
      "qwen/audio-" + omni,
      "chat.qwen.stream",
      chat(body, [], {
        gate: live(signal(a, "audio"), signal(b, "audio")),
        deltas: [
          { content: "A tone." },
          { audio: { ...meta, data: a } },
          { audio: { ...meta, data: b } },
        ],
        usage: {
          prompt_tokens: 18,
          completion_tokens: 73,
          total_tokens: 91,
          completion_tokens_details: {
            audio_tokens: 66,
            text_tokens: 7,
          },
        },
      }),
      { ...dash, modes: ["sse"] },
    );
    // Sources checked 2026-12-18 · chat.qwen.media
    // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
    yield* badVendor(
      "qwen/audio-json-" + omni,
      media,
      body,
      "This model requires streaming.",
      "stream",
      {
        ...dash,
        modes: ["json"],
      },
    );
  }
  // Sources checked 2026-12-18 · chat.qwen.media
  // https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
  yield* badVendor(
    "qwen/text-only",
    media,
    vendorQuestion("qwen3.8-omni-flash", {
      modalities: ["text", "audio"],
      audio: { voice: "Tina", format: "wav" },
    }),
    "This model has text output only.",
    "modalities",
    dash,
  );
}

export function* qwen(): Plan {
  yield* thinking();
  yield* assisted();
  yield* modalities();
}
