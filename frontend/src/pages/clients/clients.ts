import type {
  AppKind,
  Client,
  ClientKind,
  ClientMode,
  ClientOption,
  ClientOptions,
  OptionId,
} from "@/lib/clients";

type ClientTexts = {
  /** The model family whose icon stands for the client. Null shows a terminal. */
  icon: string | null;
  /** What stops working while the gateway is off, once the client uses it by default. */
  defaultKey: string | null;
  /** What else to know before that choice. */
  defaultNoteKey?: string;
  besideNoteKey?: string;
  /** What happens to running sessions. */
  sessionsKey: string;
};

export const CLIENTS: Record<ClientKind, ClientTexts> = {
  claude_code: {
    icon: "claude",
    defaultKey: "clients.defaultClaude",
    sessionsKey: "clients.sessionsSwitch",
  },
  codex: {
    icon: "gpt",
    defaultKey: "clients.defaultCodex",
    defaultNoteKey: "clients.defaultCodexNote",
    sessionsKey: "clients.sessionsStay",
  },
  omp: {
    icon: null,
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
  labelKey: string;
  /** Names for choices. Others, such as effort levels, are shown as they are. */
  choices?: { value: string; labelKey: string }[];
};

export const OPTIONS: Record<OptionId, OptionTexts> = {
  model: { labelKey: "clients.optionModel" },
  small_model: { labelKey: "clients.optionSmallModel" },
  smol: { labelKey: "clients.optionSmallModel" },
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
};

export const MODES: Record<
  ClientMode,
  {
    labelKey: string;
    titleKey: string;
    submitKey: string;
    /** What the choice means. For `default` that depends on the client. */
    hintKey?: string;
  }
> = {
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
