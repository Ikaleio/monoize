import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { b64 } from "../fixtures/media";
import {
  assistant,
  body,
  count,
  custom,
  follow,
  functions,
  hydrogen,
  invalid,
  onlyStreams,
  simple,
  signed,
  start,
  text,
  visitor,
} from "./common";
import { call, result } from "./functions";

const home = "https://example.invalid/pier/";
const source = home + "timetable";
const picture = home + "photo.png";
const document = "fileSearchStores/harbor-42";
const queries = ["North pier schedule", "North pier boarding map"];
const citationMetadata = {
  citationSources: [
    { startIndex: 0, endIndex: 6, uri: source, license: "CC0-1.0" },
    { startIndex: 6, endIndex: 15, uri: home },
  ],
};
const searchEntryPoint = {
  renderedContent: '<div data-ref="4">Port map · 船</div>',
  sdkBlob: b64(
    JSON.stringify([
      [queries[0], source],
      [queries[1], home],
    ]),
  ),
};
const web = { web: { uri: source, title: "港口" } };
const image = {
  image: {
    title: "Pier",
    sourceUri: home,
    imageUri: picture,
    domain: "example.invalid",
  },
};
const map = {
  maps: {
    title: "North pier",
    uri: home,
    placeId: "places/synthetic-pier",
    text: "Dock information",
    placeAnswerSources: {
      reviewSnippets: [
        {
          reviewId: "review1",
          googleMapsUri: home + "review",
          title: "A quick walk",
        },
        {
          reviewId: "review2",
          googleMapsUri: home + "review2",
          title: "New ramp",
        },
      ],
    },
  },
};
const retrievedContext = {
  fileSearchStore: document,
  uri: source,
  title: "schedule.pdf",
  text: "Pier 4",
  pageNumber: 4,
  mediaId: document + "/media/media-12",
  customMetadata: [
    { key: "port", stringValue: "north" },
    { key: "fare", numericValue: 10.25 },
    { key: "lines", stringListValue: { values: ["blue", "本地", "night"] } },
  ],
};
const store = {
  fileSearchStoreNames: [document, "fileSearchStores/arrivals"],
  metadataFilter: 'port = "north"',
  topK: 3,
};
const widget = "opaque-widget-token";
const support = (
  partIndex: number,
  startIndex: number,
  endIndex: number,
  text: string,
  groundingChunkIndices: number[],
  confidenceScores: number[],
  extra: Obj = {},
) => ({
  segment: { partIndex, startIndex, endIndex, text },
  groundingChunkIndices,
  confidenceScores,
  ...extra,
});
const place = support(0, 0, 6, "北岸", [0], [0.98]);
const placeTime = support(0, 10, 15, "09:35", [0, 1], [0.6, 0.85], {
  renderedParts: [0],
});
const date = {
  startTime: "2026-10-05T00:00:00Z",
  endTime: "2026-10-08T00:00:00.123Z",
};
const retrievalConfig = {
  latLng: { latitude: 22.305, longitude: 114.171 },
  languageCode: "zh-Hant",
};
const webSearch = { searchTypes: { webSearch: {} } };
const imageSearch = { searchTypes: { imageSearch: {} } };
const searchBoth = {
  searchTypes: { ...webSearch.searchTypes, ...imageSearch.searchTypes },
};
const toolConfig = { includeServerSideToolInvocations: true };

function* search(): Plan {
  const query = (googleSearch: Obj) =>
    body(
      { tools: [{ googleSearch }] },
      googleSearch === imageSearch || googleSearch === searchBoth
        ? "gemini-nano-banana-3"
        : hydrogen,
    );
  const metadata = {
    groundingChunks: [web, image],
    groundingSupports: [place, placeTime],
    webSearchQueries: queries,
    imageSearchQueries: ["North pier photo"],
    searchEntryPoint,
  };
  const context = text("Checking the timetable.", { thought: true });
  const chunks = [[context], [text("北岸🚢09:35", signed)]];
  const thinking = {
    generationConfig: { thinkingConfig: { includeThoughts: true } },
  };
  for (const [label, googleSearch] of Object.entries({
    defaults: {},
    explicit: webSearch,
    timed: { ...webSearch, timeRangeFilter: date },
    image: imageSearch,
    both: searchBoth,
  })) {
    const groundingMetadata =
      label === "both"
        ? metadata
        : label === "image"
          ? {
              groundingChunks: [image],
              imageSearchQueries: metadata.imageSearchQueries,
              groundingSupports: [place],
            }
          : {
              groundingChunks: [web],
              webSearchQueries: queries,
              groundingSupports: [place],
              searchEntryPoint,
            };
    // Sources checked 2026-12-18 · gem.search
    // https://aistudio.google.com/docs/google-search?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* custom(
      "search/" + label,
      "gem.search",
      { ...query(googleSearch), ...thinking },
      [text("北岸🚢09:35", signed)],
      chunks,
      live(signal("Checking", "reasoning"), "09:35"),
      {
        usage: count(89, 13, 105, 73),
        candidate: { citationMetadata, groundingMetadata },
      },
    );
  }
  yield* searchRange(query);
  const startText = text("North");
  const detail = text("🚢北岸09:35", signed);
  // Sources checked 2026-12-18 · gem.search
  // https://aistudio.google.com/docs/google-search?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* custom(
    "search/part-offsets",
    "gem.search",
    query(searchBoth),
    [startText, detail],
    [[text("Map: ")], [startText, detail]],
    live("Map", "北岸"),
    {
      candidate: {
        groundingMetadata: {
          ...metadata,
          groundingSupports: [
            support(1, 4, 10, "北岸", [1, 0], [0.84, 0.53], {
              renderedParts: [1],
            }),
            support(1, 10, 15, "09:35", [0], [0.98]),
          ],
        },
      },
    },
  );
}

