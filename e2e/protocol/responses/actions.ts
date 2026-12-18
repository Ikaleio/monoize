import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { boardZip, png, pngURI } from "../fixtures/media";
import {
  astra,
  item,
  outputMessage,
  respond,
  responses,
  responsesAPI,
  type Item,
} from "../fixtures/responses";
import {
  ask,
  exampleParts,
  incremental,
  input,
  invalid,
  sample,
  simple,
  user,
} from "./common";
import { stateless } from "./reasoning";
import { allowed, disabled } from "./search";

const commentary = outputMessage(["Checking", " the example."], "msg_check", {
  phase: "commentary",
});
const noteProof = live("Checking", "example.");
const direct = { type: "direct" };
const pending = [
  {
    id: "cu_check1",
    code: "sensitive_domain",
    message: "Confirm the sample destination.",
  },
  {
    id: "cu_check2",
    code: "irreversible_action",
    message: "Confirm the sample step.",
  },
];

export const computer = { type: "computer" };
export const computerCall = {
  type: "computer_call",
  id: "cu_display",
  call_id: "call_display",
  status: "completed",
  actions: [{ type: "screenshot" }],
  pending_safety_checks: [],
};
export const shot = {
  type: "computer_screenshot",
  image_url: pngURI(png(2, 1024, 768)),
};
export const computerResult = {
  type: "computer_call_output",
  call_id: computerCall.call_id,
  output: shot,
};

