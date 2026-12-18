import { live, type Obj } from "../contract";
import type { Plan } from "../examples";
import { textBlock, toolBlock } from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  cases,
  failure,
  lastOpus,
  plain,
  toolResult,
  user,
  content,
} from "./common";
import { image } from "./media";

const coordinate = [12, 23];
const region = [1, 8, 44, 50];
const computer: Record<string, Obj> = {
  screenshot: {},
  zoom: { region },
  cursor_position: {},
  mouse_move: { coordinate },
  key: { text: "Return", repeat: 2 },
  hold_key: { text: "shift", duration: 0.4 },
  type: { text: "North\n船票" },
  left_mouse_down: {},
  left_mouse_up: {},
  left_click: { coordinate },
  right_click: { coordinate, text: "ctrl" },
  middle_click: {},
  double_click: { coordinate },
  triple_click: { text: "shift" },
  left_click_drag: { start_coordinate: [2, 2], coordinate, text: "shift" },
  scroll: { scroll_amount: 4, scroll_direction: "left", coordinate },
  wait: { duration: 1.75 },
};

const tab_id = "tab-1";
const url = "https://harbor.invalid/";
const ref = { type: "ref", ref: "ref_2" };
const at = { type: "coordinate", x: 27, y: 11 };
const browser: Record<string, Obj> = {
  navigate: { url, tab_id },
  list_tabs: {},
  new_tab: {},
  switch_tab: { tab_id },
  close_tab: { tab_id: "tab-2" },
  read_page: { filter: "interactive", depth: 2, ref: "ref_1", tab_id },
  get_page_text: { tab_id },
  read_console: { tab_id },
  read_network: { tab_id },
  find: { query: "departure time", tab_id },
  form_input: { target: ref, value: false, tab_id },
  file_upload: { target: ref, document_ids: ["demo-document"], tab_id },
  scroll_to: { target: ref, tab_id },
  screenshot: { tab_id },
  zoom: { region, tab_id },
  left_click: { target: ref, tab_id, modifiers: "shift" },
  right_click: { target: at, tab_id },
  middle_click: { target: ref },
  double_click: { target: at },
  triple_click: { target: at },
  hover: { target: ref },
  left_click_drag: { from: at, target: { type: "coordinate", x: 4, y: 8 } },
  left_mouse_down: { target: at },
  left_mouse_up: { target: at },
  mouse_move: { target: at },
  scroll: { target: at, scroll_amount: 3, scroll_direction: "down" },
  type: { text: "台北" },
  key: { text: "Return", repeat: 3 },
  hold_key: { text: "shift", duration: 0.25 },
  wait: { duration: 0.5 },
  javascript_exec: { text: "document.title", tab_id },
};

const optional = { enabled: true };
const browserSet = {
  type: "browser_toolset_20260801",
  configs: {
    file_upload: optional,
    javascript_exec: optional,
    read_console: optional,
    read_network: optional,
  },
};
const computerSet = { type: "computer_toolset_20260801" };
const tab = { tab_id, title: "Timetable", url, active: true };
const opened = { tab_id: "tab-2", title: "", url: "about:blank", active: true };
const state = (changes: Obj[] = [], tabs: Obj[] = [tab]) => ({
  type: "browser_state",
  tabs,
  ...(changes.length ? { state_changes: changes } : {}),
});
const openedState = state(
  [{ type: "tab_opened", tab_id: opened.tab_id }],
  [{ ...tab, active: false }, opened],
);
const text = (text: string) => ({ type: "text", text });
const tabActions = new Set(["list_tabs", "new_tab", "close_tab", "switch_tab"]);

function* actions(set: "computer" | "browser"): Plan {
  const cap = "msg.tool." + set;
  const tools = [set === "computer" ? computerSet : browserSet];
  const entries = set === "computer" ? computer : browser;
  for (const [name, input] of Object.entries(entries)) {
    const id = "toolu_" + set + "_" + name;
    const use = { type: "tool_use", toolset_name: set, name, input, id };
    const value =
      name === "screenshot" || name === "zoom"
        ? [image]
        : tabActions.has(name)
          ? [name === "new_tab" ? openedState : state()]
          : name === "cursor_position"
            ? [text("12, 23")]
            : name === "navigate"
              ? [text("Navigation complete."), state()]
              : [text("Done.")];
    const result = {
      type: "tool_result",
      toolset_name: set,
      tool_use_id: id,
      content: value,
    };
    const history = body(
      { tools, messages: [user, assistantTurn([use]), toolResult([result])] },
      lastOpus,
    );
    // Sources checked 2026-12-18 · msg.tool.browser msg.tool.computer
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
    yield* cases("toolset/" + set + "/history-" + name, cap, plain(history));
    // Even a zero-argument action has a real text prelude. The action itself is not a proof of progress.
    const member = toolBlock(id, name, input, [JSON.stringify(input)], {
      toolset_name: set,
      caller: { type: "direct" },
    });
    // Sources checked 2026-12-18 · msg.tool.browser msg.tool.computer
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
    yield* cases(
      "toolset/" + set + "/use-" + name,
      cap,
      content(
        body({ tools }, lastOpus),
        [textBlock(["I will check", " the next step."]), member],
        live("will check", "next step"),
        { stop: "tool_use", usage: bill(set === "browser" ? 6921 : 4799, 38) },
      ),
    );
  }
  for (const [tag, extra] of Object.entries({
    strict: { strict: true },
    named: { name: set },
    loading: { defer_loading: true },
    mixed: {
      configs: {
        screenshot: { defer_loading: true },
        zoom: { defer_loading: false },
      },
    },
    invented: { configs: { unlisted: { enabled: true } } },
  }))
    // Sources checked 2026-12-18 · msg.tool.browser msg.tool.computer
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
    yield* failure(
      "toolset/" + set + "/bad-" + tag,
      cap,
      body({ tools: [{ ...tools[0], ...extra }] }, lastOpus),
      "Invalid toolset configuration.",
    );
  // Sources checked 2026-12-18 · msg.tool.browser msg.tool.computer
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
  yield* failure(
    "toolset/" + set + "/fine-grained",
    cap,
    body({ tools }, lastOpus),
    "This beta is incompatible with the toolset.",
    beta("fine-grained-tool-streaming-2025-05-14"),
  );
}

