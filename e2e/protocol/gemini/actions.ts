import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { b64, inline, png } from "../fixtures/media";
import {
  assistant,
  body,
  config,
  count,
  custom,
  follow,
  hydrogen,
  signed,
  simple,
  start,
  text,
  visitor,
} from "./common";
import { board } from "./media";

function* execution(): Plan {
  const id = "execution-14";
  const tools = [{ codeExecution: {} }];
  const code = (code: string) => ({
    thoughtSignature: b64("program-14"),
    executableCode: { id, language: "PYTHON", code },
  });
  for (const [outcome, source, output] of [
    ["OUTCOME_OK", "print(19 * 3)", "57\n"],
    [
      "OUTCOME_FAILED",
      "print(19 / 0)",
      "ZeroDivisionError: division by zero\n",
    ],
    [
      "OUTCOME_DEADLINE_EXCEEDED",
      "print(sum(range(10000000000)))",
      "Time limit exceeded\n",
    ],
    ["OUTCOME_UNSPECIFIED", "print(7)", ""],
  ]) {
    const program = code(source);
    const result = {
      codeExecutionResult: { id, outcome, output },
      thoughtSignature: b64("result-14"),
    };
    const answer =
      outcome === "OUTCOME_OK"
        ? text("Total 57.", signed)
        : text("No total.", signed);
    const parts = [program, result, answer];
    const q = body({
      tools,
      toolConfig: { includeServerSideToolInvocations: true },
    });
    // Sources checked 2026-12-18 · gem.execute gem.tools.mixed
    // https://aistudio.google.com/docs/code-execution?generate-content=true
    // https://aistudio.google.com/docs/tool-combination?generate-content=true
    yield* custom(
      "execute/" + outcome,
      "gem.execute gem.tools.mixed",
      q,
      parts,
      [[program], [result], [answer]],
      live(signal("print", "code"), "otal"),
      { usage: count(38, 29, 85, 15) },
      outcome === "OUTCOME_UNSPECIFIED"
        ? "Unspecified outcome compatibility probe."
        : undefined,
    );
    // Sources checked 2026-12-18 · gem.execute
    // https://aistudio.google.com/docs/code-execution?generate-content=true
    yield* simple("execute/replay-" + outcome, "gem.execute", {
      ...q,
      contents: [start, assistant(...parts), follow],
    });
  }
  const data = png(4, 256);
  const output = inline("image/png", data);
  const plot = code("print(image.size)");
  const dimensions = {
    codeExecutionResult: { id, outcome: "OUTCOME_OK", output: "(512, 512)" },
  };
  const parts = [plot, dimensions, output, text("Square.", signed)];
  // Sources checked 2026-12-18 · gem.execute gem.media
  // https://aistudio.google.com/docs/code-execution?generate-content=true
  // https://aistudio.google.com/docs/media-resolution?generate-content=true
  // https://aistudio.google.com/docs/file-input-methods?generate-content=true
  yield* custom(
    "execute/visual",
    "gem.execute gem.media",
    body({ tools }, hydrogen, [board, text("Inspect the picture.")]),
    parts,
    parts.map((p) => [p]),
    live(signal("print", "code"), signal(data, "media")),
  );
}

const position = { x: 0, y: 999 };
const point = [
  "click",
  "double_click",
  "triple_click",
  "middle_click",
  "right_click",
  "mouse_down",
  "mouse_up",
  "move",
];
const shared: Record<string, Obj> = {
  ...Object.fromEntries(point.map((name) => [name, position])),
  type: { text: "Look up ⛴️", press_enter: false },
  drag_and_drop: { start_x: 10, start_y: 12, end_x: 88, end_y: 120 },
  wait: { seconds: 1 },
  press_key: { key: "Tab" },
  key_down: { key: "Shift" },
  key_up: { key: "Shift" },
  hotkey: { keys: ["Control", "F"] },
  take_screenshot: {},
  scroll: { ...position, direction: "right", magnitude_in_pixels: 312 },
};
const actions = {
  ENVIRONMENT_BROWSER: {
    ...shared,
    go_back: {},
    go_forward: {},
    navigate: { url: "https://example.invalid/calendar" },
  },
  ENVIRONMENT_DESKTOP: shared,
  ENVIRONMENT_MOBILE: {
    open_app: { app_name: "Calendar" },
    click: position,
    list_apps: {},
    wait: {},
    go_back: {},
    type: { text: "Departures", press_enter: true },
    drag_and_drop: shared.drag_and_drop,
    long_press: { ...position, seconds: 2 },
    press_key: shared.press_key,
    take_screenshot: {},
  },
};
const candidate = "gem.computer";
const decision = {
  explanation: "Confirm the change of tab.",
  decision: "require_confirmation",
};
const view = visitor(text("Read a public schedule in the demo."), board);