function* desktop(): Plan {
  const name = "resp.tool.computer";
  const actions: Obj[] = [
    { type: "move", x: 0, y: 0, keys: null },
    { type: "click", button: "left", x: 89, y: 140, keys: ["SHIFT"] },
    { type: "double_click", keys: null, x: 201, y: 178 },
    {
      type: "drag",
      keys: ["SHIFT"],
      path: [
        { x: 14, y: 30 },
        { x: 16, y: 35 },
        { x: 24, y: 41 },
      ],
    },
    { type: "scroll", x: 990, y: 125, scroll_x: -80, scroll_y: 432, keys: [] },
    { type: "keypress", keys: ["CTRL", "A"] },
    { type: "type", text: "北岸\n09:35\t" },
    { type: "wait" },
    { type: "screenshot" },
  ];
  const batch = { ...computerCall, actions, pending_safety_checks: pending };
  const settings = { tools: [computer], ...stateless };
  const wire = responses(
    ask({ ...settings, tool_choice: computer }),
    [
      commentary,
      item(batch, { ...computerCall, actions: [], status: "in_progress" }),
    ],
    noteProof,
  );
  // Sources checked 2026-12-18 · resp.tool.computer resp.tool.selection
  // https://developers.openai.com/api/docs/guides/tools-computer-use
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample("desktop/multi", name + " resp.tool.selection", wire);
  for (const button of ["left", "right", "wheel", "back", "forward"]) {
    const click = { type: "click", button, x: 1023, y: 767, keys: ["ALT"] };
    // Sources checked 2026-12-18 · resp.tool.computer
    // https://developers.openai.com/api/docs/guides/tools-computer-use
    yield* sample(
      "desktop/button-" + button,
      name,
      responses(
        ask(settings),
        [commentary, item({ ...computerCall, actions: [click] })],
        noteProof,
      ),
    );
  }
  const images = {
    inline: shot,
    remote: {
      type: "computer_screenshot",
      image_url: "https://example.invalid/display.png",
    },
    file: { type: "computer_screenshot", file_id: "file-display" },
  };
  for (const [tag, output] of Object.entries(images)) {
    const record = {
      ...computerResult,
      id: "cuo_checked",
      status: "completed",
      output,
      acknowledged_safety_checks: pending,
    };
    const include = ["computer_call_output.output.image_url"];
    // Sources checked 2026-12-18 · resp.tool.computer resp.include
    // https://developers.openai.com/api/docs/guides/tools-computer-use
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "desktop/ack-" + tag,
      name + " resp.include",
      input([user(), commentary.full, batch, record], { ...settings, include }),
    );
  }
  // Sources checked 2026-12-18 · resp.tool.computer
  // https://developers.openai.com/api/docs/guides/tools-computer-use
  yield* simple(
    "desktop/no-checks",
    name,
    input(
      [
        user(),
        computerCall,
        { ...computerResult, acknowledged_safety_checks: [] },
      ],
      settings,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.computer
  // https://developers.openai.com/api/docs/guides/tools-computer-use
  yield* invalid(
    "desktop/foreign-safety-id",
    name,
    input(
      [
        user(),
        batch,
        {
          ...computerResult,
          acknowledged_safety_checks: [{ id: "unrelated" }],
        },
      ],
      settings,
    ),
    "input[2].acknowledged_safety_checks",
    "Unrecognized pending check.",
  );
  yield* desktopCuPreview(name, actions, settings);
}

function* desktopCuPreview(
  name: string,
  actions: Obj[],
  settings: { store: boolean; include: string[]; tools: { type: string }[] },
): Plan {
  for (const environment of ["windows", "mac", "linux", "ubuntu", "browser"]) {
    const preview = {
      type: "computer_use_preview",
      environment,
      display_width: 1024,
      display_height: 768,
    };
    const settings = { tools: [preview], truncation: "auto" };
    const model = "computer-use-preview";
    const legacy = {
      type: "computer_call",
      id: "cu_preview",
      call_id: "call_preview",
      pending_safety_checks: pending.slice(0, 1),
      action: actions[1],
      status: "completed",
    };
    const note =
      "Historical single-action format. The preview model retired on 2026-07-23.";
    // Sources checked 2026-12-18 · resp.tool.computer
    // https://developers.openai.com/api/docs/guides/tools-computer-use
    yield* sample(
      "desktop/legacy-" + environment,
      name,
      responses(ask(settings, model), [item(legacy)], {
        control: "terminal-only",
      }),
      responsesAPI,
      note,
    );
    // Sources checked 2026-12-18 · resp.tool.computer
    // https://developers.openai.com/api/docs/guides/tools-computer-use
    yield* simple(
      "desktop/legacy-ack-" + environment,
      name,
      input(
        [
          user(),
          legacy,
          {
            ...computerResult,
            call_id: legacy.call_id,
            acknowledged_safety_checks: pending.slice(0, 1),
          },
        ],
        settings,
        model,
      ),
      undefined,
      note,
    );
  }
  // Sources checked 2026-12-18 · resp.tool.computer
  // https://developers.openai.com/api/docs/guides/tools-computer-use
  yield* sample(
    "desktop/atomic",
    name,
    responses(ask(settings), [item(computerCall)], {
      control: "terminal-only",
    }),
    responsesAPI,
    "A screenshot request is one atomic tool action. There is no action delta.",
  );
}

export const patch = { type: "apply_patch" };
export const patchCall = {
  type: "apply_patch_call",
  id: "ap_patch",
  call_id: "call_patch",
  status: "completed",
  operation: {
    type: "update_file",
    path: "sample/board.txt",
    diff: "@@\n day\n-09:00\n+09:35\n",
  },
};
export const patchOutput = {
  type: "apply_patch_call_output",
  call_id: patchCall.call_id,
  status: "completed",
  output: "Applied.",
};

function* patches(): Plan {
  const tag = "resp.tool.patch";
  const path = "sample/北 岸.txt";
  const operations = [
    { type: "create_file", path, diff: "+north\n+09:35\n+\n" },
    patchCall.operation,
    { type: "delete_file", path },
  ];
  for (const operation of operations) {
    const call = { ...patchCall, caller: direct, operation };
    const prep = { ...call, status: "in_progress" };
    const tools = [patch];
    // Sources checked 2026-12-18 · resp.tool.patch resp.tool.selection
    // https://developers.openai.com/api/docs/guides/tools-apply-patch
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "patch/" + operation.type,
      tag + " resp.tool.selection",
      responses(
        ask({ tools, tool_choice: patch }),
        [commentary, item(call, prep)],
        noteProof,
      ),
    );
    for (const [status, output] of [
      ["completed", "Updated."],
      ["failed", "No matching context."],
    ] as const) {
      const result = { ...patchOutput, caller: direct, status, output };
      // Sources checked 2026-12-18 · resp.tool.patch
      // https://developers.openai.com/api/docs/guides/tools-apply-patch
      yield* simple(
        "patch/" + operation.type + "-" + status,
        tag,
        input([user(), commentary.full, call, result], { tools, ...stateless }),
      );
    }
  }
  for (const [tag, record] of Object.entries({
    omitted: {
      type: patchOutput.type,
      call_id: patchOutput.call_id,
      status: "completed",
    },
    nullable: { ...patchOutput, output: null },
  }))
    // Sources checked 2026-12-18 · resp.tool.patch
    // https://developers.openai.com/api/docs/guides/tools-apply-patch
    yield* simple(
      "patch/result-" + tag,
      "resp.tool.patch",
      input([user(), patchCall, record], { tools: [patch] }),
    );
}

