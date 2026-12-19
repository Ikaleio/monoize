import type { RequestLog, RequestLogsFilter } from "@/lib/request-log-types";
import {
  RELATIVE_TIME_RANGES,
  parseLogTime,
  formatLogWindow,
} from "./time-range";

export const LOG_SEARCH_DELAY_MS = 0;

export const filterKeys = [
  "q",
  "model",
  "status",
  "username",
  "channel_id",
  "api_key_id",
  "from",
  "to",
  "range",
  "request_id",
  "session_id",
  "trace_id",
  "usage",
] as const;
export type LogTerms = Partial<Record<(typeof filterKeys)[number], string>>;
export const statuses = ["pending", "success", "client_gone", "error"] as const;

const counts = new Map([
  ["in", "input"],
  ["input", "input"],
  ["input_tokens", "input"],
  ["prompt_tokens", "input"],
  ["total", "input"],
  ["out", "output"],
  ["output", "output"],
  ["output_tokens", "output"],
  ["completion_tokens", "output"],
  ["reason", "reason"],
  ["reasoning", "reason"],
  ["reasoning_tokens", "reason"],
  ["read", "read"],
  ["cache_read", "read"],
  ["cached", "read"],
  ["cached_tokens", "read"],
  ["cache_read_input_tokens", "read"],
  ["write", "write"],
  ["cache_write", "write"],
  ["cache_write_tokens", "write"],
  ["cache_creation_tokens", "write"],
  ["cache_creation_input_tokens", "write"],
  ["total_tokens", "tokens"],
  ["tokens", "tokens"],
  ["usage", "any"],
  ["any", "any"],
  ["uncached", "uncached"],
]);
const keys = new Map<string, keyof LogTerms>([
  ["username", "username"],
  ["user", "username"],
  ["model", "model"],
  ["status", "status"],
  ["channel", "channel_id"],
  ["channel_id", "channel_id"],
  ["key", "api_key_id"],
  ["api_key_id", "api_key_id"],
  ["request", "request_id"],
  ["request_id", "request_id"],
  ["requestid", "request_id"],
  ["req", "request_id"],
  ["session", "session_id"],
  ["session_id", "session_id"],
  ["sessionid", "session_id"],
  ["sid", "session_id"],
  ["from", "from"],
  ["to", "to"],
  ["range", "range"],
]);
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const normalize = (id: string) => (uuid.test(id) ? id.toLowerCase() : id);
export function parseLogSearch(
  input: string,
  admin: boolean,
): LogTerms | undefined {
  const result: LogTerms = {};
  const words: string[] = [],
    usage: string[] = [];
  let rest = input.trim();
  const today = new Date();
  while (rest) {
    const start = parseLogTime(rest, today);
    if (start) {
      if (result.from || result.to || result.range) return;
      rest = rest.slice(start.length);
      let end = start;
      const sep = /^\s*(?:\.\.|[-–—~～至])\s*/.exec(rest);
      if (sep) {
        rest = rest.slice(sep[0].length);
        const last = parseLogTime(rest, start.value);
        if (!last) return;
        if (!last.dated && last.value < start.value)
          last.value.setDate(last.value.getDate() + 1);
        end = last;
        rest = rest.slice(last.length);
      }
      if (/^\S/.test(rest) || end.value < start.value) return;
      result.from = start.value.toISOString();
      result.to = new Date(end.value.getTime() + end.unit).toISOString();
      rest = rest.trimStart();
      continue;
    }
    // A field value can be quoted when it was supplied by another filter.
    const word = /^(?:[a-z_]+[:=]"(?:[^"\\]|\\.)*"(?=\s|$)|\S+)/i.exec(
      rest,
    )![0];
    rest = rest.slice(word.length).trimStart();
    const named = /^(?:usage\.)?([a-z_]+)[:=](.*)$/i.exec(word);
    const name = named?.[1].toLowerCase();
    let v = named ? named[2] : word;
    if (name && v.startsWith('"')) {
      try {
        v = JSON.parse(v);
      } catch {
        return;
      }
    }
    if (!v || v.length > (name === "model" ? 4096 : 512) || /[\r\n]/.test(v))
      return;
    const counter = name
      ? counts.get(name)
      : /^[\d,]+$/.test(v)
        ? "any"
        : undefined;
    if (counter) {
      if (usage.length >= 8 || !/^(?:\d+|\d{1,3}(?:,\d{3})+)$/.test(v)) return;
      const n = Number(v.replaceAll(",", ""));
      if (!Number.isSafeInteger(n)) return;
      usage.push(counter + ":" + n);
      continue;
    }
    let key = name ? keys.get(name) : undefined;
    if (!name) {
      if (uuid.test(v)) key = "trace_id";
      else if (/^(?:req_|resp_|chatcmpl-|cmpl-)/.test(v)) key = "request_id";
      else if (/^(?:ses_|session_|pi[_-]|omp[_-])/.test(v)) key = "session_id";
    }
    if (!key) {
      if (
        (name && !/^[a-f]{1,4}:[a-f0-9:]+$/i.test(word)) ||
        /^\d{4}[-/]\d/.test(word) ||
        /^\d{1,2}:\d{0,2}(?::\d{0,2})?$/.test(word) ||
        words.length >= 8 ||
        word.length > 128
      )
        return;
      words.push(word);
      continue;
    }
    if (result[key] || (!admin && (key === "username" || key === "channel_id")))
      return;
    if (key === "api_key_id" && /^sk-/i.test(v)) return;
    if (key === "status" && !statuses.some((s) => s === v)) return;
    if (key === "model" && (!v.replaceAll(",", "") || v.split(",").length > 32))
      return;
    if (key === "session_id") {
      if (!/^[a-zA-Z0-9._:+~=/@-]{1,256}$/.test(v) || /^sk-/i.test(v)) return;
      v = normalize(v);
    }
    if (
      key === "range" &&
      (result.from || result.to || !RELATIVE_TIME_RANGES.some((r) => r === v))
    )
      return;
    if (key === "from" || key === "to") {
      if (result.range) return;
      const parsed = parseLogTime(v, today);
      if (parsed?.length === v.length)
        v = new Date(
          parsed.value.getTime() + (key === "to" ? parsed.unit : 0),
        ).toISOString();
      else if (
        !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{3})?Z$/.test(v) ||
        !Number.isFinite(Date.parse(v))
      )
        return;
      else v = new Date(v).toISOString();
    }
    result[key] = v;
  }
  if (result.from && result.to && result.from >= result.to) return;
  if (words.length) result.q = words.join(" ");
  if (usage.length) result.usage = usage.join(",");
  return result;
}

