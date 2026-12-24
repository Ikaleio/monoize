import {
  live,
  responseModes,
  type Mode,
  type Obj,
  type Reply,
  type Specimen,
} from "../contract";
import {
  type Generation,
  type Interface,
  nativeGeneration,
  responsesTarget,
  unimplemented,
  variants,
} from "../examples";
import { openaiError } from "../fixtures/errors";
import { badResponse } from "../fixtures/failure";
import {
  type ResponseOptions,
  astra,
  basicResponses,
  outputMessage,
  respond,
  responseCases,
  responseInput,
  responsesAPI,
} from "../fixtures/responses";

export const model62 = "gpt-6.2-astra";
export const subject = "What time does the sample ferry depart?";
export const follow = "Use the return schedule instead.";
export const instruction = "Use the supplied schedule only.";
export const user = (content: unknown = subject) => ({ role: "user", content });
export const developer = (content: unknown = instruction) => ({
  role: "developer",
  content,
});
export const text = (value: string) => ({ type: "input_text", text: value });
export const ask = (extra: Obj = {}, model = astra) =>
  responseInput(subject, extra, model);
export const input = (items: unknown[], extra: Obj = {}, model = astra) =>
  responseInput(items, extra, model);
export const answer = (id: string, phrase = "North pier at 09:35.") =>
  outputMessage([phrase], id, { phase: "final_answer" }).full;
export const exampleParts = ["Pier four", " at 09:35"];
export const proof = live(exampleParts[0], exampleParts[1]);
export const schema = {
  type: "object",
  properties: {
    place: { type: "string" },
    hour: { type: ["integer", "null"] },
  },
  required: ["place", "hour"],
  additionalProperties: false,
};
export const format = {
  type: "json_schema",
  name: "schedule_v1",
  description: "An example departure.",
  schema,
  strict: true,
};
export const jsonPieces = ['{"place":"North",', '"hour":9}'];
export const timeTool = {
  type: "function",
  name: "departure",
  description: "Read a sample schedule.",
  parameters: {
    type: "object",
    properties: { port: { type: "string" } },
    required: ["port"],
    additionalProperties: false,
  },
  strict: true,
};
export const lookup = (
  id: string,
  name = timeTool.name,
  argumentsText = '{"port":"north"}',
) => ({
  id: "fc_" + id,
  type: "function_call",
  name,
  call_id: "call_" + id,
  arguments: argumentsText,
  status: "completed",
});
export const result = (id: string, output: unknown = "09:35") => ({
  type: "function_call_output",
  call_id: "call_" + id,
  output,
});

export function sample(
  id: string,
  covers: string,
  wire: Generation,
  api = responsesAPI,
  note?: string,
) {
  return responseCases("responses/" + id, covers, wire, api, note);
}

export function simple(
  id: string,
  covers: string,
  body: Obj,
  options?: ResponseOptions,
  note?: string,
) {
  return sample(
    id,
    covers,
    respond(body, exampleParts, options),
    responsesAPI,
    note,
  );
}

export function invalid(
  id: string,
  covers: string,
  body: Obj,
  param: string,
  message: string,
) {
  return badResponse("responses/" + id, covers, body, param, message);
}

/** The gateway stores no conversations, and refuses a request that names one of the provider. */
export function withoutConversation(
  spec: Specimen,
  addressed = (reply: Reply) => reply,
) {
  const refusal = openaiError(
    spec.mode,
    "stored conversations are not supported; use previous_response_id or send the whole history in input",
    "conversation",
    "unsupported_conversation",
  );
  return unimplemented(
    spec,
    addressed(refusal),
    "Users share the account that holds the conversation. The gateway never saw it start, so it knows neither whose it is nor what it holds.",
  );
}

export function incremental(
  id: string,
  covers: string,
  wire: Generation,
  note?: string,
  api = responsesAPI,
) {
  return variants(
    "responses/" + id,
    covers,
    ["sse", "ws"] as const,
    (mode) => responsesTarget(String(wire.body.model), mode),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}

/** Give independent synthetic turns distinct times. Keep explicitly dated records as authored. */
export function timed(wire: Generation, index: number): Generation {
  if (!index || wire.result.created_at !== 1_798_000_120) return wire;
  const offset = 5 * index;
  function shift(input: Obj) {
    return {
      ...input,
      created_at: Number(input.created_at) + offset,
      completed_at:
        input.completed_at === null
          ? null
          : Number(input.completed_at) + offset,
    };
  }
  return {
    ...wire,
    result: shift(wire.result),
    events: wire.events.map((event) =>
      event.response
        ? { ...event, response: shift(event.response as Obj) }
        : event,
    ),
  };
}

export function sequence(
  id: string,
  covers: string,
  turns: Generation[],
  note?: string,
  api: Interface = responsesAPI,
) {
  return variants(
    "responses/" + id,
    covers,
    responseModes,
    (mode) => responsesTarget(String(turns[0].body.model), mode),
    (mode) =>
      turns.map((wire, i) => nativeGeneration(mode, api, timed(wire, i))),
    note,
  );
}

export const basic = (extra: Obj = {}) => ask(extra, basicResponses);
export const target = (mode: Mode) => responsesTarget(astra, mode);
