import { clipOf, type Json } from "@/lib/request-capture-types";

/** Where a value sits in its parent. An array item can have a different index on each side. */
export type DiffName =
  string | { left: number | null; right: number | null } | null;

/**
 * Why one side has the earlier conversation and the other does not: the upstream `held` it from
 * its last response, or it was `restored` for a client that named its last response.
 */
export type History = "held" | "restored";

export type DiffNode = { name: DiffName } & (
  | { kind: "same" | "added" | "removed" | History; value: Json }
  | { kind: "changed"; left: Json; right: Json }
  | { kind: "nested"; array: boolean; children: DiffNode[] }
);

export interface DiffCounts {
  changed: number;
  added: number;
  removed: number;
}

/** Bounds the quadratic steps. Longer runs of differing items are aligned with a cheaper pass. */
const MAX_ALIGN_CELLS = 4_000_000;
const MAX_PAIR_CELLS = 10_000;
/** Two array items are shown as one changed item when more than this share of them agrees. */
const MIN_SIMILARITY = 0.5;
const SIMILARITY_DEPTH = 4;
const SIMILARITY_ITEMS = 16;

type JsonObject = { [key: string]: Json };
type Pair = [left: number, right: number];

function asRecord(value: Json): JsonObject | null {
  return value !== null &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    !clipOf(value)
    ? (value as JsonObject)
    : null;
}

/** A user message never turns into a tool result, however alike the rest is. */
function differInKind(left: Json, right: Json): boolean {
  const leftObject = asRecord(left);
  const rightObject = asRecord(right);
  if (!leftObject || !rightObject) return false;
  return ["role", "type"].some(
    (key) =>
      key in leftObject &&
      key in rightObject &&
      leftObject[key] !== rightObject[key],
  );
}

/** A text, or what is known of a clipped one. */
function startOf(value: Json): string | null {
  if (typeof value === "string") return value;
  const clip = clipOf(value);
  return clip && !clip.omitted ? clip.head : null;
}

/** Gives equal values equal numbers, whatever the order of their keys. */
class Fingerprints {
  private readonly ids = new Map<string, number>();
  private readonly known = new WeakMap<object, number>();

  of(value: Json): number {
    if (value === null || typeof value !== "object") {
      return this.intern(
        typeof value === "string" ? `s${value}` : `v${String(value)}`,
      );
    }
    const known = this.known.get(value);
    if (known !== undefined) return known;
    const id = this.intern(this.describe(value));
    this.known.set(value, id);
    return id;
  }

  private describe(value: Json[] | JsonObject): string {
    const clip = clipOf(value);
    if (clip) return `c${clip.ref}`;
    if (Array.isArray(value))
      return `a${value.map((item) => this.of(item)).join()}`;
    const keys = Object.keys(value).sort();
    return `o${keys.map((key) => `${JSON.stringify(key)}${this.of(value[key])}`).join()}`;
  }

  private intern(text: string): number {
    let id = this.ids.get(text);
    if (id === undefined) {
      id = this.ids.size;
      this.ids.set(text, id);
    }
    return id;
  }
}

/** The parts that two texts share at their start and at their end. */
export function commonEnds(
  left: string,
  right: string,
): { start: number; end: number } {
  const max = Math.min(left.length, right.length);
  let start = 0;
  while (start < max && left[start] === right[start]) start += 1;
  let end = 0;
  while (
    end < max - start &&
    left[left.length - 1 - end] === right[right.length - 1 - end]
  ) {
    end += 1;
  }
  return { start, end };
}

/**
 * Pairs from the longest common subsequence of `left` and `right`. `score` rates a pair, and 0
 * forbids it.
 */
function bestPairs(
  rows: number,
  columns: number,
  score: (row: number, column: number) => number,
): Pair[] {
  const width = columns + 1;
  const best = new Float32Array((rows + 1) * width);
  for (let row = rows - 1; row >= 0; row -= 1) {
    for (let column = columns - 1; column >= 0; column -= 1) {
      const at = row * width + column;
      const value = score(row, column);
      const paired = value > 0 ? value + best[at + width + 1] : 0;
      best[at] = Math.max(paired, best[at + width], best[at + 1]);
    }
  }
  const pairs: Pair[] = [];
  let row = 0;
  let column = 0;
  while (row < rows && column < columns) {
    const at = row * width + column;
    if (best[at] === best[at + width]) row += 1;
    else if (best[at] === best[at + 1]) column += 1;
    else pairs.push([row++, column++]);
  }
  return pairs;
}

