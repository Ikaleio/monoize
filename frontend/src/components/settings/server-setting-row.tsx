import { useState } from "react";
import { useTranslation } from "react-i18next";
import { RotateCcw } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ModifiedDot } from "@/components/ui/modified-dot";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { RuntimeSettings, RuntimeValue } from "@/lib/runtime-settings";
import { serverSettingEnv } from "./server-entries";
import {
  BYTE_UNITS,
  SERVER_CHOICES,
  byteScale,
  byteUnit,
  formatServerValue,
  isServerValueInvalid,
  unitSuffix,
} from "./server-values";
import { SettingRowFrame } from "./settings-layout";
import type { ServerDraft } from "./use-server-settings";

interface ControlProps {
  id: string;
  data: RuntimeSettings;
  value: RuntimeValue;
  onChange: (value: RuntimeValue) => void;
}

function ChoiceControl({ id, data, value, onChange }: ControlProps) {
  const { t } = useTranslation();
  const { values, prefix } = SERVER_CHOICES[id]!;
  return (
    <Select value={String(value)} onValueChange={onChange}>
      <SelectTrigger id={id} className="min-w-0 flex-1">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {values.map((choice) => (
          <SelectItem
            key={choice}
            value={choice}
            disabled={data.sqlite && choice === "replica"}
          >
            {t(prefix + choice)}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function NumberControl({
  id,
  data,
  value,
  onChange,
  unit,
  onUnitChange,
}: ControlProps & { unit: number; onUnitChange: (unit: number) => void }) {
  const { t } = useTranslation();
  const bytes = id.endsWith("_bytes");
  const factor = bytes ? byteScale(unit) : 1;
  const [min, max] = data.bounds[id];
  return (
    <>
      <Input
        id={id}
        className="min-w-0 flex-1 tabular-nums"
        type="number"
        step={bytes ? "any" : "1"}
        min={min / factor}
        max={max / factor}
        aria-invalid={isServerValueInvalid(data, id, value) || undefined}
        value={value === "" ? "" : Number(value) / factor}
        onChange={(event) =>
          onChange(
            event.target.value === ""
              ? ""
              : event.target.valueAsNumber * factor,
          )
        }
      />
      {bytes ? (
        <Select
          value={String(unit)}
          onValueChange={(next) => onUnitChange(Number(next))}
        >
          <SelectTrigger
            aria-label={`${t(`runtime.${id}`)} · ${t("runtime.unit")}`}
            className="w-[5.5rem] shrink-0 gap-2 px-3"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="min-w-[5.5rem]">
            {BYTE_UNITS.map((name, index) => (
              <SelectItem key={name} value={String(index)}>
                {name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        <span className="shrink-0 text-sm text-muted-foreground empty:hidden">
          {unitSuffix(id)}
        </span>
      )}
    </>
  );
}

function TextControl({
  id,
  data,
  value,
  onChange,
  clearing,
}: ControlProps & { clearing: boolean }) {
  const secret = data.secrets.includes(id);
  return (
    <Input
      id={id}
      className="min-w-0 flex-1"
      type={secret ? "password" : "text"}
      autoComplete={secret ? "new-password" : "off"}
      spellCheck={false}
      value={value ?? ""}
      placeholder={
        secret && data.configured.includes(id) && !clearing
          ? "••••••••"
          : String(data.defaults[id])
      }
      onChange={(event) => onChange(event.target.value)}
    />
  );
}

function useHint(
  id: string,
  data: RuntimeSettings,
  value: RuntimeValue,
  changed: boolean,
): string {
  const { t } = useTranslation();
  const initial = data.defaults[id];
  if (data.secrets.includes(id)) {
    if (changed && value === null) return t("runtime.removing");
    return t(data.configured.includes(id) ? "runtime.kept" : "runtime.unset");
  }
  if (id === "http_body_max_bytes") return t("runtime.automatic");
  if (data.bounds[id] && initial === 0) {
    const effective = data.effective?.[id];
    if (changed || value !== 0 || effective == null)
      return t("runtime.autoDetect");
    const resolved = formatServerValue(id, effective, t);
    return `${t("runtime.autoDetect")} ${t("runtime.resolved", { value: resolved })}`;
  }
  if (initial === "") return t("runtime.optional");
  return t("runtime.default", { value: formatServerValue(id, initial, t) });
}

function LoadedRow({
  id,
  data,
  server,
}: {
  id: string;
  data: RuntimeSettings;
  server: ServerDraft;
}) {
  const { t } = useTranslation();
  const changed = id in server.changes;
  const value = changed ? server.changes[id] : data.values[id];
  const initial = data.defaults[id];
  const secret = data.secrets.includes(id);
  const bytes = id.endsWith("_bytes");
  const [unit, setUnit] = useState(() => (bytes ? byteUnit(Number(value)) : 0));
  const hint = useHint(id, data, value, changed);
  const label = t(`runtime.${id}`);
  const resetLabel = t(secret ? "runtime.clear" : "runtime.reset");
  const range = data.bounds[id];
  const control = {
    id,
    data,
    value,
    onChange: (next: RuntimeValue) => server.update(id, next),
  };

  return (
    <SettingRowFrame
      id={id}
      label={label}
      labelTitle={serverSettingEnv(id)}
      marker={
        changed ? (
          <>
            <ModifiedDot />
            <span className="sr-only">{t("runtime.modified")}</span>
          </>
        ) : null
      }
      description={hint}
      error={
        isServerValueInvalid(data, id, value)
          ? t("runtime.range", {
              min: formatServerValue(id, range[0], t),
              max: formatServerValue(id, range[1], t),
            })
          : null
      }
    >
      <div className="flex min-w-0 items-center gap-2">
        {SERVER_CHOICES[id] ? (
          <ChoiceControl {...control} />
        ) : range ? (
          <NumberControl {...control} unit={unit} onUnitChange={setUnit} />
        ) : (
          <TextControl {...control} clearing={changed && value === null} />
        )}
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="shrink-0 text-muted-foreground"
          title={resetLabel}
          aria-label={`${label} · ${resetLabel}`}
          disabled={
            secret
              ? !value && (!data.configured.includes(id) || changed)
              : value === initial
          }
          onClick={() => {
            server.update(id, secret ? null : initial);
            if (bytes) setUnit(byteUnit(Number(initial)));
          }}
        >
          <RotateCcw />
        </Button>
      </div>
    </SettingRowFrame>
  );
}

/** One setting of a server node, with its default and a button that restores it. */
export function ServerSettingRow({
  id,
  server,
}: {
  id: string;
  server: ServerDraft;
}) {
  if (!server.data) return null;
  // The byte unit follows the saved value, so another node starts with a new row.
  return (
    <LoadedRow
      key={server.data.node}
      id={id}
      data={server.data}
      server={server}
    />
  );
}
