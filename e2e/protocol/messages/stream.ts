import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { rejected } from "../fixtures/failure";
import { textBlock, thoughtBlock, toolBlock } from "../fixtures/messages";
import {
  beta,
  bill,
  body,
  call,
  content,
  current,
  lastOpus,
  phrase,
  plain,
  rawSignature,
  sse,
  tool,
  words,
} from "./common";

export function* messageStreams(): Plan {
  const ping = { type: "ping" };
  const first = content(
    body({ thinking: { type: "adaptive", display: "omitted" } }, lastOpus),
    [thoughtBlock([""], rawSignature), textBlock(words)],
    phrase,
    {
      usage: bill(991, 377, {
        output_tokens_details: { thinking_tokens: 359 },
      }),
      startUsage: bill(991, 1),
      deltaUsage: {
        output_tokens: 377,
        output_tokens_details: { thinking_tokens: 359 },
      },
      fragment: true,
    },
  );
  first.events.splice(5, 0, ping, {
    type: "fixture.extension",
    note: "next ferry",
    nested: { text: "next ferry" },
  });
  first.events.splice(1, 0, ping);
  first.events.splice(-2, 0, ping);
  // Sources checked 2026-12-18 · msg.stream.events live.content live.batching
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://aistudio.google.com/api-reference/generate-content
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield* sse(
    "stream/boundaries",
    "msg.stream.events live.content live.batching",
    first,
    current,
    "An unknown extension, empty thinking, ping and signature precede text. None counts as generated text.",
  );
  yield* messageStreamsInputBoundaries();
  const response = plain(body(), {}, ["Valid", " partial", " not sent"]);
  const prefix: Obj[] = response.events.slice(0, 4);
  for (const type of ["overloaded_error", "api_error", "timeout_error"]) {
    const reply = {
      ...response,
      events: [
        ...prefix,
        ping,
        {
          type: "error",
          error: { type, message: "Generation stopped." },
          request_id: "req_stream_bad",
        },
      ],
    };
    // Sources checked 2026-12-18 · msg.stream.errors live.failure
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* sse("stream/error-" + type, "msg.stream.errors live.failure", reply);
  }
  // Sources checked 2026-12-18 · msg.stream.errors live.failure
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* sse("stream/aborted", "msg.stream.errors live.failure", {
    ...response,
    events: prefix,
    disconnect: true,
  });
  // Sources checked 2026-12-18 · msg.stream.errors
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* sse(
    "stream/clean-eof",
    "msg.stream.errors",
    {
      ...response,
      events: [...prefix, { type: "content_block_stop", index: 0 }],
    },
    current,
    "A complete HTTP body ends without message_stop. Never append an invented success event.",
  );
  // Sources checked 2026-12-18 · msg.stream.errors
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* rejected(
    "messages/stream/too-early",
    "msg.stream.errors",
    current,
    body(),
    {
      status: 529,
      type: "overloaded_error",
      message: "Unavailable before streaming.",
      headers: { "retry-after": "2" },
    },
    { modes: ["sse"] },
  );
}

function* messageStreamsInputBoundaries(): Plan {
  const history = body({
    tools: [tool],
    messages: [{ role: "user", content: "Check the exact port spelling." }],
  });
  const pieces = ['{"port":"North\\\\', " Dock\\u5c", "71🚉\\n", 'A\\"B"}'];
  const input = { port: 'North\\ Dock山🚉\nA"B' };
  const wire = content(
    history,
    [toolBlock(call.id, tool.name, input, pieces)],
    live(signal("North", "arguments"), signal("A\\", "arguments")),
    { stop: "tool_use", fragment: true },
  );
  // Sources checked 2026-12-18 · msg.stream.input live.batching
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield* sse("stream/input-boundaries", "msg.stream.input live.batching", wire);
  const eager = {
    ...history,
    tools: [{ ...tool, eager_input_streaming: true }],
  };
  const incomplete = content(
    eager,
    [toolBlock(call.id, tool.name, {}, ['{"port":"Tainan', " south ⛵"])],
    live(signal("Tainan", "arguments"), signal("south", "arguments")),
    { stop: "max_tokens", fragment: true },
  );
  // Sources checked 2026-12-18 · msg.stream.input
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming
  yield* sse(
    "stream/input-limit",
    "msg.stream.input",
    incomplete,
    current,
    "The provider hit its output cap inside an argument string. The accumulated JSON is intentionally incomplete.",
  );
  const cut = {
    ...incomplete,
    events: incomplete.events.slice(0, 4),
    disconnect: true,
  };
  // Sources checked 2026-12-18 · msg.stream.input msg.stream.errors live.failure
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* sse(
    "stream/input-abort",
    "msg.stream.input msg.stream.errors live.failure",
    cut,
  );
  const fine = {
    ...wire,
    body: { ...history, tools: [{ ...tool, eager_input_streaming: false }] },
  };
  // Sources checked 2026-12-18 · msg.stream.input
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming
  yield* sse(
    "stream/input-override",
    "msg.stream.input",
    fine,
    beta("fine-grained-tool-streaming-2025-05-14"),
  );
}
