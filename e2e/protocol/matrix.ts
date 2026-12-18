import {
  both,
  googleModes,
  responseModes,
  type Mode,
  type Specimen,
} from "./contract";
import type { Family } from "./examples";

/** Ordered cells required by spec/interop.md. Each side can choose its streaming transport independently. */
export const families: Family[] = ["chat", "messages", "responses", "gemini"];
const transport: Record<Family, readonly Mode[]> = {
  chat: both,
  messages: both,
  responses: responseModes,
  gemini: googleModes,
};

export interface Axis {
  down: Family;
  up: Family;
  input: Mode;
  output: Mode;
}

export function* axes(): Generator<Axis> {
  for (const down of families)
    for (const up of families) {
      for (const input of transport[down])
        for (const output of transport[up]) {
          if ((input === "json") === (output === "json"))
            yield { down, up, input, output };
        }
    }
}

export function label(a: Axis) {
  return a.down + "-" + a.input + "_to_" + a.up + "-" + a.output;
}

/** These obligations are universal. Other grid rows have compatibility conditions in the inventory. */
export const universal = [
  "grid.text",
  "grid.history",
  "grid.control",
  "grid.schema",
  "grid.function",
  "grid.parallel",
  "grid.results",
  "grid.choice",
  "grid.vision",
  "grid.finish",
  "grid.usage",
  "grid.errors",
];

export function matrixKey(spec: Specimen) {
  const cell = spec.matrix;
  if (cell)
    return label({
      down: cell.downstream as Family,
      up: cell.upstream as Family,
      input: cell.input,
      output: cell.output,
    });
}
