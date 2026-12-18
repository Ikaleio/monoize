import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { callDelta, chat, functionCall } from "../fixtures/chat";
import {
  assistant,
  customItem,
  functionItem,
  itemEvents,
  numbered,
  outputText,
  responses,
} from "../fixtures/responses";
import { distinct } from "../match";
import type { Axis } from "../matrix";
import { envelope, grid, models, prompt, textWires } from "./profiles";
import { chatTools, responseTools } from "./tools";

const name = "sailing";
const call1 = "call_plain1";
const call2 = "call_plain2";
const argumentsA = [
  '{ "pier" : "North", "segment":0, ',
  '"thinking":false, "include":["\\u5317"], "x-key":"north-A" }',
];
const argumentsB = [
  '{"pier":"North","segment":7,',
  '"thinking":true,"include":[],"x-key":"south-B"}',
];
const common = "Check both north pier timetables.";

function* parallel(a: Axis): Plan {
  const model = models[a.up];
  const input = prompt(model, common);
  input.chat = {
    ...input.chat,
    tools: chatTools,
    parallel_tool_calls: true,
    tool_choice: "required",
  };
  input.responses = {
    ...input.responses,
    tools: responseTools,
    parallel_tool_calls: true,
    tool_choice: "required",
  };
  const { id, created, completed, tool } = envelope(a);
  const gate = live(
    signal("North", "arguments", 0),
    signal("north-A", "arguments", 0),
  );
  const wires = textWires(a, input, ["Unused", " branch."]);
  const headA = { id: call1, name };
  const headB = { id: call2, name };
  const group = (...tool_calls: Obj[]) => ({ tool_calls });
  const start =
    a.up === "chat"
      ? [
          group(
            callDelta(0, argumentsA[0], headA),
            callDelta(1, argumentsB[0], headB),
          ),
        ]
      : [
          group(callDelta(0, "", headA)),
          group(callDelta(1, "", headB)),
          group(callDelta(0, argumentsA[0])),
          group(callDelta(1, argumentsB[0])),
        ];
  wires.chat = chat(input.chat, [], {
    id,
    created,
    gate,
    finish: "tool_calls",
    message: {
      role: "assistant",
      content: null,
      refusal: null,
      tool_calls: [
        functionCall(call1, name, argumentsA.join("")),
        functionCall(call2, name, argumentsB.join("")),
      ],
    },
    deltas: [
      ...start,
      group(callDelta(1, argumentsB[1])),
      group(callDelta(0, argumentsA[1])),
    ],
  });
  const north = functionItem(tool(0), call1, name, argumentsA);
  const south = functionItem(tool(1), call2, name, argumentsB);
  const [aStart, aPart, aTail, aDone, aStop] = itemEvents(north, 0);
  const [bStart, bPart, bTail, bDone, bStop] = itemEvents(south, 1);
  wires.responses = responses(input.responses, [north, south], gate, {
    id,
    created,
    completed,
  });
  const [opened, active] = wires.responses.events;
  const early =
    a.up === "chat"
      ? [aStart, aPart, bStart, bPart]
      : [aStart, bStart, aPart, bPart];
  wires.responses.events = numbered([
    opened,
    active,
    ...early,
    bTail,
    bDone,
    bStop,
    aTail,
    aDone,
    aStop,
    { type: "response.completed", response: wires.responses.result },
  ]);
  // Sources checked 2026-12-18 · grid.argument grid.interleaved
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield grid(
    a,
    "spelling-and-interleave",
    "grid.argument" + (a.input === "json" ? "" : " grid.interleaved"),
    wires,
    {
      note: "Two calls share their name and first string. B finishes first. Bind the early witness to A and keep escaped argument spelling.",
    },
  );
  if (a.input !== "json") {
    // Sources checked 2026-12-18 · grid.interleaved
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield grid(a, "interleave-index-one", "grid.interleaved", wires, {
      observation: live(
        signal("North", "arguments", 1),
        signal("south-B", "arguments", 1),
      ),
      note: "The other call has exactly the same early word. Only index one releases its second fragment.",
    });
  }
}

