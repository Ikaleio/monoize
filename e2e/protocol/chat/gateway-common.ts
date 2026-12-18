import { live, signal, type Obj } from "../contract";
import { type Generation } from "../examples";
import { chat } from "../fixtures/chat";

export const openai = "openai/gpt-5.4";

export const claude = "anthropic/claude-sonnet-4.6";

export const legacy = "anthropic/claude-sonnet-4.5";

export const details = [
  {
    type: "reasoning.text",
    index: 0,
    format: "anthropic-claude-v1",
    text: "Find the stop.",
    signature: "c2lnbmVkLXRleHQ=",
  },
  {
    type: "reasoning.summary",
    index: 0,
    format: "openai-responses-v1",
    summary: "Find the stop.",
  },
  {
    type: "reasoning.encrypted",
    index: 1,
    format: "openai-responses-v1",
    data: "ZW5jcnlwdGVkLXBsYW4=",
  },
];

export const gatewayUsage = {
  prompt_tokens: 73,
  completion_tokens: 38,
  total_tokens: 111,
  completion_tokens_details: { reasoning_tokens: 21 },
};

export function signed(body: Obj, anthropic: boolean): Generation {
  const group = anthropic ? [details[0]] : [details[1], details[2]];
  const header = { type: group[0].type, format: group[0].format, index: 0 };
  const key = anthropic ? "text" : "summary";
  const reasoning = "Find the stop.";
  const delta = (part: string) => ({
    reasoning: part,
    reasoning_details: [{ ...header, [key]: part }],
  });
  const last = anthropic
    ? { ...header, text: "", signature: details[0].signature }
    : details[2];
  return chat(body, [], {
    gate: live(signal("Find", "reasoning"), "Platform"),
    message: {
      role: "assistant",
      content: "Platform 4.",
      reasoning,
      reasoning_details: group,
    },
    deltas: [
      delta("Find"),
      delta(" the stop."),
      { reasoning_details: [last] },
      { content: "Platform" },
      { content: " 4." },
    ],
    usage: gatewayUsage,
  });
}
