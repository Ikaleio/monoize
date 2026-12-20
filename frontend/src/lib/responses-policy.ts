/** How a Responses Channel handles a client `stream_id` on a downstream WebSocket. */
export type ResponsesNamedStreams = "anonymize" | "preserve" | "reject";

/** How an API key routes downstream Responses WebSocket turns. */
export type ResponsesWsMode = "auto" | "force_named";

/** Upstream settings for a Responses Channel or an explicit Responses model override. */
export interface ResponsesOptions {
  dialect?: "standard" | "codex";
  transport?: "follow" | "prefer_ws" | "http";
  multiplex?: boolean | null;
  continuation?: boolean | null;
  fork?: boolean | null;
  auto_prefix?: boolean;
  min_warm_connections?: number;
  named_streams?: ResponsesNamedStreams;
  max_named_streams?: number;
  max_active_streams?: number;
  store_continuation?: boolean;
  store_ttl_seconds?: number | null;
  count_tokens_via?: "messages" | "gemini" | null;
}
