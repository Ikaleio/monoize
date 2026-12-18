import { both, live, signal, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  nativeGeneration,
  route,
  variants,
} from "../examples";
import { chat, chatChunk } from "../fixtures/chat";
import { rejected } from "../fixtures/failure";
import { imageURI, smallPNG } from "../fixtures/media";
import {
  answer,
  messageInput,
  messages,
  textBlock,
  thoughtBlock,
} from "../fixtures/messages";
import {
  assistant,
  refusal,
  respond,
  responseInput,
  responses,
} from "../fixtures/responses";
import {
  badVendor,
  functionTurn,
  service,
  thoughts,
  tool,
  toolHistory,
  vendorQuestion,
} from "./vendors";
import {
  model,
  counts,
  dsChat,
  deep,
  off,
  selected,
  pro,
  profile,
  active,
  beta,
  turns,
  dsMessages,
  msgMeta,
  reminder,
  msgAPI,
  respAPI,
  url,
  finalText,
  filesAPI,
  dsResponses,
  respCommon,
  read,
  prior,
  msgUsage,
  msgTools,
  msgStart,
  lookup,
  signature,
  fingerprint,
} from "./deepseek-common";

export function* reasoning(): Plan {
  for (const effort of [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
  ]) {
    const enabled = effort !== "none";
    const body = vendorQuestion(model, {
      reasoning_effort: effort,
      user_id: "u".repeat(512),
      max_tokens: 393216,
    });
    const usage = {
      ...counts,
      completion_tokens_details: { reasoning_tokens: enabled ? 18 : 0 },
    };
    // Sources checked 2026-12-18 · chat.deepseek.reason
    // https://api-docs.deepseek.com/api/create-chat-completion/
    yield* dsChat(
      "effort/" + effort,
      "chat.deepseek.reason",
      deep(enabled ? thoughts(body) : chat(body), usage, true),
    );
  }
  for (const [tag, options] of Object.entries({
    disabled: { thinking: off, reasoning_effort: "max" },
    enabled: { thinking: selected, reasoning_effort: "none" },
    follow: { thinking: null, reasoning_effort: "low" },
    default: {},
  })) {
    const body = vendorQuestion(pro, options);
    // Sources checked 2026-12-18 · chat.deepseek.reason
    // https://api-docs.deepseek.com/api/create-chat-completion/
    yield* dsChat(
      "switch/" + tag,
      "chat.deepseek.reason",
      deep(
        tag === "disabled" ? chat(body) : thoughts(body),
        counts,
        tag === "default" ? undefined : false,
      ),
    );
  }
  for (const finish of ["insufficient_system_resource", "aborted"]) {
    // Sources checked 2026-12-18 · chat.deepseek.reason
    // https://api-docs.deepseek.com/api/create-chat-completion/
    yield* dsChat(
      "finish/" + finish,
      "chat.deepseek.reason",
      deep(
        thoughts(
          vendorQuestion(model, { thinking: selected }),
          "reasoning_content",
          { finish },
        ),
      ),
    );
  }
  // Sources checked 2026-12-18 · chat.deepseek.reason
  // https://api-docs.deepseek.com/api/create-chat-completion/
  yield* dsChat(
    "tool-replay",
    "chat.deepseek.reason",
    deep(
      functionTurn({
        model,
        thinking: selected,
        tools: [tool],
        messages: toolHistory({
          reasoning_content: "Inspect the previous date.",
        }),
      }),
    ),
  );
  yield* reasoningDeepseekReject();
}

