import { both, live, signal, type Obj } from "../contract";
import { variants, type Plan } from "../examples";
import { b64, jpeg, pages, pcm, png, wave } from "../fixtures/media";
import { question } from "./common";
import {
  cases,
  contentTag,
  query,
  phrase,
  generated,
  count,
  normal,
  source,
  tool,
  reply,
  thinking,
  textGate,
  toolTag,
  model,
  interaction,
  fc,
  fr,
  first,
  second,
  user,
} from "./interaction-common";

export const googleFile = (name: string) =>
  "https://generativelanguage.googleapis.com/v1beta/files/" + name;

export const board = {
  type: "image",
  mime_type: "image/jpeg",
  data: jpeg,
  resolution: "high",
};

export const processing = {
  type: "static",
  start_offset: "1.250s",
  end_offset: "8s",
};

export const video = {
  type: "video",
  mime_type: "video/mp4",
  uri: googleFile("boat"),
};

export function* content(): Plan {
  const requestTypes = {
    inline: board,
    image: {
      type: "image",
      mime_type: "image/png",
      uri: googleFile("photo"),
      resolution: "ultra_high",
    },
    audio: {
      type: "audio",
      mime_type: "audio/wav",
      data: wave(16000),
      channels: 1,
      sample_rate: 16000,
    },
    audioURI: {
      type: "audio",
      mime_type: "audio/mpeg",
      uri: googleFile("clip"),
      processing,
    },
    video: {
      ...video,
      resolution: "medium",
      processing: {
        ...processing,
        fps: 2.5,
        content_layers: ["frames", "audio", "transcript"],
      },
    },
    automatic: { ...video, processing: "auto" },
    page: {
      type: "document",
      mime_type: "application/pdf",
      resolution: "high",
      data: pages(3),
      processing: {
        type: "static",
        page_options: {
          start_page: 2,
          end_page: 3,
          content_layers: ["page_image", "page_text"],
        },
      },
    },
    sheet: {
      type: "document",
      mime_type:
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
      uri: googleFile("times"),
      processing: {
        type: "static",
        spreadsheet_options: {
          visible_cells: "B2:F6",
          sheet_index: 2,
          content_layers: ["visual", "data", "formulas"],
        },
      },
    },
  };
  for (const [name, media] of Object.entries(requestTypes))
    // Sources checked 2026-12-18 · gem.interaction.content
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
    yield* cases(
      "input-" + name,
      contentTag,
      query([phrase("Look or listen."), media, phrase(question)]),
    );
  yield* contentImage();
  const asr = (mode: unknown) =>
    query(
      [requestTypes.audioURI],
      {
        generation_config: {
          transcription_config: {
            mode,
            language_codes: ["en-US"],
            custom_vocabulary: ["Ferry"],
          },
        },
      },
      "gemini-transcribe-1",
    );
  yield* contentTranscribe(asr);
}

function* contentTranscribe(
  asr: (mode: unknown) => { model: string; input: unknown },
): Plan {
  const asrRequest = asr({
    type: "verbatim",
    timestamp_granularities: ["word"],
    diarization_mode: "speaker",
  });
  const annotations = [
    {
      type: "word_info",
      text: "North",
      start_offset: "0.02s",
      end_offset: "0.5s",
      speaker: "spk:0",
      language_code: "en",
      start_index: 0,
      end_index: 5,
    },
    {
      type: "word_info",
      text: "pier",
      start_offset: "0.5s",
      end_offset: "0.9s",
      speaker: "spk:0",
      language_code: "en",
      start_index: 6,
      end_index: 10,
    },
  ];
  // Sources checked 2026-12-18 · gem.interaction.content
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
  yield* cases("transcribe", contentTag, asrRequest, [
    generated(
      [phrase("North pier.", { annotations })],
      [...normal, { type: "text_annotation_delta", annotations }],
    ),
  ]);
  // Sources checked 2026-12-18 · gem.interaction.content
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
  yield* cases(
    "transcribe-edit",
    contentTag,
    asr({ type: "smart", source_text: "South pier." }),
  );
}

