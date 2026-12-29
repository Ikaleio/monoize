import type { TFunction } from "i18next";
import { DashboardApiError } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import type {
  AppKind,
  Client,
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
  /** The model family whose icon stands for the client. Null shows a terminal. */
  icon: string | null;
  /** What stops working while the gateway is off, once the client uses it by default. */
  defaultKey: string | null;
  /** What else to know before that choice. */
  defaultNoteKey?: string;
  besideNoteKey?: string;
  /** Words for `beside` in a client that offers providers to choose from instead of models. */
  beside?: ModeTexts & { statusKey: string };
  /** What else undoing means. */
  undoNoteKey?: string;
  /** What else to know before giving roles to other models. */
  roleNoteKey?: string;
  /** The client's own words for its roles, which its documentation and commands use. */
  roleWords?: true;
  /** What happens to running sessions. */
  sessionsKey: string;
};

export const CLIENTS: Record<ClientKind, ClientTexts> = {
  claude_code: {
    icon: "claude",
    defaultKey: "clients.defaultClaude",
    sessionsKey: "clients.sessionsSwitch",
    roleNoteKey: "clients.rolesClaude",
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
    icon: null,
    roleWords: true,
    defaultKey: "clients.defaultOmp",
    sessionsKey: "clients.sessionsStay",
  },
  pi: {
    icon: null,
    defaultKey: "clients.defaultPi",
    sessionsKey: "clients.sessionsStay",
  },
  opencode: {
    icon: null,
    defaultKey: "clients.defaultOpencode",
    besideNoteKey: "clients.besideOpencode",
    sessionsKey: "clients.sessionsStay",
  },
  fx: {
    icon: null,
    defaultKey: "clients.defaultFx",
    sessionsKey: "clients.sessionsStay",
  },
  agy: {
    icon: "gemini",
    defaultKey: null,
    sessionsKey: "clients.sessionsStay",
  },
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
  choices?: { value: string; labelKey: string }[];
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
};

export const modeTexts = ({ client }: Client, mode: ClientMode): ModeTexts =>
  (mode === "beside" && CLIENTS[client].beside) || MODES[mode];

export const APP_KEYS: Record<AppKind, { labelKey: string }> = {
  cli: { labelKey: "clients.appCli" },
  desktop: { labelKey: "clients.appDesktop" },
  ide: { labelKey: "clients.appIde" },
};

const has = ({ apps }: Client, kind: AppKind) =>
  apps.some((app) => app.kind === kind);

/** Says which other programs follow the client's default. */
export function alsoKey(client: Client) {
  const ide = has(client, "ide");
  if (has(client, "desktop"))
    return ide
      ? { textKey: "clients.alsoDesktopIde" }
      : { textKey: "clients.alsoDesktop" };
  return ide ? { textKey: "clients.alsoIde" } : null;
}

export const isInstalled = ({ apps }: Client) =>
  apps.some(({ installed }) => installed);

/** It has other programs too, but none of them can use the gateway. */
export const isCliOnly = ({ apps, modes }: Client) =>
  !modes.includes("default") &&
  apps.some((app) => app.kind !== "cli" && app.installed);

/** The command line tool is there, which is the one that can be started from here. */
export const isLaunchable = ({ apps }: Client) =>
  apps.some(({ kind, installed }) => kind === "cli" && installed);

export const optionsOf = (options: ClientOption[]): ClientOptions =>
  Object.fromEntries(
    options.flatMap(({ id, value }) => (value === null ? [] : [[id, value]])),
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
  (active === "beside" || active === "default") && key_id === null;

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
 * different models. The service says which two, the one that decides first.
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
  return apiErrorMessage(error, t);
}