function* reasoningDeepseekReject(): Plan {
  for (const [tag, value] of Object.entries({
    tooLong: { user_id: "船".repeat(171) },
    invalidThinking: { thinking: {} },
    max: { max_tokens: 393217 },
    forced: { thinking: selected, tools: [tool], tool_choice: "required" },
    named: {
      thinking: selected,
      tools: [tool],
      tool_choice: { type: "function", function: { name: service } },
    },
  }))
    // Sources checked 2026-12-18 · chat.deepseek.reason
    // https://api-docs.deepseek.com/api/create-chat-completion/
    yield* badVendor(
      "deepseek/reject-" + tag,
      "chat.deepseek.reason",
      vendorQuestion(model, value),
      "Unsupported DeepSeek combination.",
      Object.keys(value).at(-1)!,
      profile,
    );
  // Sources checked 2026-12-18 · chat.deepseek.reason
  // https://api-docs.deepseek.com/api/create-chat-completion/
  yield* badVendor(
    "deepseek/nonstream-options",
    "chat.deepseek.reason",
    vendorQuestion(model, {
      stream_options: { include_usage: true },
      stream: false,
    }),
    "Expected stream=true.",
    "stream_options",
    { ...profile, modes: ["json"] },
  );

  // Sources checked 2026-12-18 · chat.deepseek.prefix
  // https://api-docs.deepseek.com/api/create-chat-completion/
  yield* dsChat(
    "prefix",
    "chat.deepseek.prefix",
    deep(
      chat(
        {
          model,
          thinking: selected,
          messages: [
            active,
            {
              role: "assistant",
              content: "The next departure is ",
              reasoning_content: "Select the earliest.",
              prefix: true,
            },
          ],
        },
        ["at 09", ":35."],
      ),
    ),
    beta,
  );
  // Sources checked 2026-12-18 · chat.deepseek.prefix
  // https://api-docs.deepseek.com/api/create-chat-completion/
  yield* dsChat(
    "strict",
    "chat.deepseek.prefix",
    deep(
      functionTurn(
        vendorQuestion(model, {
          thinking: off,
          tool_choice: "required",
          tools: [
            { type: "function", function: { ...tool.function, strict: true } },
          ],
        }),
      ),
    ),
    beta,
  );
  // Sources checked 2026-12-18 · chat.deepseek.prefix
  // https://api-docs.deepseek.com/api/create-chat-completion/
  yield* dsChat(
    "json",
    "chat.deepseek.prefix",
    deep(
      chat(
        vendorQuestion(
          model,
          { thinking: off, response_format: { type: "json_object" } },
          "Give the answer in JSON.",
        ),
        ['{"time":', '"09:35"}'],
      ),
    ),
  );
}

export function* metadata(): Plan {
  const covers = "chat.deepseek.marker";
  // Sources checked 2026-12-18 · chat.deepseek.marker
  // https://api-docs.deepseek.com/guides/latest_reminder/
  yield* dsChat("reminder", covers, deep(chat({ model, messages: turns })));
  // Sources checked 2026-12-18 · chat.deepseek.marker
  // https://api-docs.deepseek.com/guides/latest_reminder/
  yield* dsMessages(
    "reminder",
    covers,
    answer({ model, messages: turns }, ["Now", " boarding."], msgMeta),
  );
  for (const [name, status, bad] of [
    ["placement", 400, [active, reminder]],
    [
      "shape",
      422,
      [
        { ...reminder, content: [{ type: "text", text: "not a string" }] },
        active,
      ],
    ],
    [
      "date",
      400,
      [{ ...reminder, content: "2026-37-44,Friday,,Web,English" }, active],
    ],
  ] as const) {
    const body = { model, messages: bad };
    // Sources checked 2026-12-18 · chat.deepseek.marker
    // https://api-docs.deepseek.com/guides/latest_reminder/
    yield* badVendor(
      "deepseek/bad-marker-" + name,
      covers,
      body,
      "Invalid latest_reminder.",
      "messages",
      profile,
      {
        status,
      },
    );
    // Sources checked 2026-12-18 · chat.deepseek.marker
    // https://api-docs.deepseek.com/guides/latest_reminder/
    yield* rejected(
      "chat/deepseek/messages/bad-marker-" + name,
      covers,
      msgAPI,
      body,
      { message: "Invalid latest_reminder.", status },
      { target: { base: "/anthropic" } },
    );
  }
  // Sources checked 2026-12-18 · chat.deepseek.marker
  // https://api-docs.deepseek.com/guides/latest_reminder/
  yield* rejected(
    "chat/deepseek/responses/marker",
    covers,
    respAPI,
    { model, input: [reminder, active] },
    { message: "Unsupported role.", param: "input[0].role" },
    { modes: both, target: { dialect: "deepseek" } },
  );
}

