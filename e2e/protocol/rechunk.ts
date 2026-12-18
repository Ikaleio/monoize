import { isDeepStrictEqual } from "node:util";
import type { Frame, Obj } from "./contract";
import { jsonString } from "./match";
import { array, object } from "./output";

type Path = (string | number)[];

function only(value: Obj, ...allowed: string[]) {
  return Object.keys(value).every((name) => allowed.includes(name));
}

function* chatUnits(
  frame: Frame,
  row: Obj,
  choices: unknown[],
): Generator<Frame> {
  const seen = new Set<unknown>();
  for (const raw of choices) {
    const choice = object(raw);
    if (seen.has(choice.index))
      throw new Error("Repeated choice index within a Chat chunk");
    seen.add(choice.index);
    const delta = object(choice.delta);
    const put = (delta: Obj, finish_reason: unknown = null): Frame => ({
      ...frame,
      data: { ...row, choices: [{ ...choice, delta, finish_reason }] },
    });
    if (
      !choice.logprobs &&
      delta.role === "assistant" &&
      only(delta, "role", "content")
    ) {
      yield put({ role: "assistant", content: "" });
      if (
        delta.content !== undefined &&
        delta.content !== "" &&
        delta.content !== null
      )
        yield put({ content: delta.content });
      if (choice.finish_reason != null) yield put({}, choice.finish_reason);
      continue;
    }
    const tools = array(delta.tool_calls);
    if (
      tools.length > 1 &&
      only(delta, "tool_calls") &&
      !choice.logprobs &&
      choice.finish_reason === null
    ) {
      for (const tool of tools) yield* units(put({ tool_calls: [tool] }));
      continue;
    }
    if (
      tools.length === 1 &&
      only(delta, "tool_calls") &&
      !choice.logprobs &&
      choice.finish_reason === null
    ) {
      const tool = object(tools[0]);
      const custom = object(tool.custom);
      if (
        typeof tool.id === "string" &&
        typeof custom.name === "string" &&
        typeof custom.input === "string" &&
        only(tool, "index", "type", "id", "custom") &&
        only(custom, "name", "input")
      ) {
        yield put({
          tool_calls: [{ ...tool, custom: { name: custom.name, input: "" } }],
        });
        if (custom.input)
          yield put({
            tool_calls: [
              { index: tool.index, custom: { input: custom.input } },
            ],
          });
        continue;
      }
      const fn = object(tool.function);
      if (
        typeof tool.id === "string" &&
        typeof fn.name === "string" &&
        typeof fn.arguments === "string" &&
        only(tool, "index", "type", "id", "function") &&
        only(fn, "name", "arguments")
      ) {
        yield put({
          tool_calls: [{ ...tool, function: { name: fn.name, arguments: "" } }],
        });
        if (fn.arguments)
          yield put({
            tool_calls: [
              { index: tool.index, function: { arguments: fn.arguments } },
            ],
          });
        continue;
      }
    }
    if (
      !choice.logprobs &&
      choice.finish_reason != null &&
      typeof delta.content === "string" &&
      delta.content.length &&
      only(delta, "content")
    ) {
      yield put(delta);
      yield put({}, choice.finish_reason);
      continue;
    }
    yield { ...frame, data: { ...row, choices: [raw] } };
  }
}

/** Separate headers and terminal metadata only where an API can legally combine them with text. */
function* units(frame: Frame): Generator<Frame> {
  const row = object(frame.data);
  if (Array.isArray(row.choices) && row.choices.length && row.usage == null) {
    yield* chatUnits(frame, row, row.choices);
    return;
  }
  if (
    Array.isArray(row.candidates) &&
    row.candidates.length &&
    only(row, "responseId", "modelVersion", "candidates", "usageMetadata")
  ) {
    const { usageMetadata, ...base } = row;
    const seen = new Set<unknown>();
    for (const raw of row.candidates) {
      const candidate = object(raw);
      if (seen.has(candidate.index))
        throw new Error("Repeated candidate index within a Google chunk");
      seen.add(candidate.index);
      const { finishReason, content, ...rest } = candidate;
      if (finishReason && content && only(rest, "index")) {
        yield {
          ...frame,
          data: { ...base, candidates: [{ ...rest, content }] },
        };
        yield {
          ...frame,
          data: { ...base, candidates: [{ ...rest, finishReason }] },
        };
      } else {
        yield { ...frame, data: { ...base, candidates: [raw] } };
      }
    }
    if (usageMetadata !== undefined) {
      const { candidates: _candidates, ...meta } = base;
      yield { ...frame, data: { ...meta, usageMetadata } };
    }
    return;
  }
  yield frame;
}

