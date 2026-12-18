import {
  both,
  live,
  signal,
  type Mode,
  type Obj,
  type Reply,
  type Target,
} from "../contract";
import {
  type Generation,
  type Interface,
  generationRequest,
  nativeGeneration,
  providerRequest,
  route,
  same,
  variants,
} from "../examples";
import {
  callDelta,
  chat,
  chatAPI,
  functionCall,
  type ChatOptions,
} from "../fixtures/chat";
import { type Rejection, rejected } from "../fixtures/failure";

export interface Vendor {
  api?: Interface;
  target?: Partial<Target>;
  modes?: readonly Mode[];
  note?: string;
  error?: (message: string, param: string, status: number) => Reply;
}

export function vendor(
  id: string,
  covers: string,
  value: Generation,
  profile: Vendor = {},
) {
  return variants(
    "chat/" + id,
    covers,
    profile.modes ?? both,
    route("chat_completion", String(value.body.model), {
      dialect: "generic",
      ...profile.target,
    }),
    (mode) => nativeGeneration(mode, profile.api ?? chatAPI, value),
    profile.note,
  );
}

export function badVendor(
  id: string,
  covers: string,
  body: Obj,
  message: string,
  param: string,
  profile: Vendor = {},
  extra?: Partial<Rejection>,
) {
  if (profile.error) {
    const api = profile.api ?? chatAPI;
    const reply = profile.error(message, param, extra?.status ?? 400);
    return variants(
      "chat/" + id,
      covers,
      profile.modes ?? both,
      route("chat_completion", String(body.model), {
        dialect: "generic",
        ...profile.target,
      }),
      (mode) => {
        const client = generationRequest(mode, api, { body });
        return same(
          client,
          reply,
          mode === "json" ? undefined : { control: "rejected" },
          providerRequest(client, api),
        );
      },
      profile.note,
    );
  }
  return rejected(
    "chat/" + id,
    covers,
    profile.api ?? chatAPI,
    body,
    { message, param, ...extra },
    {
      modes: profile.modes,
      target: { dialect: "generic", ...profile.target },
      note: profile.note,
    },
  );
}

export function vendorQuestion(
  model: string,
  parameters: Obj = {},
  content: unknown = "Which train leaves first?",
) {
  return { model, messages: [{ role: "user", content }], ...parameters };
}

export const service = "departure";
export const params = {
  type: "object",
  properties: { city: { type: "string" } },
  required: ["city"],
  additionalProperties: false,
};
export const tool = {
  type: "function",
  function: {
    name: service,
    description: "Look up departures.",
    parameters: params,
  },
};
export const previous = functionCall("call_T1", service, '{"city":"Taipei"}');
export const user = { role: "user", content: "Look up the next departure." };
export const next = { role: "user", content: "What about Tainan?" };
export const returned = {
  role: "tool",
  tool_call_id: previous.id,
  content: '{"time":"09:35"}',
};
export function toolHistory(extra: Obj = {}) {
  return [
    user,
    { role: "assistant", content: null, tool_calls: [previous], ...extra },
    returned,
    next,
  ];
}

export function functionTurn(body: Obj, settings: ChatOptions = {}) {
  const call = functionCall("call_T2", service, '{"city":"Tainan"}');
  return chat(body, [], {
    finish: "tool_calls",
    message: { role: "assistant", content: null, tool_calls: [call] },
    deltas: [
      {
        tool_calls: [
          callDelta(0, '{"city":"Tai', { id: call.id, name: service }),
        ],
      },
      { tool_calls: [callDelta(0, 'nan"}')] },
    ],
    gate: live(signal("Tai", "arguments"), signal("nan", "arguments")),
    ...settings,
  });
}

export function thoughts(
  body: Obj,
  field = "reasoning_content",
  options: ChatOptions = {},
  analysis = ["Compare", " local times."],
  answer = ["First", " train."],
): Generation {
  return chat(body, [], {
    message: {
      role: "assistant",
      [field]: analysis.join(""),
      content: answer.join(""),
    },
    deltas: [
      ...analysis.map((part) => ({ [field]: part })),
      ...answer.map((content) => ({ content })),
    ],
    usage: {
      prompt_tokens: 32,
      completion_tokens: 27,
      total_tokens: 59,
      completion_tokens_details: { reasoning_tokens: 14 },
    },
    gate: live(signal(analysis[0], "reasoning"), answer[0]),
    ...options,
  });
}
