import type {
  Frame,
  Gate,
  Obj,
  OutputKind,
  Pair,
  Reply,
  Signal,
  Step,
} from "./contract";
import { check, inspect, observe, offer, prefix, send } from "./contract";

export function object(value: unknown): Obj {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Obj)
    : {};
}

/** Google Live uses stream_id for media tracks inside one session. Responses uses it for request multiplexing. */
export function laneOf(value: unknown): string {
  const row = object(value);
  return row.event_type === undefined && typeof row.stream_id === "string"
    ? row.stream_id
    : "";
}

export function array(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function media(value: unknown): string | undefined {
  if (typeof value !== "string") return;
  const encoded = value.replace(/^data:[^,]+;base64,/, "");
  if (
    !/^[A-Za-z0-9+/]+={0,2}$/.test(encoded) ||
    !Buffer.from(encoded, "base64").length
  )
    return;
  return encoded;
}

const deltas: Record<string, OutputKind> = {
  "response.output_text.delta": "text",
  "response.refusal.delta": "refusal",
  "response.function_call_arguments.delta": "arguments",
  "response.custom_tool_call_input.delta": "arguments",
  "response.mcp_call_arguments.delta": "arguments",
  "response.reasoning_text.delta": "reasoning",
  "response.reasoning_summary_text.delta": "reasoning",
  "response.audio.delta": "audio",
  "response.audio.transcript.delta": "text",
  "response.code_interpreter_call_code.delta": "code",
  "response.shell_call_command.delta": "code",
};

interface Fragment extends Signal {
  position: string;
}

function liveBinary(frame: Frame): Obj {
  if (typeof frame.data !== "string") return {};
  try {
    const packet = object(
      JSON.parse(
        new TextDecoder("utf8", { fatal: true }).decode(
          Buffer.from(frame.data, "base64"),
        ),
      ),
    );
    return { serverContent: object(packet.serverContent) };
  } catch {
    return {};
  }
}

type AddFragment = (
  kind: OutputKind,
  value: unknown,
  index?: unknown,
  part?: unknown,
  callId?: unknown,
  jsonPath?: unknown,
) => void;

function chatFragments(row: Obj, add: AddFragment) {
  for (const choice of array(row.choices).map(object)) {
    const d = object(choice.delta);
    add("text", d.content, choice.index);
    add("reasoning", d.reasoning_content, choice.index, "reasoning_content");
    add("reasoning", d.reasoning, choice.index);
    add("refusal", d.refusal, choice.index);
    add("audio", object(d.audio).data, choice.index);
    add("text", object(d.audio).transcript, choice.index, "audio");
    add("arguments", object(d.function_call).arguments, choice.index);
    for (const t of array(d.tool_calls).map(object)) {
      add("arguments", object(t.function).arguments, t.index, choice.index);
      add("arguments", object(t.custom).input, t.index, choice.index);
    }
    for (const item of array(d.content).map(object)) {
      if (item.type === "text") add("text", item.text, choice.index);
      if (item.type === "thinking")
        for (const thought of array(item.thinking).map(object))
          add("reasoning", thought.text, choice.index);
    }
    for (const img of array(d.images).map(object))
      add("media", object(img.image_url).url, choice.index);
    for (const detail of array(d.reasoning_details).map(object)) {
      if (detail.type === "reasoning.text")
        add("reasoning", detail.text, choice.index);
      if (detail.type === "reasoning.summary")
        add("reasoning", detail.summary, choice.index);
    }
  }
}

function googleFragments(row: Obj, add: AddFragment) {
  function parts(content: unknown, index?: unknown) {
    for (const [position, p] of array(object(content).parts)
      .map(object)
      .entries()) {
      add(
        p.thought === true || p.rawThought === true ? "reasoning" : "text",
        p.text,
        index,
        position,
      );
      const call = object(p.functionCall);
      if (Object.keys(object(call.args)).length)
        add("arguments", JSON.stringify(call.args), index, position, call.id);
      for (const arg of array(call.partialArgs).map(object))
        add(
          "arguments",
          arg.stringValue,
          index,
          position,
          call.id,
          arg.jsonPath,
        );
      const blob = object(p.inlineData);
      if (p.thought !== true && typeof blob.mimeType === "string")
        add(
          blob.mimeType.startsWith("audio/") ? "audio" : "media",
          blob.data,
          index,
        );
      if (p.thought !== true) add("result", object(p.fileData).fileUri, index);
      add("code", object(p.executableCode).code, index, position);
      add("result", object(p.codeExecutionResult).output, index, position);
    }
  }
  const google = row.response && !row.type ? object(row.response) : row;
  if (!google.isKeepAlivePing) {
    for (const c of array(google.candidates).map(object))
      parts(c.content, c.index ?? 0);
    const server = object(google.serverContent);
    parts(server.modelTurn);
    // Only the dedicated live transcription profile sets a transcript witness.
    add(
      "transcript",
      object(server.interimInputTranscription).text,
      undefined,
      "interim",
    );
    add(
      "transcript",
      object(server.inputTranscription).text,
      undefined,
      "final",
    );
    for (const call of array(object(google.toolCall).functionCalls).map(
      object,
    )) {
      if (Object.keys(object(call.args)).length)
        add("arguments", JSON.stringify(call.args), undefined, call.id);
    }
  }
}

/** Inspect output-bearing positions only. Never search the serialized event for the marker. */
function fragments(frame: Frame): Fragment[] {
  if (frame.comment !== undefined || frame.data === "[DONE]") return [];
  const row = frame.binary ? liveBinary(frame) : object(frame.data);
  const batch = array(row.events);
  if (
    batch.length &&
    batch.every((entry) => typeof object(entry).event_type === "string")
  )
    return batch.flatMap((entry) => fragments({ data: entry }));
  const result: Fragment[] = [];
  const add: AddFragment = (kind, value, index, part, callId, jsonPath) => {
    if (typeof value !== "string" || !value.length) return;
    if (kind === "media" || kind === "audio") {
      value = media(value);
      if (typeof value !== "string") return;
    }
    const agent = object(row.agent).agent_name;
    const position = JSON.stringify([
      row.stream_id,
      row.response_id,
      row.item_id,
      row.call_id,
      row.content_index,
      row.summary_index,
      row.command_index,
      row.agent_id,
      agent,
      index,
      part,
      callId,
      jsonPath,
    ]);
    result.push({
      kind,
      value,
      position,
      ...(typeof callId === "string" ? { callId } : {}),
      ...(typeof jsonPath === "string" ? { jsonPath } : {}),
      ...(row.event_type === "output.audio.append"
        ? { audioStream: String(row.stream_id ?? "") }
        : {}),
      ...(typeof index === "number" ? { index } : {}),
      ...(typeof row.command_index === "number"
        ? { commandIndex: row.command_index }
        : {}),
      ...(typeof agent === "string" ? { agent } : {}),
      ...(typeof row.item_id === "string" ? { item: row.item_id } : {}),
    });
  };
  if (frame.event === "output") add("text", frame.data);
  const type = row.type;
  if (typeof type === "string" && Object.hasOwn(deltas, type))
    add(deltas[type], row.delta, row.output_index);
  if (type === "response.shell_call_output_content.delta") {
    add("result", object(row.delta).stdout, row.output_index, "stdout");
    add("result", object(row.delta).stderr, row.output_index, "stderr");
  }
  if (type === "response.image_generation_call.partial_image")
    add("media", row.partial_image_b64, row.output_index);
  if (
    type === "image_generation.partial_image" ||
    type === "image_edit.partial_image"
  )
    add("media", row.b64_json, row.partial_image_index);
  if (type === "image_generation.text_chunk" && row.phase === "content")
    add("code", row.text);

  const delta = object(row.delta);
  if (type === "content_block_delta") {
    if (delta.type === "text_delta") add("text", delta.text, row.index);
    if (delta.type === "thinking_delta")
      add("reasoning", delta.thinking, row.index);
    if (delta.type === "input_json_delta")
      add("arguments", delta.partial_json, row.index);
  }
  if (row.event_type === "output.audio.append") add("audio", row.data);
  if (row.event_type === "step.delta") {
    if (delta.type === "text") add("text", delta.text, row.index);
    if (
      delta.type === "thought_summary" &&
      object(delta.content).type === "text"
    )
      add("reasoning", object(delta.content).text, row.index);
    if (delta.type === "code_execution_call")
      add("code", object(delta.arguments).code, row.index);
    if (delta.type === "code_execution_result")
      add("result", delta.result, row.index);
    if (delta.type === "image" || delta.type === "audio")
      add(delta.type === "image" ? "media" : "audio", delta.data, row.index);
    if (delta.type === "arguments_delta")
      add("arguments", delta.arguments, row.index);
  }
  chatFragments(row, add);
  googleFragments(row, add);
  return result;
}

function meaningful(mark: Signal): boolean {
  if (!mark.value.trim()) return false;
  if (mark.kind === "arguments")
    return !!mark.value.replace(/[\s{}\[\]",:]/g, "");
  return true;
}

export function outputs(frame: Frame): Signal[] {
  return fragments(frame).filter(meaningful);
}

/** Preserve whitespace and punctuation between fragments, even when neither can unlock the gate alone. */
export class Probe {
  private readonly suffix = new Map<string, string>();
  constructor(private readonly mark: Signal) {}

  read(frame: Frame) {
    if (!meaningful(this.mark)) return false;
    const { kind, index, value } = this.mark;
    for (const output of fragments(frame)) {
      if (
        output.kind !== kind ||
        (index !== undefined && output.index !== index)
      )
        continue;
      if (
        this.mark.commandIndex !== undefined &&
        output.commandIndex !== this.mark.commandIndex
      )
        continue;
      if (this.mark.agent !== undefined && output.agent !== this.mark.agent)
        continue;
      if (
        this.mark.audioStream !== undefined &&
        output.audioStream !== this.mark.audioStream
      )
        continue;
      if (this.mark.callId !== undefined && output.callId !== this.mark.callId)
        continue;
      if (
        this.mark.jsonPath !== undefined &&
        output.jsonPath !== this.mark.jsonPath
      )
        continue;
      if (this.mark.item !== undefined && output.item !== this.mark.item)
        continue;
      if (kind === "media" || kind === "audio") {
        if (output.value === value) return true;
      } else {
        const current = (this.suffix.get(output.position) ?? "") + output.value;
        if (current.includes(value)) return true;
        this.suffix.set(
          output.position,
          current.slice(Math.max(0, current.length - value.length + 1)),
        );
      }
    }
    return false;
  }
}

export function containsSignal(
  frames: readonly Frame[],
  mark: Signal,
): boolean {
  const probe = new Probe(mark);
  return frames.some((frame) => probe.read(frame));
}

/** A terminal Images raster can be withheld. It cannot open a gate on its own stream. */
export function remaining(frames: readonly Frame[], mark: Signal): boolean {
  const probe = new Probe(mark);
  for (const frame of frames) {
    if (probe.read(frame)) return true;
    const row = object(frame.data);
    if (mark.kind === "media" && meaningful(mark)) {
      if (
        (row.type === "image_generation.completed" ||
          row.type === "image_edit.completed") &&
        media(row.b64_json) === mark.value
      )
        return true;
      const item = object(row.item);
      if (
        row.type === "response.output_item.done" &&
        item.type === "image_generation_call" &&
        (mark.index === undefined || mark.index === row.output_index) &&
        media(item.result) === mark.value
      )
        return true;
    }
    if (endsOutput(frame, mark)) break;
  }
  return false;
}

const terminal = new Set([
  "response.completed",
  "response.failed",
  "response.incomplete",
  "message_stop",
  "image_generation.completed",
  "image_edit.completed",
  "interaction.completed",
  "error",
]);

export function isTerminal(frame: Frame): boolean {
  const o = frame.binary ? liveBinary(frame) : object(frame.data);
  if (
    array(o.events).some(
      (entry) =>
        typeof object(entry).event_type === "string" &&
        isTerminal({ data: entry }),
    )
  )
    return true;
  const google = object(o.response ?? o);
  const candidates = array(google.candidates).map(object);
  const choices = array(o.choices).map(object);
  return (
    frame.data === "[DONE]" ||
    frame.event === "done" ||
    (choices.length > 0 && choices.every((c) => !!c.finish_reason)) ||
    (candidates.length > 0 &&
      candidates.every(
        (c) =>
          !!c.finishReason && c.finishReason !== "FINISH_REASON_UNSPECIFIED",
      )) ||
    terminal.has(String(o.type ?? o.event_type)) ||
    object(google.serverContent).turnComplete === true ||
    object(google.serverContent).generationComplete === true
  );
}

/** A different candidate may finish while the observed candidate is still generating. */
export function endsOutput(frame: Frame, mark: Signal): boolean {
  if (mark.index === undefined || mark.kind === "arguments")
    return isTerminal(frame);
  const row = object(frame.data);
  const candidates = array(object(row.response ?? row).candidates);
  if (candidates.length)
    return candidates
      .map(object)
      .some(
        (c) =>
          (c.index ?? 0) === mark.index &&
          !!c.finishReason &&
          c.finishReason !== "FINISH_REASON_UNSPECIFIED",
      );
  if (array(row.choices).length)
    return array(row.choices)
      .map(object)
      .some((c) => c.index === mark.index && !!c.finish_reason);
  return isTerminal(frame);
}

/** Split only the upstream fixture. The downstream answer remains an independent full transcript. */
export function split(reply: Reply, gate: Gate): [Reply, Reply] {
  if (!reply.feed)
    throw new Error("A live exchange needs a streaming provider");
  const { frames } = reply.feed;
  const probe = new Probe(gate.first);
  const cut = frames.findIndex((frame) => probe.read(frame)) + 1;
  const head = frames.slice(0, cut);
  const tail = frames.slice(cut);
  if (
    !cut ||
    head.some((frame) => endsOutput(frame, gate.first)) ||
    containsSignal(head, gate.later) ||
    !remaining(tail, gate.later)
  )
    throw new Error(
      `Invalid output gate. Need distinct non-terminal content on both sides of the hold: ${JSON.stringify(gate).slice(0, 250)}`,
    );
  return [
    { ...reply, feed: { ...reply.feed, frames: head, disconnect: false } },
    { ...reply, feed: { ...reply.feed, frames: tail } },
  ];
}

/** Compile one independent four-leg example into a deterministic client/provider dialogue. */
export function exchange(key: string, pair: Pair): Step[] {
  const { client, upstream, offered, expected, observation } = pair;
  const steps = [send(key, client), inspect(key, upstream)];
  if (observation && "first" in observation) {
    if (!expected.feed)
      throw new Error(`${key} cannot witness output on a buffered client`);
    const [head, tail] = split(offered, observation);
    steps.push(offer(key, head, "head"), observe(key, observation));
    if (observation.prefix) steps.push(prefix(key, observation.prefix));
    steps.push(offer(key, tail, "tail"));
  } else {
    if ((expected.feed || offered.feed) && !observation)
      throw new Error(
        `${key} has a stream without an output gate or an explicit exception`,
      );
    steps.push(offer(key, offered));
  }
  steps.push(
    check(
      key,
      expected,
      observation && "control" in observation ? observation.control : undefined,
    ),
  );
  return steps;
}
