import type { TFunction } from "i18next";

import type { RuntimeSettings, RuntimeValue } from "@/lib/runtime-settings";
import { SERVER_ENTRIES } from "./server-entries";
import type { HighRiskChange, SettingChange } from "./settings-diff";

export type ServerChanges = Record<string, RuntimeValue>;

/** Fields with a fixed set of values, and the i18n prefix of their names. */
export const SERVER_CHOICES: Record<
  string,
  { values: readonly string[]; prefix: string } | undefined
> = {
  storage: {
    values: ["auto", "memory", "tempdir"],
    prefix: "runtime.storage_",
  },
  node_role: { values: ["primary", "replica"], prefix: "runtime." },
};

export const BYTE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB"];
export const byteScale = (unit: number) => 1024 ** unit;

/** Largest unit that shows `value` as a whole number. */
export function byteUnit(value: number): number {
  return value === 0
    ? 2
    : BYTE_UNITS.reduce(
        (best, _, unit) => (value % byteScale(unit) === 0 ? unit : best),
        0,
      );
}

export function unitSuffix(id: string): string {
  if (/_sec(ond)?s$/.test(id)) return "s";
  return id.endsWith("_ms") ? "ms" : "";
}

export function formatServerValue(
  id: string,
  value: RuntimeValue,
  t: TFunction,
): string {
  if (value === null || value === "") return "—";
  const choice = SERVER_CHOICES[id];
  if (choice) return t(choice.prefix + value);
  if (typeof value === "number" && id.endsWith("_bytes")) {
    const unit = byteUnit(value);
    return `${value / byteScale(unit)} ${BYTE_UNITS[unit]}`;
  }
  return `${value} ${unitSuffix(id)}`.trim();
}

export function isServerValueInvalid(
  data: RuntimeSettings,
  id: string,
  value: RuntimeValue,
): boolean {
  const range = data.bounds[id];
  return (
    range !== undefined &&
    (typeof value !== "number" ||
      !Number.isSafeInteger(value) ||
      value < range[0] ||
      value > range[1])
  );
}

/** Whether the saved value of a setting differs from the default. */
export function isServerValueCustom(
  data: RuntimeSettings,
  id: string,
): boolean {
  return data.secrets.includes(id)
    ? data.configured.includes(id)
    : data.values[id] !== data.defaults[id];
}

const ENTRY_ORDER = new Map<string, number>(
  SERVER_ENTRIES.map(({ id }, index) => [id, index]),
);

/** Draft values that differ from the saved ones, in page order. */
export function diffServerSettings(
  data: RuntimeSettings,
  changes: ServerChanges,
  t: TFunction,
): SettingChange[] {
  const secret = (set: boolean) => (set ? "••••••••" : "—");
  return Object.entries(changes)
    .sort(([a], [b]) => (ENTRY_ORDER.get(a) ?? 0) - (ENTRY_ORDER.get(b) ?? 0))
    .map(([id, value]) => {
      const hidden = data.secrets.includes(id);
      return {
        entryId: id,
        label: t(`runtime.${id}`),
        oldValue: hidden
          ? secret(data.configured.includes(id))
          : formatServerValue(id, data.values[id], t),
        newValue: hidden
          ? secret(value !== null)
          : formatServerValue(id, value, t),
      };
    });
}

const SERVER_RISKS: Record<string, string> = {
  node_role: "settings.riskNodeRole",
  request_log_spool_dir: "settings.riskSpoolDir",
  replica_metering_spool_dir: "settings.riskSpoolDir",
};

export function serverRisks(
  changes: ServerChanges,
  t: TFunction,
): HighRiskChange[] {
  return Object.keys(changes)
    .filter((id) => id in SERVER_RISKS)
    .map((id) => ({
      entryId: id,
      label: t(`runtime.${id}`),
      risk: t(SERVER_RISKS[id]),
    }));
}