function* contentImage(): Plan {
  const mime_type = "image/png";
  const picture = (data: string, annotations?: Obj[]) => ({
    type: "image",
    mime_type,
    data,
    ...(annotations ? { annotations } : {}),
  });
  const prompt = query(
    [
      picture(png(1), [
        { type: "image_metadata", reference_type: "base_image" },
      ]),
      picture(png("binary"), [
        { type: "image_metadata", reference_type: "mask" },
      ]),
      phrase("Replace the white area with a blue field. Describe the edit."),
    ],
    {
      response_format: [
        { type: "text" },
        {
          type: "image",
          mime_type,
          image_size: "1K",
          aspect_ratio: "1:1",
          background: "opaque",
        },
      ],
    },
    "gemini-nano-banana-3",
  );
  const after = png("edited");
  const caption = phrase("A blue field.");
  // Sources checked 2026-12-18 · gem.interaction.content
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
  yield* cases(
    "image",
    contentTag,
    prompt,
    [generated([picture(after), caption])],
    live(signal(after, "media"), "blue"),
    {
      extra: {
        usage: {
          ...count(2300, 1126, 0),
          output_tokens_by_modality: [
            { modality: "image", tokens: 1120 },
            { modality: "text", tokens: 6 },
          ],
        },
      },
    },
  );
  yield* contentSpeech();
}

function* contentSpeech(): Plan {
  const q = query(
    [
      phrase("Board at pier four.", {
        annotations: [
          {
            type: "speech_metadata",
            speaker: "A",
            style: "clear",
            start_index: 0,
            end_index: 19,
          },
        ],
      }),
    ],
    {
      generation_config: {
        structured_speech_config: {
          speakers: [{ voice: "Kore", speaker: "A", language: "en-US" }],
          text_normalization: "enabled",
        },
      },
      response_format: {
        type: "audio",
        mime_type: "audio/l16",
        sample_rate: 24000,
        delivery: "inline",
      },
    },
    "gemini-3.8-flash-tts",
  );
  const sound = (data: string) => ({
    type: "audio",
    mime_type: "audio/l16",
    sample_rate: 24000,
    channels: 1,
    data,
  });
  const a = pcm();
  const b = pcm(24000, 2400, 440);
  const combined = Buffer.concat([
    Buffer.from(a, "base64"),
    Buffer.from(b, "base64"),
  ]).toString("base64");
  // Sources checked 2026-12-18 · gem.interaction.content
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Content
  yield* cases(
    "speech",
    contentTag,
    q,
    [generated([sound(combined)], [sound(a), sound(b)])],
    live(signal(a, "audio"), signal(b, "audio")),
    {
      extra: {
        usage: {
          ...count(26, 8, 0),
          output_tokens_by_modality: [{ modality: "audio", tokens: 8 }],
        },
      },
    },
  );
}

interface Hosted {
  kind: string;
  tool?: Obj;
  input?: unknown;
  call: Obj;
  reply: Obj;
  annotation?: Obj;
}

export function* hosted(): Plan {
  const queries = ["North pier"];
  const review = { title: "Easy to find", url: source, review_id: "rev5" };
  const place = {
    place_id: "places/port11",
    name: "North",
    url: source,
    review_snippets: [review],
  };
  const examples: Hosted[] = [
    {
      kind: "google_search",
      tool: { type: "google_search", search_types: ["web_search"] },
      call: { arguments: { queries }, search_type: "web_search" },
      reply: {
        result: [{ search_suggestions: "<div>Pier</div>" }],
        is_error: false,
      },
      annotation: { type: "url_citation", title: "Pier", url: source },
    },
    {
      kind: "google_maps",
      tool: {
        type: "google_maps",
        latitude: 22.31,
        longitude: 114.17,
        enable_widget: true,
      },
      call: { arguments: { queries } },
      reply: {
        result: [{ places: [place], widget_context_token: "widget_14" }],
      },
      annotation: { type: "place_citation", ...place },
    },
    {
      kind: "url_context",
      tool: { type: "url_context" },
      input: "Compare " + source,
      call: { arguments: { urls: [source] } },
      reply: { result: [{ url: source, status: "success" }], is_error: false },
      annotation: { type: "url_citation", url: source },
    },
    {
      kind: "file_search",
      tool: {
        type: "file_search",
        file_search_store_names: ["fileSearchStores/port-4"],
        metadata_filter: 'day = "monday"',
        top_k: 3,
      },
      call: {},
      reply: {},
      annotation: {
        type: "file_citation",
        document_uri: source,
        file_name: "times.pdf",
        source: "schedule",
        media_id: "fileSearchStores/port-4/media/crop",
        page_number: 2,
        custom_metadata: { day: "monday" },
      },
    },
    {
      kind: "code_execution",
      tool: { type: "code_execution" },
      call: { arguments: { language: "python", code: "print('North')" } },
      reply: { result: "North\n", is_error: false },
    },
    {
      kind: "processing",
      input: [{ ...video, processing: "agentic" }, phrase(question)],
      call: {},
      reply: {},
    },
    {
      kind: "mcp_server_tool",
      tool: {
        type: "mcp_server",
        name: "dock",
        url: "https://example.invalid/mcp",
        headers: { "X-Tenant": "north" },
        allowed_tools: [{ mode: "auto", tools: [tool.name] }],
      },
      call: {
        name: tool.name,
        server_name: "dock",
        arguments: { port: "North" },
      },
      reply: {
        name: tool.name,
        server_name: "dock",
        result: [phrase("09:35")],
      },
    },
    {
      kind: "tool_search",
      tool: { type: "tool_search", execution: "server" },
      call: { arguments: { function_names: [tool.name] } },
      reply: { result: [tool] },
    },
  ];
  for (const part of examples) {
    const { kind, annotation } = part;
    const tools = part.tool ? [part.tool] : [];
    if (kind === "tool_search")
      tools.push({
        ...tool,
        short_description: "Read a time.",
        defer_loading: true,
      });
    yield* hostedThenFunction(part, kind, annotation, tools);
  }
}

