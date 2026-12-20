import { useTranslation } from "react-i18next";
import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { SearchPicker } from "./search-picker";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { EmptyState } from "@/components/ui/empty-state";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { monotone, niceStep, type Point } from "./curve";
import useSWR from "swr";
import { api, type UsageRequest } from "@/lib/api";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { num, pct, short, stamp, usd } from "./utils";
export interface Analysis {
  inspect: string | null;
  select: (model: string | null) => void;
}
const metrics: Record<string, { measure: (r: UsageRequest) => number; format: (value: number) => string }> = {
  ttft: { measure: (r) => (r.ttft == null ? NaN : r.ttft / 1000), format: (v) => `${v.toFixed(2)} s` },
  ttfb: { measure: (r) => (r.ttfb == null ? NaN : r.ttfb / 1000), format: (v) => `${v.toFixed(2)} s` },
  speed: {
    measure: (r) => {
      const start = r.ttft ?? r.ttfb;
      const ms = r.duration && start != null && r.duration > start ? r.duration - start : r.duration;
      return ms && ms > 0 && r.output && r.output > 0 ? (r.output * 1000) / ms : NaN;
    },
    format: (v) => `${v.toFixed(1)} tok/s`,
  },
  cache: {
    measure: (r) => (r.input && r.input > 0 && r.read != null ? r.read / r.input : NaN),
    format: (v) => pct(v, 2),
  },
  inputLength: { measure: (r) => r.input ?? NaN, format: short },
  perCall: { measure: (r) => Number(r.cost ?? 0) / 1e9, format: (v) => usd(v, 4) },
};
const options = Object.keys(metrics);
function median(values: number[]) {
  const a = [...values].sort((x, y) => x - y),
    mid = Math.floor(a.length / 2);
  return a.length % 2 ? a[mid] : (a[mid - 1] + a[mid]) / 2;
}
function Distribution({
  recent,
  previous,
  mode,
  names,
}: {
  recent: UsageRequest[];
  previous: UsageRequest[];
  mode: string;
  names: Map<string, string>;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [cursor, setCursor] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = box.current!;
    const observer = new ResizeObserver(() => setWidth(el.clientWidth));
    setWidth(el.clientWidth);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const n = recent.length;
  const { measure, format: fmt } = metrics[mode];
  const values = recent.map(measure),
    few = n < 10;
  const baseline = n >= 50 && previous.length >= 50 ? median(previous.map(measure)) : null;
  const p95 = n < 50 ? null : [...values].sort((a, b) => a - b)[Math.ceil(0.95 * n) - 1];
  const low = Math.min(...values, baseline ?? Infinity),
    high = Math.max(...values, baseline ?? -Infinity);
  const step = mode === "cache" ? Math.min(0.25, niceStep(Math.max(0.002, 1 - low) / 4)) : niceStep(high / 4);
  const top = mode === "cache" ? 1 : Math.max(1, Math.ceil(high / step)) * step;
  const bottom = mode === "cache" ? Math.max(0, 1 - 4 * step) : 0;
  const ticks = Array.from({ length: Math.round((top - bottom) / step) + 1 }, (_, i) => bottom + i * step);
  const height = few ? 138 : 204,
    left = few ? 30 : 6,
    right = few ? 87 : 65,
    span = Math.max(1, width - left - right);
  const x = (i: number) => left + (n === 1 ? 0.5 : i / (n - 1)) * span;
  const y = (v: number) => height - ((height - 24) * (v - bottom)) / (top - bottom || 1);
  const trend: Point[] = [];
  if (!few) for (let i = 6; i < n; i++) trend.push([x(i), y(median(values.slice(i - 6, i + 1)))]);
  const count = Math.min(n, Math.max(2, Math.min(few ? n : 6, Math.floor(span / 66) + 1)));
  const labels = Array.from({ length: count }, (_, i) => Math.round((i * (n - 1)) / Math.max(1, count - 1)));
  const current = Math.min(cursor ?? n - 1, n - 1),
    hit = recent[current];
  const input = hit.input,
    effort = hit.effort;
  const axis = (v: number) =>
    mode === "ttft" || mode === "ttfb"
      ? `${+v.toFixed(3)} s`
      : mode === "speed"
        ? num(v)
        : mode === "cache"
          ? pct(v, step < 0.01 ? 2 : 1)
          : mode === "inputLength"
            ? short(v)
            : `$${+v.toFixed(3)}`;
  function point(e: React.PointerEvent) {
    const local = e.clientX - box.current!.getBoundingClientRect().left - left;
    setCursor(Math.max(0, Math.min(n - 1, Math.round((local / span) * (n - 1)))));
  }
  return (
    <>
      <div className="mt-4 flex flex-wrap items-baseline gap-x-6 gap-y-2 border-t pt-4">
        <div className="flex items-baseline gap-2">
          <span className="sub">{t(few ? "latest" : "median")}</span>
          <strong className="font-display text-2xl font-medium">
            {fmt(few ? values.at(-1)! : median(values))}
          </strong>
        </div>
        {p95 !== null && (
          <div className="row">
            <span className="sub">P95</span>
            <strong className="font-medium">{fmt(p95)}</strong>
          </div>
        )}
        <div className="ml-auto flex flex-wrap items-center gap-x-5 gap-y-1 text-xs text-muted-foreground">
          <span className="row">
            <i className="size-2 rounded-full bg-primary/50" />
            {t("individual")}
          </span>
          {!few && (
            <span className="row">
              <i className="w-4 border-t-2 border-primary" />
              {t("rolling")}
            </span>
          )}
          {baseline !== null && (
            <span className="row">
              <i className="w-4 border-t border-dashed border-muted-foreground" />
              {t("baseline", { n: previous.length, value: fmt(baseline) })}
            </span>
          )}
        </div>
      </div>
      <div
        className="plot mt-3"
        role="slider"
        aria-label={t(mode)}
        tabIndex={0}
        ref={box}
        aria-valuemin={1}
        aria-valuemax={n}
        aria-valuenow={current + 1}
        aria-valuetext={`#${current + 1} · ${stamp(hit.at)}，${fmt(values[current])}`}
        onPointerDown={point}
        onPointerMove={(e) => {
          if (e.pointerType === "mouse" || e.buttons) point(e);
        }}
        onPointerLeave={(e) => {
          if (e.pointerType === "mouse") setCursor(null);
        }}
        onBlur={() => setCursor(null)}
        onKeyDown={(e) => {
          const next = (
            { ArrowLeft: current - 1, ArrowRight: current + 1, Home: 0, End: n - 1 } as Record<string, number>
          )[e.key];
          if (next !== undefined) {
            e.preventDefault();
            setCursor(Math.max(0, Math.min(n - 1, next)));
          } else if (e.key === "Escape") setCursor(null);
        }}
      >
        <svg width="100%" height={height + 37} aria-hidden="true">
          {ticks.map((v, i) => (
            <g key={i}>
              <line x1="2" x2={width - 60} y1={y(v)} y2={y(v)} stroke="var(--edge)" opacity={i ? 0.65 : 1} />
              <text x={width - 53} y={y(v) + 4}>
                {axis(v)}
              </text>
            </g>
          ))}
          {labels.map((i) => (
            <text
              x={x(i)}
              y={height + 24}
              textAnchor={few ? "middle" : i === 0 ? "start" : i === n - 1 ? "end" : "middle"}
              key={i}
            >
              #{i + 1}
            </text>
          ))}
          {baseline !== null && (
            <line
              x1="2"
              x2={width - 60}
              y1={y(baseline)}
              y2={y(baseline)}
              stroke="var(--gray)"
              strokeDasharray="5 5"
            />
          )}
          {values.map((v, i) => (
            <g key={i}>
              <circle cx={x(i)} cy={y(v)} r={few ? 4 : 3} fill="var(--brand)" opacity={few ? 0.85 : 0.42} />
              {few && span / Math.max(1, n - 1) > 59 && (
                <text className="pointLabel" textAnchor="middle" x={x(i)} y={y(v) - 11}>
                  {mode === "speed" ? num(v) : fmt(v)}
                </text>
              )}
            </g>
          ))}
          {trend.length > 0 && (
            <path
              d={monotone(trend)}
              fill="none"
              stroke="var(--brand)"
              strokeWidth="2"
              strokeLinejoin="round"
              strokeLinecap="round"
            />
          )}
          {cursor !== null && (
            <g className="cursor" style={{ transform: `translateX(${x(current)}px)` }}>
              <line y1="12" y2={height} stroke="var(--gray)" strokeDasharray="3 3" />
              <circle cy={y(values[current])} r="5" fill="var(--brand)" stroke="var(--surface)" strokeWidth="2" />
            </g>
          )}
        </svg>
        {cursor !== null && width > 520 && (
          <div
            className="tooltip"
            style={{ width: 238, left: x(current) + 255 < width ? x(current) + 14 : x(current) - 250 }}
          >
            <code>
              #{current + 1} · {stamp(hit.at)}
            </code>
            <div>
              {t(mode)}
              <b>{fmt(values[current])}</b>
            </div>
            {mode !== "inputLength" && input != null && (
              <div>
                {t("input")}
                <b>{num(input)} Token</b>
              </div>
            )}
            <div>
              {t("effort")}
              <b>{effort ?? "—"}</b>
            </div>
            <div>
              {t("keyLabel")}
              <b>{names.get(hit.key)}</b>
            </div>
          </div>
        )}
      </div>
      <div
        className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 border-t pt-3 text-xs tabular-nums text-muted-foreground"
        aria-live="polite"
      >
        <code>
          #{current + 1} · {stamp(hit.at)}
        </code>
        <b className="font-medium text-foreground">
          {t(mode)} {fmt(values[current])}
        </b>
        <span>
          {names.get(hit.key)}
          {effort && ` · ${effort}`}
        </span>
        {mode !== "inputLength" && input != null && (
          <span>
            {t("input")} {num(input)} Token
          </span>
        )}
        {few && <span className="ml-auto">{t("tooFew")}</span>}
      </div>
    </>
  );
}
export function Experience({
  model,
  keyId,
  select,
  models,
  names,
  userId,
}: {
  model: string;
  keyId?: string;
  select: Analysis["select"];
  models: string[];
  names: Map<string, string>;
  userId: string;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [selection, setMode] = useState<string>();
  const ref = useRef<HTMLDivElement>(null);
  const { data, error, isLoading, mutate, isValidating } = useSWR(
    ["model-samples", userId, model, keyId],
    () => api.getRecentModelUsage(model, keyId),
    { refreshInterval: 60000 },
  );
  const mode = selection ?? (data?.some((r) => r.ttft != null) ? "ttft" : "ttfb");
  const { measure } = metrics[mode];
  const valid = data?.filter((r) => Number.isFinite(measure(r))) ?? [];
  const recent = valid.slice(0, 100).reverse(),
    previous = valid.slice(100);
  useEffect(() => {
    ref.current?.scrollIntoView({
      behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth",
      block: "start",
    });
  }, [model]);
  return (
    <Card ref={ref} id="experience" className="min-w-0">
      <CardHeader className="gap-2 space-y-0 p-4 pb-0 md:p-5 md:pb-0">
        <div className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-2 sm:flex">
          <CardTitle className="shrink-0">{t("experience")}</CardTitle>
          <div className="col-span-2 row-start-2 min-w-0 sm:mr-auto [&>button]:max-w-full max-sm:[&>button]:w-full">
            <SearchPicker
              kind="model"
              name={t("analyzeModel")}
              options={models}
              value={model}
              set={(v) => select(v ?? null)}
            />
          </div>
          <Button
            variant="ghost"
            size="icon"
            className="col-start-2 row-start-1 shrink-0"
            aria-label={t("closeAnalysis")}
            onClick={() => select(null)}
          >
            <X />
          </Button>
        </div>
        <div className="sectionHead">
          <p className="sub">
            {t("lookback")} · {keyId === undefined ? t("allKeys") : names.get(keyId)}
            {recent.length > 0 && t("latestSamples", { n: recent.length, time: stamp(recent.at(-1)!.at) })}
          </p>
          <div className="hidden sm:block">
            <SegmentedControl
              value={mode}
              options={options}
              onChange={setMode}
              ariaLabel={t("metric")}
              label={(v) => t(v)}
            />
          </div>
          <div className="w-full sm:hidden">
            <Select value={mode} onValueChange={setMode}>
              <SelectTrigger aria-label={t("metric")}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {options.map((name) => (
                  <SelectItem key={name} value={name}>
                    {t(name)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
      </CardHeader>
      <CardContent className="p-4 pt-0 md:p-5 md:pt-0">
        {error ? (
          <QueryError onRetry={mutate} retrying={isValidating} />
        ) : isLoading ? (
          <Skeleton className="mt-3 h-60 w-full" />
        ) : recent.length ? (
          <Distribution
            key={`${model}-${keyId}-${mode}`}
            recent={recent}
            previous={previous}
            names={names}
            mode={mode}
          />
        ) : (
          <EmptyState variant="inline" title={t("noSamples")} description={t("tryOthers")} />
        )}
      </CardContent>
    </Card>
  );
}
