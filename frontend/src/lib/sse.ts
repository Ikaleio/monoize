import { useLayoutEffect, useRef, useState } from "react";
import useSWRSubscription from "swr/subscription";
import type { SWRSubscriptionOptions } from "swr/subscription";
import { connectEventStream, type EventBlock } from "./event-stream";
import type { RequestLog } from "./request-log-types";

export type RequestLogStreamEvent =
  | { type: "log_batch"; logs: RequestLog[]; initial?: boolean }
  | { type: "capture_ready"; request_id: string; user_id: string }
  | { type: "resync" };

const REQUEST_LOG_STREAM_KEY = "/dashboard/request-logs/stream-subscription";

// The server splits the initial pending snapshot across frames and closes it
// with `: ready`. Holding the rows until then lets the page replace its pending
// rows once instead of pruning rows that a later frame still carries.
type ConnectionState = { snapshot: RequestLog[] | null };

/** Publishes what one block of the stream says. */
function readEventBlock(
  { event, data, comments }: EventBlock,
  state: ConnectionState,
  publish: (event: RequestLogStreamEvent) => void,
) {
  if (!event) {
    if (comments.includes("ready") && state.snapshot) {
      publish({ type: "log_batch", logs: state.snapshot, initial: true });
      state.snapshot = null;
    }
    return;
  }

  if (event === "log_batch") {
    if (!data) {
      return;
    }

    let logs: RequestLog[];
    try {
      logs = JSON.parse(data) as RequestLog[];
    } catch {
      return;
    }
    if (state.snapshot) {
      state.snapshot.push(...logs);
    } else {
      publish({ type: "log_batch", logs });
    }
    return;
  }

  if (event === "capture_ready") {
    try {
      const payload: unknown = JSON.parse(data);
      if (
        typeof payload === "object" &&
        payload !== null &&
        "request_id" in payload &&
        typeof payload.request_id === "string" &&
        "user_id" in payload &&
        typeof payload.user_id === "string"
      ) {
        publish({
          type: "capture_ready",
          request_id: payload.request_id,
          user_id: payload.user_id,
        });
      }
    } catch {
      return;
    }
    return;
  }

  if (event === "resync") {
    publish({ type: "resync" });
  }
}

export function useRequestLogSSE(
  enabled: boolean,
  onEvent: (event: RequestLogStreamEvent) => void,
) {
  const [connected, setConnected] = useState(false);
  const onEventRef = useRef(onEvent);
  useLayoutEffect(() => {
    onEventRef.current = onEvent;
  }, [onEvent]);

  const subscribe = (
    _key: string,
    { next }: SWRSubscriptionOptions<RequestLogStreamEvent, Error>,
  ) => {
    // Deliver every frame before React can coalesce subscription state updates.
    const publish = (event: RequestLogStreamEvent) => {
      onEventRef.current(event);
      next(null, event);
    };
    let state: ConnectionState = { snapshot: [] };
    return connectEventStream("/api/dashboard/request-logs/stream", {
      onOpen: () => {
        state = { snapshot: [] };
      },
      onConnected: setConnected,
      onBlock: (block) => readEventBlock(block, state, publish),
      onResync: () => publish({ type: "resync" }),
      onError: (error) => next(error),
    });
  };

  const { error } = useSWRSubscription<RequestLogStreamEvent, Error>(
    enabled ? REQUEST_LOG_STREAM_KEY : null,
    subscribe,
  );

  return { connected, error };
}
