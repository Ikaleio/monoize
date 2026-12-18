import { live, signal, type Obj } from "../../contract";
import { dialogue, type Plan } from "../../examples";
import { assistant, lite, start, text, visitor } from "../../gemini/common";
import {
  cloudTarget,
  declaration,
  flash,
  hint,
  instruction,
  model,
  native,
  oldUA,
  order,
  session,
  signed,
  wrapper,
  content,
  envelope,
  fn,
  type Result,
} from "./common";

const system = { systemInstruction: instruction };
const parent = "00000000-0000-4000-8000-000000000029";
const root = "00000000-0000-4000-8000-000000000020";
const thread = "00000000-0000-4000-8000-000000000023";
const exec = "00000000-0000-4000-8000-000000000012";
const marker = "00000000-0000-4000-8000-000000000099";
const low = "gemini-4-hydrogen-sonar";
const config = (thinkingLevel: string, maxOutputTokens?: number) => ({
  generationConfig: {
    ...(maxOutputTokens ? { maxOutputTokens } : {}),
    thinkingConfig: { includeThoughts: true, thinkingLevel },
  },
});
const mcp = {
  name: "mcp_harbor_timetable",
  description: "Return a time for a tag and the selected city.",
  parameters: {
    type: "OBJECT",
    properties: {
      city: { type: "STRING", description: "Name of the terminal." },
      tag: { type: "STRING", enum: ["day", "night"] },
      options: {
        type: "OBJECT",
        properties: {
          local: { type: "BOOLEAN" },
          row_ids: { type: "ARRAY", items: { type: "INTEGER" } },
        },
      },
    },
    required: ["city", "tag"],
  },
};
const two = [
  {
    ...signed,
    functionCall: { name: fn.name, id: "ferry1", args: { port: "North" } },
  },
  { functionCall: { name: fn.name, id: "ferry2", args: { port: "South" } } },
];
const reply = (id: string, response: Obj) => ({
  functionResponse: { id, name: fn.name, response },
});
const history = [
  start,
  assistant({ ...signed }, text("I will check.")),
  visitor(text("Check both piers.")),
  assistant(...two),
  visitor(
    reply("ferry1", { output: "Departing 09:35." }),
    reply("ferry2", { error: "Dock closed." }),
  ),
];
const markerType = (modelName: string) =>
  modelName === model
    ? "MODEL_PLACEHOLDER_M532"
    : modelName === flash
      ? "MODEL_PLACEHOLDER_M320"
      : "MODEL_PLACEHOLDER_M198";
const profile = (modelName: string) =>
  modelName === model
    ? config("HIGH", 262144)
    : config("LOW", modelName === lite ? 65535 : 65536);
const served = (requested: string) =>
  requested === flash ? "gemini-3.8-flash-n" : requested;
const aggregate = (candidatesTokenCount: number) => ({
  promptTokenCount: 631,
  candidatesTokenCount,
  totalTokenCount: 631 + candidatesTokenCount,
});

function outgoing(
  modelName: string,
  kind: "agent" | "custom_agent",
  continued: boolean,
  withSystem: boolean,
) {
  const child = kind === "custom_agent";
  const cascade = child ? parent : order;
  const trajectory = child ? thread : hint;
  const n = continued ? "4" : "0";
  const requestId = [kind, cascade, "1798000120000", trajectory, n].join("/");
  const labels = {
    cascade_id: cascade,
    last_step_index: n,
    model_enum: markerType(modelName),
    request_id: marker + "-" + n,
    root_cascade_id: child && withSystem ? root : cascade,
    trajectory_id: trajectory,
    trajectory_source: "CORTEX_TRAJECTORY_SOURCE_CLI",
    used_claude: "false",
    used_claude_conservative: "false",
    used_non_gemini_model: "false",
    ...(continued && child ? { last_execution_id: exec } : {}),
  };
  const request = {
    ...profile(modelName),
    labels,
    contents: continued ? history : [start],
    sessionId: child ? "4123802468124111721" : session,
    ...(withSystem ? system : {}),
    tools: child ? [{ functionDeclarations: [fn, mcp] }] : [declaration],
  };
  return wrapper(request, { requestId, requestType: kind, model: modelName });
}

