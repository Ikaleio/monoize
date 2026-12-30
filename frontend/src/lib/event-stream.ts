import { openStream } from "./transport";

const INITIAL_RECONNECT_DELAY_MS = 1_000;
const MAX_RECONNECT_DELAY_MS = 30_000;
const CONNECT_TIMEOUT_MS = 30_000;
const STALE_STREAM_TIMEOUT_MS = 45_000;

/** One block of a server-sent event stream. `event` is empty in a block of comments. */
export interface EventBlock {
  event: string;
  data: string;
  comments: string[];
}

export interface EventStreamHandlers {
  /** A connection is up. Its blocks do not continue those of an earlier one. */
  onOpen: () => void;
  onConnected: (connected: boolean) => void;
  onBlock: (block: EventBlock) => void;
  /** Events may have been missed. */
  onResync: () => void;
  onError: (error: Error) => void;
}

function parseBlock(text: string): EventBlock {
  const block: EventBlock = { event: "", data: "", comments: [] };
  const data: string[] = [];
  for (const line of text.split("\n")) {
    if (line.startsWith(":")) block.comments.push(line.slice(1).trim());
    else if (line.startsWith("event:"))
      block.event = line.slice("event:".length).trim();
    else if (line.startsWith("data:")) {
      const value = line.slice("data:".length);
      data.push(value.startsWith(" ") ? value.slice(1) : value);
    }
  }
  block.data = data.join("\n");
  return block;
}

type Timer = ReturnType<typeof setTimeout> | undefined;

class EventStream {
  private reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
  private reconnectTimer: Timer;
  private connectTimer: Timer;
  private staleTimer: Timer;
  /** The connection in use. A step that waited must check that it is still this one. */
  private controller: AbortController | null = null;
  private staleAt: number | null = null;
  private readonly path: string;
  private readonly handlers: EventStreamHandlers;

  constructor(path: string, handlers: EventStreamHandlers) {
    this.path = path;
    this.handlers = handlers;
    document.addEventListener("visibilitychange", this.handleVisibilityChange);
    window.addEventListener("online", this.restart);
    window.addEventListener("pagehide", this.disconnect);
    void this.connect();
  }

  close() {
    document.removeEventListener(
      "visibilitychange",
      this.handleVisibilityChange,
    );
    window.removeEventListener("online", this.restart);
    window.removeEventListener("pagehide", this.disconnect);
    this.disconnect();
  }

  // Also when the user leaves the page: browsers keep it for the back button, and its stream would
  // hold a connection. `handleVisibilityChange` connects again when the page returns.
  private disconnect = () => {
    this.handlers.onConnected(false);
    clearTimeout(this.reconnectTimer);
    clearTimeout(this.connectTimer);
    clearTimeout(this.staleTimer);
    const active = this.controller;
    this.controller = null;
    active?.abort();
  };

  private restart = () => {
    this.reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
    this.disconnect();
    this.handlers.onResync();
    void this.connect();
  };

  private handleVisibilityChange = () => {
    if (document.visibilityState !== "visible") {
      clearTimeout(this.staleTimer);
    } else if (this.controller && !this.controller.signal.aborted) {
      // Count heartbeats received while hidden toward the current stream's deadline.
      this.armStaleTimer();
    } else {
      this.restart();
    }
  };

  private scheduleReconnect() {
    this.handlers.onConnected(false);
    const delay = this.reconnectDelayMs;
    this.reconnectDelayMs = Math.min(delay * 2, MAX_RECONNECT_DELAY_MS);
    this.reconnectTimer = setTimeout(() => void this.connect(), delay);
  }

  private armStaleTimer() {
    clearTimeout(this.staleTimer);
    if (this.staleAt === null || document.visibilityState !== "visible") return;
    this.staleTimer = setTimeout(
      this.restart,
      Math.max(0, this.staleAt - Date.now()),
    );
  }

  private noteActivity() {
    this.staleAt = Date.now() + STALE_STREAM_TIMEOUT_MS;
    this.armStaleTimer();
  }

  private async connect() {
    const controller = new AbortController();
    this.controller = controller;
    this.staleAt = null;
    this.connectTimer = setTimeout(
      () => controller.abort(),
      CONNECT_TIMEOUT_MS,
    );
    try {
      const response = await openStream(this.path, controller.signal);
      if (this.controller !== controller) return;
      clearTimeout(this.connectTimer);
      if (!response.ok || !response.body) {
        void response.body?.cancel();
        throw new Error(`SSE stream failed with status ${response.status}`);
      }
      this.handlers.onConnected(true);
      this.noteActivity();
      this.handlers.onOpen();
      await readEventBlocks(
        response.body.getReader(),
        this.handlers.onBlock,
        () => {
          if (this.controller !== controller) return false;
          this.reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
          this.noteActivity();
          return true;
        },
      );
    } catch (error) {
      const aborted =
        error instanceof DOMException && error.name === "AbortError";
      if (this.controller === controller && !aborted) {
        this.handlers.onError(
          error instanceof Error ? error : new Error("SSE stream failed"),
        );
      }
    } finally {
      if (this.controller === controller) {
        this.controller = null;
        clearTimeout(this.connectTimer);
        clearTimeout(this.staleTimer);
        this.scheduleReconnect();
      }
    }
  }
}

/** Read one connection without reconnecting. A terminal event can stop the reader. */
export async function readEventBlocks(
  reader: ReadableStreamDefaultReader<Uint8Array>,
  onBlock: (block: EventBlock) => void | false,
  onChunk?: () => boolean,
) {
  const decoder = new TextDecoder();
  let buffer = "";
  let trailingCR = false;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (!done && onChunk && !onChunk()) return;
      let chunk = decoder.decode(value, { stream: !done });
      if (trailingCR) {
        trailingCR = false;
        if (chunk.startsWith("\n")) chunk = chunk.slice(1);
      }
      if (chunk.endsWith("\r")) {
        trailingCR = true;
        chunk = chunk.slice(0, -1) + "\n";
      }
      buffer += chunk.replaceAll("\r\n", "\n").replaceAll("\r", "\n");
      for (
        let end = buffer.indexOf("\n\n");
        end !== -1;
        end = buffer.indexOf("\n\n")
      ) {
        const text = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        if (text.trim() && onBlock(parseBlock(text)) === false) return;
      }
      if (done) return;
    }
  } finally {
    void reader.cancel().catch(() => {});
  }
}

/**
 * Reads server-sent events from `path` until the returned function is called. It connects again
 * after an error, after silence, and when the page returns to view.
 */
export function connectEventStream(
  path: string,
  handlers: EventStreamHandlers,
): () => void {
  const stream = new EventStream(path, handlers);
  return () => stream.close();
}
