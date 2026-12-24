import { object } from "./output";
import { compareMask, type Mask } from "./images/mask";
import type { Headers } from "./contract";

type RuleKind =
  | "oneOf"
  | "optional"
  | "id"
  | "unix"
  | "json"
  | "iso"
  | "ordered"
  | "positive"
  | "matches"
  | "pngMask";

/** Placeholders are reserved for representation choices and identifiers generated during translation. */
export class Rule {
  constructor(
    readonly rule: RuleKind,
    readonly value: unknown,
  ) {}
  toJSON() {
    return { $expect: this.rule, value: this.value };
  }
}

export function isRule(value: unknown): value is Rule {
  return value instanceof Rule;
}

export const pngMask = (spec: Mask) => new Rule("pngMask", spec);
export const oneOf = (...values: unknown[]) => new Rule("oneOf", values);
export const optional = (expected: unknown) => new Rule("optional", expected);
export const identifier = (name: string, pattern = "^[A-Za-z0-9_.:-]+$") =>
  new Rule("id", { name, pattern });
/** Different names in one namespace must identify different generated calls or items. */
export const distinct = (
  name: string,
  group: string,
  pattern = "^[A-Za-z0-9_.:-]+$",
) => new Rule("id", { name, group, pattern });
export const unixTime = (name = "created") => new Rule("unix", name);
export const isoTime = (name = "created") => new Rule("iso", name);
export const jsonString = (value: unknown) => new Rule("json", value);
export const orderedKeys = (value: unknown) => new Rule("ordered", value);
export const positive = new Rule("positive", null);
export const matches = (pattern: string) => new Rule("matches", pattern);

export function headerMap(headers: Headers = {}): Headers {
  return Object.fromEntries(
    Object.entries(headers).map(([k, v]) => [k.toLowerCase(), v]),
  );
}

export type Concern =
  | "request"
  | "reply"
  | "stream"
  | "timing"
  | "sequence"
  | "harness"
  | "billing";
export interface Issue {
  concern: Concern;
  path: string;
  message: string;
}

function display(value: unknown): string {
  if (value === undefined) return "<absent>";
  const text = JSON.stringify(value) ?? String(value);
  return text.length > 210
    ? `${text.slice(0, 120)}…${text.slice(-45)} (${text.length} chars)`
    : text;
}

const mismatch = (wanted: unknown, got: unknown) =>
  `wanted ${display(wanted)}, received ${display(got)}`;

/** Exact by default, including extra keys, list order, null versus absence and repeated opaque values. */
export class Comparison {
  readonly issues: Issue[] = [];
  private bindings = new Map<string, unknown>();
  private owners = new Map<string, string>();

  issue(concern: Concern, path: string, message: string) {
    if (this.issues.filter((i) => i.concern === concern).length < 24)
      this.issues.push({ concern, path, message });
  }

  headers(
    concern: Concern,
    path: string,
    expected: Headers | undefined,
    received: Headers,
    absent: string[] = [],
  ) {
    const lower = headerMap(received);
    for (const key of absent)
      if (Object.hasOwn(lower, key.toLowerCase()))
        this.issue(concern, path + "." + key, "Forbidden header present");
    for (const [key, value] of Object.entries(headerMap(expected))) {
      if (lower[key] !== value)
        this.issue(concern, `${path}.${key}`, mismatch(value, lower[key]));
    }
  }