function quote(value: string) {
  return /[\s"]/.test(value) ? JSON.stringify(value) : value;
}

/** Serialize the applied URL filters so panel edits and shared links are directly editable. */
export function formatLogSearch(f: LogTerms) {
  return [
    f.q,
    f.model && "model:" + quote(f.model.replace(/\s*,\s*/g, ",")),
    f.username && "user:" + quote(f.username),
    f.status && "status:" + f.status,
    f.channel_id && "channel:" + quote(f.channel_id),
    f.api_key_id && "key:" + quote(f.api_key_id),
    f.request_id && "request:" + quote(f.request_id),
    f.session_id && "session:" + f.session_id,
    f.trace_id,
    f.usage
      ?.split(",")
      .map((v) =>
        v
          .replace(/^any:/, "")
          .replace(/^input:/, "in:")
          .replace(/^output:/, "out:"),
      )
      .join(" "),
    f.range
      ? "range:" + f.range
      : (formatLogWindow(
          f.from ? new Date(f.from) : undefined,
          f.to ? new Date(f.to) : undefined,
        ) ??
        [f.from && "from:" + f.from, f.to && "to:" + f.to]
          .filter(Boolean)
          .join(" ")),
  ]
    .filter(Boolean)
    .join(" ");
}

// Match the database's ASCII-only case folding, including in non-English locales.
function asciiLower(text: string) {
  return text.replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/** Apply the same filters to local search previews and incoming SSE rows. */
export function logMatcher(f: RequestLogsFilter) {
  const models = f.model?.split(",").map((part) => asciiLower(part.trim())).filter(Boolean);
  const words = f.search && asciiLower(f.search).split(/\s+/);
  const from = f.time_from ? Date.parse(f.time_from) : undefined;
  const to = f.time_to ? Date.parse(f.time_to) : undefined;
  return (log: RequestLog) => {
    if (models?.length) {
      const model = asciiLower(log.model);
      if (!models.some((part) => model.includes(part))) return false;
    }
    if (f.status && log.status !== f.status) return false;
    if (f.api_key_id && log.api_key?.id !== f.api_key_id) return false;
    if (f.channel_id && log.channel?.id !== f.channel_id) return false;
    if (
      f.username && log.user?.username !== f.username &&
      log.request_kind !== "active_probe_connectivity"
    ) return false;
    if (from != null || to != null) {
      const ms = Date.parse(log.created_at);
      if (!Number.isFinite(ms) || (from != null && ms < from) || (to != null && ms >= to)) return false;
    }
    if (words) {
      const fields = [log.request_id, log.model, log.upstream_model, log.request_ip].map(
        (value) => value && asciiLower(value),
      );
      if (!words.every((term) => fields.some((field) => field?.includes(term)))) return false;
    }
    return matchesIdentifiersAndUsage(log, f);
  };
}

function matchesIdentifiersAndUsage(log: RequestLog, f: RequestLogsFilter) {
  const request = log.request_id,
    sessions = log.session_ids ?? [];
  if (
    f.request_id &&
    request !== f.request_id &&
    !(f.request_id.startsWith("req_") && request === f.request_id.slice(4))
  )
    return false;
  if (f.session_id && !sessions.includes(normalize(f.session_id))) return false;
  if (
    f.trace_id &&
    request !== f.trace_id &&
    request !== normalize(f.trace_id) &&
    !sessions.includes(normalize(f.trace_id))
  )
    return false;
  if (!f.usage) return true;
  const {
    input,
    output,
    cache_read: read,
    cache_creation: write,
    reasoning: reason,
  } = log.tokens ?? {};
  const values: Record<string, number | null | undefined> = {
    input,
    output,
    read,
    write,
    reason,
    tokens: input != null && output != null ? input + output : null,
    uncached:
      input != null ? Math.max(0, input - (read ?? 0) - (write ?? 0)) : null,
  };
  return f.usage.split(",").every((term) => {
    const [field, n] = term.split(":");
    return field === "any"
      ? Object.values(values).includes(Number(n))
      : values[field] === Number(n);
  });
}
