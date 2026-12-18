import {
  both,
  googleModes,
  json,
  request,
  responseModes,
  type Obj,
  type Pair,
  type Provider,
} from "../contract";
import {
  dialogue,
  nativeGeneration,
  responsesTarget,
  route,
  same,
  single,
  variants,
  type Plan,
} from "../examples";
import { chat, chatInput } from "../fixtures/chat";
import { generate, geminiInput } from "../fixtures/gemini";
import {
  b64,
  fieldPart,
  filePart,
  imageURI,
  inline,
  png,
  smallPNG,
} from "../fixtures/media";
import { answer, messageInput } from "../fixtures/messages";
import { respond, responseInput } from "../fixtures/responses";
import { axes } from "../matrix";
import { contentGrid } from "./content";
import { vendorGrid } from "./vendor";
import { committedGrid } from "./failures";
import { historyGrid } from "./history";
import { openAIGrid } from "./openai";
import { outcomeGrid } from "./outcomes";
import { models, perFamily } from "./profiles";
import { googleTools, messageTools, responseTools, toolsGrid } from "./tools";

const system = "Answer with a time.";
const question = "Which pier is shown?";
const call = "call_existing";
const name = "sailing";
const args = {
  pier: "N",
  segment: 0,
  thinking: false,
  include: [],
  "x-key": null,
};
const argsText =
  '{"pier":"N","segment":0,"thinking":false,"include":[],"x-key":null}';
const next = "What is the next departure?";
const result = '{"eta":"09:35"}';

function* counts(): Plan {
  const surfaces = ["messages", "responses", "gemini"] as const;
  for (const up of surfaces)
    for (const down of surfaces) {
      const model = models[up];
      const requests = {
        messages: request(
          "/v1/messages/count_tokens",
          {
            model,
            system,
            tools: messageTools,
            messages: [
              {
                role: "user",
                content: [
                  { type: "text", text: question },
                  {
                    type: "image",
                    source: {
                      type: "base64",
                      media_type: "image/png",
                      data: smallPNG,
                    },
                  },
                ],
              },
              {
                role: "assistant",
                content: [{ type: "tool_use", id: call, name, input: args }],
              },
              {
                role: "user",
                content: [
                  { type: "tool_result", tool_use_id: call, content: result },
                  { type: "text", text: next },
                ],
              },
            ],
          },
          { auth: "x-api-key", headers: { "anthropic-version": "2023-06-01" } },
        ),
        responses: request("/v1/responses/input_tokens", {
          model,
          instructions: system,
          tools: responseTools,
          input: [
            {
              role: "user",
              content: [
                { type: "input_text", text: question },
                { type: "input_image", image_url: imageURI, detail: "auto" },
              ],
            },
            { type: "function_call", name, call_id: call, arguments: argsText },
            { type: "function_call_output", call_id: call, output: result },
            { role: "user", content: next },
          ],
        }),
        gemini: request(
          "/v1beta/models/" + model + ":countTokens",
          {
            generateContentRequest: {
              model: "models/" + model,
              systemInstruction: { parts: [{ text: system }] },
              tools: googleTools,
              contents: [
                {
                  role: "user",
                  parts: [{ text: question }, inline("image/png", smallPNG)],
                },
                {
                  role: "model",
                  parts: [{ functionCall: { id: call, name, args } }],
                },
                {
                  role: "user",
                  parts: [
                    {
                      functionResponse: {
                        id: call,
                        name,
                        response: { eta: "09:35" },
                      },
                    },
                    { text: next },
                  ],
                },
              ],
            },
          },
          { auth: "x-goog-api-key" },
        ),
      };
      const replies = {
        messages: json({ input_tokens: 481 }),
        responses: json({ object: "response.input_tokens", input_tokens: 481 }),
        gemini: json({ totalTokens: 481 }),
      };
      // Sources checked 2026-12-18 · grid.count
      // https://platform.claude.com/docs/en/api/messages/count_tokens
      // https://aistudio.google.com/api-reference/tokens/count-tokens
      // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
      yield single(
        "grid/count/" + down + "_to_" + up,
        "grid.count",
        up === "responses" ? responsesTarget(model, "json") : route(up, model),
        {
          client: requests[down],
          upstream: requests[up],
          offered: replies[up],
          expected: replies[down],
        },
      );
    }
}

interface Work {
  name: string;
  provider: Provider;
  endpoint: string;
  model: string;
  inputs: Obj[];
  outputs: Obj[];
}