function* computer(): Plan {
  for (const [environment, variants] of Object.entries(actions)) {
    const tools = [
      { computerUse: { environment, enablePromptInjectionDetection: true } },
    ];
    const input = config(
      { thinkingConfig: { includeThoughts: true } },
      hydrogen,
      { tools, contents: [view] },
    );
    for (const [name, parameters] of Object.entries(variants)) {
      const id = "action-" + name;
      const args = {
        ...parameters,
        intent: "Locate sailing times.",
        ...(name === "click" ? { safety_decision: decision } : {}),
      };
      const action = { functionCall: { id, name, args }, ...signed };
      const insight = text("Inspect calendar.", { thought: true });
      const contents = [insight, action];
      // Sources checked 2026-12-18 · gem.computer
      // https://aistudio.google.com/docs/computer-use?generate-content=true
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield* custom(
        "computer/" + environment + "-" + name,
        candidate,
        input,
        contents,
        [[insight], [action]],
        live(signal("Inspect", "reasoning"), signal("Locate", "arguments")),
        { usage: count(782, 33, 83) },
      );
      const response = {
        ...(environment === "ENVIRONMENT_BROWSER"
          ? { url: "https://example.invalid/calendar" }
          : {}),
        ...(name === "click" ? { safety_acknowledgement: true } : {}),
        status: "ok",
      };
      const result = {
        functionResponse: {
          id,
          name,
          response,
          parts: [inline("image/png", png(6, 512))],
        },
      };
      // Sources checked 2026-12-18 · gem.computer gem.tool.media
      // https://aistudio.google.com/docs/computer-use?generate-content=true
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      // https://aistudio.google.com/docs/function-calling?generate-content=true
      yield* simple(
        "computer/result-" + environment + "-" + name,
        candidate + " gem.tool.media",
        {
          ...input,
          contents: [view, assistant(...contents), visitor(result)],
        },
      );
    }
    for (const enablePromptInjectionDetection of [false, true]) {
      const computerUse = {
        environment,
        excludedPredefinedFunctions: ["click", "type"],
        enablePromptInjectionDetection,
      };
      const customTools = [
        { computerUse },
        {
          functionDeclarations: [
            { name: "yield_to_user", description: "Ask for help." },
          ],
        },
      ];
      // Sources checked 2026-12-18 · gem.computer
      // https://aistudio.google.com/docs/computer-use?generate-content=true
      // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
      yield* simple(
        "computer/exclusions-" +
          environment +
          "-" +
          enablePromptInjectionDetection,
        candidate,
        body({ tools: customTools, contents: [view] }),
      );
    }
  }
  for (const policy of [
    "FINANCIAL_TRANSACTIONS",
    "SENSITIVE_DATA_MODIFICATION",
    "COMMUNICATION_TOOL",
    "ACCOUNT_CREATION",
    "DATA_MODIFICATION",
    "USER_CONSENT_MANAGEMENT",
    "LEGAL_TERMS_AND_AGREEMENTS",
  ]) {
    const computerUse = {
      environment: "ENVIRONMENT_DESKTOP",
      disabledSafetyPolicies: [policy],
    };
    // Sources checked 2026-12-18 · gem.computer
    // https://aistudio.google.com/docs/computer-use?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* simple(
      "computer/policy-" + policy,
      candidate,
      body({ tools: [{ computerUse }], contents: [view] }),
      {},
      "Transport a provider policy setting. The transcript contains no external action.",
    );
  }
}

export function* actionsAndExecution(): Plan {
  yield* execution();
  yield* computer();
}