/** In one translated choice, a call header can arrive alone or with its first argument fragment. */
function* groupToolHeaders(frames: Frame[]) {
  const heads: Frame[] = [];
  const fragments: Frame[] = [];
  const emitted = new Set<number>();
  function* flush() {
    yield* heads;
    yield* fragments;
    heads.length = fragments.length = 0;
    emitted.clear();
  }
  for (const frame of frames) {
    const row = object(frame.data);
    const choice = object(array(row.choices)[0]);
    const delta = object(choice.delta);
    const calls = array(delta.tool_calls);
    const tool = object(calls[0]);
    if (
      calls.length !== 1 ||
      !only(delta, "tool_calls") ||
      choice.finish_reason != null ||
      choice.logprobs != null ||
      typeof tool.index !== "number" ||
      (typeof object(tool.function).arguments !== "string" &&
        typeof object(tool.custom).input !== "string")
    ) {
      yield* flush();
      yield frame;
    } else if (typeof tool.id === "string") {
      if (emitted.has(tool.index))
        throw new Error("A tool header followed arguments for the same index");
      heads.push(frame);
    } else {
      emitted.add(tool.index);
      fragments.push(frame);
    }
  }
  yield* flush();
}

function* separate(input: Frame[]): Generator<Frame> {
  const tracks = new Map<number, Frame[]>();
  function* flush() {
    for (const key of [...tracks.keys()].sort((a, b) => a - b))
      yield* groupToolHeaders(tracks.get(key)!);
    tracks.clear();
  }
  for (const frame of input) {
    for (const unit of units(frame)) {
      const row = object(unit.data);
      const index = object(array(row.choices ?? row.candidates)[0]).index;
      if (typeof index === "number") {
        if (!tracks.has(index)) tracks.set(index, []);
        tracks.get(index)!.push(unit);
      } else {
        yield* flush();
        yield unit;
      }
    }
  }
  yield* flush();
}

function field(data: Obj): Path | undefined {
  if (
    typeof data.delta === "string" &&
    typeof data.type === "string" &&
    data.type.startsWith("response.") &&
    data.type.endsWith(".delta") &&
    !data.type.startsWith("response.audio.") &&
    !array(data.logprobs).length &&
    only(
      data,
      "type",
      "sequence_number",
      "item_id",
      "output_index",
      "content_index",
      "stream_id",
      "delta",
      "logprobs",
      "summary_index",
      "call_id",
      "response_id",
    )
  )
    return ["delta"];
  const delta = object(data.delta);
  if (
    data.type === "content_block_delta" &&
    only(data, "type", "index", "delta")
  ) {
    if (
      delta.type === "input_json_delta" &&
      only(delta, "type", "partial_json")
    )
      return ["delta", "partial_json"];
    if (delta.type === "text_delta" && only(delta, "type", "text"))
      return ["delta", "text"];
    if (delta.type === "thinking_delta" && only(delta, "type", "thinking"))
      return ["delta", "thinking"];
  }
  const choices = array(data.choices);
  if (
    choices.length === 1 &&
    data.usage == null &&
    only(
      data,
      "id",
      "model",
      "created",
      "choices",
      "usage",
      "object",
      "system_fingerprint",
      "service_tier",
    )
  ) {
    const choice = object(choices[0]);
    if (
      choice.logprobs != null ||
      choice.finish_reason != null ||
      !only(choice, "index", "logprobs", "delta", "finish_reason")
    )
      return;
    const d = object(choice.delta);
    for (const kind of [
      "content",
      "reasoning_content",
      "reasoning",
      "refusal",
    ]) {
      if (typeof d[kind] === "string" && only(d, kind))
        return ["choices", 0, "delta", kind];
    }
    const calls = array(d.tool_calls);
    if (
      calls.length === 1 &&
      only(d, "tool_calls") &&
      only(object(calls[0]), "index", "custom") &&
      only(object(object(calls[0]).custom), "input") &&
      typeof object(object(calls[0]).custom).input === "string"
    )
      return ["choices", 0, "delta", "tool_calls", 0, "custom", "input"];
    if (
      calls.length === 1 &&
      only(d, "tool_calls") &&
      only(object(calls[0]), "index", "function") &&
      only(object(object(calls[0]).function), "arguments")
    )
      return ["choices", 0, "delta", "tool_calls", 0, "function", "arguments"];
  }
  const candidates = array(data.candidates);
  const c = object(candidates[0]);
  const content = object(c.content);
  const parts = array(content.parts);
  if (
    candidates.length === 1 &&
    parts.length === 1 &&
    only(data, "responseId", "modelVersion", "candidates") &&
    only(c, "index", "content") &&
    only(content, "role", "parts") &&
    only(object(parts[0]), "text", "thought")
  )
    return ["candidates", 0, "content", "parts", 0, "text"];
}

