/** One send to an upstream, with the channel that it went to. */
export interface CapturedCall {
  provider_type?: string;
  upstream_model?: string;
  body: unknown;
}

/** What the tests need of a request that the gateway recorded. */
export interface Capture {
  request_id: string;
  protocol: string;
  /** As the client named it. */
  model?: string;
  /** Nothing was left out, and the recording came to its end. */
  is_complete: boolean;
  calls: CapturedCall[];
}

/** The lines of a capture file that matter here, see `src/request_capture.rs`. */
type Line =
  | { k: "start"; request_id: string; protocol: string }
  | {
      k: "blob";
      id: string;
      text?: string;
      omitted?: boolean;
      shared?: boolean;
    }
  | { k: "client_request"; body: { model?: string } }
  | { k: "attempt"; n: number; provider_type: string; upstream_model: string }
  | { k: "call"; n: number; body: unknown }
  | { k: "gap" }
  | { k: "end" };

const MARKER = /~monoize-spool:([0-9a-f]{64})~/g;

/** Puts the large texts back where the bodies refer to them. */
function expand(value: unknown, texts: Map<string, string>): unknown {
  if (typeof value === "string")
    return value.replace(MARKER, (marker, id) => texts.get(id) ?? marker);
  if (Array.isArray(value)) return value.map((item) => expand(item, texts));
  if (typeof value === "object" && value !== null)
    return Object.fromEntries(
      Object.entries(value).map(([name, field]) => [
        name,
        expand(field, texts),
      ]),
    );
  return value;
}

/** `readShared` gets a text that the gateway keeps outside of the file. */
export function readCapture(
  text: string,
  readShared: (id: string) => string,
): Capture {
  const texts = new Map<string, string>();
  const attempts = new Map<number, Extract<Line, { k: "attempt" }>>();
  const calls: Extract<Line, { k: "call" }>[] = [];
  let start: Extract<Line, { k: "start" }> | undefined;
  let model: string | undefined;
  let hasEnd = false;
  let hasHole = false;
  for (const json of text.split("\n").filter(Boolean)) {
    // The gateway under test wrote the file.
    const line = JSON.parse(json) as Line;
    switch (line.k) {
      case "start":
        start = line;
        break;
      case "blob":
        if (line.shared) texts.set(line.id, readShared(line.id));
        else if (line.text !== undefined) texts.set(line.id, line.text);
        hasHole ||= line.omitted === true;
        break;
      case "client_request":
        model = line.body.model;
        break;
      case "attempt":
        attempts.set(line.n, line);
        break;
      case "call":
        calls.push(line);
        break;
      case "gap":
        hasHole = true;
        break;
      case "end":
        hasEnd = true;
        break;
    }
  }
  if (!start) throw new Error("not a capture");
  return {
    request_id: start.request_id,
    protocol: start.protocol,
    model,
    is_complete: hasEnd && !hasHole,
    calls: calls.map((call) => ({
      provider_type: attempts.get(call.n)?.provider_type,
      upstream_model: attempts.get(call.n)?.upstream_model,
      body: expand(call.body, texts),
    })),
  };
}
