/** The gateway service on this computer: its state, its profiles and the clients connected to it. */
import useSWR, { mutate } from "swr";
import useSWRSubscription from "swr/subscription";
import { api } from "./api";
import { connectEventStream } from "./event-stream";
import { SWR_KEYS } from "./swr";

export type Health =
  | { status: "running" | "needs_upstream" }
  | { status: "missing_variable"; upstream: string; variable: string }
  | { status: "invalid_config" | "listen_failed"; message: string };

export interface Service {
  version: string;
  /** Names the state of the file. A write that was based on another one is refused. */
  revision: string;
  config_path: string;
  health: Health;
  /** The address in the file. */
  listen: string;
  /** The base URL that accepts requests now. */
  serving: string | null;
  restart_required: boolean;
  active_profile: string | null;
  /** The exact names a client can ask for now. */
  models: string[];
}

export interface Profile {
  name: string;
  /** Provider ids, first choice first. */
  providers: string[];
  /** False when the file says more about it than this page can show. */
  editable: boolean;
}

export type ClientKind = "claude_code" | "codex";

export interface Client {
  client: ClientKind;
  installed: boolean;
  config_path: string;
  connection:
    | { status: "disconnected" | "changed" }
    | { status: "connected"; model: string; small_model: string | null }
    | { status: "unreadable"; message: string };
}

/** Shortens the home directory in a path that is only shown. */
export const shortPath = (path: string) =>
  path
    .replace(/^(?:\/Users|\/home)\/[^/]+(?=\/)/, "~")
    .replace(/^[A-Z]:\\Users\\[^\\]+(?=\\)/i, "~");

const SERVICE = "/dashboard/service";
const PROFILES = "/dashboard/profiles";
const CLIENTS = "/dashboard/clients";

export const useService = () =>
  useSWR(SERVICE, () => api.request<Service>("/service"));
export const useProfiles = () =>
  useSWR(PROFILES, () => api.request<Profile[]>("/profiles"));
// The clients' files change without the service, so this one is read again on every visit.
export const useClients = () =>
  useSWR(CLIENTS, () => api.request<Client[]>("/clients"));

/** The profile in use. Null when every provider is used, in the order of the file. */
export function useActiveProfile(): Profile | null {
  const name = useService().data?.active_profile;
  const { data: profiles } = useProfiles();
  return profiles?.find((profile) => profile.name === name) ?? null;
}

/** Keeps the service and the profiles current while `enabled`. */
export function useServiceEvents(enabled: boolean) {
  useSWRSubscription(
    enabled ? `${SERVICE}/stream` : null,
    (_key: string, { next }) => {
      const refresh = () => {
        void mutate(SERVICE);
        void mutate(PROFILES);
      };
      let active: string | null | undefined;
      const receive = (service: Service) => {
        void mutate(SERVICE, service, false);
        // The active profile decides the order of the providers. The tray can switch it too.
        if (active !== undefined && active !== service.active_profile)
          void mutate(SWR_KEYS.PROVIDERS);
        active = service.active_profile;
      };
      return connectEventStream("/api/dashboard/service/stream", {
        onOpen: () => {},
        onConnected: () => {},
        onBlock: ({ event, data }) => {
          if (event === "service") receive(JSON.parse(data));
          else if (event === "profiles")
            void mutate(PROFILES, JSON.parse(data), false);
        },
        onResync: refresh,
        onError: (error) => next(error),
      });
    },
  );
}

const json = (method: string, body?: object): RequestInit => ({
  method,
  body: body && JSON.stringify(body),
});
const at = (path: string, name: string) =>
  `${path}/${encodeURIComponent(name)}`;
const based = (path: string, revision: string) =>
  `${path}?revision=${encodeURIComponent(revision)}`;

/** Shows the answer at once, and reads the state again when the write is refused. */
async function writeService(path: string, init: RequestInit) {
  try {
    await mutate(SERVICE, api.request<Service>(path, init), false);
  } catch (error) {
    void mutate(SERVICE);
    throw error;
  }
}

export const saveListen = (listen: string, revision: string) =>
  writeService(based("/service", revision), json("PATCH", { listen }));
export const activateProfile = (name: string | null) =>
  writeService("/service/profile", json("PUT", { name }));
export const restartService = () =>
  api.request("/service/restart", json("POST"));

async function writeProfiles(path: string, init: RequestInit) {
  try {
    await api.request(path, init);
  } finally {
    await Promise.all([mutate(PROFILES), mutate(SERVICE)]);
  }
}

/** Adds a profile, or changes and possibly renames `previous`. */
export const saveProfile = (
  previous: string | null,
  profile: Omit<Profile, "editable">,
  revision: string,
) =>
  previous === null
    ? writeProfiles(based("/profiles", revision), json("POST", profile))
    : writeProfiles(
        based(at("/profiles", previous), revision),
        json("PUT", profile),
      );
export const deleteProfile = (name: string, revision: string) =>
  writeProfiles(based(at("/profiles", name), revision), json("DELETE"));

async function writeClient(client: ClientKind, init: RequestInit) {
  try {
    await api.request(at("/clients", client), init);
  } finally {
    await mutate(CLIENTS);
  }
}

export const connectClient = (
  client: ClientKind,
  model: string,
  small_model: string | null,
) => writeClient(client, json("PUT", { model, small_model }));
export const disconnectClient = (client: ClientKind) =>
  writeClient(client, json("DELETE"));