export const local = { type: "local" };
export const container = {
  type: "container_reference",
  container_id: "cntr_wire",
};
export const shell = { type: "shell", environment: local };
const pieces = [
  ["printf ", '"north\\n"'],
  ["printf ", '"late\\n" >&2'],
];
const commands = pieces.map((parts) => parts.join(""));
const length = 4096;
export const shellCall = {
  type: "shell_call",
  id: "sh_call",
  call_id: "call_shell",
  status: "completed",
  environment: local,
  action: { commands, max_output_length: length, timeout_ms: 120000 },
};
const lines = [
  { outcome: { type: "exit", exit_code: 0 }, stdout: "north\n", stderr: "" },
  { outcome: { type: "exit", exit_code: 0 }, stdout: "", stderr: "late\n" },
];
export const shellOutput = {
  type: "shell_call_output",
  call_id: shellCall.call_id,
  max_output_length: length,
  output: lines,
};

function commandItem(environment: Obj): Item {
  const call = { ...shellCall, environment, caller: direct };
  const events = pieces.flatMap((parts, command_index) => [
    { type: "response.shell_call_command.added", command_index, command: "" },
    ...parts.map((delta, index) => ({
      type: "response.shell_call_command.delta",
      command_index,
      delta,
      ...(index === 0 ? { obfuscation: "uB2m" } : {}),
    })),
    {
      type: "response.shell_call_command.done",
      command_index,
      command: commands[command_index],
    },
  ]);
  return item(
    call,
    {
      ...call,
      status: "in_progress",
      action: { ...call.action, commands: [] },
    },
    events,
  );
}

function outputItem(stamped: boolean) {
  const item_id = "sho_output";
  const rows = lines.map((row, i) =>
    stamped ? { ...row, created_by: "writer-" + i } : row,
  );
  const full = {
    ...shellOutput,
    id: item_id,
    status: "completed",
    output: rows,
    caller: direct,
    ...(stamped ? { created_by: "collector" } : {}),
  };
  return item(
    full,
    { ...full, status: "in_progress", output: [] },
    rows.flatMap((row, command_index) => [
      {
        type: "response.shell_call_output_content.delta",
        item_id,
        command_index,
        delta: command_index ? { stderr: "late\n" } : { stdout: "north\n" },
      },
      {
        type: "response.shell_call_output_content.done",
        item_id,
        command_index,
        output: [row],
      },
    ]),
  );
}