const transcript = (
  modelVersion: string,
  textParts = ["North", " pier leaves at 09:35."],
) => {
  const wire = content(
    [text(textParts.join(""))],
    [[text(textParts[0])], [text(textParts[1])], [text("")]],
    live(textParts[0], textParts[1]),
    { modelVersion, usage: aggregate(9) },
  );
  return {
    ...wire,
    frames: wire.frames.map((f, i) => ({
      ...f,
      response: {
        ...(f.response as Obj),
        usageMetadata: aggregate([2, 9, 9][i]),
      },
    })),
  };
};
function cli(
  name: string,
  tags: string,
  body: Obj,
  output: Result,
  platform: "darwin" | "windows" = "darwin",
  note?: string,
) {
  return dialogue(
    "agy/cli/" + name,
    "agy.wire agy.profiles " + tags,
    "sse",
    cloudTarget(String(body.model)),
    [native("sse", body, output, { "user-agent": oldUA(platform) })],
    note,
  );
}

export function* agentRequests(): Plan {
  for (const [kind, requested, withSystem] of [
    ["agent", model, true],
    ["agent", flash, true],
    ["custom_agent", model, false],
    ["custom_agent", flash, true],
    ["custom_agent", lite, true],
  ] as const) {
    const tag = kind === "agent" ? "agy.agent" : "agy.custom";
    for (const prior of [false, true]) {
      const query = outgoing(requested, kind, prior, withSystem);
      const title = kind + "-" + requested + (prior ? "-history" : "-first");
      // Sources checked 2026-12-18 · agy.agent agy.custom agy.history agy.wire agy.profiles
      // Antigravity CLI 1.5.20 · archived /v1internal:streamGenerateContent?alt=sse request profiles.
      // https://antigravity.google/docs/changelog/
      // Antigravity CLI 1.5.32 macOS arm64 · v1internal/prediction_service.proto at file byte 84414634.
      yield cli(
        title,
        tag + (prior ? " agy.history" : ""),
        query,
        transcript(served(requested)),
        prior ? "darwin" : "windows",
      );
    }
  }
  for (const [requestType, requested, level] of [
    ["agent_monitoring", low, "LOW"],
    ["agent_monitoring", lite, "MINIMAL"],
    ["checkpoint", lite, "LOW"],
  ]) {
    const short =
      requestType === "checkpoint" ? { ...system, sessionId: session } : {};
    const request = {
      ...short,
      ...config(level),
      contents: [visitor(text("Summarize the current public queue."))],
    };
    const body = wrapper(request, {
      model: requested,
      requestType,
      requestId: requestType + "/" + order,
    });
    // Sources checked 2026-12-18 · agy.monitor agy.wire agy.profiles
    // Antigravity CLI 1.5.20 · archived /v1internal:streamGenerateContent?alt=sse request profiles.
    // https://antigravity.google/docs/changelog/
    // Antigravity CLI 1.5.32 macOS arm64 · v1internal/prediction_service.proto at file byte 84414634.
    yield cli(
      requestType + "-" + requested,
      "agy.monitor",
      body,
      transcript(requested, ["Three", " tasks remain."]),
    );
  }
  const q = outgoing(model, "custom_agent", false, false);
  const full = { modelVersion: model, responseId: "agent-one" };
  const close = envelope({
    ...full,
    candidates: [{ content: assistant(text("")), finishReason: "STOP" }],
    usageMetadata: aggregate(19),
  });
  for (const [key, parts] of Object.entries({
    text: [text("North pier.")],
    one: [two[0]],
    many: two,
  })) {
    const only = envelope({
      ...full,
      candidates: [{ content: assistant(...parts) }],
      usageMetadata: aggregate(19),
    });
    // Sources checked 2026-12-18 · agy.custom agy.wire agy.profiles
    // Antigravity CLI 1.5.20 · archived /v1internal:streamGenerateContent?alt=sse request profiles.
    // https://antigravity.google/docs/changelog/
    // Antigravity CLI 1.5.32 macOS arm64 · v1internal/prediction_service.proto at file byte 84414634.
    yield cli(
      "single-payload-" + key,
      "agy.custom",
      q,
      { body: {}, frames: [only, close], gate: { control: "terminal-only" } },
      "darwin",
      "The archived shape contains one substantive packet and an empty STOP. Check framing separately from live siblings.",
    );
  }
  // Sources checked 2026-12-18 · agy.custom agy.wire agy.profiles
  // Antigravity CLI 1.5.20 · archived /v1internal:streamGenerateContent?alt=sse request profiles.
  // https://antigravity.google/docs/changelog/
  // Antigravity CLI 1.5.32 macOS arm64 · v1internal/prediction_service.proto at file byte 84414634.
  yield cli(
    "parallel",
    "agy.custom",
    q,
    content(
      two,
      [[two[0]], [two[1]], [text("")]],
      live(signal("North", "arguments"), signal("South", "arguments")),
    ),
  );
}
