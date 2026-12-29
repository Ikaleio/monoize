import type { TFunction } from "i18next";
import { DashboardApiError } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import {
  ANTIGRAVITY,
  FX,
  OMP,
  OPENCODE,
  PI,
  type Mark,
  ZAI,
} from "./client-marks";
import type {
  Client,
  ClientApp,
  ClientKind,
  ClientMode,
  ClientOption,
  ClientOptions,
  OptionId,
} from "@/lib/clients";

type ModeTexts = {
  labelKey: string;
  titleKey: string;
  submitKey: string;
  /** What the choice means. For `default` that depends on the client. */
  hintKey?: string;
};

type ClientTexts = {
  /** The client's own mark, or the model family whose icon stands for it. */
  icon: string | Mark;
  /** What stops working while the gateway is off, once the client uses it by default. */
  defaultKey: string | null;
  /** What else to know before that choice. */
  defaultNoteKey?: string;
  besideNoteKey?: string;
  /** Words for `beside` in a client that offers providers to choose from instead of models. */
  beside?: ModeTexts & { statusKey: string };
  /** What else undoing means. */
  undoNoteKey?: string;
  /** What to know once a model is chosen that the client does not know. */
  foreignModelKey?: string;
  /** The client's own words for its roles, which its documentation and commands use. */
  roleWords?: true;
  /** Its sessions stay with the model they began with. */
  keepsSessions?: true;
  /** What happens to running sessions. */
  sessionsKey: string;
};

export const CLIENTS: Record<ClientKind, ClientTexts> = {
  claude_code: {
    icon: "claude",
    defaultKey: "clients.defaultClaude",
    sessionsKey: "clients.sessionsSwitch",
    foreignModelKey: "clients.foreignClaude",
  },
  claude_desktop: {
    icon: "claude",
    defaultKey: null,
    sessionsKey: "clients.sessionsStay",
    undoNoteKey: "clients.undoClaudeDesktop",
  },
  codex: {
    icon: "gpt",
    defaultKey: "clients.defaultCodex",
    defaultNoteKey: "clients.defaultCodexNote",
    besideNoteKey: "clients.providerNote",
    beside: {
      labelKey: "clients.provider",
      titleKey: "clients.providerTitle",
      hintKey: "clients.providerHint",
      submitKey: "clients.providerSubmit",
      statusKey: "clients.isProvider",
    },
    undoNoteKey: "clients.undoCodex",
    sessionsKey: "clients.sessionsStay",
  },
  omp: {
    icon: OMP,
    roleWords: true,
    defaultKey: "clients.defaultOmp",
    sessionsKey: "clients.sessionsStay",
  },
  pi: {
    icon: PI,
    defaultKey: "clients.defaultPi",
    sessionsKey: "clients.sessionsStay",
  },
  opencode: {
    icon: OPENCODE,
    defaultKey: "clients.defaultOpencode",
    besideNoteKey: "clients.besideOpencode",
    sessionsKey: "clients.sessionsStay",
  },
  fx: {
    icon: FX,
    defaultKey: "clients.defaultFx",
    sessionsKey: "clients.sessionsStay",
  },
  agy: {
    icon: ANTIGRAVITY,
    defaultKey: null,
    sessionsKey: "clients.sessionsStay",
  },
  kimi: {
    icon: "kimi",
    defaultKey: "clients.defaultKimi",
    keepsSessions: true,
    sessionsKey: "clients.sessionsClose",
    undoNoteKey: "clients.undoModels",
  },
  zcode: {
    icon: ZAI,
    defaultKey: "clients.defaultZcode",
    besideNoteKey: "clients.besideZcode",
    keepsSessions: true,
    sessionsKey: "clients.sessionsClose",
    undoNoteKey: "clients.undoModels",
  },
  dsh: {
    icon: "deepseek",
    defaultKey: null,
    besideNoteKey: "clients.besideDsh",
    sessionsKey: "clients.sessionsStay",
  },
};

type Choice = {
  value: string;
  labelKey: string;
  hintKey?: string;
  /** Cannot be started from here, only added to. */
  besideOnly?: true;
  /** The command does nothing without a task, which the user writes behind it. */
  needsTask?: true;
};

