import {
  type Headers,
  type Mode,
  type Obj,
  type Observation,
  type Pair,
  type Reply,
  type Request,
  type Specimen,
  type Target,
} from "../contract";
import {
  type Family,
  type Generation,
  type Interface,
  dialogue,
  generationReply,
  generationRequest,
  responsesTarget,
  route,
} from "../examples";
import { basicChat, chat, chatAPI } from "../fixtures/chat";
import { basicGemini, geminiAPI, generate } from "../fixtures/gemini";
import { answer, basicClaude, messagesAPI } from "../fixtures/messages";
import { basicResponses, respond, responsesAPI } from "../fixtures/responses";
import { type Axis, label } from "../matrix";
import { object } from "../output";
import {
  distinct,
  identifier,
  isRule,
  oneOf,
  optional,
  unixTime,
} from "../match";

export type Profiles<T> = Record<Family, T>;
export type Inputs = Profiles<Obj>;
export type Wires = Profiles<Generation>;
export const perFamily: Profiles<Interface> = {
  chat: chatAPI,
  messages: messagesAPI(),
  responses: responsesAPI,
  gemini: geminiAPI,
};
export const models: Profiles<string> = {
  chat: basicChat,
  messages: basicClaude,
  responses: basicResponses,
  gemini: basicGemini,
};
export const providerIds = {
  chat: "chatcmpl_gridG1",
  messages: "msg_01gridG2",
  responses: "resp_gridG3",
  gemini: "GmGridG4",
};

export function envelope(a: Axis) {
  const nativeTime = a.up === "chat" || a.up === "responses";
  return {
    id: providerIds[a.up],
    created: nativeTime ? 1_798_000_120 : unixTime("response start"),
    completed: a.up === "responses" ? 1_798_000_122 : unixTime("response end"),
    message:
      a.up === "responses" ? "msg_gridAnswer" : distinct("answer", "items"),
    tool: (index: number) =>
      a.up === "responses"
        ? "fc_gridCall" + index
        : distinct(
            "call" + index,
            "items",
            "^(?!call_new[NS]$|call_plain[12]$)[A-Za-z0-9_.:-]+$",
          ),
    thought:
      a.up === "responses" ? "rs_gridReasoning" : distinct("summary", "items"),
  };
}

export function channel(a: Axis, model: string): Target {
  if (a.up === "messages") return route("messages", model);
  if (a.up === "chat")
    return route("chat_completion", model, { dialect: "openai" });
  if (a.up === "responses") {
    const transport =
      a.output === "ws" ? (a.input === "ws" ? "follow" : "prefer_ws") : "http";
    return responsesTarget(model, a.output, { transport });
  }
  // Pin the origin's HTTP representation independently of the client's transport.
  const headers: Headers | undefined =
    a.output === "json"
      ? undefined
      : {
          accept:
            a.output === "array" ? "application/json" : "text/event-stream",
        };
  return route("gemini", model, { headers });
}

export function prompt(model: string, text: string, cap = 512): Inputs {
  return {
    chat: {
      model,
      messages: [{ role: "user", content: text }],
      max_completion_tokens: cap,
    },
    messages: {
      model,
      messages: [{ role: "user", content: text }],
      max_tokens: cap,
    },
    responses: {
      model,
      input: [{ role: "user", content: text }],
      max_output_tokens: cap,
    },
    gemini: {
      model,
      contents: [{ role: "user", parts: [{ text }] }],
      generationConfig: { maxOutputTokens: cap },
    },
  };
}

export function textWires(a: Axis, inputs: Inputs, pieces: string[]): Wires {
  const { id, created, completed, message } = envelope(a);
  return {
    chat: chat(inputs.chat, pieces, { id, created }),
    messages: answer(inputs.messages, pieces, { id }),
    responses: respond(
      inputs.responses,
      pieces,
      { id, created, completed },
      message,
    ),
    gemini: generate(inputs.gemini, pieces, { id }),
  };
}

export interface Override {
  client?: Request;
  upstream?: Request;
  offered?: Reply;
  expected?: Reply;
  observation?: Observation;
  target?: Target;
  headers?: Profiles<Interface>;
  note?: string;
}