function* custom(a: Axis): Plan {
  const model = "gpt-5.4";
  const { id, created, completed } = envelope(a);
  const toolName = "pier_label";
  const description = "Write the pier label.";
  const call = "call_label_next";
  const previous = "call_label_old";
  const item =
    a.up === "responses"
      ? "ctc_return"
      : distinct("label item", "items", "^(?!call_label_next$)[a-zA-Z0-9_-]+$");
  for (const [syntax, definition] of [
    ["text", ""],
    ["regex", "[NS]-[0-9]{2}"],
    ["lark", 'start: ("N" | "S") "-" INT\n%import common.INT'],
  ] as const) {
    const { pieces, gate, inputs } = customPiecesSetup(
      model,
      toolName,
      description,
      previous,
      syntax,
      definition,
    );
    const wires = textWires(a, inputs, ["Unused", " branch."]);
    wires.chat = chat(inputs.chat, [], {
      id,
      created,
      gate,
      finish: "tool_calls",
      message: {
        role: "assistant",
        content: null,
        refusal: null,
        tool_calls: [
          {
            id: call,
            type: "custom",
            custom: { name: toolName, input: pieces.join("") },
          },
        ],
      },
      deltas: [
        {
          tool_calls: [
            {
              index: 0,
              id: call,
              type: "custom",
              custom: { name: toolName, input: pieces[0] },
            },
          ],
        },
        { tool_calls: [{ index: 0, custom: { input: pieces[1] } }] },
      ],
    });
    wires.responses = responses(
      inputs.responses,
      [customItem(item, call, toolName, pieces)],
      gate,
      {
        id,
        created,
        completed,
      },
    );
    // Sources checked 2026-12-18 · grid.custom
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield grid(a, "custom-" + syntax, "grid.custom", wires, {
      note: "Chat custom deltas extend the documented nonstreaming call. The mock exposes this streaming representation.",
    });
  }
  for (const mode of ["auto", "required"]) {
    const data = buildCustomData(model, mode);
    const wires = textWires(a, data, ["Unused", " branch."]);
    const gate = live(
      signal("North", "arguments", 0),
      signal("north-A", "arguments", 0),
    );
    wires.chat = chat(data.chat, [], {
      id,
      created,
      gate,
      finish: "tool_calls",
      message: {
        role: "assistant",
        content: null,
        refusal: null,
        tool_calls: [functionCall(call1, name, argumentsA.join(""))],
      },
      deltas: [
        { tool_calls: [callDelta(0, argumentsA[0], { id: call1, name })] },
        { tool_calls: [callDelta(0, argumentsA[1])] },
      ],
    });
    wires.responses = responses(
      data.responses,
      [functionItem(envelope(a).tool(0), call1, name, argumentsA)],
      gate,
      { id, created, completed },
    );
    // Sources checked 2026-12-18 · grid.custom
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield grid(a, "allowed-" + mode, "grid.custom", wires);
  }
}