type OptionTexts = {
  /** A name that is not translated, such as that of a model. */
  label?: string;
  labelKey?: string;
  /** What most people come for. The other roles wait behind a button. */
  common?: true;
  /** Only the models that are offered can do this work, so no other name is accepted. */
  offeredOnly?: true;
  /** Names for choices. Others, such as effort levels, are shown as they are. */
  choices?: Choice[];
  /** What no value means, when that is one of the choices. */
  implicit?: string;
  /** What to know while there is no value. */
  unsetHintKey?: string;
};

export const OPTIONS: Record<OptionId, OptionTexts> = {
  model: { labelKey: "clients.optionModel" },
  small_model: { labelKey: "clients.optionSmallModel" },
  web_search: {
    labelKey: "clients.optionSearch",
    choices: [
      { value: "cached", labelKey: "clients.searchCached" },
      { value: "live", labelKey: "clients.searchLive" },
      { value: "disabled", labelKey: "clients.searchOff" },
    ],
  },
  reasoning: { labelKey: "clients.optionEffort" },
  thinking: { labelKey: "clients.optionEffort" },
  profile: {
    labelKey: "clients.optionProfile",
    implicit: "web",
    choices: [
      { value: "web", labelKey: "clients.profileWeb" },
      {
        value: "headless",
        labelKey: "clients.profileHeadless",
        hintKey: "clients.profileHeadlessHint",
        needsTask: true,
      },
      {
        value: "desktop",
        labelKey: "clients.appDesktop",
        hintKey: "clients.profileDesktopHint",
        besideOnly: true,
      },
    ],
  },
  title: {
    labelKey: "clients.roleTitle",
    unsetHintKey: "clients.titleHint",
    choices: [{ value: "primary", labelKey: "clients.titlePrimary" }],
  },
  role_haiku: { label: "Haiku", common: true },
  role_sonnet: { label: "Sonnet" },
  role_opus: { label: "Opus" },
  role_fable: { label: "Fable" },
  role_luna: { labelKey: "clients.roleLuna", common: true },
  role_terra: { label: "Terra" },
  role_sol: { label: "Sol" },
  role_astra: { label: "Astra" },
  role_flash_lite: { label: "Flash Lite", common: true },
  role_flash: { label: "Flash", common: true },
  role_pro: { label: "Pro" },
  role_neon: { label: "Neon" },
  role_subagent: { labelKey: "clients.roleSubagent", common: true },
  role_auxiliary: { labelKey: "clients.roleAuxiliary", common: true },
  role_review: { labelKey: "clients.roleReview", common: true },
  role_title: { labelKey: "clients.roleTitle" },
  role_image: { labelKey: "clients.roleImage", offeredOnly: true },
  role_web: { labelKey: "clients.optionSearch" },
  role_compaction: { labelKey: "clients.roleCompaction" },
  role_smol: { labelKey: "clients.roleSmol", common: true },
  role_slow: { labelKey: "clients.roleSlow", common: true },
  role_tiny: { labelKey: "clients.roleTiny", common: true },
  role_vision: { labelKey: "clients.roleVision" },
  role_plan: { labelKey: "clients.rolePlan" },
  role_commit: { labelKey: "clients.roleCommit" },
  role_memory: { labelKey: "clients.roleMemory" },
  role_task: { labelKey: "clients.roleTask" },
  role_advisor: { labelKey: "clients.roleAdvisor" },
  role_widget: { labelKey: "clients.roleWidget" },
  role_judge: { labelKey: "clients.roleJudge" },
};

const MODES: Record<ClientMode, ModeTexts> = {
  launch: {
    labelKey: "clients.launchOnly",
    titleKey: "clients.launchOnlyTitle",
    hintKey: "clients.launchOnlyHint",
    submitKey: "clients.launchOnlySubmit",
  },
  beside: {
    labelKey: "clients.beside",
    titleKey: "clients.besideTitle",
    hintKey: "clients.besideHint",
    submitKey: "clients.besideSubmit",
  },
  default: {
    labelKey: "clients.default",
    titleKey: "clients.defaultTitle",
    submitKey: "clients.defaultSubmit",
  },
  export: {
    labelKey: "clients.setUp",
    titleKey: "clients.exportTitle",
    hintKey: "clients.exportHint",
    submitKey: "clients.exportSubmit",
  },
};

export const modeTexts = ({ client }: Client, mode: ClientMode): ModeTexts =>
  (mode === "beside" && CLIENTS[client].beside) || MODES[mode];

/** An app with the name of its client is told apart by what it is. */
export const appName = (client: Client, { name }: ClientApp, t: TFunction) =>
  name === client.name ? t("clients.appDesktop") : name;