function* work(): Generator<Work> {
  const colors = ["blue", "green"];
  const prompts = colors.map((text) => "Return the word " + text + ".");
  const model = "gpt-4.1";
  const chatInputs = prompts.map((p) => chatInput(p, {}, model));
  const bodies = prompts.map((p) => responseInput(p, {}, model));
  // Sources checked 2026-12-18 · grid.batch
  // https://developers.openai.com/api/docs/guides/batch
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield {
    name: "chat",
    provider: "chat_completion",
    endpoint: "/v1/chat/completions",
    model,
    inputs: chatInputs,
    outputs: chatInputs.map(
      (input, n) =>
        chat(input, [colors[n], "."], { id: "chatcmpl_batch" + n }).result,
    ),
  };
  // Sources checked 2026-12-18 · grid.batch
  // https://developers.openai.com/api/docs/guides/batch
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield {
    name: "responses",
    provider: "responses",
    endpoint: "/v1/responses",
    model,
    inputs: bodies,
    outputs: bodies.map(
      (input, n) =>
        respond(
          input,
          [colors[n], "."],
          { id: "resp_batch" + n },
          "msg_batch" + n,
        ).result,
    ),
  };
  const embedModel = "text-embedding-3-small";
  // Sources checked 2026-12-18 · grid.batch
  // https://developers.openai.com/api/docs/guides/batch
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield {
    name: "embeddings",
    provider: "chat_completion",
    endpoint: "/v1/embeddings",
    model: embedModel,
    inputs: colors.map((input) => ({
      model: embedModel,
      input,
      dimensions: 2,
      encoding_format: "float",
    })),
    outputs: [
      [0.6, -0.8],
      [0.8, 0.6],
    ].map((embedding) => ({
      object: "list",
      model: embedModel,
      data: [{ object: "embedding", index: 0, embedding }],
      usage: { prompt_tokens: 1, total_tokens: 1 },
    })),
  };
  const imageModel = "gpt-image-2";
  for (const edit of [false, true])
    // Sources checked 2026-12-18 · grid.batch
    // https://developers.openai.com/api/docs/guides/batch
    // https://developers.openai.com/api/docs/guides/image-generation
    // https://developers.openai.com/api/docs/guides/tools-image-generation
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield {
      name: edit ? "edits" : "generations",
      provider: "openai_image",
      endpoint: edit ? "/v1/images/edits" : "/v1/images/generations",
      model: imageModel,
      inputs: colors.map((color) => ({
        model: imageModel,
        prompt: "Use " + color + " for the box.",
        size: "1024x1024",
        ...(edit
          ? { images: [{ image_url: "https://assets.invalid/source.png" }] }
          : {}),
      })),
      outputs: [3, 5].map((style) => ({
        created: 1_798_000_250,
        data: [{ b64_json: png(style) }],
        size: "1024x1024",
        output_format: "png",
      })),
    };
}

const jsonl = (entries: Obj[]) =>
  entries.map((entry) => JSON.stringify(entry) + "\n").join("");

function* batches(): Plan {
  for (const job of work()) {
    const { target, custom, output, id, created, active, poll, start } =
      batchesTargetSetup(job);
    const results = [1, 0].map((i) => ({
      id: "batch_req_" + i,
      custom_id: custom[i],
      response: {
        status_code: 200,
        request_id: "req_out_" + i,
        body: job.outputs[i],
      },
      error: null,
    }));
    const download = (id: string, rows: Obj[]) =>
      same(
        request("/v1/files/" + id + "/content", undefined, { method: "GET" }),
        {
          headers: { "content-type": "application/jsonl" },
          raw: jsonl(rows),
        },
      );
    const finalizing = {
      ...active,
      status: "finalizing",
      finalizing_at: created + 165,
      request_counts: { total: 2, completed: 2, failed: 0 },
    };
    // Sources checked 2026-12-18 · grid.batch
    // https://developers.openai.com/api/docs/guides/batch
    yield dialogue(
      "grid/batch/" + job.name + "/done",
      "grid.batch",
      "json",
      target,
      [
        ...start,
        same(poll, json(finalizing)),
        same(
          poll,
          json({
            ...finalizing,
            status: "completed",
            output_file_id: output,
            completed_at: created + 180,
          }),
        ),
        download(output, results),
      ],
    );
    const stopping = {
      ...active,
      status: "cancelling",
      cancelling_at: created + 153,
    };
    // Sources checked 2026-12-18 · grid.batch
    // https://developers.openai.com/api/docs/guides/batch
    yield dialogue(
      "grid/batch/" + job.name + "/cancel",
      "grid.batch",
      "json",
      target,
      [
        ...start,
        same(request("/v1/batches/" + id + "/cancel"), json(stopping)),
        same(
          poll,
          json({
            ...stopping,
            status: "cancelled",
            cancelled_at: created + 159,
            output_file_id: output,
          }),
        ),
        download(output, [results[0]]),
      ],
    );
    const errorFile = "file-Error_" + job.name;
    // Sources checked 2026-12-18 · grid.batch
    // https://developers.openai.com/api/docs/guides/batch
    yield dialogue(
      "grid/batch/" + job.name + "/expire",
      "grid.batch",
      "json",
      target,
      [
        ...start,
        same(
          poll,
          json({
            ...active,
            status: "expired",
            expired_at: created + 86400,
            output_file_id: output,
            error_file_id: errorFile,
            request_counts: { total: 2, completed: 1, failed: 1 },
          }),
        ),
        download(output, [results[1]]),
        download(errorFile, [
          {
            id: "batch_req_1",
            custom_id: custom[1],
            response: null,
            error: {
              code: "batch_expired",
              message: "Request expired before it could be executed.",
            },
          },
        ]),
      ],
    );
  }
}

