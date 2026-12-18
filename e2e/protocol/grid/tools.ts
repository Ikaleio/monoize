import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { callDelta, chat, functionCall } from "../fixtures/chat";
import { gemini } from "../fixtures/gemini";
import { messages, textBlock, toolBlock } from "../fixtures/messages";
import { functionItem, outputMessage, responses } from "../fixtures/responses";
import { jsonString } from "../match";
import { type Axis } from "../matrix";
import {
  type Inputs,
  type Wires,
  envelope,
  grid,
  models,
  prompt,
  textWires,
} from "./profiles";

const name = "sailing";
const description = "Look up one departure.";
const parameters = {
  type: "object",
  properties: {
    pier: { type: "string" },
    segment: { type: "integer" },
    thinking: { type: "boolean" },
    include: { type: "array", items: { type: "string" } },
    "x-key": { anyOf: [{ type: "string" }, { type: "null" }] },
  },
  required: ["pier", "segment", "thinking", "include", "x-key"],
  additionalProperties: false,
};
const other = { name: "tides", description: "List tide heights." };
const lookup = { name, description };

export const chatTools = [lookup, other].map((tool) => ({
  type: "function",
  function: { ...tool, parameters, strict: false },
}));
export const messageTools = [lookup, other].map((tool) => ({
  ...tool,
  input_schema: parameters,
  strict: false,
}));
export const responseTools = [lookup, other].map((tool) => ({
  type: "function",
  ...tool,
  parameters,
  strict: false,
}));
export const googleTools = [
  {
    functionDeclarations: [lookup, other].map((tool) => ({
      ...tool,
      parametersJsonSchema: parameters,
    })),
  },
];

type Policy = "auto" | "none" | "required" | "named";
const query = "Look up the specified sailings.";
const policies = {
  auto: ["auto", "auto", "AUTO"],
  none: ["none", "none", "NONE"],
  required: ["required", "any", "ANY"],
  named: ["named", "tool", "ANY"],
} as const;

function selected(model: string, policy: Policy, parallel?: boolean): Inputs {
  const base = prompt(model, query);
  const [oa, anthropic, google] = policies[policy];
  const flags = parallel === undefined ? {} : { parallel_tool_calls: parallel };
  return {
    chat: {
      ...base.chat,
      tools: chatTools,
      tool_choice:
        policy === "named" ? { type: "function", function: { name } } : oa,
      ...flags,
    },
    responses: {
      ...base.responses,
      tools: responseTools,
      tool_choice: policy === "named" ? { type: "function", name } : oa,
      ...flags,
    },
    messages: {
      ...base.messages,
      tools: messageTools,
      tool_choice: {
        type: anthropic,
        ...(policy === "named" ? { name } : {}),
        ...(parallel === undefined
          ? {}
          : { disable_parallel_tool_use: !parallel }),
      },
    },
    gemini: {
      ...base.gemini,
      tools: googleTools,
      toolConfig: {
        functionCallingConfig: {
          mode: google,
          ...(policy === "named" ? { allowedFunctionNames: [name] } : {}),
        },
      },
    },
  };
}

const pierA = {
  pier: "A",
  segment: 0,
  thinking: false,
  include: ["晚"],
  "x-key": null,
};
const pierB = {
  pier: "B",
  segment: 2,
  thinking: true,
  include: [],
  "x-key": "x",
};
const rawA =
  '{"pier":"A","segment":0,"thinking":false,"include":["晚"],"x-key":null}';
const rawB =
  '{"pier":"B","segment":2,"thinking":true,"include":[],"x-key":"x"}';
const idA = "call_history01";
const idB = "call_history02";

function historyValues(
  a: Axis,
  model: string,
  scalar: boolean,
  reverse: boolean,
) {
  const fromObject = a.down === "gemini" || a.down === "messages";
  const rawArg = (raw: string, parsed: Obj) =>
    fromObject ? jsonString(parsed) : raw;
  const enabled = a.up !== "gemini" && a.down !== "gemini";
  const base = selected(model, "auto", enabled ? true : undefined);
  const next = scalar
    ? "Read the two cached values."
    : "Look up both return trips.";
  const value = {
    eta: "09:35",
    content: null,
    thinking: false,
    extra_body: { id: "007" },
  };
  const first = scalar ? "42" : "";
  const firstString =
    a.down === "gemini" ? JSON.stringify({ output: first }) : first;
  const secondString =
    '{"eta":"09:35","content":null,"thinking":false,"extra_body":{"id":"007"}}';
  const results = (x: Obj, y: Obj) => (reverse ? [y, x] : [x, y]);
  return {
    rawArg,
    base,
    next,
    value,
    first,
    firstString,
    secondString,
    results,
  };
}

