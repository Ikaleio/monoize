import { type Mode, type Specimen } from "./contract";
import { axes, label, matrixKey, universal } from "./matrix";
import { inventory, validate } from "./validate";

export class Coverage {
  private readonly requirements = inventory();
  private readonly cases = new Set<string>();
  private readonly byMode = new Map<string, string[]>();
  private readonly cells = new Map<string, Set<string>>();
  private readonly scenarios = new Set<string>();
  private readonly reasoningCells = new Set<string>();
  private readonly liveCells = new Set<string>();
  private readonly exceptions = new Map<string, number>();
  /** They prove no requirement. */
  private readonly unimplemented: string[] = [];
  private live = 0;

  add(spec: Specimen) {
    const count = validate(spec);
    if (this.cases.has(spec.id))
      throw new Error("Duplicate case ID " + spec.id);
    this.cases.add(spec.id);
    if (spec.unimplemented) {
      this.unimplemented.push(spec.id);
      return;
    }
    this.live += count;
    const cell = matrixKey(spec);
    if (cell && spec.matrix) {
      const sample = spec.matrix.scenario + "/" + cell;
      this.scenarios.add(sample);
      if (count > 0) this.liveCells.add(sample);
      if (
        spec.covers.includes("grid.reason") &&
        spec.steps.some(
          (step) =>
            step.op === "observe" &&
            [
              step.gate.first,
              step.gate.later,
              step.gate.visible,
              step.gate.visibleLater,
            ].every((s) => !s || s.kind === "reasoning"),
        )
      )
        this.reasoningCells.add(sample);
    }
    for (const key of new Set(spec.covers)) {
      const row = this.requirements.get(key);
      if (!row)
        throw new Error(spec.id + " references unknown requirement " + key);
      if (!row.modes.includes(spec.mode))
        throw new Error(spec.id + " has an unlisted transport for " + key);
      const slot = key + "/" + spec.mode;
      if (!this.byMode.has(slot)) this.byMode.set(slot, []);
      this.byMode.get(slot)!.push(spec.id);
      if (cell) {
        if (!this.cells.has(key)) this.cells.set(key, new Set());
        this.cells.get(key)!.add(cell);
      }
    }
    for (const step of spec.steps) {
      if (step.op !== "check" || !step.control) continue;
      this.exceptions.set(
        step.control,
        1 + (this.exceptions.get(step.control) ?? 0),
      );
    }
  }

  report() {
    const missing: string[] = [];
    const entries: {
      requirement: string;
      mode: Mode;
      document: string;
      cases: string[];
    }[] = [];
    for (const [key, row] of this.requirements) {
      for (const mode of row.modes) {
        const id = key + "/" + mode;
        const cases = this.byMode.get(id) ?? [];
        if (!cases.length) missing.push(id);
        entries.push({ requirement: key, mode, document: row.document, cases });
      }
    }
    const requiredCells = [...axes()].map(label);
    for (const key of universal)
      for (const cell of requiredCells)
        if (!this.cells.get(key)?.has(cell)) missing.push(key + "/" + cell);
    // Count direction, transport and behavior independently of aggregate tag counts.
    const expectedScenarios = [
      "unicode",
      "transcript",
      "choice-auto",
      "choice-none",
      "choice-required",
      "choice-named",
      "parallel",
      "scalar-results",
      "filtered-after-text",
      "error-invalid",
      "error-rate",
      "error-capacity",
      "error-quota",
      "successive-signed-calls",
    ];
    const requireLive = [
      "unicode",
      "parallel",
      "choice-auto",
      "choice-required",
      "scalar-results",
      "filtered-after-text",
    ];
    for (const axis of axes()) {
      const cell = label(axis);
      for (const name of expectedScenarios) {
        if (!this.scenarios.has(name + "/" + cell))
          missing.push("scenario/" + name + "/" + cell);
      }
      if (axis.down !== "chat" && axis.up !== "chat") {
        const summary = "summary/" + cell;
        if (!this.scenarios.has(summary)) missing.push("scenario/" + summary);
        else if (axis.input !== "json" && !this.reasoningCells.has(summary))
          missing.push("reasoning/" + summary);
      }
      if (axis.input === "json") continue;
      for (const name of requireLive)
        if (!this.liveCells.has(name + "/" + cell))
          missing.push("stream/" + name + "/" + cell);
      if (axis.down !== axis.up && !this.liveCells.has("abort/" + cell))
        missing.push("abort/" + cell);
      if (
        [axis.down, axis.up].every((f) => f === "chat" || f === "responses") &&
        !this.liveCells.has("spelling-and-interleave/" + cell)
      )
        missing.push("interleaving/" + cell);
    }
    return {
      summary: {
        requirements: this.requirements.size,
        obligations: entries.length,
        cases: this.cases.size,
        unimplemented: this.unimplemented.length,
        requiredPairTransports: requiredCells.length,
        plannedGates: this.live,
        controls: Object.fromEntries(this.exceptions),
      },
      missing,
      unimplemented: this.unimplemented,
      entries,
      grid: Object.fromEntries(
        [...this.cells].map(([key, values]) => [key, [...values]]),
      ),
    };
  }
}