export function wireRequest(
  which: Family,
  mode: Mode,
  wire: Generation,
  api = perFamily,
) {
  return generationRequest(mode, api[which], wire);
}

/** A foreign API may not disclose any token count until its terminal event. */
function deferredUsage(wire: Generation): Generation {
  const pending = {
    input_tokens: optional(oneOf(0, null)),
    output_tokens: oneOf(0, 1),
    cache_creation_input_tokens: optional(oneOf(0, null)),
    cache_read_input_tokens: optional(oneOf(0, null)),
  };
  return {
    ...wire,
    events: wire.events.map((event) => {
      if (event.type === "message_start")
        return {
          ...event,
          message: { ...object(event.message), usage: pending },
        };
      if (event.type === "message_delta")
        return { ...event, usage: wire.result.usage };
      return event;
    }),
  };
}

function bindResponseId(
  value: unknown,
  literal: string,
  rule: unknown,
): unknown {
  if (Array.isArray(value))
    return value.map((item) => bindResponseId(item, literal, rule));
  if (!value || typeof value !== "object" || isRule(value)) return value;
  const src = value as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(src)) {
    if ((k === "id" || k === "responseId") && v === literal) out[k] = rule;
    else out[k] = bindResponseId(v, literal, rule);
  }
  return out;
}

function withBoundResponseId(reply: Reply, literal: string): Reply {
  const idRule = identifier("response-id", "^[A-Za-z0-9_.:-]+$");
  return {
    ...reply,
    ...(reply.body !== undefined
      ? { body: bindResponseId(reply.body, literal, idRule) }
      : {}),
    ...(reply.feed
      ? {
          feed: {
            ...reply.feed,
            frames: reply.feed.frames.map((frame) =>
              frame.binary
                ? frame
                : {
                    ...frame,
                    data: bindResponseId(frame.data, literal, idRule),
                  },
            ),
          },
        }
      : {}),
  };
}

/** Pick two independently authored protocol examples. Never translate one wire object to produce the other. */
export function grid(
  a: Axis,
  scenario: string,
  covers: string,
  wires: Wires,
  changes: Override = {},
): Specimen {
  const { down, up, input, output } = a;
  const native = down === up;
  const api = changes.headers ?? perFamily;
  const source = wires[down];
  const remote = wires[up];
  const target = changes.target ?? channel(a, String(remote.body.model));
  const upstream = changes.upstream ?? wireRequest(up, output, remote, api);
  const client = changes.client ?? wireRequest(down, input, source, api);
  const offered = changes.offered ?? generationReply(output, api[up], remote);
  const downstream =
    !native && down === "messages" && input === "sse"
      ? deferredUsage(source)
      : source;
  const rawExpected =
    changes.expected ?? generationReply(input, api[down], downstream);
  const expected =
    !native || down === "responses"
      ? withBoundResponseId(rawExpected, providerIds[up])
      : rawExpected;
  const observation =
    input === "json" ? undefined : (changes.observation ?? remote.gate);
  const pair: Pair = {
    upstream: {
      ...upstream,
      headers: { ...upstream.headers, ...target.headers },
      absentHeaders: [
        ...(upstream.absentHeaders ?? []),
        ...(!native
          ? [
              "x-claude-code-session-id",
              "x-codex-turn-state",
              "chatgpt-account-id",
            ]
          : []),
        ...(up !== "messages" ? ["anthropic-beta", "anthropic-version"] : []),
      ],
    },
    client,
    offered,
    expected:
      native || !expected.feed
        ? expected
        : {
            ...expected,
            rechunk: true,
            ...(up === "gemini" &&
            covers
              .split(" ")
              .some((key) => key === "grid.function" || key === "grid.parallel")
              ? { argumentObjects: true as const }
              : {}),
          },
    observation,
  };
  const proof =
    scenario === "unicode" && observation && "first" in observation
      ? " live.gate live.content live.batching"
      : "";
  const result = dialogue(
    "grid/" + scenario + "/" + label(a),
    covers + proof,
    input,
    target,
    [pair],
    changes.note,
  );
  result.matrix = { downstream: down, upstream: up, input, output, scenario };
  return result;
}