function replace(input: unknown, path: Path, value: string): unknown {
  if (!path.length) return value;
  const [key, ...tail] = path;
  if (typeof key === "number") {
    const items = [...array(input)];
    items[key] = replace(items[key], tail, value);
    return items;
  }
  const record = object(input);
  return { ...record, [key]: replace(record[key], tail, value) };
}

/**
 * Only translated streams may regroup adjacent text. Keep event kinds, ordering, lane, headers, IDs,
 * argument bytes, annotations and every non-fragment field. Require consecutive sequence numbers first.
 */
export function regroup(input: Frame[]): Frame[] {
  const result: Frame[] = [];
  let slot: { shell: Frame; path: Path; text: string } | undefined;
  let sequence: number | undefined;
  let firstNumber = 0;
  for (const event of separate(input)) {
    if (
      event.data === null ||
      typeof event.data !== "object" ||
      Array.isArray(event.data)
    ) {
      result.push(event);
      slot = undefined;
      continue;
    }
    let data = object(event.data);
    if (typeof data.sequence_number === "number") {
      if (sequence === undefined) firstNumber = data.sequence_number;
      else if (data.sequence_number !== sequence + 1)
        throw new Error("Nonconsecutive response sequence number");
      sequence = data.sequence_number;
      data = { ...data, sequence_number: firstNumber };
    }
    const next = {
      ...event,
      data:
        typeof event.data === "object" && event.data !== null
          ? data
          : event.data,
    };
    const path = field(data);
    const value = path?.reduce<unknown>(
      (obj, key) =>
        typeof key === "number" ? array(obj)[key] : object(obj)[key],
      data,
    );
    if (!path || typeof value !== "string" || value.length === 0) {
      result.push(next);
      slot = undefined;
      continue;
    }
    const shell = { ...event, data: replace(data, path, "") };
    if (
      slot &&
      isDeepStrictEqual(slot.path, path) &&
      isDeepStrictEqual(slot.shell, shell)
    ) {
      slot.text += value;
      result[result.length - 1] = {
        ...next,
        data: replace(data, path, slot.text),
      };
    } else {
      slot = { shell, path, text: value };
      result.push(next);
    }
  }
  return result;
}

/** Turn only authored, complete argument strings into structural matchers. Never inspect received bytes to set expectations. */
export function objectArguments(frames: Frame[]): Frame[] {
  const parsed = (value: unknown) =>
    typeof value === "string" && value ? jsonString(JSON.parse(value)) : value;
  const call = (value: unknown) => {
    const item = object(value);
    return item.type === "function_call"
      ? { ...item, arguments: parsed(item.arguments) }
      : value;
  };
  return frames.map((frame) => {
    const row = object(frame.data);
    const changed = (fields: Obj) => ({
      ...frame,
      data: { ...row, ...fields },
    });
    if (row.type === "response.function_call_arguments.delta")
      return changed({ delta: parsed(row.delta) });
    if (row.type === "response.function_call_arguments.done")
      return changed({ arguments: parsed(row.arguments) });
    if (row.type === "response.output_item.done")
      return changed({ item: call(row.item) });
    if (row.type === "response.completed") {
      const response = object(row.response);
      return changed({
        response: { ...response, output: array(response.output).map(call) },
      });
    }
    if (
      row.type === "content_block_delta" &&
      object(row.delta).type === "input_json_delta"
    ) {
      const delta = object(row.delta);
      return changed({
        delta: { ...delta, partial_json: parsed(delta.partial_json) },
      });
    }
    const choice = object(array(row.choices)[0]);
    const delta = object(choice.delta);
    const tool = object(array(delta.tool_calls)[0]);
    const fn = object(tool.function);
    if (typeof fn.arguments !== "string" || !fn.arguments) return frame;
    return changed({
      choices: [
        {
          ...choice,
          delta: {
            ...delta,
            tool_calls: [
              { ...tool, function: { ...fn, arguments: parsed(fn.arguments) } },
            ],
          },
        },
      ],
    });
  });
}