function* searchRange(
  query: (googleSearch: Obj) => {
    model: string;
    contents: { role: string; parts: Obj[] }[];
  },
): Plan {
  for (const [tag, timeRangeFilter] of Object.entries({
    start: { startTime: date.startTime },
    end: { endTime: date.endTime },
  })) {
    // Sources checked 2026-12-18 · gem.search
    // https://aistudio.google.com/docs/google-search?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* invalid(
      "search/range-" + tag,
      "gem.search",
      query({ timeRangeFilter }),
      "Specify both endpoints of a search interval.",
    );
  }
  for (const dynamicThreshold of [0, 0.48, 1]) {
    const dynamicRetrievalConfig = { mode: "MODE_DYNAMIC", dynamicThreshold };
    const q = body(
      { tools: [{ googleSearchRetrieval: { dynamicRetrievalConfig } }] },
      "gemini-1.5-flash",
    );
    // Sources checked 2026-12-18 · gem.search
    // https://aistudio.google.com/docs/google-search?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "search/historical-" + dynamicThreshold,
      "gem.search",
      q,
      {
        candidate: {
          groundingMetadata: {
            retrievalMetadata: { googleSearchDynamicRetrievalScore: 0.73 },
            ...(dynamicThreshold < 0.73
              ? { groundingChunks: [web], webSearchQueries: queries }
              : {}),
          },
        },
      },
      "Historical dynamic retrieval profile.",
    );
  }
  const frame = (value: string, groundingMetadata: Obj, finish = false) => ({
    modelVersion: hydrogen,
    responseId: "grounding42",
    candidates: [
      {
        index: 0,
        content: assistant(text(value, finish ? signed : {})),
        groundingMetadata,
        ...(finish ? { finishReason: "STOP", citationMetadata } : {}),
      },
    ],
    ...(finish ? { usageMetadata: count(78, 15, 59, 182) } : {}),
  });
  // Sources checked 2026-12-18 · gem.search.chunks gem.search gem.stream
  // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
  // https://aistudio.google.com/docs/google-search?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* onlyStreams(
    "search/cross-frame-index",
    "gem.search.chunks gem.search gem.stream",
    {
      body: query(webSearch),
      result: frame(
        "北岸🚢09:35",
        {
          groundingChunks: [web, { web: { uri: home, title: "Schedule" } }],
          groundingSupports: [place, placeTime],
          webSearchQueries: queries,
        },
        true,
      ),
      gate: live("北岸", "09:35"),
      fragment: true,
      events: [
        frame("北岸🚢", {
          groundingChunks: [web],
          webSearchQueries: queries,
          groundingSupports: [place],
        }),
        frame(
          "09:35",
          {
            groundingChunks: [{ web: { uri: home, title: "Schedule" } }],
            groundingSupports: [
              support(0, 0, 5, "09:35", [0, 1], [0.6, 0.85], {
                renderedParts: [0],
              }),
            ],
            searchEntryPoint,
          },
          true,
        ),
      ],
    },
    "The last frame cites two sources but introduces only one. Chunk indexes span frames. Byte offsets address the supplied Part.",
  );
}

const anchored = (
  id: string,
  tag: string,
  q: Obj,
  options: { candidate: Obj },
) =>
  custom(
    id,
    tag,
    q,
    [text("North pier at 09:35.")],
    [[text("Location: ")], [text("North pier at 09:35.")]],
    live("Location", "North"),
    options,
  );

