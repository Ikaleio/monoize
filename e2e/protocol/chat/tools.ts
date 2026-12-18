import { live, signal, type Obj } from "../contract";
import { type Plan } from "../examples";
import {
  basicChat,
  callDelta,
  chat,
  chatCases,
  chatChunk,
  chatInput,
  chatUsage,
  choice,
  functionCall,
} from "../fixtures/chat";
import { badChat } from "../fixtures/failure";
import { scores } from "../fixtures/moderation";

const name = "lookup_departure";
const named = { type: "function", function: { name } };
const parameters = {
  type: "object",
  properties: { dock: { type: "string" }, day: { type: ["integer", "null"] } },
  additionalProperties: false,
  required: ["dock", "day"],
};
const descriptor = {
  name,
  description: "Get departure time for a dock.",
  parameters,
};
const tools = [
  { type: "function", function: { ...descriptor, strict: true } },
  { type: "function", function: { name: "now" } },
];
const user = { role: "user", content: "Check departures." };
const rawA = ' { "dock" : "北",\n"day":null } ';
const rawB = '{"dock":"S","day":1}';
const first = functionCall("call_A", name, rawA);
const second = functionCall("call_B", name, rawB);
const args = ['{"dock":"E', 'ast","day":3}'];
const callGate = live(signal("dock", "arguments"), signal("day", "arguments"));

function* functions(): Plan {
  for (const content of ["null", "omitted"]) {
    const history = [
      user,
      {
        role: "assistant",
        ...(content === "null" ? { content: null } : {}),
        tool_calls: [first, second],
      },
      {
        role: "tool",
        tool_call_id: "call_B",
        content: [
          { type: "text", text: "12:10" },
          { type: "text", text: "\nS" },
        ],
      },
      {
        role: "tool",
        tool_call_id: "call_A",
        content: '{"time":"09:35","delay":null}',
      },
      { role: "user", content: "Check two more." },
    ];
    const body = {
      model: basicChat,
      messages: history,
      tools,
      tool_choice: "required",
      parallel_tool_calls: true,
    };
    const a = functionCall("call_C", name, args.join(""));
    const b = functionCall("call_D", name, '{"dock":"West","day":4}');
    const deltas = [
      {
        tool_calls: [
          callDelta(0, "", { id: a.id, name }),
          callDelta(1, '{"dock":', { id: b.id, name }),
        ],
      },
      { tool_calls: [callDelta(1, '"West",')] },
      { tool_calls: [callDelta(0, args[0])] },
      { tool_calls: [callDelta(1, '"day":4}'), callDelta(0, args[1])] },
    ];
    // Sources checked 2026-12-18 · chat.roles chat.tools chat.parallel chat.selection
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
    yield* chatCases(
      "chat/tools/parallel-" + content,
      "chat.roles chat.tools chat.parallel chat.selection",
      chat(body, [], {
        gate: live(
          signal("West", "arguments", 1),
          signal("ast", "arguments", 0),
        ),
        message: {
          role: "assistant",
          content: null,
          refusal: null,
          tool_calls: [a, b],
        },
        deltas,
        finish: "tool_calls",
      }),
    );
  }
  yield* functionsCallN();
}

function* functionsCallN(): Plan {
  for (const [label, tool_choice] of Object.entries({
    auto: "auto",
    none: "none",
    required: "required",
    named,
    "allowed-auto": {
      type: "allowed_tools",
      allowed_tools: { mode: "auto", tools: [named] },
    },
    "allowed-required": {
      type: "allowed_tools",
      allowed_tools: { mode: "required", tools: [named] },
    },
  })) {
    const body = {
      model: basicChat,
      messages: [user],
      tools,
      tool_choice,
      parallel_tool_calls: false,
    };
    const wire =
      label === "none"
        ? chat(body)
        : chat(body, [], {
            gate: callGate,
            finish: "tool_calls",
            message: {
              role: "assistant",
              content: null,
              refusal: null,
              tool_calls: [functionCall("call_N", name, args.join(""))],
            },
            deltas: [
              { tool_calls: [callDelta(0, args[0], { id: "call_N", name })] },
              { tool_calls: [callDelta(0, args[1])] },
            ],
          });
    // Sources checked 2026-12-18 · chat.tools chat.selection
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/tools/choose-" + label,
      "chat.tools chat.selection",
      wire,
    );
  }
  for (const [label, pieces] of Object.entries({
    whitespace: ['  {\n "dock" : "北\\u5cb8", ', ' "day" : 0 }  '],
    incomplete: ['{"dock":"N",', '"day":'],
    trailing: ['{"dock":"N",', '"day":1,}'],
  })) {
    const body = chatInput(user.content, {
      tools: [{ type: "function", function: { ...descriptor, strict: false } }],
    });
    // Sources checked 2026-12-18 · chat.tools
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/tools/arguments-" + label,
      "chat.tools",
      chat(body, [], {
        gate: callGate,
        finish: "tool_calls",
        message: {
          role: "assistant",
          content: null,
          refusal: null,
          tool_calls: [functionCall("call_free", name, pieces.join(""))],
        },
        deltas: pieces.map((piece, n) => ({
          tool_calls: [
            callDelta(0, piece, n ? undefined : { id: "call_free", name }),
          ],
        })),
      }),
    );
  }
  // Sources checked 2026-12-18 · chat.selection chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/tools/bad-name",
    "chat.selection chat.errors",
    chatInput("Select.", {
      tools,
      tool_choice: { type: "function", function: { name: "absent" } },
    }),
    "tool_choice",
    "Selected function is not in tools.",
  );
}