export function* vision(): Plan {
  const asset = "file-api-media091";
  const image = {
    type: "image_url",
    image_url: { url: imageURI, detail: "original" },
  };
  yield* visionCall(asset, image);

  for (const n of [1, 20, 21]) {
    const file_id = "file-api-parsed948";
    const repeat = (part: Obj, text = "text") => [
      ...Array(n).fill(part),
      { type: text, text: "Read the document." },
    ];
    const c = vendorQuestion(model, {}, repeat({ type: "file", file_id }));
    const m = messageInput(
      repeat({ type: "document", source: { type: "file", file_id } }),
      {},
      model,
    );
    const r = responseInput(
      [
        {
          role: "user",
          content: repeat({ type: "input_file", file_id }, "input_text"),
        },
      ],
      {},
      model,
    );
    if (n <= 20) {
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* dsChat("pdf-" + n, "ds.documents", deep(chat(c)));
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* dsMessages(
        "pdf-" + n,
        "ds.documents",
        answer(m, finalText, msgMeta),
        filesAPI,
      );
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* dsResponses(
        "pdf-" + n,
        "ds.documents",
        respond(r, finalText, { common: respCommon }),
      );
    } else {
      const error = { message: "More than 20 documents." };
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* badVendor(
        "deepseek/pdf-limit",
        "ds.documents",
        c,
        error.message,
        "messages",
        profile,
      );
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* rejected(
        "chat/deepseek/messages/pdf-limit",
        "ds.documents",
        filesAPI,
        m,
        error,
        {
          target: { base: "/anthropic" },
        },
      );
      // Sources checked 2026-12-18 · ds.documents
      // https://api-docs.deepseek.com/guides/document_parsing/
      yield* rejected(
        "chat/deepseek/responses/pdf-limit",
        "ds.documents",
        respAPI,
        r,
        error,
        { modes: both, target: { dialect: "deepseek" } },
      );
    }
  }
  // Sources checked 2026-12-18 · ds.documents chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/document_parsing/
  // https://api-docs.deepseek.com/guides/vision/
  yield* rejected(
    "chat/deepseek/responses/pdf-as-image",
    "ds.documents chat.deepseek.vision",
    respAPI,
    responseInput(
      [
        {
          role: "user",
          content: [{ type: "input_image", file_id: "file-api-parsed948" }],
        },
      ],
      {},
      model,
    ),
    { message: "The document is not an image.", param: "input[0].content[0]" },
    { modes: both, target: { dialect: "deepseek" } },
  );
}

