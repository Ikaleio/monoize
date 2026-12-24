import { useDeferredValue, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import useSWR from "swr";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { api } from "@/lib/api";
import { formatNanoUsd } from "@/lib/exact-decimal";
import type {
  Medium,
  PriceEstimateInput,
  PriceMode,
  PriceSheet,
} from "@/lib/price-sheet";
import {
  QUALITIES,
  RESOLUTIONS,
  TIERS,
  describeCondition,
  describePath,
} from "./price-conditions";

const DEFAULTS: Record<string, string> = {
  "text.input": "10000",
  "text.output": "1000",
  "image.pieces.output": "1",
};
/** Select items cannot have an empty value. */
const UNSET = "unset";

function Choice({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: readonly (readonly [value: string, label: string])[];
  onChange: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className="min-w-0 space-y-1">
      <Label htmlFor={id} className="text-xs font-normal text-muted-foreground">
        {label}
      </Label>
      <Select value={value} onValueChange={onChange}>
        <SelectTrigger id={id} className="h-8">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map(([each, name]) => (
            <SelectItem key={each} value={each}>
              {name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function Count({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className="min-w-0 space-y-1">
      <Label htmlFor={id} className="text-xs font-normal text-muted-foreground">
        {label}
      </Label>
      <Input
        id={id}
        className="h-8 font-mono"
        inputMode="numeric"
        autoComplete="off"
        placeholder="0"
        value={value}
        onChange={({ target }) =>
          onChange(target.value.replace(/\D/g, "").slice(0, 9))
        }
      />
    </div>
  );
}

type Counter = (key: string) => number;

/** Each field counts apart, while a provider reports the sum with a part for each medium. */
function tokenCounts(count: Counter, others: Medium[]) {
  const sideOf = (side: string) => {
    const parts = others.map(
      (name) => [name, count(`${name}.${side}`)] as const,
    );
    const sum = parts.reduce(
      (total, [, tokens]) => total + tokens,
      count(`text.${side}`),
    );
    return { sum, parts: Object.fromEntries(parts) };
  };
  const [read, written] = [sideOf("input"), sideOf("output")];
  const cached = count("text.input.cache.read");
  return {
    input: read.sum + cached,
    cache_read: cached,
    output: written.sum,
    input_by_medium: read.parts,
    output_by_medium: written.parts,
  };
}

/** Charges the request, and names the rules that applied. */
function useEstimate(input: PriceEstimateInput | null) {
  const { t } = useTranslation();
  const request = useDeferredValue(input && JSON.stringify(input));
  const { data, error } = useSWR(
    request ? (["price-estimate", request] as const) : null,
    ([, body]) => api.estimatePrice(JSON.parse(body)),
    {
      keepPreviousData: true,
      revalidateOnFocus: false,
      shouldRetryOnError: false,
    },
  );
  if (!input) return {};
  if (error instanceof Error) return { note: error.message };
  const applied = [...(data?.overrides ?? []), ...(data?.multipliers ?? [])];
  const names = [
    ...new Set(applied.map(({ when }) => describeCondition(when, t))),
  ].filter(Boolean);
  return {
    charge: data && formatNanoUsd(data.charge_nano, 6),
    note: names.length
      ? t("modelPricing.estimate.applied", {
          rules: names.join(t("modelPricing.conditions.and")),
        })
      : undefined,
  };
}

interface PriceEstimateProps {
  /** Null while the form is invalid. */
  sheet: PriceSheet | null;
  mode: PriceMode;
  /** The media with token prices of their own. */
  media: Medium[];
}

/** Charges an imagined request by the sheet in the form. */
export function PriceEstimate({ sheet, mode, media }: PriceEstimateProps) {
  const { t } = useTranslation();
  const id = useId();
  const [typed, setTyped] = useState(DEFAULTS);
  const [tier, setTier] = useState("standard");
  const [quality, setQuality] = useState(UNSET);
  const [resolution, setResolution] = useState(UNSET);
  const [at, setAt] = useState("");
  const isPiece = mode === "per_image";
  const others = media.filter((medium) => medium !== "text");
  const count: Counter = (key) => Number(typed[key] ?? 0);
  const label = (path: string) =>
    describePath(others.length ? path : path.replace("text.", ""), t);
  const fields = isPiece
    ? ["output", "input"].map((side) => [
        `image.pieces.${side}`,
        t(`modelPricing.piece.count_${side}`),
      ])
    : [
        "text.input",
        "text.input.cache.read",
        "text.output",
        ...others.flatMap((name) => [`${name}.input`, `${name}.output`]),
      ].map((path) => [path, label(path)]);
  const images = {
    input: count("image.pieces.input"),
    output: count("image.pieces.output"),
    quality: quality === UNSET ? undefined : quality,
    resolution: resolution === UNSET ? undefined : resolution,
  };
  const { charge, note } = useEstimate(
    sheet && {
      sheet,
      ...(isPiece ? { images } : { counts: tokenCounts(count, others) }),
      service_tier: tier,
      at: at ? new Date(at).toISOString() : undefined,
    },
  );
  const hint = isPiece ? "hintPiece" : "hint";
  const named = (options: readonly string[]) => [
    [UNSET, t("modelPricing.estimate.unset")] as const,
    ...options.map((each) => [each, each] as const),
  ];
  const tiers = TIERS.map((each) => {
    const name = describeCondition({ service_tier: { equals: each } }, t);
    return [each, name] as const;
  });
  return (
    <section className="space-y-3 rounded-lg bg-muted/40 p-3">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
        <h3 className="text-sm font-medium">
          {t("modelPricing.estimate.title")}
        </h3>
        <output className="font-mono text-lg tabular-nums" aria-live="polite">
          {charge ?? "—"}
        </output>
      </div>
      <div className="grid grid-cols-2 items-end gap-3 sm:grid-cols-6">
        {fields.map(([key, name]) => (
          <Count
            key={key}
            label={name}
            value={typed[key] ?? ""}
            onChange={(value) => setTyped({ ...typed, [key]: value })}
          />
        ))}
        {isPiece && (
          <>
            <Choice
              label={t("modelPricing.conditions.add_quality")}
              value={quality}
              options={named(QUALITIES)}
              onChange={setQuality}
            />
            <Choice
              label={t("modelPricing.conditions.add_resolution")}
              value={resolution}
              options={named(RESOLUTIONS)}
              onChange={setResolution}
            />
          </>
        )}
        <Choice
          label={t("modelPricing.conditions.add_tier")}
          value={tier}
          options={[
            ["standard", t("modelPricing.estimate.standard")],
            ...tiers,
          ]}
          onChange={setTier}
        />
        <div className="col-span-2 min-w-0 space-y-1">
          <Label
            htmlFor={id}
            className="text-xs font-normal text-muted-foreground"
          >
            {t("modelPricing.estimate.at")}
          </Label>
          <Input
            id={id}
            type="datetime-local"
            className="h-8 min-w-0"
            value={at}
            onChange={({ target }) => setAt(target.value)}
          />
        </div>
      </div>
      <p className="break-words text-xs text-muted-foreground">
        {note ?? t(`modelPricing.estimate.${hint}`)}
      </p>
    </section>
  );
}