function* shells(): Plan {
  const tag = "resp.tool.shell";
  const cap = "resp.tool.container";
  const tool_choice = { type: "shell" };
  const gate = live(signal("printf", "code", 0), signal("north", "code", 0));
  const inline = {
    type: "inline",
    name: "read-board",
    description: "Read a timetable from the example.",
    source: { type: "base64", media_type: "application/zip", data: boardZip },
  };
  const reference = {
    type: "skill_reference",
    skill_id: "skill_01sample",
    version: "2",
  };
  const manifest = {
    name: inline.name,
    description: inline.description,
    path: "/examples/read-board/SKILL.md",
  };
  for (const environment of [local, { ...local, skills: [manifest] }]) {
    const name = "skills" in environment ? "skills" : "basic";
    const tools = [{ ...shell, environment }];
    const wire = responses(
      ask({ tools, tool_choice }),
      [commandItem(local)],
      gate,
    );
    // Sources checked 2026-12-18 · resp.tool.shell resp.tool.container resp.tool.selection
    // https://developers.openai.com/api/docs/guides/tools-shell
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "shell/local-" + name,
      tag + " " + cap + " resp.tool.selection",
      wire,
    );
    if (name === "basic")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("shell/commands", "resp.stream.hosted", wire);
    // Sources checked 2026-12-18 · resp.tool.shell
    // https://developers.openai.com/api/docs/guides/tools-shell
    yield* simple(
      "shell/local-result-" + name,
      tag,
      input([user(), shellCall, shellOutput], { tools }),
    );
  }
  yield* shellsAction();
  const environments: Record<string, Obj> = { attached: container };
  for (const memory_limit of ["1g", "4g", "16g", "64g"]) {
    environments[memory_limit] = {
      type: "container_auto",
      file_ids: ["file-board"],
      memory_limit,
      network_policy: memory_limit === "4g" ? allowed : disabled,
      skills: [inline, reference],
    };
  }
  environments.latest = {
    type: "container_auto",
    skills: [{ ...reference, version: "latest" }],
  };
  for (const [name, environment] of Object.entries(environments)) {
    const body = ask({ tools: [{ ...shell, environment }], tool_choice });
    const wire = responses(
      body,
      [
        commandItem(container),
        outputItem(name === "attached"),
        outputMessage(exampleParts),
      ],
      live(signal("north", "result", 1), signal("late", "result", 1)),
    );
    // Sources checked 2026-12-18 · resp.tool.shell resp.tool.container
    // https://developers.openai.com/api/docs/guides/tools-shell
    yield* sample("shell/hosted-" + name, tag + " " + cap, wire);
    if (name === "attached")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("shell/stdout-stderr", "resp.stream.hosted", wire);
  }
  yield* shellsShellInterleaved(tag, cap, reference);
  // Sources checked 2026-12-18 · resp.tool.container
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* invalid(
    "shell/network-without-host",
    cap,
    ask({
      tools: [
        {
          type: "shell",
          environment: {
            type: "container_auto",
            network_policy: {
              ...allowed,
              allowed_domains: ["other.example.invalid"],
            },
          },
        },
      ],
    }),
    "tools[0].environment.network_policy",
    "The secret domain must be allowed.",
  );
  yield* shellsLscExample(tag);
}