function* visionCall(
  asset: string,
  image: { type: string; image_url: { url: string; detail: string } },
): Plan {
  const fromFile = { type: "file", file_id: asset };
  const fromData = { type: "file", file_data: imageURI, filename: "blue.png" };
  const body = {
    model,
    tools: [tool],
    thinking: off,
    messages: [
      {
        role: "system",
        content: [image, { type: "text", text: "The legend." }],
      },
      {
        role: "user",
        content: [
          fromFile,
          {
            type: "image_url",
            image_url: { url: url + ".jpg", detail: "low" },
          },
          fromData,
        ],
      },
      {
        role: "assistant",
        content: null,
        tool_calls: [
          {
            id: "call_1",
            type: "function",
            function: { name: service, arguments: '{"city":"Tainan"}' },
          },
        ],
      },
      {
        role: "tool",
        tool_call_id: "call_1",
        content: [image, { type: "text", text: "Map" }],
      },
    ],
  };
  // Sources checked 2026-12-18 · chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/vision/
  yield* dsChat("vision/roles", "chat.deepseek.vision", deep(chat(body)));
  // Sources checked 2026-12-18 · chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/vision/
  yield* dsMessages(
    "vision",
    "chat.deepseek.vision",
    answer(
      messageInput(
        [
          {
            type: "image",
            source: { type: "base64", data: smallPNG, media_type: "image/png" },
          },
          { type: "image", source: { type: "url", url: url + ".png" } },
          { type: "image", source: { type: "file", file_id: asset } },
          { type: "text", text: "Compare." },
        ],
        {},
        model,
      ),
      finalText,
      msgMeta,
    ),
    filesAPI,
  );
  // Sources checked 2026-12-18 · chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/vision/
  yield* badVendor(
    "deepseek/vision/assistant",
    "chat.deepseek.vision",
    {
      model,
      messages: [active, { role: "assistant", content: [image] }, active],
    },
    "Images in assistant.",
    "messages[1]",
    profile,
  );
  // Sources checked 2026-12-18 · chat.deepseek.vision
  // https://api-docs.deepseek.com/guides/vision/
  yield* badVendor(
    "deepseek/vision/both",
    "chat.deepseek.vision",
    vendorQuestion(model, {}, [{ ...fromData, ...fromFile }]),
    "Use a single source.",
    "messages[0]",
    profile,
  );
  for (const limit of [600, 601]) {
    const input = vendorQuestion(model, {}, [
      ...Array(limit).fill(fromFile),
      { type: "text", text: "Find a match." },
    ]);
    if (limit === 600)
      // Sources checked 2026-12-18 · chat.deepseek.vision
      // https://api-docs.deepseek.com/guides/vision/
      yield* dsChat("vision/600", "chat.deepseek.vision", deep(chat(input)));
    else
      // Sources checked 2026-12-18 · chat.deepseek.vision
      // https://api-docs.deepseek.com/guides/vision/
      yield* badVendor(
        "deepseek/vision/601",
        "chat.deepseek.vision",
        input,
        "More than 600 images.",
        "messages",
        profile,
      );
  }
}

export function* midGeneration(): Plan {
  const message = "Incomplete generation.";
  const error = { type: "server_error", code: "server_error", message };
  const c = deep(
    chat(
      vendorQuestion(model, { tools: [read], thinking: off }, prior.content),
      finalText,
    ),
    counts,
    true,
  );
  c.events = [
    ...c.events.slice(0, 3),
    { ...c.events[0], choices: [], error, usage: counts },
  ];
  c.result = { error, usage: counts };
  c.omitDone = true;
  // Sources checked 2026-12-18 · chat.deepseek.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsChat("generation-failed", "chat.deepseek.web", c);
  const failure = {
    type: "error",
    error: { type: "api_error", message },
    usage: msgUsage,
  };
  const m = answer(
    messageInput(prior.content, { tools: msgTools }, model),
    finalText,
    msgMeta,
  );
  m.result = failure;
  m.events = [...m.events.slice(0, 4), failure];
  // Sources checked 2026-12-18 · ds.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsMessages("generation-failed", "ds.web", m);
  // Sources checked 2026-12-18 · ds.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsResponses(
    "generation-failed",
    "ds.web",
    respond(responseInput(prior.content, { tools: [read] }, model), finalText, {
      status: "failed",
      common: respCommon,
      error: { code: "server_error", message },
    }),
  );
}

export function* extraProfiles(): Plan {
  const policy = { level: "high" };
  const description = "Image rejected at messages.0.content.0";
  const stop_details = {
    type: "refusal",
    category: null,
    explanation: description,
  };
  const usage = { ...msgUsage, output_tokens_details: { safety_tokens: 4 } };
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsMessages(
    "safety-image",
    "chat.deepseek.safety",
    messages(
      messageInput(
        [
          {
            type: "image",
            source: { type: "base64", media_type: "image/png", data: smallPNG },
          },
        ],
        { safety_check: policy },
        model,
      ),
      [textBlock([])],
      { control: "no-output" },
      {
        stop: "refusal",
        complete: { stop_details },
        delta: { stop_details },
        startUsage: msgStart,
        usage,
        deltaUsage: usage,
      },
    ),
  );
  const body = responseInput(
    [{ role: "user", content: [{ type: "input_image", image_url: imageURI }] }],
    { safety_check: policy, reasoning: { effort: "none" } },
    model,
  );
  const single = assistant("msg_blocked", [
    refusal(["Image rejected at input.0.content.0"]),
  ]);
  single.inner = single.inner.filter(
    (e) => e.type !== "response.refusal.delta",
  );
  // Sources checked 2026-12-18 · chat.deepseek.safety
  // https://api-docs.deepseek.com/guides/safety/
  yield* dsResponses(
    "safety-image",
    "chat.deepseek.safety",
    responses(
      body,
      [single],
      { control: "no-output" },
      {
        common: respCommon,
        status: "incomplete",
        incomplete: "content_filter",
        usage: {
          input_tokens: 100,
          input_tokens_details: { cached_tokens: 0 },
          output_tokens: 4,
          output_tokens_details: { reasoning_tokens: 0, safety_tokens: 4 },
          total_tokens: 104,
        },
      },
    ),
  );
  yield* extraProfilesAnyReference();
}

