import { json, type Obj } from "../contract";
import { dialogue, route, same, single, type Plan } from "../examples";
import { googleError } from "../fixtures/errors";
import { b64 } from "../fixtures/media";
import { google, jobStats } from "../gemini/jobs";
import { current, old, phrase, prefix, word } from "./common";
import { embed, embedding, reduced, stats, text, uri } from "./google";

const tag = "emb.google.async";
const created = "2026-12-12T03:01:00.120Z";
const updated = "2026-12-12T03:03:46.981Z";
const ended = "2026-12-12T03:09:58Z";
const id = "batches/embedding42";
const metadata = [
  { key: "c2", slot: 5 },
  { key: "c0", labels: { group: "北岸", second: null } },
  { key: "c1", slot: 0 },
];
const file = { fileName: "files/embed-job" };
const failure = {
  code: 3,
  message: "Invalid input.",
  details: [
    {
      "@type": "type.googleapis.com/google.rpc.BadRequest",
      fieldViolations: [{ field: "content", description: "Invalid content." }],
    },
  ],
};

export function* embeddingJobs(): Plan {
  for (const version of ["v1", "v1beta"])
    for (const model of [old, current]) {
      const root = prefix("async/" + version + "/" + model + "/");
      const target = route("gemini", model);
      const path = uri(model, "asyncBatchEmbedContent", version);
      const track = "/" + version + "/" + id;
      const poll = google(track, undefined, "GET");
      const requests = [word, phrase, "北岸"].map((value, i) => ({
        request: embed(model, [text(value)], reduced(128)),
        metadata: metadata[i],
      }));
      const inline = { requests: { requests } };
      const initial = {
        model: "models/" + model,
        displayName: "Public schedules",
        priority: "-10",
      };
      for (const [via, inputConfig] of Object.entries({ inline, file })) {
        const { post, running, ready, download, active, operation } =
          batchLifecycle(model, version, via, inputConfig);
        // Sources checked 2026-12-18 · emb.google.async
        // https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
        yield dialogue(
          root + via,
          tag,
          "json",
          target,
          [post, running, ready, ...(via === "file" ? [download] : [])],
          via === "file"
            ? "Each downloaded line is an EmbedContentResponse."
            : "The operation succeeds even when an individual input fails. Keep the exact metadata on each inline entry.",
        );
        if (version === "v1beta") yield* sdkJob(model, via, inputConfig);
        const patch = google(
          track + ":updateEmbedContentBatch?updateMask=priority",
          { name: id, priority: "9007199254740995" },
          "PATCH",
        );
        // Sources checked 2026-12-18 · emb.jobs
        // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
        // https://aistudio.google.com/docs/batch-api
        yield dialogue(root + via + "-priority", "emb.jobs", "json", target, [
          post,
          same(
            patch,
            json({
              ...active,
              priority: "9007199254740995",
              updateTime: updated,
            }),
          ),
        ]);
        for (const [status, code] of [
          ["FAILED", 13],
          ["CANCELLED", 1],
          ["EXPIRED", 4],
        ] as const) {
          const endTime = status === "EXPIRED" ? "2026-12-14T03:02:00Z" : ended;
          const final = {
            ...active,
            state: "BATCH_STATE_" + status,
            endTime,
            updateTime: endTime,
            batchStats: jobStats(0, 0, 3),
          };
          // Sources checked 2026-12-18 · emb.google.async emb.jobs
          // https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
          // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
          // https://aistudio.google.com/docs/batch-api
          yield dialogue(
            root + via + "-" + status,
            tag + " emb.jobs",
            "json",
            target,
            [
              post,
              ...(status === "CANCELLED"
                ? [same(google(track + ":cancel"), json({}))]
                : []),
              same(
                poll,
                operation(final, {
                  error: { code, message: "Batch " + status, details: [] },
                }),
              ),
            ],
          );
        }
      }
      for (const [name, inputConfig] of Object.entries({
        double: { ...inline, ...file },
        none: {},
        empty: { requests: { requests: [] } },
        wrong: {
          requests: {
            requests: [
              { request: embed(model === old ? current : old, [text(word)]) },
            ],
          },
        },
      }))
        // Sources checked 2026-12-18 · emb.google.async
        // https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
        yield single(
          root + "error-" + name,
          tag,
          target,
          same(
            google(path, { batch: { ...initial, inputConfig } }),
            googleError("Invalid embedding job input."),
          ),
        );
    }
}
function batchLifecycle(
  model: string,
  version: string,
  via: string,
  inputConfig: Obj,
) {
  const path = uri(model, "asyncBatchEmbedContent", version);
  const track = "/" + version + "/" + id;
  const poll = google(track, undefined, "GET");
  const initial = {
    model: "models/" + model,
    displayName: "Public schedules",
    priority: "-10",
  };
  const statsType =
    "type.googleapis.com/google.ai.generativelanguage." + version + ".";
  const batch = { ...initial, inputConfig };
  const active = {
    ...batch,
    name: id,
    createTime: created,
    state: "BATCH_STATE_PENDING",
    batchStats: jobStats(3, 0, 0),
  };
  const operation = (meta: Obj, result?: Obj) =>
    json({
      name: id,
      metadata: { "@type": statsType + "EmbedContentBatch", ...meta },
      done: !!result,
      ...result,
    });
  const post = same(google(path, { batch }), operation(active));
  const running = same(
    poll,
    operation({
      ...active,
      state: "BATCH_STATE_RUNNING",
      updateTime: updated,
      batchStats: jobStats(1, 2, 0),
    }),
  );
  const result = {
    inlinedResponses: {
      inlinedResponses: [
        { metadata: metadata[0], response: vector(model, 0) },
        { metadata: metadata[1], error: failure },
        { metadata: metadata[2], response: vector(model, 2) },
      ],
    },
  };
  const output =
    via === "file" ? { responsesFile: "files/embedding-results" } : result;
  const done = {
    ...active,
    state: "BATCH_STATE_SUCCEEDED",
    updateTime: ended,
    endTime: ended,
    batchStats: via === "file" ? jobStats(0, 3, 0) : jobStats(0, 2, 1),
  };
  const ready = same(
    poll,
    operation(done, {
      response: {
        "@type": statsType + "AsyncBatchEmbedContentResponse",
        output,
      },
    }),
  );
  const lines =
    [0, 1, 2].map((i) => JSON.stringify(vector(model, i))).join("\n") + "\n";
  const download = same(
    google(
      "/download/" + version + "/files/embedding-results:download?alt=media",
      undefined,
      "GET",
    ),
    {
      headers: { "content-type": "application/jsonl" },
      bytes: b64(lines),
    },
  );
  return { post, running, ready, download, active, done, operation, output };
}
function* sdkJob(model: string, via: string, inputConfig: Obj): Plan {
  const version = "v1beta";
  const root = prefix("async/" + version + "/" + model + "/");
  const target = route("gemini", model);
  const path = uri(model, "asyncBatchEmbedContent", version);
  const track = "/" + version + "/" + id;
  const poll = google(track, undefined, "GET");
  const initial = {
    model: "models/" + model,
    displayName: "Public schedules",
    priority: "-10",
  };
  const statsType =
    "type.googleapis.com/google.ai.generativelanguage." + version + ".";
  const { active, done, operation, output, download } = batchLifecycle(
    model,
    version,
    via,
    inputConfig,
  );
  const sdkConfig =
    via === "file"
      ? { file_name: file.fileName }
      : {
          requests: {
            requests: [word, phrase, "北岸"].map((s) => ({
              request: {
                content: { role: "user", parts: [text(s)] },
                outputDimensionality: 128,
              },
            })),
          },
        };
  const sdkBatch = {
    displayName: initial.displayName,
    inputConfig: sdkConfig,
  };
  const sdkOutput =
    via === "file"
      ? output
      : {
          inlinedResponses: {
            inlinedResponses: [
              { response: vector(model, 0) },
              { error: failure },
              { response: vector(model, 2) },
            ],
          },
        };
  const sdkActive = {
    ...active,
    inputConfig: sdkConfig,
    priority: "0",
  };
  // Sources checked 2026-12-18 · emb.google.async emb.job.sdk
  // https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
  // https://unpkg.com/@google/genai@3.11.1/dist/node/index.mjs
  yield dialogue(
    root + via + "-sdk",
    tag + " emb.job.sdk",
    "json",
    target,
    [
      same(google(path, { batch: sdkBatch }), operation(sdkActive)),
      same(
        poll,
        operation(
          {
            ...done,
            inputConfig: sdkConfig,
            priority: "0",
            output: sdkOutput,
          },
          {
            response: {
              "@type": statsType + "AsyncBatchEmbedContentResponse",
              output: sdkOutput,
            },
          },
        ),
      ),
      ...(via === "file" ? [download] : []),
    ],
    "The Node client reads the output in operation metadata. Keep both output locations.",
  );
}
function vector(model: string, i: number) {
  return {
    embedding: embedding(model, 128, i),
    usageMetadata: stats(4 + i),
  };
}
