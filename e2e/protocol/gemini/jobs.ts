import { json, request, type Obj, type Request } from "../contract";
import { dialogue, route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import { b64 } from "../fixtures/media";
import {
  assistant,
  count,
  flash,
  follow,
  functions,
  hydrogen,
  instruction,
  start,
  text,
  visitor,
} from "./common";
import { board, document, remote } from "./media";

export const google = (
  path: string,
  value?: unknown,
  method?: Request["method"],
) => request(path, value, { auth: "x-goog-api-key", method });
const stats = (modality: string, tokenCount: number) => ({
  modality,
  tokenCount,
});
const generation = {
  model: "models/" + hydrogen,
  tools: functions,
  systemInstruction: instruction,
  contents: [start, assistant(text("North.")), follow],
  generationConfig: { thinkingConfig: { thinkingLevel: "LOW" } },
};

function* tokenCounts(): Plan {
  const cap = "gem.count";
  const target = route("gemini", hydrogen);
  const media = [
    visitor(
      board,
      document,
      {
        ...remote("audio/wav", "hour"),
        audioMetadata: { startOffset: "360s", endOffset: "370.250s" },
      },
      text("Compare."),
    ),
  ];
  for (const version of ["v1", "v1beta"]) {
    const path = "/" + version + "/models/" + hydrogen + ":countTokens";
    const id = "gemini/count/" + version + "/";
    const sample = (suffix: string, q: Obj, out: Obj, note?: string) =>
      single(id + suffix, cap, target, same(google(path, q), json(out)), note);
    // Sources checked 2026-12-18 · gem.count
    // https://aistudio.google.com/api-reference/tokens/count-tokens
    yield sample("contents", { contents: [start] }, { totalTokens: 8 });
    // Sources checked 2026-12-18 · gem.count
    // https://aistudio.google.com/api-reference/tokens/count-tokens
    yield sample(
      "full",
      { generateContentRequest: generation },
      { totalTokens: 166, promptTokensDetails: [stats("TEXT", 166)] },
    );
    // Sources checked 2026-12-18 · gem.count
    // https://aistudio.google.com/api-reference/tokens/count-tokens
    yield sample(
      "media",
      { contents: media },
      {
        totalTokens: 793,
        promptTokensDetails: [
          stats("IMAGE", 258),
          stats("DOCUMENT", 269),
          stats("AUDIO", 260),
          stats("TEXT", 6),
        ],
      },
    );
    const both = { contents: media, generateContentRequest: generation };
    // Sources checked 2026-12-18 · gem.count
    // https://aistudio.google.com/api-reference/tokens/count-tokens
    yield single(
      id + "both-strict",
      cap,
      target,
      same(
        google(path, both),
        googleError(
          "Specify only one token counting input.",
          "INVALID_ARGUMENT",
          400,
        ),
      ),
    );
    // Sources checked 2026-12-18 · gem.count
    // https://aistudio.google.com/api-reference/tokens/count-tokens
    yield sample(
      "both-ignore",
      both,
      { totalTokens: 166 },
      "The field description also allows an origin to ignore contents. Preserve both keys and that response.",
    );
  }
  // Sources checked 2026-12-18 · gem.count
  // https://aistudio.google.com/api-reference/tokens/count-tokens
  yield single(
    "gemini/count/explicit-cache",
    cap,
    route("gemini", flash),
    same(
      google("/v1beta/models/" + flash + ":countTokens", {
        generateContentRequest: {
          model: "models/" + flash,
          cachedContent: "cachedContents/schedule",
          contents: [start],
        },
      }),
      json({
        totalTokens: 2064,
        cachedContentTokenCount: 2048,
        cacheTokensDetails: [stats("TEXT", 2048)],
        promptTokensDetails: [stats("TEXT", 2064)],
      }),
    ),
  );
}

const meta = {
  key: "north-1",
  group: "north",
  trace: { turn: 1, previous: null },
};
const other = { key: "other-2", nested: { used: false } };
const inline = {
  requests: {
    requests: [
      {
        request: {
          contents: [start],
          systemInstruction: instruction,
          tools: functions,
        },
        metadata: meta,
      },
      {
        request: {
          contents: [visitor(board, text("What time?"))],
          generationConfig: { maxOutputTokens: 78 },
        },
        metadata: other,
      },
    ],
  },
};
const file = { fileName: "files/jobs202612" };
const model = "models/" + hydrogen;
const create = "/v1beta/" + model + ":batchGenerateContent";
const results = {
  modelVersion: hydrogen,
  responseId: "batch_1",
  candidates: [
    { content: assistant(text("North pier.")), finishReason: "STOP", index: 0 },
  ],
  usageMetadata: count(229, 6),
};
const failure = {
  code: 8,
  message: "Insufficient capacity for this item.",
  details: [
    { "@type": "type.googleapis.com/google.rpc.RetryInfo", retryDelay: "3s" },
  ],
};
const half = {
  inlinedResponses: {
    inlinedResponses: [
      { metadata: meta, response: results },
      { metadata: other, error: failure },
    ],
  },
};
const fileOutput = { responsesFile: "files/result12" };
const records =
  [
    { key: "other-2", error: failure },
    { key: "north-1", response: results },
  ]
    .map((record) => JSON.stringify(record))
    .join("\n") + "\n";
const created = "2026-12-12T12:02:56Z";
const updated = "2026-12-12T12:08:55.982Z";
const displayName = "North pier · December";
const type = (name: string) => ({
  "@type": "type.googleapis.com/google.ai.generativelanguage.v1beta." + name,
});
const destination = route("gemini", hydrogen);

export function jobStats(pending: number, ok: number, bad: number) {
  return {
    requestCount: String(pending + ok + bad),
    pendingRequestCount: String(pending),
    successfulRequestCount: String(ok),
    failedRequestCount: String(bad),
  };
}

function* jobs(): Plan {
  for (const [suffix, fromFile] of [
    ["inline", false],
    ["file", true],
  ] as const) {
    const name = "batches/" + (fromFile ? "file26" : "inline22");
    const path = "/v1beta/" + name;
    const { createdBatch, base, start, running, complete } =
      jobsCreatedBatchSetup(fromFile, name);
    const op = (meta: Obj, final?: Obj) =>
      json({
        name,
        metadata: { ...type("GenerateContentBatch"), ...meta },
        done: !!final,
        ...final,
      });
    const submit = same(google(create, { batch: createdBatch }), op(start));
    const poll = google(path, undefined, "GET");
    const response = {
      ...type("GenerateContentBatchOutput"),
      ...(fromFile ? fileOutput : half),
    };
    const ready = same(poll, op(complete, { response }));
    const download = same(
      google(
        "/download/v1beta/" + fileOutput.responsesFile + ":download?alt=media",
        undefined,
        "GET",
      ),
      {
        status: 200,
        bytes: b64(records),
        headers: { "content-type": "application/jsonl" },
      },
    );
    // Sources checked 2026-12-18 · gem.batch gem.jobs
    // https://aistudio.google.com/docs/batch-api
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield dialogue(
      "gemini/jobs/" + suffix,
      "gem.batch gem.jobs",
      "json",
      destination,
      [submit, same(poll, op(running)), ready, ...(fromFile ? [download] : [])],
    );
    const alt = {
      batch: {
        display_name: displayName,
        input_config: fromFile ? { file_name: file.fileName } : inline,
      },
    };
    // Sources checked 2026-12-18 · gem.batch
    // https://aistudio.google.com/docs/batch-api
    yield single(
      "gemini/jobs/implicit-model-" + suffix,
      "gem.batch",
      destination,
      same(google(create, alt), json({ name })),
    );
    // Sources checked 2026-12-18 · gem.jobs
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://aistudio.google.com/docs/batch-api
    yield dialogue(
      "gemini/jobs/edit-" + suffix,
      "gem.jobs",
      "json",
      destination,
      [
        submit,
        same(
          google(
            path + ":updateGenerateContentBatch?updateMask=priority",
            { name, priority: "9007199254740993" },
            "PATCH",
          ),
          json({ ...start, priority: "9007199254740993", updateTime: updated }),
        ),
      ],
    );
    for (const [state, code] of [
      ["FAILED", 13],
      ["CANCELLED", 1],
      ["EXPIRED", 4],
    ] as const) {
      const metadata = {
        ...base,
        state: "BATCH_STATE_" + state,
        endTime: state === "EXPIRED" ? "2026-12-14T12:03:00Z" : updated,
      };
      const response = op(metadata, {
        error: { code, message: state, details: [] },
      });
      // Sources checked 2026-12-18 · gem.batch gem.jobs
      // https://aistudio.google.com/docs/batch-api
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield dialogue(
        "gemini/jobs/" + suffix + "-" + state,
        "gem.batch gem.jobs",
        "json",
        destination,
        [
          submit,
          ...(state === "CANCELLED"
            ? [same(google(path + ":cancel"), json({}))]
            : []),
          same(poll, response),
          same(google(path, undefined, "DELETE"), json({})),
        ],
      );
    }
  }
  yield* jobsStable();
}

function jobsCreatedBatchSetup(fromFile: boolean, name: string) {
  const createdBatch = {
    displayName,
    inputConfig: fromFile ? file : inline,
    model,
    priority: "-3",
  };
  const base = { ...createdBatch, name, createTime: created };
  const start = {
    ...base,
    state: "BATCH_STATE_PENDING",
    batchStats: jobStats(2, 0, 0),
  };
  const running = {
    ...base,
    state: "BATCH_STATE_RUNNING",
    batchStats: jobStats(1, 1, 0),
    updateTime: updated,
  };
  const complete = {
    ...base,
    state: "BATCH_STATE_SUCCEEDED",
    batchStats: jobStats(0, 1, 1),
    endTime: updated,
  };
  return { createdBatch, base, start, running, complete };
}

function* jobsStable(): Plan {
  const stableName = "batches/stable21";
  // Sources checked 2026-12-18 · gem.batch gem.jobs
  // https://aistudio.google.com/docs/batch-api
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield dialogue(
    "gemini/jobs/stable",
    "gem.batch gem.jobs",
    "json",
    destination,
    [
      same(
        google("/v1/" + model + ":batchGenerateContent", {
          batch: { displayName, inputConfig: inline },
        }),
        json({ name: stableName, done: false }),
      ),
      same(
        google("/v1/" + stableName, undefined, "GET"),
        json({
          name: stableName,
          done: true,
          response: {
            "@type":
              "type.googleapis.com/google.ai.generativelanguage.v1.GenerateContentBatchOutput",
            ...half,
          },
        }),
      ),
    ],
  );
  const list = "/v1beta/batches?pageSize=1";
  // Sources checked 2026-12-18 · gem.jobs
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  // https://aistudio.google.com/docs/batch-api
  yield single(
    "gemini/jobs/unsupported-partial",
    "gem.jobs",
    destination,
    same(
      google(list + "&returnPartialSuccess=true", undefined, "GET"),
      googleError(
        "Partial success requires a cross-collection request.",
        "UNIMPLEMENTED",
        501,
      ),
    ),
  );
  // Sources checked 2026-12-18 · gem.jobs
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  // https://aistudio.google.com/docs/batch-api
  yield dialogue("gemini/jobs/pages", "gem.jobs", "json", destination, [
    same(
      google(list, undefined, "GET"),
      json({
        operations: [{ name: "batches/one", done: false }],
        nextPageToken: "page+2/=",
      }),
    ),
    same(
      google(list + "&pageToken=page%2B2%2F%3D", undefined, "GET"),
      json({
        operations: [{ name: "batches/two", done: true, error: failure }],
      }),
    ),
  ]);
  // Sources checked 2026-12-18 · gem.batch
  // https://aistudio.google.com/docs/batch-api
  yield single(
    "gemini/jobs/two-sources",
    "gem.batch",
    destination,
    same(
      google(create, {
        batch: { displayName, inputConfig: { ...file, ...inline } },
      }),
      googleError("Choose one source.", "INVALID_ARGUMENT", 400),
    ),
  );
}

export function* googleJobs(): Plan {
  yield* tokenCounts();
  yield* jobs();
}