function customPiecesSetup(
  model: string,
  toolName: string,
  description: string,
  previous: string,
  syntax: "text" | "regex" | "lark",
  definition: string,
) {
  const chatFormat =
    syntax === "text"
      ? { type: "text" }
      : { type: "grammar", grammar: { syntax, definition } };
  const responseFormat =
    syntax === "text"
      ? { type: "text" }
      : { type: "grammar", syntax, definition };
  const old = syntax === "text" ? "S-03 🚢\n" : "S-03";
  const pieces = syntax === "text" ? ["N-", "27 🚢\n"] : ["N-", "27"];
  const gate = live(signal("N-", "arguments", 0), signal("27", "arguments", 0));
  const promptA = "Name the south pier.";
  const promptB = "Now name the north pier.";
  const inputs = prompt(model, promptA);
  inputs.chat = {
    ...inputs.chat,
    messages: [
      { role: "user", content: promptA },
      {
        role: "assistant",
        content: null,
        tool_calls: [
          {
            type: "custom",
            id: previous,
            custom: { name: toolName, input: old },
          },
        ],
      },
      { role: "tool", tool_call_id: previous, content: "Registered." },
      { role: "user", content: promptB },
    ],
    tools: [
      {
        type: "custom",
        custom: { name: toolName, description, format: chatFormat },
      },
    ],
    tool_choice: { type: "custom", custom: { name: toolName } },
    parallel_tool_calls: false,
  };
  inputs.responses = {
    ...inputs.responses,
    input: [
      { role: "user", content: promptA },
      {
        type: "custom_tool_call",
        call_id: previous,
        name: toolName,
        input: old,
      },
      {
        type: "custom_tool_call_output",
        call_id: previous,
        output: "Registered.",
      },
      { role: "user", content: promptB },
    ],
    tools: [
      { type: "custom", name: toolName, description, format: responseFormat },
    ],
    tool_choice: { type: "custom", name: toolName },
    parallel_tool_calls: false,
  };
  return { pieces, gate, inputs };
}

function buildCustomData(model: string, mode: string) {
  const data = prompt(model, common);
  data.chat = {
    ...data.chat,
    tools: chatTools,
    tool_choice: {
      type: "allowed_tools",
      allowed_tools: {
        mode,
        tools: [{ type: "function", function: { name } }],
      },
    },
  };
  data.responses = {
    ...data.responses,
    tools: responseTools,
    tool_choice: {
      type: "allowed_tools",
      mode,
      tools: [{ type: "function", name }],
    },
  };
  return data;
}

function* citations(a: Axis): Plan {
  const model = a.up === "chat" ? "gpt-5-search-api" : "gpt-5.4";
  const inputs = prompt(model, "Name the port and cite the source.");
  inputs.chat.web_search_options = {};
  inputs.responses.tools = [{ type: "web_search" }];
  const { id, created, completed, message } = envelope(a);
  const parts = ["🚢 ", "North Pier", " / ", "West Pier"];
  const gate = live("North", "West");
  const urls = [
    {
      title: "North",
      url: "https://example.invalid/piers/north?a=1%2B2",
      start_index: 2,
      end_index: 12,
    },
    {
      title: "West",
      url: "https://example.invalid/piers/west",
      start_index: 15,
      end_index: 24,
    },
  ];
  const annotations = urls.map((url_citation) => ({
    type: "url_citation",
    url_citation,
  }));
  const wires = textWires(a, inputs, parts);
  wires.chat = chat(inputs.chat, parts, {
    id,
    created,
    gate,
    message: {
      role: "assistant",
      refusal: null,
      content: parts.join(""),
      annotations,
    },
    deltas: [...parts.map((content) => ({ content })), { annotations }],
  });
  const reference = urls.map((value) => ({ type: "url_citation", ...value }));
  const text = assistant(message, [outputText(parts, reference)]);
  wires.responses = responses(inputs.responses, [text], gate, {
    id,
    created,
    completed,
  });
  // Sources checked 2026-12-18 · grid.citations
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/docs/guides/tools-web-search
  yield grid(a, "cite-ranges", "grid.citations", wires, {
    note: "This mock uses the Chat annotation delta extension and Unicode code point offsets on both interfaces. Headers, citations and the leading emoji cannot unlock North.",
  });
}

export function* openAIGrid(a: Axis): Plan {
  if (![a.down, a.up].every((f) => f === "chat" || f === "responses")) return;
  // Sources checked 2026-12-18 · grid.argument grid.interleaved
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* parallel(a);
  // Sources checked 2026-12-18 · grid.custom
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* custom(a);
  // Sources checked 2026-12-18 · grid.citations
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/docs/guides/tools-web-search
  yield* citations(a);
}
