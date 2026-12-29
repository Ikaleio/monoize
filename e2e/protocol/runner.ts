import { access, mkdir, open } from "node:fs/promises";
import { constants } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { suites } from "./catalog";
import type { Specimen } from "./contract";
import { Coverage } from "./coverage";
import { execute } from "./driver";
import { artifacts, Gateway } from "./gateway";
import { OriginHost } from "./origin";
import { validate } from "./validate";

const usage = [
  "bun e2e/protocol/runner.ts --list [--suite NAME] [--match SUBSTRING]",
  "bun e2e/protocol/runner.ts --show ID",
  "bun e2e/protocol/runner.ts --coverage",
  "bun e2e/protocol/runner.ts --run --binary PATH [--suite NAME] [--match SUBSTRING] [--timeout-ms N] [--concurrency N] [--quiet] [--fail-fast] [--baseline] [--envelopes]",
  "Suites " + Object.keys(suites).join(", "),
].join("\n");

function parseOptions() {
  const { values } = parseArgs({
    args: Bun.argv.slice(2),
    strict: true,
    options: {
      help: { type: "boolean" },
      list: { type: "boolean" },
      show: { type: "string" },
      coverage: { type: "boolean" },
      run: { type: "boolean" },
      envelopes: { type: "boolean" },
      baseline: { type: "boolean" },
      binary: { type: "string" },
      suite: { type: "string" },
      match: { type: "string" },
      "timeout-ms": { type: "string", default: "5000" },
      concurrency: { type: "string", default: "1" },
      quiet: { type: "boolean" },
      "fail-fast": { type: "boolean" },
    },
  });
  for (const name of ["show", "match", "suite", "binary"] as const) {
    const value = values[name];
    if (value !== undefined && !value.trim())
      throw new Error("Empty --" + name + " value");
  }
  const commands = [
    values.list,
    values.show,
    values.coverage,
    values.run,
  ].filter((value) => value !== undefined).length;
  if (!commands || values.help) return;
  if (commands !== 1) throw new Error(usage);
  if (
    values.baseline &&
    (!values.run || values.suite || values.match || values["fail-fast"])
  )
    throw new Error("--baseline requires an unfiltered full run");
  if (values.suite && !Object.hasOwn(suites, values.suite))
    throw new Error("Unknown suite " + values.suite);
  if (values.coverage && (values.suite || values.match))
    throw new Error("Coverage requires the full inventory");
  const timeout = Number(values["timeout-ms"]);
  if (!Number.isSafeInteger(timeout) || timeout < 100 || timeout > 600000)
    throw new Error("Invalid timeout");
  const concurrency = Number(values.concurrency);
  if (!Number.isSafeInteger(concurrency) || concurrency < 1 || concurrency > 64)
    throw new Error("Invalid concurrency (1-64)");
  return { values, timeout, concurrency };
}

interface Options {
  values: {
    show?: string;
    suite?: string;
    match?: string;
    baseline?: boolean;
    envelopes?: boolean;
    quiet?: boolean;
    "fail-fast"?: boolean;
  };
  timeout: number;
  concurrency: number;
}

function* selected({ values }: Options) {
  for (const [name, generate] of Object.entries(suites)) {
    if (values.suite && name !== values.suite) continue;
    for (const spec of generate()) {
      if (values.show && spec.id !== values.show) continue;
      if (
        values.match &&
        ![spec.id, ...spec.covers].some((s) => s.includes(values.match!))
      )
        continue;
      yield { suite: name, spec };
    }
  }
}

async function main() {
  const options = parseOptions();
  if (!options) return console.log(usage);
  const { values } = options;
  if (values.coverage) {
    const coverage = new Coverage();
    for (const { spec } of selected(options)) coverage.add(spec);
    const report = coverage.report();
    console.log(JSON.stringify(report, null, 2));
    if (report.missing.length) process.exitCode = 1;
    return;
  }
  if (!values.run) {
    let found = false;
    for (const { spec } of selected(options)) {
      const gates = validate(spec);
      found = true;
      if (values.show) return console.log(JSON.stringify(spec, null, 2));
      console.log(
        [
          spec.id,
          spec.mode,
          spec.target.provider,
          spec.covers.join(","),
          "gates=" + gates,
        ].join("\t"),
      );
    }
    if (!found) throw new Error("No matching cases");
    return;
  }

  if (!values.binary)
    throw new Error("Pass a local Monoize binary with --binary");
  const binary = resolve(values.binary);
  await access(binary, constants.X_OK);
  const queue: { suite: string; spec: Specimen }[] = [];
  const seen = new Set<string>();
  for (const item of selected(options)) {
    if (seen.has(item.spec.id))
      throw new Error("Duplicate case ID " + item.spec.id);
    seen.add(item.spec.id);
    queue.push(item);
  }
  if (!queue.length) throw new Error("No matching cases");
  // Longest-processing-time-first scheduling: start multi-step WS/Codex/live cases at t=0 so stragglers never form a tail.
  const weight = (item: { suite: string; spec: Specimen }) =>
    (item.spec.mode === "ws" ? 1000 : 0) +
    (item.suite === "ws" || item.suite === "codex" || item.suite === "live"
      ? 500
      : 0) +
    item.spec.steps.length * 10;
  queue.sort((a, b) => weight(b) - weight(a));
  await runCases(options, binary, queue);
}