  private compareRule(
    concern: Concern,
    path: string,
    expected: Rule,
    actual: unknown,
  ) {
    const report = (message: string) => this.issue(concern, path, message);
    const { rule, value } = expected;
    if (rule === "pngMask") {
      try {
        compareMask(value as Mask, actual);
      } catch (error) {
        report(String(error));
      }
      return;
    }
    if (rule === "optional") {
      if (actual !== undefined) this.compare(concern, path, value, actual);
      return;
    }
    if (rule === "oneOf") {
      let closest: Issue[] | undefined;
      for (const variant of value as unknown[]) {
        const option = new Comparison();
        option.bindings = new Map(this.bindings);
        option.owners = new Map(this.owners);
        option.compare(concern, path, variant, actual);
        if (option.issues.length === 0) {
          this.bindings = option.bindings;
          this.owners = option.owners;
          return;
        }
        if (!closest || option.issues.length < closest.length)
          closest = option.issues;
      }
      if (!closest) throw new Error("An empty alternative cannot match");
      for (const item of closest)
        this.issue(item.concern, item.path, item.message);
      return;
    }
    if (rule === "json") {
      if (typeof actual !== "string") return report(mismatch(expected, actual));
      let parsed: unknown;
      try {
        parsed = JSON.parse(actual);
      } catch {
        return report(`Invalid JSON text ${display(actual)}`);
      }
      this.compare(concern, path, value, parsed);
      return;
    }
    if (rule === "ordered") {
      this.compare(
        concern,
        path + ".[keys]",
        Object.keys(object(value)),
        Object.keys(object(actual)),
      );
      this.compare(concern, path, value, actual);
      return;
    }
    if (rule === "matches") {
      if (
        typeof actual !== "string" ||
        !new RegExp(String(value), "u").test(actual)
      )
        report(mismatch(expected, actual));
      return;
    }
    if (rule === "positive") {
      if (typeof actual !== "number" || !Number.isFinite(actual) || actual <= 0)
        report(mismatch(expected, actual));
      return;
    }
    const name = rule === "id" ? String(object(value).name) : String(value);
    const valid =
      rule === "id"
        ? typeof actual === "string" &&
          new RegExp(String(object(value).pattern), "u").test(actual)
        : rule === "unix"
          ? typeof actual === "number" &&
            actual > 1_000_000_000 &&
            actual < 10_000_000_000
          : typeof actual === "string" &&
            /^\d{4}-\d\d-\d\dT/.test(actual) &&
            Number.isFinite(Date.parse(actual));
    if (valid && rule === "id" && typeof object(value).group === "string") {
      const key = JSON.stringify([object(value).group, actual]);
      const prior = this.owners.get(key);
      if (prior && prior !== name)
        report(`Expected distinct IDs for ${name} and ${prior}`);
      else this.owners.set(key, name);
    }
    if (!valid) report(mismatch(expected, actual));
    else if (this.bindings.has(name))
      this.compare(concern, path, this.bindings.get(name), actual);
    else this.bindings.set(name, actual);
  }

  compare(concern: Concern, path: string, expected: unknown, actual: unknown) {
    if (expected instanceof Rule)
      return this.compareRule(concern, path, expected, actual);
    const report = (message: string) => this.issue(concern, path, message);
    if (expected === actual) return;
    if (Array.isArray(expected)) {
      if (!Array.isArray(actual)) return report(mismatch(expected, actual));
      if (actual.length !== expected.length)
        report(`wanted ${expected.length} entries, received ${actual.length}`);
      for (let i = 0; i < Math.min(actual.length, expected.length); i++)
        this.compare(concern, `${path}[${i}]`, expected[i], actual[i]);
      return;
    }
    if (expected !== null && typeof expected === "object") {
      if (
        actual === null ||
        typeof actual !== "object" ||
        Array.isArray(actual)
      )
        return report(mismatch(expected, actual));
      const a = object(actual);
      const e = object(expected);
      for (const key of Object.keys(e))
        this.compare(
          concern,
          `${path}.${key}`,
          e[key],
          Object.hasOwn(a, key) ? a[key] : undefined,
        );
      for (const key of Object.keys(a))
        if (!Object.hasOwn(e, key))
          this.issue(
            concern,
            `${path}.${key}`,
            `unexpected ${display(a[key])}`,
          );
      return;
    }
    report(mismatch(expected, actual));
  }
}

/** Only the address of this process's loopback fixture is substituted in a transcript. */
export function localize<T>(value: T, origin: string): T {
  if (typeof value === "string")
    return value.replaceAll("{{origin}}", origin) as T;
  if (value instanceof Rule)
    return new Rule(value.rule, localize(value.value, origin)) as T;
  if (Array.isArray(value)) return value.map((v) => localize(v, origin)) as T;
  if (value !== null && typeof value === "object")
    return Object.fromEntries(
      Object.entries(value).map(([key, v]) => [key, localize(v, origin)]),
    ) as T;
  return value;
}