function withHistory(
  a: Axis,
  model: string,
  scalar: boolean,
  reverse = false,
): Inputs {
  const {
    rawArg,
    base,
    next,
    value,
    first,
    firstString,
    secondString,
    results,
  } = historyValues(a, model, scalar, reverse);
  return {
    chat: {
      ...base.chat,
      messages: [
        { role: "user", content: query },
        {
          role: "assistant",
          content: null,
          tool_calls: [
            {
              id: idA,
              type: "function",
              function: { name, arguments: rawArg(rawA, pierA) },
            },
            {
              id: idB,
              type: "function",
              function: { name, arguments: rawArg(rawB, pierB) },
            },
          ],
        },
        ...results(
          { role: "tool", tool_call_id: idA, content: firstString },
          { role: "tool", tool_call_id: idB, content: secondString },
        ),
        { role: "user", content: next },
      ],
    },
    messages: {
      ...base.messages,
      messages: [
        { role: "user", content: query },
        {
          role: "assistant",
          content: [
            { type: "tool_use", id: idA, name, input: pierA },
            { type: "tool_use", id: idB, name, input: pierB },
          ],
        },
        {
          role: "user",
          content: [
            ...results(
              { type: "tool_result", tool_use_id: idA, content: firstString },
              { type: "tool_result", tool_use_id: idB, content: secondString },
            ),
            { type: "text", text: next },
          ],
        },
      ],
    },
    responses: {
      ...base.responses,
      input: [
        { role: "user", content: query },
        {
          type: "function_call",
          call_id: idA,
          name,
          arguments: rawArg(rawA, pierA),
        },
        {
          type: "function_call",
          call_id: idB,
          name,
          arguments: rawArg(rawB, pierB),
        },
        ...results(
          { type: "function_call_output", call_id: idA, output: firstString },
          { type: "function_call_output", call_id: idB, output: secondString },
        ),
        { role: "user", content: next },
      ],
    },
    gemini: {
      ...base.gemini,
      contents: [
        { role: "user", parts: [{ text: query }] },
        {
          role: "model",
          parts: [
            { functionCall: { id: idA, name, args: pierA } },
            { functionCall: { id: idB, name, args: pierB } },
          ],
        },
        {
          role: "user",
          parts: [
            {
              functionResponse: { id: idA, name, response: { output: first } },
            },
            { functionResponse: { id: idB, name, response: value } },
            { text: next },
          ],
        },
      ],
    },
  };
}

const call1 = "call_newN";
const call2 = "call_newS";
const north = {
  pier: "North",
  segment: 0,
  thinking: false,
  include: ["a", "b"],
  "x-key": "北端",
};
const south = {
  pier: "South",
  segment: 7,
  thinking: true,
  include: [],
  "x-key": "南端",
};
const args1 = [
  '{"pier":"North","segment":0,',
  '"thinking":false,"include":["a","b"],"x-key":"北端"}',
];
const args2 = [
  '{"pier":"South","segment":7,',
  '"thinking":true,"include":[],"x-key":"南端"}',
];
const lead = "Checking the schedule.";