function batchesTargetSetup(job: Work) {
  const { model, endpoint } = job;
  const target =
    job.provider === "responses"
      ? responsesTarget(model, "json")
      : route(job.provider, model);
  const custom = ["case-002", "case-001"];
  const input = jsonl(
    job.inputs.map((body, n) => ({
      method: "POST",
      url: endpoint,
      custom_id: custom[n],
      body,
    })),
  );
  const file = "file-Input_" + job.name;
  const output = "file-Output_" + job.name;
  const fileName = job.name + ".jsonl";
  const id = "batch_" + job.name;
  const created = 1_798_000_100;
  const batch = {
    id,
    object: "batch",
    endpoint,
    completion_window: "24h",
    input_file_id: file,
    created_at: created,
    errors: null,
    output_file_id: null,
    error_file_id: null,
    expires_at: created + 86400,
    in_progress_at: null,
    completed_at: null,
    finalizing_at: null,
    failed_at: null,
    expired_at: null,
    cancelling_at: null,
    cancelled_at: null,
    status: "validating",
    request_counts: { total: 0, completed: 0, failed: 0 },
    metadata: { tag: "preserve:批" },
  };
  const active = {
    ...batch,
    status: "in_progress",
    in_progress_at: created + 5,
    request_counts: { total: 2, completed: 1, failed: 0 },
  };
  const poll = request("/v1/batches/" + id, undefined, { method: "GET" });
  const start: Pair[] = [
    same(
      request("/v1/files", undefined, {
        multipart: [
          fieldPart("purpose", "batch"),
          filePart("file", fileName, "application/jsonl", b64(input)),
        ],
      }),
      json({
        id: file,
        object: "file",
        filename: fileName,
        purpose: "batch",
        created_at: created - 1,
        bytes: Buffer.byteLength(input),
        status: "processed",
      }),
    ),
    same(
      request("/v1/batches", {
        endpoint,
        input_file_id: file,
        completion_window: "24h",
        metadata: batch.metadata,
        output_expires_after: { anchor: "created_at", seconds: 3600 },
      }),
      json(batch),
    ),
    same(poll, json(active)),
  ];
  return { target, custom, output, id, created, active, poll, start };
}

function* interrupted(): Plan {
  for (const family of ["chat", "responses", "messages", "gemini"] as const) {
    const pieces = ["First visible", " then interrupted", " never delivered."];
    const model = models[family];
    const value = {
      chat: chat(chatInput(question), pieces),
      messages: answer(messageInput(question), pieces),
      responses: respond(responseInput(question), pieces),
      gemini: generate(geminiInput(question), pieces),
    }[family];
    const prefix = { chat: 3, messages: 4, responses: 6, gemini: 2 }[family];
    const modes =
      family === "gemini"
        ? googleModes
        : family === "responses"
          ? responseModes
          : both;
    // Sources checked 2026-12-18 · live.failure
    // https://developers.openai.com/api/docs/guides/error-codes
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    yield* variants(
      "grid/disconnect/" + family,
      "live.failure",
      modes.filter((m) => m !== "json"),
      (mode) =>
        family === "responses"
          ? responsesTarget(model, mode)
          : route(family === "chat" ? "chat_completion" : family, model),
      (mode) =>
        nativeGeneration(mode, perFamily[family], {
          ...value,
          events: value.events.slice(0, prefix),
          disconnect: true,
        }),
      "Disconnect after a valid prefix. No retry is safe once a client has received generated output.",
    );
  }
}

export function* interoperability(): Plan {
  for (const axis of axes()) {
    // Content surfaces checked 2026-12-18 · https://aistudio.google.com/api-reference/generate-content
    yield* contentGrid(axis);
    // Tool types checked 2026-12-18 · https://developers.openai.com/api/docs/guides/function-calling
    yield* toolsGrid(axis);
    // Event ordering checked 2026-12-18 · https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* openAIGrid(axis);
    // History checked 2026-12-18 · https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* historyGrid(axis);
    // Reasoning fields checked 2026-12-18 · https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    yield* vendorGrid(axis);
    // Stream errors checked 2026-12-18 · https://openrouter.ai/docs/api/reference/streaming
    yield* committedGrid(axis);
    // Error mapping checked 2026-12-18 · https://platform.claude.com/docs/en/api/errors
    yield* outcomeGrid(axis);
  }
  yield* counts();
  yield* batches();
  yield* interrupted();
}
