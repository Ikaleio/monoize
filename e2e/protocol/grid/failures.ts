import { live, signal, type Obj } from "../contract";
import { type Plan, route } from "../examples";
import { callDelta, chat } from "../fixtures/chat";
import { messages, textBlock, toolBlock } from "../fixtures/messages";
import {
  functionItem,
  numbered,
  outputMessage,
  responses,
} from "../fixtures/responses";
import type { Axis } from "../matrix";
import {
  channel,
  envelope,
  grid,
  models,
  perFamily,
  prompt,
  textWires,
} from "./profiles";
import { chatTools, messageTools, responseTools } from "./tools";

const error = "Generation was interrupted.";
const pieces = ["North pier", " via the bay"];
const args = ['{"pier":"North', ' Pier","segment":7,"include":['];
const id = "call_unfinished";
const name = "sailing";

/** These failures occur after HTTP 200 or a successful upgrade. Neither response contains a success terminator. */
export function* committedGrid(a: Axis): Plan {
  if (a.input === "json" || a.down === "gemini" || a.up === "gemini") return;
  const model = models[a.up];
  const api =
    a.up === "chat"
      ? {
          ...perFamily,
          chat: { ...perFamily.chat, path: "/api/v1/chat/completions" },
        }
      : perFamily;
  const target =
    a.up === "chat"
      ? route("chat_completion", "openai/gpt-4.1", {
          dialect: "openrouter",
          base: "/api",
          models: { [model]: "openai/gpt-4.1" },
        })
      : channel(a, model);
  const { created, message, tool } = envelope(a);
  const responseId = a.up === "chat" ? "gen-1798000120-cut" : envelope(a).id;
  for (const partial of [false, true]) {
    const input = prompt(
      model,
      partial ? "Check the sailings." : "Give a departure time.",
    );
    input.chat.model = a.up === "chat" ? target.model : model;
    if (partial) {
      input.chat.tools = chatTools;
      input.messages.tools = messageTools;
      input.responses.tools = responseTools;
    }
    const wires = textWires(a, input, pieces);
    const gate = partial
      ? live(signal("North", "arguments", 0), signal("segment", "arguments", 0))
      : live("North", "bay");
    const changes = partial
      ? [
          { tool_calls: [callDelta(0, args[0], { id, name })] },
          { tool_calls: [callDelta(0, args[1])] },
        ]
      : pieces.map((content) => ({ content }));
    const chatWire = chat(input.chat, [], {
      id: responseId,
      created,
      gate,
      deltas: changes,
      include: false,
      usage: null,
    });
    const rows = chatWire.events.slice(0, 3);
    const final = {
      ...rows[0],
      choices: [{ index: 0, delta: { content: "" }, finish_reason: "error" }],
      error: {
        code: 502,
        message: error,
        metadata: { error_type: "provider_unavailable" },
      },
    };
    wires.chat = { ...chatWire, events: [...rows, final], omitDone: true };
    const blocks = partial
      ? [toolBlock(id, name, {}, args)]
      : [textBlock(pieces)];
    const claude = messages(input.messages, blocks, gate, { id: responseId });
    wires.messages = {
      ...claude,
      events: [
        ...claude.events.slice(0, 4),
        {
          type: "error",
          error: { type: "api_error", message: error },
          ...(a.up === "messages" ? { request_id: "req_msg_failed" } : {}),
        },
      ],
    };
    const entry = partial
      ? functionItem(tool(0), id, name, args)
      : outputMessage(pieces, message);
    const streamed = responses(input.responses, [entry], gate, {
      id: responseId,
      created,
      status: "failed",
      usage: null,
      error: { code: "server_error", message: error },
    });
    const partialItem: Obj = { ...entry.full, status: "incomplete" };
    const failure = { ...streamed.result, output: [partialItem] };
    wires.responses = {
      ...streamed,
      events: numbered([
        ...streamed.events.slice(0, partial ? 5 : 6),
        { type: "response.failed", response: failure },
      ]),
    };
    // Sources checked 2026-12-18 · grid.committed
    // https://openrouter.ai/docs/api/reference/streaming
    // https://platform.claude.com/docs/en/api/messages-streaming
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield grid(
      a,
      "committed-" + (partial ? "args" : "text"),
      "grid.committed",
      wires,
      {
        headers: api,
        target,
        note: "Preserve delivered content, then the provider failure. Do not retry, complete the argument or claim success.",
      },
    );
  }
}
