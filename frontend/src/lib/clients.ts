/** The coding clients on this computer, and how each one uses the gateway. */
import useSWR, { mutate } from "swr";
import { api, basedOn } from "./api";
import { clientCommand } from "./shell";

export type ClientKind =
  | "claude_code"
  | "claude_desktop"
  | "codex"
  | "omp"
  | "pi"
  | "opencode"
  | "fx"
  | "agy"
  | "kimi"
  | "zcode"
  | "dsh";

/**
 * When a client uses the gateway. `launch`: only when it is started from here. `beside`: also when
 * one of the gateway's models is chosen in it. `default`: always. `export`: a file is written, which
 * the user imports in the client.
 */
export type ClientMode = "launch" | "beside" | "default" | "export";

/** `changed`: the user edited what was written. `unreadable`: the file cannot be parsed. */
export type ClientStatus = "current" | "changed" | "unreadable";

export type OptionId =
  | "model"
  | "small_model"
  | "web_search"
  | "reasoning"
  | "thinking"
  | "profile"
  | "title"
  | RoleId;

/** A model class or a kind of work that a client gives to a model of its own. */
export type RoleId = `role_${
  | "haiku"
  | "sonnet"
  | "opus"
  | "fable"
  | "luna"
  | "terra"
  | "sol"
  | "astra"
  | "flash_lite"
  | "flash"
  | "pro"
  | "neon"
  | "subagent"
  | "auxiliary"
  | "review"
  | "title"
  | "image"
  | "web"
  | "compaction"
  | "smol"
  | "slow"
  | "tiny"
  | "vision"
  | "plan"
  | "commit"
  | "memory"
  | "task"
  | "advisor"
  | "widget"
  | "judge"}`;

export interface ClientOption {
  id: OptionId;
  kind: "model" | "choice";
  choices: string[];
  /** Null leaves the decision to the client. */
  value: string | null;
  /** True when the client has no default of its own that works here. */
  required: boolean;
  /** The user edited its rule on the API Keys page. It is not set from here until a new choice. */
  changed_by_user: boolean;
}

export interface ClientFile {
  path: string;
  /** One line per changed value, starting with `+` or `-`. Keys are masked. Empty for Monoize's own files. */
  change: string;
  status: ClientStatus;
  /** Why the file cannot be read. */
  message: string | null;
}

export type AppKind = "cli" | "desktop" | "ide";

/** A program that reads the client's settings. */
export interface ClientApp {
  kind: AppKind;
  name: string;
  installed: boolean;
  /** Installed, and can be started from here on this system. */
  launchable: boolean;
  version: string | null;
}

export interface Client {
  client: ClientKind;
  name: string;
  /** All of them follow the client's default. */
  apps: ClientApp[];
  /** The ways that can be chosen for this client. */
  modes: ClientMode[];
  /** Null while nothing has been set up for it. */
  active: ClientMode | null;
  status: ClientStatus;
  /** Null when its key was deleted, or does not exist yet. */
  key_id: string | null;
  /** Since the service started. */
  last_used_at: string | null;
  options: ClientOption[];
  files: ClientFile[];
  /** The file to import, once there is one. */
  export_path: string | null;
}

/** The options that have a value. A client decides the others itself. */
export type ClientOptions = Partial<Record<OptionId, string>>;

export interface ClientPreview {
  /** Names the state of the files. A write that was based on another one is refused. */
  revision: string;
  files: ClientFile[];
}

export interface UndoResult {
  /** Keys that the user has changed, which stay for that reason. */
  kept_keys: string[];
  /** The files that could not be put back, each with what to do. */
  errors: string[];
}

const CLIENTS = "/dashboard/clients";

// The clients' files change without the service, so they are read again on every visit.
export const useClients = () =>
  useSWR(CLIENTS, () => api.request<Client[]>("/clients"), {
    dedupingInterval: 0,
  });

/** The command that starts a client through the gateway in the user's terminal. */
export const useClientCommand = (client: ClientKind) =>
  useSWR(["client-command", client], () => clientCommand(client), {
    revalidateOnFocus: false,
  });

const send = (method: string, body?: object): RequestInit => ({
  method,
  body: body && JSON.stringify(body),
});

/** What a choice would change, without writing it. `opening` tells one look from the next. */
export const useClientPreview = (
  request: {
    client: ClientKind;
    mode: ClientMode;
    options: ClientOptions;
  } | null,
  opening: number,
) =>
  useSWR(
    request && ["client-preview", opening, request],
    ([, , { client, mode, options }]) =>
      api.request<ClientPreview>(
        `/clients/${client}/preview`,
        send("POST", { mode, options }),
      ),
  );

export async function setClientMode(
  client: ClientKind,
  mode: ClientMode,
  options: ClientOptions,
  revision?: string,
) {
  const path = `/clients/${client}`;
  try {
    await api.request(
      revision === undefined ? path : basedOn(path, revision),
      send("PUT", { mode, options }),
    );
  } finally {
    await mutate(CLIENTS);
  }
}

/** Takes back everything that was set up for one client, or for all of them. */
export async function undoClients(client?: ClientKind) {
  try {
    return await api.request<UndoResult>(
      client ? `/clients/${client}` : "/clients",
      send("DELETE"),
    );
  } finally {
    await mutate(CLIENTS);
  }
}