function* providers(): Plan {
  for (const enableWidget of [false, true]) {
    const q = body({
      tools: [{ googleMaps: { enableWidget } }],
      toolConfig: { retrievalConfig },
    });
    // Sources checked 2026-12-18 · gem.maps
    // https://aistudio.google.com/docs/maps-grounding?generate-content=true
    yield* anchored("maps/widget-" + enableWidget, "gem.maps", q, {
      candidate: {
        groundingMetadata: {
          groundingChunks: [map],
          groundingSupports: [support(0, 0, 5, "North", [0], [0.95])],
          ...(enableWidget ? { googleMapsWidgetContextToken: widget } : {}),
        },
      },
    });
  }
  const urls = ["SUCCESS", "ERROR", "PAYWALL", "UNSAFE", "UNSPECIFIED"].map(
    (value, n) => ({
      retrievedUrl: n === 0 ? source : home + "page-" + n,
      urlRetrievalStatus: "URL_RETRIEVAL_STATUS_" + value,
    }),
  );
  const links = urls.map(({ retrievedUrl }) => retrievedUrl).join("\n");
  for (const tools of [
    [{ urlContext: {} }],
    [{ urlContext: {} }, { googleSearch: {} }],
  ]) {
    // Sources checked 2026-12-18 · gem.url
    // https://aistudio.google.com/docs/url-context?generate-content=true
    yield* anchored(
      "url/retrieval-" + tools.length,
      "gem.url",
      body({ tools }, hydrogen, "Compare these links.\n" + links),
      {
        candidate: {
          urlContextMetadata: { urlMetadata: urls },
          groundingMetadata: {
            groundingChunks: [web],
            groundingSupports: [support(0, 0, 5, "North", [0], [0.71])],
          },
        },
      },
    );
  }
  for (const [key, other] of Object.entries({
    search: { googleSearch: {} },
    url: { urlContext: {} },
  }))
    // Sources checked 2026-12-18 · gem.files
    // https://aistudio.google.com/docs/file-search?generate-content=true
    yield* invalid(
      "files/incompatible-" + key,
      "gem.files",
      body({ tools: [{ fileSearch: store }, other] }),
      "File search cannot be combined with that hosted tool.",
    );
  yield* providersFiles();
}

function* providersFiles(): Plan {
  const groundingAttributions = [
    {
      sourceId: { groundingPassage: { passageId: "schedule", partIndex: 0 } },
      content: { parts: [text("North")] },
    },
    {
      sourceId: {
        semanticRetrieverChunk: {
          source: "corpora/42",
          chunk: "corpora/42/documents/book/chunks/4",
        },
      },
      content: { parts: [text("09:35")] },
    },
  ];
  for (const [profile, fileSearch] of Object.entries({
    one: { fileSearchStoreNames: [document] },
    many: store,
  })) {
    // Sources checked 2026-12-18 · gem.files
    // https://aistudio.google.com/docs/file-search?generate-content=true
    yield* anchored(
      "files/" + profile,
      "gem.files",
      body({ tools: [{ fileSearch }] }),
      {
        candidate: {
          groundingMetadata: {
            groundingChunks: [{ retrievedContext }],
            groundingSupports: [support(0, 0, 5, "North", [0], [0.67])],
          },
        },
      },
    );
  }
  // Sources checked 2026-12-18 · gem.files
  // https://aistudio.google.com/docs/file-search?generate-content=true
  yield* simple(
    "files/attribution",
    "gem.files",
    body({ tools: [{ fileSearch: store }] }),
    {
      candidate: { groundingAttributions },
    },
    "Compatibility sample for attribution source unions in Candidate.",
  );
  for (const terminateOnClose of [false, true]) {
    const mcpServers = [
      {
        name: "harbor",
        streamableHttpTransport: {
          url: "https://example.invalid/mcp",
          headers: {
            Authorization: "Bearer fictional-server-token",
            "X-Route": "north",
          },
          timeout: "15.250s",
          sseReadTimeout: "45.000000001s",
          terminateOnClose,
        },
      },
      {
        name: "ships",
        streamableHttpTransport: { url: "https://ships.invalid/mcp?shard=A" },
      },
    ];
    // Sources checked 2026-12-18 · gem.mcp
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "mcp/termination-" + terminateOnClose,
      "gem.mcp",
      body({ tools: [{ mcpServers }] }),
    );
  }
}

const hosts: [string, Obj, Obj?, Obj?][] = [
  [
    "GOOGLE_SEARCH_WEB",
    { googleSearch: webSearch },
    { queries },
    { search_suggestions: "<span>North pier</span>" },
  ],
  [
    "GOOGLE_SEARCH_IMAGE",
    { googleSearch: imageSearch },
    { queries: ["north pier picture"] },
    { search_suggestions: "pier" },
  ],
  [
    "GOOGLE_MAPS",
    { googleMaps: { enableWidget: true } },
    { queries },
    { places: [map.maps], google_maps_widget_context_token: widget },
  ],
  [
    "URL_CONTEXT",
    { urlContext: {} },
    { urls: [source] },
    {
      url_metadata: [
        {
          retrieved_url: source,
          url_retrieval_status: "URL_RETRIEVAL_STATUS_SUCCESS",
        },
      ],
    },
  ],
  ["FILE_SEARCH", { fileSearch: store }],
];