function calls(
  a: Axis,
  inputs: Inputs,
  parallel: boolean,
  forced = false,
  atomic = false,
): Wires {
  const { id, created, completed, tool, message } = envelope(a);
  const pure = parallel || forced;
  const gate = atomic
    ? { control: "terminal-only" as const }
    : parallel
      ? a.up === "gemini"
        ? live(signal("North", "arguments"), signal("South", "arguments"))
        : live(signal("北端", "arguments"), signal("南端", "arguments"))
      : forced
        ? live(signal("North", "arguments"), signal("北端", "arguments"))
        : live(lead, signal("North", "arguments"));
  const objectSource =
    a.output === "json" && (a.up === "gemini" || a.up === "messages");
  const callA = objectSource
    ? {
        id: call1,
        type: "function",
        function: { name, arguments: jsonString(north) },
      }
    : functionCall(call1, name, args1.join(""));
  const callB = objectSource
    ? {
        id: call2,
        type: "function",
        function: { name, arguments: jsonString(south) },
      }
    : functionCall(call2, name, args2.join(""));
  const deltas: Obj[] = pure ? [] : [{ content: lead }];
  const firstArgs = atomic ? [args1.join("")] : args1;
  deltas.push({
    tool_calls: [callDelta(0, firstArgs[0], { name, id: call1 })],
  });
  if (!atomic) deltas.push({ tool_calls: [callDelta(0, firstArgs[1])] });
  if (parallel)
    deltas.push(
      { tool_calls: [callDelta(1, args2[0], { name, id: call2 })] },
      { tool_calls: [callDelta(1, args2[1])] },
    );
  const first = toolBlock(call1, name, north, firstArgs);
  const second = toolBlock(call2, name, south, args2);
  const aItem = functionItem(tool(0), call1, name, firstArgs);
  const bItem = functionItem(tool(1), call2, name, args2);
  if (objectSource) {
    aItem.full.arguments = jsonString(north);
    bItem.full.arguments = jsonString(south);
  }
  const googleA = { functionCall: { id: call1, name, args: north } };
  const googleB = { functionCall: { id: call2, name, args: south } };
  return {
    chat: chat(inputs.chat, [], {
      id,
      created,
      gate,
      finish: "tool_calls",
      message: {
        role: "assistant",
        content: pure ? null : lead,
        refusal: null,
        tool_calls: parallel ? [callA, callB] : [callA],
      },
      deltas,
    }),
    messages: messages(
      inputs.messages,
      parallel
        ? [first, second]
        : forced
          ? [first]
          : [textBlock([lead]), first],
      gate,
      { id, stop: "tool_use" },
    ),
    responses: responses(
      inputs.responses,
      parallel
        ? [aItem, bItem]
        : forced
          ? [aItem]
          : [outputMessage([lead], message), aItem],
      gate,
      { id, created, completed },
    ),
    gemini: gemini(
      inputs.gemini,
      parallel
        ? [googleA, googleB]
        : forced
          ? [googleA]
          : [{ text: lead }, googleA],
      parallel
        ? [[googleA], [googleB]]
        : forced
          ? [[googleA]]
          : [[{ text: lead }], [googleA]],
      gate,
      { id },
    ),
  };
}

export function* toolsGrid(a: Axis): Plan {
  const model = models[a.up];
  const parallel = a.up === "gemini" || a.down === "gemini" ? undefined : false;
  for (const kind of ["auto", "none", "required", "named"] as const) {
    const inputs = selected(
      model,
      kind,
      kind === "none" ? undefined : parallel,
    );
    const text = kind === "none";
    // Forced Anthropic tool use can suppress natural-language lead-in. Google emits complete calls.
    const forced = kind === "named" || kind === "required";
    const atomic = kind === "named" && parallel === undefined;
    const answer = text
      ? textWires(a, inputs, ["No", " lookup."])
      : calls(
          a,
          inputs,
          kind === "required" && parallel === undefined,
          forced,
          atomic,
        );
    // Sources checked 2026-12-18 · grid.choice grid.function grid.extra
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(
      a,
      "choice-" + kind,
      text ? "grid.choice" : "grid.choice grid.function grid.extra",
      answer,
      atomic
        ? {
            note: "One forced Google call is one object. Check framing here. Required and parallel calls carry live gates.",
          }
        : {},
    );
  }
  // Sources checked 2026-12-18 · grid.parallel grid.results grid.extra grid.argument
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield grid(
    a,
    "parallel",
    "grid.parallel grid.results grid.extra grid.argument",
    calls(a, withHistory(a, model, false), true),
    {
      note: "Hold back a second complete call. Google has object arguments and can deliver the first complete call before the second.",
    },
  );
  if (a.down !== "gemini") {
    // Sources checked 2026-12-18 · grid.results grid.parallel
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(
      a,
      "reverse-results",
      "grid.results grid.parallel",
      textWires(a, withHistory(a, model, true, true), [
        "Second result",
        " arrived first.",
      ]),
      {
        note: "Keep response IDs attached to results. Use call order when exporting the result list to Google.",
      },
    );
  }
  // Sources checked 2026-12-18 · grid.results grid.extra
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "scalar-results",
    "grid.results grid.extra",
    textWires(a, withHistory(a, model, true), ["Read both", " values."]),
    {
      note: "Use response.output for scalar tool text in Google. Keep an existing Google response object intact on export.",
    },
  );
}