/** Equal items in order: each one takes the next free equal item of the other side. */
function nextEqualPairs(left: number[], right: number[]): Pair[] {
  const positions = new Map<number, number[]>();
  right.forEach((id, index) => {
    const list = positions.get(id);
    if (list) list.push(index);
    else positions.set(id, [index]);
  });
  const pairs: Pair[] = [];
  let from = 0;
  left.forEach((id, index) => {
    const next = positions.get(id)?.find((position) => position >= from);
    if (next === undefined) return;
    pairs.push([index, next]);
    from = next + 1;
  });
  return pairs;
}

function equalPairs(left: number[], right: number[]): Pair[] {
  const max = Math.min(left.length, right.length);
  let start = 0;
  while (start < max && left[start] === right[start]) start += 1;
  let end = 0;
  while (
    end < max - start &&
    left[left.length - 1 - end] === right[right.length - 1 - end]
  ) {
    end += 1;
  }
  const innerLeft = left.slice(start, left.length - end);
  const innerRight = right.slice(start, right.length - end);
  const inner =
    innerLeft.length * innerRight.length <= MAX_ALIGN_CELLS
      ? bestPairs(innerLeft.length, innerRight.length, (row, column) =>
          innerLeft[row] === innerRight[column] ? 1 : 0,
        )
      : nextEqualPairs(innerLeft, innerRight);
  return [
    ...Array.from({ length: start }, (_, index): Pair => [index, index]),
    ...inner.map(([row, column]): Pair => [row + start, column + start]),
    ...Array.from({ length: end }, (_, index): Pair => [
      left.length - end + index,
      right.length - end + index,
    ]),
  ];
}

class Differ {
  private readonly prints = new Fingerprints();

  diff(name: DiffName, left: Json, right: Json): DiffNode {
    if (this.prints.of(left) === this.prints.of(right))
      return { name, kind: "same", value: right };
    if (Array.isArray(left) && Array.isArray(right)) {
      return {
        name,
        kind: "nested",
        array: true,
        children: this.items(left, right),
      };
    }
    const leftObject = asRecord(left);
    const rightObject = asRecord(right);
    if (!leftObject || !rightObject)
      return { name, kind: "changed", left, right };
    return {
      name,
      kind: "nested",
      array: false,
      children: this.fields(leftObject, rightObject),
    };
  }

  private fields(left: JsonObject, right: JsonObject): DiffNode[] {
    const nodes = Object.keys(left).map((name) =>
      Object.hasOwn(right, name)
        ? this.diff(name, left[name], right[name])
        : ({ name, kind: "removed", value: left[name] } as const),
    );
    for (const name of Object.keys(right)) {
      if (!Object.hasOwn(left, name))
        nodes.push({ name, kind: "added", value: right[name] });
    }
    return nodes;
  }

  private items(left: Json[], right: Json[]): DiffNode[] {
    const equal = equalPairs(
      left.map((item) => this.prints.of(item)),
      right.map((item) => this.prints.of(item)),
    );
    const nodes: DiffNode[] = [];
    let row = 0;
    let column = 0;
    const between = (rowEnd: number, columnEnd: number) => {
      const similar = this.similarPairs(
        left.slice(row, rowEnd),
        right.slice(column, columnEnd),
      );
      const pairs = similar.map(([a, b]): Pair => [row + a, column + b]);
      for (const [a, b] of [...pairs, [rowEnd, columnEnd] as Pair]) {
        for (; row < a; row += 1) {
          nodes.push({
            name: { left: row, right: null },
            kind: "removed",
            value: left[row],
          });
        }
        for (; column < b; column += 1) {
          nodes.push({
            name: { left: null, right: column },
            kind: "added",
            value: right[column],
          });
        }
        if (a < rowEnd && b < columnEnd) {
          nodes.push(this.diff({ left: a, right: b }, left[a], right[b]));
          row = a + 1;
          column = b + 1;
        }
      }
    };
    for (const [a, b] of equal) {
      between(a, b);
      nodes.push({
        name: { left: a, right: b },
        kind: "same",
        value: right[b],
      });
      row = a + 1;
      column = b + 1;
    }
    between(left.length, right.length);
    return nodes;
  }