/** The other programs that follow the client's default, by name. */
export const otherApps = (client: Client, t: TFunction) =>
  client.apps
    .filter(({ kind }) => kind !== "cli")
    .map((app) => appName(client, app, t))
    .join(t("clients.separator"));

export const isInstalled = ({ apps }: Client) =>
  apps.some(({ installed }) => installed);

export const isExport = ({ modes }: Client) => modes.includes("export");

/** What the button of the row starts: the command line tool, or an app where there is no tool. */
export const mainApp = ({ apps }: Client) =>
  apps.find(({ kind, launchable }) => kind === "cli" && launchable) ??
  apps.find(({ launchable }) => launchable);

/** The graphical apps that can be started from here. */
export const launchableApps = ({ apps }: Client) =>
  apps.filter(({ kind, launchable }) => kind !== "cli" && launchable);

/** It has other programs too, but none of them can use the gateway. */
export const isCliOnly = (client: Client) =>
  client.modes.join() === "launch" &&
  launchableApps(client).length === 0 &&
  client.apps.some(({ kind, installed }) => kind !== "cli" && installed);

/** What is known about the value of an option, if it has one of the named choices. */
export const choiceOf = ({ id, value }: ClientOption) =>
  OPTIONS[id].choices?.find((choice) => choice.value === value);

export const isBesideOnly = ({ options }: Client) =>
  options.some((option) => choiceOf(option)?.besideOnly);

export const needsTask = ({ options }: Client) =>
  options.some((option) => choiceOf(option)?.needsTask);

export const optionsOf = (options: ClientOption[]): ClientOptions =>
  Object.fromEntries(
    // A role that the user changed on the API Keys page is left to that page.
    options.flatMap(({ id, value, changed_by_user }) =>
      value === null || changed_by_user ? [] : [[id, value]],
    ),
  );

/** The client with choices that are not saved yet. */
export const withDraft = (
  client: Client,
  draft: ClientOptions | undefined,
): Client =>
  draft
    ? {
        ...client,
        options: client.options.map((option) => ({
          ...option,
          value: draft[option.id] ?? null,
          changed_by_user: option.changed_by_user && !draft[option.id],
        })),
      }
    : client;

export const isIncomplete = ({ options }: Client) =>
  options.some(({ required, value }) => required && value === null);

/** False for a client that needs an entry in its settings before it can be launched. */
export const canStart = ({ active, modes }: Client) =>
  active !== null || modes.includes("launch");

/** The key was deleted while the client's settings still name it. */
export const lacksKey = ({ active, key_id }: Client) =>
  active !== null && active !== "launch" && key_id === null;

export const optionFieldId = (client: Client, option: ClientOption) =>
  `client-${client.client}-${option.id}`;

export const isRole = ({ id }: ClientOption) => id.startsWith("role_");

/** The name of an option, with the client's own word for it where there is one. */
export function optionLabel(client: Client, id: OptionId, t: TFunction) {
  const { label, labelKey } = OPTIONS[id];
  const name = labelKey ? t(labelKey) : (label ?? id);
  return CLIENTS[client.client].roleWords && id.startsWith("role_")
    ? `${name} (${id.slice("role_".length)})`
    : name;
}

/**
 * Why a choice was refused. Two roles can lead to the same request, and then they cannot name
 * different models. The service says which two, the one that decides first. A rule that the user
 * wrote for the client's key can also decide before a role, and is named by its place in the list.
 */
export function clientErrorMessage(
  error: unknown,
  client: Client,
  options: ClientOptions,
  t: TFunction,
): string {
  if (error instanceof DashboardApiError && error.code === "role_conflict") {
    const [first, second] = (error.param ?? "").split(",") as OptionId[];
    return t("clients.roleConflict", {
      first: optionLabel(client, first, t),
      firstModel: options[first],
      second: optionLabel(client, second, t),
      secondModel: options[second],
    });
  }
  if (
    error instanceof DashboardApiError &&
    error.code === "role_rule_conflict"
  ) {
    const [role, rule] = (error.param ?? "").split(",");
    return t("clients.ruleConflict", {
      role: optionLabel(client, role as OptionId, t),
      rule,
    });
  }
  // The other refusals have no code of their own, but each says in English what to do about it.
  if (
    error instanceof DashboardApiError &&
    !["config_conflict", "request_failed"].includes(error.code)
  )
    return t("clients.refused", { name: client.name, reason: error.message });
  return apiErrorMessage(error, t);
}