function* shellsShellInterleaved(
  tag: string,
  cap: string,
  reference: { type: string; skill_id: string; version: string },
): Plan {
  const combined = outputItem(false);
  const id = "sho_output";
  const fragment = (command_index: number, delta: Obj) => ({
    type: "response.shell_call_output_content.delta",
    command_index,
    item_id: id,
    delta,
  });
  const rows = [
    { ...lines[0], stdout: "northbound", stderr: "warning" },
    { ...lines[1], stdout: "thbound", stderr: "late\n" },
  ];
  combined.full = { ...combined.full, output: rows };
  combined.inner = [
    fragment(0, { stdout: "nor", stderr: "warning" }),
    fragment(1, { stdout: "thbound" }),
    fragment(0, { stdout: "thbound" }),
    fragment(1, { stderr: "late\n" }),
    ...rows.map((value, command_index) => ({
      type: "response.shell_call_output_content.done",
      command_index,
      item_id: id,
      output: [value],
    })),
  ];
  const pair = {
    ...shellCall,
    environment: container,
    action: {
      ...shellCall.action,
      commands: [
        "printf northbound && printf warning >&2",
        "printf thbound && echo late >&2",
      ],
    },
  };
  const active = [{ ...shell, environment: container }];
  // Sources checked 2026-12-18 · resp.stream.hosted
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental(
    "shell/interleaved",
    "resp.stream.hosted",
    responses(
      ask({ tools: active }),
      [item(pair), combined, outputMessage(exampleParts)],
      live(
        { ...signal("northbound", "result", 1), commandIndex: 0, item: id },
        { ...signal("late", "result", 1), commandIndex: 1, item: id },
      ),
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.shell
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* simple(
    "shell/replay-hosted",
    tag,
    input(
      [
        user(),
        pair,
        combined.full,
        outputMessage(exampleParts, "msg_previous").full,
        user("Use the same container."),
      ],
      { ...stateless, tools: active },
    ),
  );
  const protectedTool = {
    ...shell,
    environment: { type: "container_auto", network_policy: allowed },
  };
  const sanitized = {
    ...shell,
    environment: {
      type: "container_auto",
      network_policy: {
        type: "allowlist",
        allowed_domains: allowed.allowed_domains,
      },
    },
  };
  // Sources checked 2026-12-18 · resp.tool.container
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* simple("shell/omitted-secrets", cap, ask({ tools: [protectedTool] }), {
    common: { tools: [sanitized] },
  });
  // Sources checked 2026-12-18 · resp.tool.container
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* invalid(
    "shell/hosted-skill-on-local",
    cap,
    ask({
      tools: [{ ...shell, environment: { ...local, skills: [reference] } }],
    }),
    "tools[0].environment.skills",
    "Local skills require local paths.",
  );
}

function* shellsLscExample(tag: string): Plan {
  const action = {
    type: "exec",
    command: ["printf", "North"],
    env: { LC_ALL: "C" },
    user: "sample",
    timeout_ms: 2000,
    working_directory: "/examples",
  };
  const legacy = {
    type: "local_shell_call",
    id: "lsc_example",
    call_id: "call_legacy",
    status: "completed",
    action,
  };
  const result = {
    type: "local_shell_call_output",
    id: legacy.id,
    output: "North",
    status: "completed",
  };
  const tools = [{ type: "local_shell" }];
  const old = "codex-mini-latest";
  const note =
    "Historical local shell profile. The model and local_shell tool retired on 2026-02-12.";
  // Sources checked 2026-12-18 · resp.tool.shell
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* sample(
    "shell/legacy",
    tag,
    responses(ask({ tools }, old), [item(legacy)], {
      control: "terminal-only",
    }),
    responsesAPI,
    note,
  );
  // Sources checked 2026-12-18 · resp.tool.shell
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* sample(
    "shell/legacy-result",
    tag,
    respond(input([user(), legacy, result], { tools }, old)),
    responsesAPI,
    note,
  );
  // Sources checked 2026-12-18 · resp.tool.shell
  // https://developers.openai.com/api/docs/guides/tools-shell
  yield* invalid(
    "shell/legacy-retired",
    tag,
    ask({ tools }, astra),
    "tools[0].type",
    "Use shell with a local environment.",
  );
}

function* shellsAction(): Plan {
  for (const [tag, outcome] of Object.entries({
    timeout: { type: "timeout" },
    nonzero: { type: "exit", exit_code: 17 },
  })) {
    const action = {
      commands: ["read_example"],
      max_output_length: null,
      timeout_ms: 1000,
    };
    const row = { stdout: "partial\n", stderr: "no entry\n", outcome };
    // Sources checked 2026-12-18 · resp.tool.shell
    // https://developers.openai.com/api/docs/guides/tools-shell
    yield* simple(
      "shell/" + tag,
      "resp.tool.shell",
      input(
        [
          user(),
          { ...shellCall, action },
          { ...shellOutput, max_output_length: null, output: [row] },
        ],
        {
          tools: [shell],
          ...stateless,
        },
      ),
    );
  }
}

export function* actionTools(): Plan {
  yield* desktop();
  yield* patches();
  yield* shells();
}