function* hostedThenFunction(
  part: Hosted,
  kind: string,
  annotation: Obj | undefined,
  tools: Obj[],
): Plan {
  const id = "hosted-8";
  const q = query(part.input, tools.length ? { tools } : {});
  const signed = kind !== "mcp_server_tool";
  const initial = (type: string, fields: Obj) => ({
    type,
    ...fields,
    ...(signed ? { signature: "" } : {}),
  });
  const c = initial(kind + "_call", { id });
  const r = initial(kind + "_result", { call_id: id });
  const call = {
    ...part.call,
    ...(signed ? { signature: b64("call-" + kind) } : {}),
  };
  const result = {
    ...part.reply,
    ...(signed ? { signature: b64("response-" + kind) } : {}),
  };
  const annotations = annotation
    ? [{ ...annotation, start_index: 0, end_index: 5 }]
    : undefined;
  const text = annotations
    ? generated(
        [phrase("North pier.", { annotations })],
        [...normal, { type: "text_annotation_delta", annotations }],
      )
    : reply;
  const callDelta: Obj = { type: c.type, ...call };
  if (kind === "google_search") delete callDelta.search_type;
  const responseDelta = {
    type: r.type,
    ...(kind === "file_search" ? { result: [] } : {}),
    ...result,
  };
  const parts = [
    { initial: c, full: { ...c, ...call }, deltas: [callDelta] },
    { initial: r, full: { ...r, ...result }, deltas: [responseDelta] },
  ];
  const qUsage = {
    ...count(159, 8, 63, 36),
    tool_use_tokens_by_modality: [{ modality: "text", tokens: 36 }],
    ...(["google_maps", "google_search"].includes(kind)
      ? { grounding_tool_count: [{ type: kind, count: 1 }] }
      : {}),
  };
  // Sources checked 2026-12-18 · gem.interaction.hosted
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Step
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
  yield* cases(
    "hosted-" + kind,
    "gem.interaction.hosted",
    q,
    [...parts, thinking(false), text],
    kind === "code_execution"
      ? live(signal("print", "code"), signal("North", "result"))
      : textGate,
    { extra: { usage: qUsage } },
  );
  if (kind === "google_search") {
    const mixed = { ...q, tools: [...tools, tool], store: true };
    // Sources checked 2026-12-18 · gem.interaction.tool gem.interaction.hosted
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Step
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
    yield* variants(
      "gemini/interaction/search-then-function",
      toolTag + " gem.interaction.hosted",
      both,
      model(mixed),
      (mode) => [
        interaction(
          mode,
          mixed,
          [
            ...parts,
            thinking(false),
            fc("c1", "North", false),
            fc("c2", "South", false),
          ],
          live(signal("North", "arguments"), signal("South", "arguments")),
          { extra: { status: "requires_action", usage: qUsage } },
        ),
        interaction(
          mode,
          query([fr("c1", "Boarding"), fr("c2", "Closed")], {
            previous_interaction_id: first,
          }),
          [reply],
          textGate,
          { extra: { id: second } },
        ),
      ],
    );
  }
  // Sources checked 2026-12-18 · gem.interaction.hosted
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:Step
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
  yield* cases("history-" + kind, "gem.interaction.hosted", {
    ...q,
    store: false,
    input: [
      Array.isArray(part.input)
        ? user(...part.input)
        : user(phrase(String(part.input ?? question))),
      ...parts.map((v) => v.full),
      thinking(false).full,
      text.full,
      user(phrase("Repeat the port.")),
    ],
  });
}
