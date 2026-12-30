/** The bridge to the native window around the page. It carries streams and what a page cannot do. */
import { useSyncExternalStore } from "react";
import type { SupportedLanguage } from "@/i18n";
import type { AppKind, ClientKind } from "./clients";
import type { ThemePreference } from "./theme";

export type Preferences = {
  language: SupportedLanguage | "system";
  theme: ThemePreference;
  /** Open the window's app when the user logs in to the computer. */
  login: boolean;
};

/** `missing`: no service answers. `connecting`: one is starting or being reconnected. */
export type ServiceStatus = "missing" | "connecting" | "online";

export type ShellErrorCode =
  "offline" | "missing_command" | "app_running" | "other";

export class ShellError extends Error {
  readonly code: ShellErrorCode;
  constructor(code: ShellErrorCode, message: string) {
    super(message);
    this.code = code;
  }
}

type Failure = { code: ShellErrorCode; message: string };

export type DesktopUpdateState =
  | { status: "idle" | "current" | "installing" | "restarting" }
  | { status: "checking"; automatic: boolean }
  | { status: "available"; version: string; download: string | null }
  | { status: "downloading"; percent: number }
  | {
      status: "failed";
      reason:
        | "network"
        | "verification"
        | "unavailable"
        | "config"
        | "io"
        | "permission"
        | "install"
        | "restart";
    };

type Message =
  | { id: number; value: unknown }
  | { id: number; error: Failure }
  | { id: number; type: "head"; status: number }
  | { id: number; type: "chunk"; text: string }
  | { id: number; type: "end" }
  | { type: "service"; status: ServiceStatus }
  | { type: "update"; state: DesktopUpdateState }
  | { event: "settings" }
  | { event: "error"; data: Failure };

declare global {
  interface Window {
    monoize: { preferences: Preferences; locale: string };
    ipc: { postMessage(message: string): void };
  }
}

type State = {
  service: ServiceStatus;
  desktopUpdate: DesktopUpdateState;
  installing: boolean;
  installError: ShellError | null;
  preferences: Preferences;
};

type Handlers = {
  /** The user asked for the settings from a native menu. */
  onSettings: () => void;
  /** Something failed that the page did not ask for, such as a choice in the tray menu. */
  onFailure: (error: ShellError) => void;
};

let state: State | undefined;
const listeners = new Set<() => void>();
const waiting = new Map<number, (message: Message) => void>();
let lastId = 0;

const current = () =>
  (state ??= {
    service: "connecting",
    desktopUpdate: { status: "idle" },
    installing: false,
    installError: null,
    preferences: window.monoize.preferences,
  });

function update(patch: Partial<State>) {
  state = { ...current(), ...patch };
  for (const listener of listeners) listener();
}

const post = (message: object) =>
  window.ipc.postMessage(JSON.stringify(message));

function receive(message: Message, handlers: Handlers) {
  if ("id" in message) waiting.get(message.id)?.(message);
  else if ("type" in message && message.type === "update")
    update({ desktopUpdate: message.state });
  else if ("type" in message)
    update({
      service: message.status,
      ...(message.status === "online" && { installError: null }),
    });
  else if (message.event === "settings") handlers.onSettings();
  else
    handlers.onFailure(new ShellError(message.data.code, message.data.message));
}

/** The window answers with null when an action has no result. */
function call<T = null>(method: string, params?: object): Promise<T> {
  const id = ++lastId;
  return new Promise((resolve, reject) => {
    waiting.set(id, (message) => {
      waiting.delete(id);
      if ("error" in message)
        reject(new ShellError(message.error.code, message.error.message));
      else if ("value" in message) resolve(message.value as T);
    });
    post({ id, shell: { method, params } });
  });
}

/** Starts listening, and tells the window that it can send. Returns how to stop. */
export function startShell(handlers: Handlers) {
  const listener = (event: Event) =>
    receive((event as CustomEvent<Message>).detail, handlers);
  window.addEventListener("monoize", listener);
  call("ready").catch(handlers.onFailure);
  return () => window.removeEventListener("monoize", listener);
}

export const useShell = () =>
  useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, current);

export const preferredTheme = () => current().preferences.theme;

/** Ask the native shell to refresh the offer or install exactly the version shown. */
export const requestDesktopUpdate = (version?: string) =>
  post({
    desktop_update: version
      ? { action: "install", version }
      : { action: "check" },
  });

/** The language to show now. `system` is that of the computer, which the page cannot see itself. */
export function preferredLanguage(
  { language } = current().preferences,
): SupportedLanguage {
  if (language !== "system") return language;
  const tag = window.monoize.locale.toLowerCase();
  if (tag.startsWith("zh")) return /hant|tw|hk|mo/.test(tag) ? "zh-TW" : "zh";
  return tag.startsWith("ja") ? "ja" : "en";
}

/** Installs the service if there is none, and starts it. `useShell` tells how it goes. */
export async function installService() {
  update({ installing: true, installError: null });
  try {
    await call("install");
  } catch (error) {
    update({ installError: error as ShellError });
  } finally {
    update({ installing: false });
  }
}

/** Opens the service's own file, or one that belongs to a client, in the user's editor. */
export const openConfigFile = (file?: { client: ClientKind; path: string }) =>
  call("open_config", file);

/** Asks for a folder and starts the client there in a terminal. Also ends when the user cancels. */
export const launchClient = (client: ClientKind) =>
  call("launch_client", { client });

/** Starts a client's graphical app once with the gateway. It must not be running. */
export const launchApp = (client: ClientKind, app: AppKind) =>
  call("launch_app", { client, app });

export const clientCommand = (client: ClientKind) =>
  call<string>("client_command", { client });

export async function savePreferences(preferences: Preferences) {
  await call("save_preferences", preferences);
  update({ preferences });
}

/** Opens a stream through the window: one `pull` allows it to send one chunk. */
export function openShellStream(
  path: string,
  signal: AbortSignal,
): Promise<Response> {
  const id = ++lastId;
  const encoder = new TextEncoder();
  const close = () => {
    waiting.delete(id);
    post({ type: "close", id });
  };
  return new Promise((resolve, reject) => {
    let body: ReadableStreamDefaultController<Uint8Array>;
    let pulled = () => {};
    signal.addEventListener("abort", () => {
      if (!waiting.has(id)) return;
      close();
      // Rejecting an answer that already arrived does nothing, and so does the reverse.
      reject(signal.reason);
      body?.error(signal.reason);
    });
    waiting.set(id, (message) => {
      if (!("type" in message)) return;
      if (message.type === "head") {
        const stream = new ReadableStream<Uint8Array>(
          {
            start: (controller) => {
              body = controller;
            },
            pull: () => {
              post({ type: "pull", id });
              return new Promise((done) => {
                pulled = done;
              });
            },
            cancel: () => {
              if (waiting.has(id)) close();
            },
          },
          { highWaterMark: 0 },
        );
        resolve(new Response(stream, { status: message.status }));
      } else if (message.type === "chunk") {
        body.enqueue(encoder.encode(message.text));
        pulled();
      } else if (message.type === "end") {
        waiting.delete(id);
        body.close();
        pulled();
      }
    });
    post({ type: "open", id, path });
  });
}