function* circulation(): Plan {
  const tag = "gem.tools.mixed";
  const customCall = call("departure_43", "North", signed);
  for (const [toolType, hosted, args, response] of hosts) {
    const id = "server_" + toolType;
    const note =
      toolType === "GOOGLE_SEARCH_IMAGE"
        ? "Discovery compatibility probe. Public image search is documented on image generation models."
        : undefined;
    const tc = {
      toolCall: { id, toolType, ...(args ? { args } : {}) },
      thoughtSignature: b64(id + "-call"),
    };
    const tr = {
      toolResponse: { id, toolType, ...(response ? { response } : {}) },
      thoughtSignature: b64(id + "-reply"),
    };
    const base = [tc, tr];
    const visible = [
      text("North", { thoughtSignature: b64("location") }),
      text(" gate.", signed),
    ];
    const steps = [...base, ...visible];
    // Sources checked 2026-12-18 · gem.tools.mixed
    // https://aistudio.google.com/docs/tool-combination?generate-content=true
    yield* custom(
      "hosted/only-" + toolType,
      tag,
      body({ tools: [hosted], toolConfig }),
      steps,
      steps.map((p) => [p]),
      live("North", "gate"),
      { usage: count(77, 24, 140, 52) },
      note,
    );
    const mix = { tools: [hosted, ...functions], toolConfig };
    for (const position of ["first", "last"]) {
      const order =
        position === "first" ? [customCall, ...base] : [...base, customCall];
      const all = [
        text("Checking.", { thought: true, thoughtSignature: b64("check") }),
        ...order,
      ];
      const query = configForMixed(mix);
      // Sources checked 2026-12-18 · gem.tools.mixed
      // https://aistudio.google.com/docs/tool-combination?generate-content=true
      yield* custom(
        "hosted/mixed-" + toolType + "-" + position,
        tag,
        query,
        all,
        all.map((item) => [item]),
        live(signal("Checking", "reasoning"), signal("North", "arguments")),
        { usage: count(125, 41, 85, 72) },
        note,
      );
      // Sources checked 2026-12-18 · gem.tools.mixed
      // https://aistudio.google.com/docs/tool-combination?generate-content=true
      yield* simple(
        "hosted/replay-" + toolType + "-" + position,
        tag,
        {
          ...query,
          contents: [start, assistant(...all), visitor(result("departure_43"))],
        },
        {},
        note,
      );
    }
    // Sources checked 2026-12-18 · gem.tools.mixed
    // https://aistudio.google.com/docs/tool-combination?generate-content=true
    yield* simple(
      "hosted/history-" + toolType,
      tag,
      body({
        tools: [hosted],
        toolConfig,
        contents: [start, assistant(...steps), follow],
      }),
      {},
      note,
    );
  }
  const tools = [...functions, { googleSearch: {} }];
  for (const mode of ["NONE", "VALIDATED"])
    // Sources checked 2026-12-18 · gem.tools.mixed
    // https://aistudio.google.com/docs/tool-combination?generate-content=true
    yield* simple(
      "hosted/config-" + mode,
      tag,
      body({
        tools,
        toolConfig: { ...toolConfig, functionCallingConfig: { mode } },
      }),
    );
  // Sources checked 2026-12-18 · gem.tools.mixed
  // https://aistudio.google.com/docs/tool-combination?generate-content=true
  yield* invalid(
    "hosted/auto",
    tag,
    body({
      tools,
      toolConfig: { ...toolConfig, functionCallingConfig: { mode: "AUTO" } },
    }),
    "AUTO does not support combined tools.",
  );
  for (const [name, extra] of Object.entries({
    omitted: {},
    off: { toolConfig: { includeServerSideToolInvocations: false } },
  })) {
    // Sources checked 2026-12-18 · gem.tools.mixed
    // https://aistudio.google.com/docs/tool-combination?generate-content=true
    yield* invalid(
      "hosted/flag-" + name,
      tag,
      body({ tools, ...extra }),
      "Enable server tool context circulation.",
    );
  }
}

function configForMixed(mix: Obj) {
  return body({
    ...mix,
    generationConfig: { thinkingConfig: { includeThoughts: true } },
  });
}

export function* grounding(): Plan {
  yield* search();
  yield* providers();
  yield* circulation();
}