function* extraProfilesAnyReference(): Plan {
  const any = {
    model,
    tools: [lookup],
    messages: [active],
    thinking: selected,
    output_config: { effort: "ultra" },
    tool_choice: { type: "any" },
  };
  const used = { ...msgUsage, output_tokens_details: { thinking_tokens: 11 } };
  const accepted = messages(
    any,
    [thoughtBlock(["Read", " the board."], signature), textBlock(finalText)],
    live(signal("Read", "reasoning"), "09:35"),
    { startUsage: msgStart, usage: used, deltaUsage: used },
  );
  // Sources checked 2026-12-18 · ds.effort
  // https://api-docs.deepseek.com/api/create-message/
  yield* variants(
    "chat/deepseek/messages/any-reference",
    "ds.effort",
    both,
    route("messages", model, { base: "/anthropic" }),
    (mode) => nativeGeneration(mode, msgAPI, accepted),
    "The Messages reference treats any as auto. The compatibility guide describes a rejection.",
  );
  // Sources checked 2026-12-18 · ds.effort
  // https://api-docs.deepseek.com/api/create-message/
  yield* rejected(
    "chat/deepseek/messages/any-guide",
    "ds.effort",
    msgAPI,
    any,
    {
      message: "Any is not supported in thinking mode with only client tools.",
    },
    {
      target: { base: "/anthropic" },
      note: "Use the alternative server response from the compatibility guide. Check fidelity in both branches.",
    },
  );
  const message = "No completion available.";
  const error = { message, code: "server_error", type: "server_error" };
  const input = vendorQuestion(
    model,
    { tools: [read], thinking: off, title: { enabled: true } },
    prior.content,
  );
  const empty = { ...counts, completion_tokens: 0, total_tokens: 289 };
  const failed: Generation = {
    body: input,
    result: { error, usage: empty },
    events: [
      chatChunk(model, [], {
        error,
        usage: empty,
        system_fingerprint: fingerprint,
      }),
    ],
    gate: { control: "rejected" },
    omitDone: true,
  };
  // Sources checked 2026-12-18 · ds.generation
  // https://api-docs.deepseek.com/guides/web_tools/#generation-failures
  yield* dsChat("generation-failed-first", "ds.generation", failed);
  const mError = {
    type: "error",
    error: { type: "api_error", message },
    usage: msgStart,
  };
  const mInput = {
    model,
    messages: [prior],
    tools: msgTools,
    title: { enabled: true },
  };
  // Sources checked 2026-12-18 · ds.generation
  // https://api-docs.deepseek.com/guides/web_tools/#generation-failures
  yield* dsMessages("generation-failed-first", "ds.generation", {
    body: mInput,
    result: mError,
    events: [mError],
    gate: { control: "rejected" },
  });
  // Sources checked 2026-12-18 · ds.generation
  // https://api-docs.deepseek.com/guides/web_tools/#generation-failures
  yield* dsResponses(
    "generation-failed-first",
    "ds.generation",
    responses(
      responseInput(
        prior.content,
        { tools: [read], title: { enabled: true } },
        model,
      ),
      [],
      { control: "no-output" },
      {
        status: "failed",
        common: respCommon,
        error: { code: "server_error", message },
        usage: {
          input_tokens: 289,
          output_tokens: 0,
          total_tokens: 289,
          input_tokens_details: { cached_tokens: 256 },
          output_tokens_details: { reasoning_tokens: 0 },
        },
      },
    ),
  );
}
