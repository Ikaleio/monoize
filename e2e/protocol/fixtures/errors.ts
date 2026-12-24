import {
  json,
  ws,
  type Headers,
  type Mode,
  type Obj,
  type Reply,
} from "../contract";
import type { Rule } from "../match";

export function openaiError(
  mode: Mode,
  message: string | Rule,
  param: string | null = null,
  code: string | null = "invalid_value",
  status = 400,
  type = "invalid_request_error",
  ...[headers, extra = {}]: [headers?: Headers, extra?: Obj]
): Reply {
  const error = { type, message, param, code, ...extra };
  if (mode === "ws")
    return ws({
      type: "error",
      status,
      error: { ...error, ...(headers ? { headers } : {}) },
    });
  return json({ error }, status, headers);
}

export function claudeError(
  message: string,
  type = "invalid_request_error",
  status = 400,
  headers?: Headers,
  extra: Obj = {},
) {
  return json(
    {
      type: "error",
      error: { type, message, ...extra },
      request_id: "req_01wireFailure",
    },
    status,
    { "request-id": "req_01wireFailure", ...headers },
  );
}

export function googleError(
  message: string,
  status = "INVALID_ARGUMENT",
  code = 400,
  details?: Obj[],
  headers?: Headers,
) {
  return json(
    { error: { code, status, message, ...(details ? { details } : {}) } },
    code,
    headers,
  );
}