function* legacy(): Plan {
  for (const [tag, function_call] of Object.entries({
    none: "none",
    auto: "auto",
    named: { name },
  })) {
    const body = {
      model: "gpt-4o",
      function_call,
      functions: [descriptor],
      messages: [
        user,
        {
          role: "assistant",
          content: null,
          function_call: { name, arguments: rawA },
        },
        { role: "function", name, content: null },
        { role: "user", content: "Check tomorrow." },
      ],
    };
    // Sources checked 2026-12-18 · chat.roles chat.legacy
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/legacy/" + tag,
      "chat.roles chat.legacy",
      tag === "none"
        ? chat(body)
        : chat(body, [], {
            gate: callGate,
            finish: "function_call",
            message: {
              role: "assistant",
              content: null,
              refusal: null,
              function_call: { name, arguments: args.join("") },
            },
            deltas: [
              { function_call: { name, arguments: args[0] } },
              { function_call: { arguments: args[1] } },
            ],
          }),
    );
  }
}

function* custom(): Plan {
  const formats: Record<string, [Obj, string[], string]> = {
    text: [{ type: "text" }, ["north\n", "🌊 schedule\\x00"], "south\nnote"],
    regex: [
      {
        type: "grammar",
        grammar: { syntax: "regex", definition: "[NS]-[0-9]{2}" },
      },
      ["N-", "43"],
      "S-01",
    ],
    lark: [
      {
        type: "grammar",
        grammar: {
          syntax: "lark",
          definition: 'start: "N" "-" INT\n%import common.INT',
        },
      },
      ["N-", "72"],
      "N-13",
    ],
  };
  for (const [tag, [format, pieces, prior]] of Object.entries(formats)) {
    const tool = {
      type: "custom",
      custom: { name: "pier_text", format, description: "A pier label." },
    };
    const header = { type: "custom", custom: { name: "pier_text" } };
    const body = {
      model: "gpt-5.4",
      parallel_tool_calls: false,
      tools: [tool],
      tool_choice: header,
      messages: [
        user,
        {
          role: "assistant",
          tool_calls: [
            {
              id: "call_prior",
              type: "custom",
              custom: { name: "pier_text", input: prior },
            },
          ],
        },
        { role: "tool", tool_call_id: "call_prior", content: "Recorded" },
        { role: "user", content: "Next label." },
      ],
    };
    const message = {
      role: "assistant",
      content: null,
      refusal: null,
      tool_calls: [
        {
          id: "call_raw",
          type: "custom",
          custom: { name: "pier_text", input: pieces.join("") },
        },
      ],
    };
    // Sources checked 2026-12-18 · chat.custom chat.selection
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/tools/custom-" + tag,
      "chat.custom chat.selection",
      chat(body, [], {
        gate: live(
          signal(pieces[0], "arguments"),
          signal(pieces[1], "arguments"),
        ),
        finish: "tool_calls",
        message,
        deltas: [
          {
            tool_calls: [
              {
                index: 0,
                id: "call_raw",
                type: "custom",
                custom: { name: "pier_text", input: pieces[0] },
              },
            ],
          },
          { tool_calls: [{ index: 0, custom: { input: pieces[1] } }] },
        ],
      }),
    );
  }
}

function* multiChoice(): Plan {
  const body = chatInput("Give alternatives.", {
    tools,
    n: 3,
    moderation: { model: "omni-moderation-latest" },
  });
  const wire = chat(body, ["North", " pier."]);
  const assistant = { role: "assistant", refusal: null, content: null };
  const output = { input: scores(false), output: scores(false, false, false) };
  wire.result = {
    ...wire.result,
    choices: [
      {
        index: 0,
        message: { ...assistant, content: "North pier." },
        logprobs: null,
        finish_reason: "stop",
      },
      {
        index: 1,
        message: { ...assistant, refusal: "North unconfirmed." },
        logprobs: null,
        finish_reason: "length",
      },
      {
        index: 2,
        message: {
          ...assistant,
          tool_calls: [functionCall("call_m", name, args.join(""))],
        },
        logprobs: null,
        finish_reason: "tool_calls",
      },
    ],
    moderation: output,
  };
  const chunk = (items: Obj[]) => chatChunk(basicChat, items, { usage: null });
  wire.events = [
    chunk([0, 1, 2].map((n) => choice({ role: "assistant" }, null, n))),
    chunk([
      choice({ refusal: "North" }, null, 1),
      choice({ content: "North" }),
    ]),
    chunk([
      choice(
        { tool_calls: [callDelta(0, args[0], { name, id: "call_m" })] },
        null,
        2,
      ),
    ]),
    chunk([
      choice({ content: " pier." }),
      choice({ refusal: " unconfirmed." }, null, 1),
    ]),
    chunk([choice({ tool_calls: [callDelta(0, args[1])] }, null, 2)]),
    chunk([
      choice({}, "stop"),
      choice({}, "length", 1),
      choice({}, "tool_calls", 2),
    ]),
    chatChunk(basicChat, [], { usage: chatUsage, moderation: output }),
  ];
  wire.gate = live(signal("North", "text", 0), signal("day", "arguments", 0));
  // Sources checked 2026-12-18 · chat.choices chat.moderation chat.tools
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
  yield* chatCases(
    "chat/choices/interleaved",
    "chat.choices chat.moderation chat.tools",
    wire,
  );
}

export function* chatTools(): Plan {
  yield* functions();
  yield* custom();
  yield* legacy();
  yield* multiChoice();
}