function browserActions() {
  const cap = "msg.tool.browser";
  const event = (name: string, id: string, input: Obj) => ({
    type: "tool_use",
    toolset_name: "browser",
    name,
    input,
    id,
  });
  const result = (id: string, content: Obj[]) => ({
    type: "tool_result",
    toolset_name: "browser",
    tool_use_id: id,
    content,
  });
  const tools = [browserSet];
  return { cap, event, result, tools };
}
function* handoffs(): Plan {
  const { cap, event, result, tools } = browserActions();
  const started = {
    type: "download_started",
    download_id: "dl-1",
    url: url + "times.csv",
  };
  for (const status of ["download_completed", "download_failed"]) {
    const update = {
      ...started,
      type: status,
      ...(status === "download_completed"
        ? { size_bytes: 479, path: "/workspace/times.csv" }
        : { error: "Canceled" }),
    };
    const input = body(
      {
        tools,
        messages: [
          user,
          assistantTurn([event("left_click", "toolu_get", browser.left_click)]),
          toolResult([
            result("toolu_get", [text("Download started."), state([started])]),
          ]),
          assistantTurn([event("read_page", "toolu_read", browser.read_page)]),
          toolResult([
            result("toolu_read", [
              text('link "Timetable" [ref_2]'),
              state([update]),
            ]),
          ]),
        ],
      },
      lastOpus,
    );
    // Sources checked 2026-12-18 · msg.tool.browser
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
    yield* cases("toolset/browser/" + status, cap, plain(input));
  }
  const actions = [
    event("navigate", "toolu_nav", { url }),
    event("read_page", "toolu_page", { filter: "all" }),
    event("file_upload", "toolu_up", {
      target: ref,
      paths: ["/workspace/fixture.pdf"],
    }),
  ];
  const read = result("toolu_page", [text("Upload [ref_2]")]);
  const uploaded = result("toolu_up", [text("One document selected.")]);
  // Sources checked 2026-12-18 · msg.tool.browser
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
  yield* cases(
    "toolset/browser/ordered",
    cap,
    plain(
      body(
        {
          tools,
          messages: [
            user,
            assistantTurn(actions),
            toolResult([
              result("toolu_nav", [text("Loaded."), state()]),
              read,
              uploaded,
            ]),
          ],
        },
        lastOpus,
      ),
    ),
  );
  yield* browserToolConflicts();
}
function* browserToolConflicts(): Plan {
  const { cap, event, result, tools } = browserActions();
  const client = {
    type: "tool_use",
    id: "toolu_client",
    name: "screenshot",
    input: { frame: "camera" },
  };
  const desktop = {
    type: "tool_use",
    id: "toolu_desktop",
    name: "screenshot",
    input: {},
    toolset_name: "computer",
  };
  const browserShot = event("screenshot", "toolu_web", browser.screenshot);
  // Sources checked 2026-12-18 · msg.tool.browser msg.tool.computer
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
  yield* cases(
    "toolset/overlapping-names",
    "msg.tool.browser msg.tool.computer",
    plain(
      body(
        {
          tools: [
            browserSet,
            computerSet,
            {
              name: "screenshot",
              input_schema: {
                type: "object",
                properties: { frame: { type: "string" } },
              },
            },
          ],
          messages: [
            user,
            assistantTurn([client, desktop, browserShot]),
            toolResult([
              {
                type: "tool_result",
                tool_use_id: client.id,
                content: "Ready.",
              },
              {
                type: "tool_result",
                tool_use_id: desktop.id,
                content: [image],
                toolset_name: "computer",
              },
              result(browserShot.id, [image]),
            ]),
          ],
        },
        lastOpus,
      ),
    ),
  );
  const newTab = event("new_tab", "toolu_tab", {});
  for (const [tag, change] of Object.entries({
    missing: { content: [state()] },
    emptyChanges: { content: [{ ...openedState, state_changes: [] }] },
    inactive: {
      content: [
        state(openedState.state_changes, [{ ...opened, active: false }]),
      ],
    },
    double: { content: [state(openedState.state_changes, [tab, opened])] },
    extra: { content: [openedState, text("Done.")] },
    wrongSet: { content: [openedState], toolset_name: "computer" },
    failed: { content: [openedState], is_error: true },
  }))
    // Sources checked 2026-12-18 · msg.tool.browser
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
    yield* failure(
      "toolset/browser/invalid-" + tag,
      cap,
      body(
        {
          tools,
          messages: [
            user,
            assistantTurn([newTab]),
            toolResult([{ ...result(newTab.id, []), ...change }]),
          ],
        },
        lastOpus,
      ),
      "Invalid tab state or toolset.",
    );
}

export function* toolsets(): Plan {
  // Sources checked 2026-12-18 · msg.tool.browser
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/browser-use-tool
  yield* actions("browser");
  // Sources checked 2026-12-18 · msg.tool.computer
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
  yield* actions("computer");
  yield* handoffs();
}