async function baselineIds(enabled: boolean) {
  const required = new Set<string>();
  if (enabled) {
    const ids = (await Bun.file(join(import.meta.dir, "passing.txt")).text())
      .trim()
      .split("\n");
    for (const id of ids) {
      if (!id || required.has(id))
        throw new Error("Invalid baseline ID: " + id);
      required.add(id);
    }
  }
  return required;
}

interface Tally {
  passed: number;
  failed: number;
  /** Refused as decided. These cases follow the gateway and not the protocol. */
  unimplemented: number;
}

interface RunResult extends Tally {
  total: number;
  elapsedSec: number;
  interrupted: boolean;
  bySuite: Record<string, Tally>;
  billingFailures: string[];
  regressions: string[];
  filename: string;
}

function report(result: RunResult, baseline: boolean) {
  console.log(JSON.stringify(result, null, 2));
  const violations = baseline
    ? result.regressions.length + result.billingFailures.length
    : result.failed;
  process.exitCode = result.interrupted ? 130 : violations ? 1 : 0;
}

async function runCases(
  { values, timeout, concurrency }: Options,
  binary: string,
  queue: { suite: string; spec: Specimen }[],
) {
  const required = await baselineIds(!!values.baseline);
  const billingFailures: string[] = [];

  await mkdir(artifacts, { recursive: true });
  const filename = join(
    artifacts,
    "run-" + new Date().toISOString().replaceAll(":", "-") + ".jsonl",
  );
  const file = await open(filename, "wx", 0o600);
  const workers = Math.min(concurrency, queue.length);
  const gateways = Array.from({ length: workers }, () => new Gateway());
  const hosts = Array.from({ length: workers }, () => new OriginHost());
  const none: Tally = { passed: 0, failed: 0, unimplemented: 0 };
  const bySuite: Record<string, Tally> = {};
  const total = { ...none };
  let cursor = 0;
  let stop = false;
  let writeChain = Promise.resolve();
  const startedAt = performance.now();
  const interrupt = () => {
    stop = true;
  };
  process.once("SIGINT", interrupt);
  process.once("SIGTERM", interrupt);
  console.log(
    `Report ${filename} (cases=${queue.length}, concurrency=${workers})`,
  );
  try {
    await Promise.all([
      ...gateways.map((gw) => gw.start(binary, timeout, values.envelopes)),
      ...hosts.map((h) => h.start()),
    ]);
    const runWorker = async (gw: Gateway, host: OriginHost) => {
      while (!stop) {
        const index = cursor++;
        if (index >= queue.length) break;
        const { suite, spec } = queue[index];
        const result = await execute(gw, spec, timeout, () => stop, host);
        const line =
          JSON.stringify({
            suite,
            suiteCase: spec.id,
            covers: spec.covers,
            mode: spec.mode,
            matrix: spec.matrix,
            unimplemented: spec.unimplemented,
            ...result,
          }) + "\n";
        writeChain = writeChain.then(() => file.writeFile(line));
        const stats = (bySuite[suite] ??= { ...none });
        if (result.issues.length) {
          if (result.issues.some((issue) => issue.concern === "billing"))
            billingFailures.push(spec.id);
          total.failed++;
          stats.failed++;
          if (!values.quiet) console.error("FAIL", spec.id, result.issues[0]);
          if (values["fail-fast"]) {
            stop = true;
            break;
          }
        } else {
          required.delete(spec.id);
          const outcome = spec.unimplemented ? "unimplemented" : "passed";
          total[outcome]++;
          stats[outcome]++;
          if (!values.quiet)
            console.log(
              spec.unimplemented ? "UNIMPLEMENTED" : "PASS",
              spec.id,
              "observed=" + result.evidence.length,
            );
        }
        const done = total.passed + total.failed + total.unimplemented;
        if (values.quiet && (done % 500 === 0 || done === queue.length)) {
          const elapsed = ((performance.now() - startedAt) / 1000).toFixed(1);
          console.log(
            `Progress ${done}/${queue.length} (pass=${total.passed}, fail=${total.failed}, unimplemented=${total.unimplemented}, ${elapsed}s)`,
          );
        }
      }
    };
    await Promise.all(gateways.map((gw, i) => runWorker(gw, hosts[i])));
    await writeChain;
  } finally {
    try {
      for (const h of hosts) h.close();
      await Promise.allSettled(gateways.map((gw) => gw.close()));
    } finally {
      await file.close();
      process.off("SIGINT", interrupt);
      process.off("SIGTERM", interrupt);
    }
  }
  const elapsedSec = Number(
    ((performance.now() - startedAt) / 1000).toFixed(2),
  );
  const regressions = [...required].sort();
  report(
    {
      ...total,
      total: queue.length,
      elapsedSec,
      interrupted: stop,
      bySuite,
      billingFailures,
      regressions,
      filename,
    },
    !!values.baseline,
  );
}

if (import.meta.main)
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 2;
  });