  private similarPairs(left: Json[], right: Json[]): Pair[] {
    if (left.length === 0 || right.length === 0) return [];
    if (left.length * right.length > MAX_PAIR_CELLS) {
      return Array.from(
        { length: Math.min(left.length, right.length) },
        (_, index): Pair => [index, index],
      ).filter(
        ([index]) =>
          this.similarity(left[index], right[index], 0) > MIN_SIMILARITY,
      );
    }
    const pairs = bestPairs(left.length, right.length, (row, column) => {
      const similarity = this.similarity(left[row], right[column], 0);
      return similarity > MIN_SIMILARITY ? similarity : 0;
    });
    if (pairs.length > 0 || left.length !== right.length) return pairs;
    // Between the same neighbors, equally many items most likely kept their places.
    return left
      .map((_, index): Pair => [index, index])
      .filter(([index]) => !differInKind(left[index], right[index]));
  }

  /** How much two values agree, from 0 to 1. */
  private similarity(left: Json, right: Json, depth: number): number {
    if (this.prints.of(left) === this.prints.of(right)) return 1;
    const leftText = startOf(left);
    const rightText = startOf(right);
    if (leftText !== null && rightText !== null) {
      const { start, end } = commonEnds(leftText, rightText);
      return (start + end) / Math.max(leftText.length, rightText.length);
    }
    if (depth >= SIMILARITY_DEPTH) return 0;
    if (Array.isArray(left) && Array.isArray(right)) {
      const compared = Math.min(left.length, right.length, SIMILARITY_ITEMS);
      let sum = 0;
      for (let index = 0; index < compared; index += 1) {
        sum += this.similarity(left[index], right[index], depth + 1);
      }
      return (
        sum / Math.min(Math.max(left.length, right.length), SIMILARITY_ITEMS)
      );
    }
    const leftObject = asRecord(left);
    const rightObject = asRecord(right);
    if (!leftObject || !rightObject || differInKind(left, right)) return 0;
    const keys = new Set([
      ...Object.keys(leftObject),
      ...Object.keys(rightObject),
    ]);
    let sum = 0;
    for (const key of keys) {
      if (key in leftObject && key in rightObject) {
        sum += this.similarity(leftObject[key], rightObject[key], depth + 1);
      }
    }
    return sum / keys.size;
  }
}

function childOf(node: DiffNode | undefined, name: string) {
  return node?.kind === "nested"
    ? node.children.find((child) => child.name === name)
    : undefined;
}

/** The history is the first run of items that only one side has. */
function markHistory(node: DiffNode | undefined, history: History) {
  if (node?.kind !== "nested" || !node.array) return;
  const [own, other] =
    history === "held" ? ["removed", "added"] : ["added", "removed"];
  const nodes = node.children;
  const start = nodes.findIndex(({ kind }) => kind === own);
  if (start < 0) return;
  let end = start;
  while (nodes[end]?.kind === own) end += 1;
  // Without a shared item after it, the run also has the new items that were rewritten.
  if (nodes.slice(end).every(({ kind }) => kind === other))
    end -= nodes.filter(({ kind }) => kind === other).length;
  for (let index = start; index < end; index += 1) {
    const { name, value } = nodes[index] as Extract<DiffNode, { value: Json }>;
    nodes[index] = { name, value, kind: history };
  }
}

/** The fields that hold the messages of a request. */
export const isConversation = (name: DiffName) =>
  name === "input" || name === "messages" || name === "contents";

/** An unchanged conversation is still what a request is about, so its messages stay apart. */
function splitConversation(node: DiffNode): DiffNode {
  if (
    node.kind !== "same" ||
    !isConversation(node.name) ||
    !Array.isArray(node.value)
  )
    return node;
  const children = node.value.map((value, index): DiffNode => ({
    name: { left: index, right: index },
    kind: "same",
    value,
  }));
  return { name: node.name, kind: "nested", array: true, children };
}

export function diffJson(
  left: Json,
  right: Json,
  history: History | null = null,
): DiffNode {
  const root = new Differ().diff(null, left, right);
  if (root.kind !== "nested") return root;
  root.children = root.children.map(splitConversation);
  if (history) {
    const input = childOf(root, "input");
    // The common form keeps the conversation in two lists.
    for (const list of [
      input,
      childOf(input, "messages"),
      childOf(input, "nodes"),
    ])
      markHistory(list, history);
  }
  return root;
}

export function countDiff(node: DiffNode): DiffCounts {
  const counts: DiffCounts = { changed: 0, added: 0, removed: 0 };
  const visit = (current: DiffNode) => {
    if (current.kind === "nested") current.children.forEach(visit);
    else if (current.kind in counts)
      counts[current.kind as keyof DiffCounts] += 1;
  };
  visit(node);
  return counts;
}
