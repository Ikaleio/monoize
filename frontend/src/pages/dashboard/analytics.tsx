import { useTranslation } from "react-i18next";
import React, { useDeferredValue, useState, useMemo } from "react";
import { ArrowDown, ArrowUp, ArrowUpRight, ChevronDown, ChevronRight } from "lucide-react";
import { ModelBadge } from "@/components/ModelBadge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader, CardTitle, CardContent } from "@/components/ui/card";
import { EmptyState } from "@/components/ui/empty-state";
import { Skeleton } from "@/components/ui/skeleton";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableHeader, TableBody, TableRow, TableCell, TableHead, TableFooter } from "@/components/ui/table";
import { Experience, type Analysis } from "./experience";
import { Linked, Legend, Plot, Spark, type Line } from "./plots";
import { useCursor } from "./cursor";
import { formatNanoUsd } from "@/lib/exact-decimal";
import type { PersonalUsage, UsageBucket, UsageDrilldown, UsagePeriod } from "@/lib/api";
import { day, minute } from "@/lib/usage-window";
import { UsageDialog, type Detail } from "./usage-dialog";
import {
  buckets,
  change,
  costHistory,
  group,
  label,
  seriesColors,
  neutral,
  num,
  pct,
  short,
  stamp,
  stats,
  sum,
  swatches,
  usd,
  type Stats,
  type Period,
} from "./utils";
interface Scope {
  p: Period;
  rows: UsageBucket[];
  before: UsageBucket[];
  names: Map<string, string>;
  colors: Map<string, string>;
  show: (detail: Detail) => void;
}
const metrics = ["cost", "calls", "tokens", "rate"] as const;
const modes = [
  ["interval", "cumulative"],
  ["calls", "RPM"],
  ["interval", "TPM", "cumulative"],
  ["rate", "errors"],
];
const groupings = ["model", "key", "all"];
const currencyTick = (v: number) => "$" + (v >= 10000 ? short(v) : Number(v.toPrecision(3)));
const grade = (v: number) => (Number.isFinite(v) ? pct(v, 2) : "—");
function groupTotals(rows: UsageBucket[], p: Period, field: "model" | "key" | "all") {
  const items = Array.from(group(rows, field), ([id, list]) => ({ id, list, amount: stats(list).cost })).sort(
    (a, b) => b.amount - a.amount || a.id.localeCompare(b.id),
  );
  const combined = items.length > 5;
  const groups = items
    .slice(0, combined ? 4 : 5)
    .map(({ id, list }) => ({ id: id as string | null, bins: buckets(list, p) }));
  if (combined)
    groups.push({
      id: null,
      bins: buckets(
        items.slice(4).flatMap((s) => s.list),
        p,
      ),
    });
  return groups;
}
function Readout({
  lines,
  p,
  ratio,
  format,
  unit,
}: {
  lines: Line[];
  p: Period;
  ratio: boolean;
  format: (v: number) => string;
  unit: string;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const { at } = useCursor();
  const vals = lines[0].values.map((_, i) => {
    const data = lines.map((s) => s.values[i]).filter(Number.isFinite);
    return ratio ? (data.length ? Math.min(...data) : NaN) : sum(data);
  });
  const extreme = ratio ? Math.min(...vals.filter(Number.isFinite)) : Math.max(...vals),
    index = vals.indexOf(extreme);
  if (at !== null)
    return (
      <code>
        {label(p, at, true)} · {ratio ? t("minimum") : t("total")} {isFinite(vals[at]) ? format(vals[at]) : "—"}
      </code>
    );
  return (
    <code>
      {unit} · {ratio ? t("groupLow") : t("peak")}{" "}
      {index >= 0 ? `${format(extreme)} · ${label(p, index, true)}` : "—"}
    </code>
  );
}
function Overview({
  scope,
  totals,
  previous,
  history,
  by,
  setBy,
  metric,
  selectMetric,
  view,
  setView,
}: {
  scope: Scope;
  totals: Stats;
  previous: Stats;
  history: Stats[];
  by: string;
  setBy: (s: string) => void;
  metric: number;
  selectMetric: (i: number) => void;
  view: string;
  setView: (s: string) => void;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const { p, rows, names, colors, show } = scope;
  const [hidden, setHidden] = useState<string[]>([]);
  const len = (p.to - p.from) / minute;
  const mode = modes[metric].includes(view) ? view : modes[metric][0];
  const extra = [
    t("hourly", { price: usd((totals.cost * 60) / len) }),
    (totals.calls / len).toFixed(2) + " RPM",
    short(totals.tokens / len) + " TPM",
    t("failures", { n: num(totals.errors) }),
  ];
  const fmt = [(v: number) => usd(v), num, short, grade];
  const field = by === "model" ? "model" : by === "key" ? "key" : "all";
  const data = useMemo(() => groupTotals(rows, p, field), [rows, p, field]);
  const ratio = mode === "rate";
  const lines = data.map(({ id, bins }) => {
    const name =
      id == null ? t("other") : field === "all" ? t("overall") : field === "key" ? (names.get(id) ?? id) : id;
    const color = id == null ? neutral : (colors.get(id) ?? swatches[0]);
    let running = 0;
    const values = bins.map((b, i) => {
      const value = b[metrics[metric]];
      if (mode === "cumulative") return (running += value);
      if (mode === "errors") return b.errors;
      if (mode === "RPM" || mode === "TPM") return (value * minute) / (p.boundaries[i + 1] - p.boundaries[i]);
      if (ratio && b.calls < 5) return NaN;
      return value;
    });
    return { id, name, color, values, isModel: field === "model" && id !== null };
  });
  const visible = lines.filter((l) => !hidden.includes(l.name));
  const shown = visible.length ? visible : lines;
  const format = mode === "errors" ? num : mode === "RPM" ? (v: number) => v.toFixed(2) : fmt[metric];
  const unit =
    p.step < 60 * minute
      ? t("minutes", { n: p.step / minute })
      : p.step < day
        ? t("hours", { n: p.step / (60 * minute) })
        : t("daily");
  const title =
    mode === "errors"
      ? t("errors")
      : mode === "RPM" || mode === "TPM"
        ? mode
        : t(mode === "cumulative" ? "cumulativeTrend" : "trend", { metric: t(metrics[metric]) });
  function open(i?: number) {
    const from = i == null ? p.from : p.boundaries[i];
    const filters: UsageDrilldown = {
      from,
      to: i == null ? p.to : p.boundaries[i + 1],
      model: p.model,
      key: p.key,
      failed: mode === "errors",
    };
    if (field !== "all" && shown.length !== lines.length) {
      const exclude = shown.some((s) => s.id === null);
      const ids = lines.filter((l) => l.id !== null && shown.includes(l) !== exclude).map((l) => l.id);
      filters.series = JSON.stringify({ field, exclude, ids });
    }
    show({
      title: i == null ? t("filtered") : label(p, i, true),
      filters,
      sessionRange: { from: p.from, to: p.to, model: p.model },
    });
  }
  const toggle = (name: string) =>
    setHidden(
      hidden.includes(name) ? hidden.filter((h) => h !== name) : shown.length === 1 ? [] : hidden.concat(name),
    );
  return (
    <Card id="usage">
      <div className="kpis">
        {metrics.map((key, i) => {
          const value = totals[key],
            delta = change(value, previous[key], i === 3);
          return (
            <button
              key={key}
              aria-pressed={metric === i}
              onClick={() => {
                selectMetric(i);
                setView("");
              }}
            >
              <span className="metricLabel">{t(key)}</span>
              <strong>{i === 0 ? formatNanoUsd(totals.nano, 2) : fmt[i](value)}</strong>
              <span className="context">
                <span
                  title={t(p.previous < p.from - (p.to - p.from) ? "yesterday" : "previous")}
                  className={i === 3 && /^[+−]/.test(delta) ? (value > previous[key] ? "good" : "warn") : ""}
                >
                  {delta}
                </span>
                <span>{extra[i]}</span>
              </span>
              <Spark values={history.map((b) => (key === "rate" && b.calls < 5 ? NaN : b[key]))} />
            </button>
          );
        })}
      </div>
      <CardContent className="chartBody p-4 pb-0 md:p-5 md:pb-0">
        <div className="sectionHead">
          <div className="row">
            <CardTitle>{title}</CardTitle>
            <span className="sub">{unit}</span>
          </div>
          <div className="row controls">
            <Select value={by} onValueChange={setBy}>
              <SelectTrigger aria-label={t("groupBy")} className="w-auto gap-2">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {groupings.map((option) => (
                  <SelectItem key={option} value={option}>
                    {t(option)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <SegmentedControl
              options={modes[metric]}
              ariaLabel={t("view")}
              label={(v) => t(v)}
              value={mode}
              onChange={setView}
            />
          </div>
        </div>
        <Legend series={lines} hidden={hidden} toggle={toggle} />
        <Plot
          id={title}
          series={shown}
          p={p}
          ratio={ratio}
          kind={ratio ? "line" : metric === 1 || mode === "errors" ? "bar" : "area"}
          format={format}
          tick={metric === 0 ? currencyTick : mode === "RPM" ? (v) => String(+v.toFixed(2)) : short}
          open={open}
        />
        <div className="readout">
          <Readout
            lines={shown}
            p={p}
            ratio={ratio}
            format={format}
            unit={ratio ? t("minFive") : mode === "interval" || mode === "calls" ? unit : t(mode)}
          />
          <Button variant="link" size="sm" className="px-0" onClick={() => open()}>
            {t("requests")}
            <ArrowUpRight />
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
function Breakdown({
  fees,
  history,
  total,
  p,
  percent,
  setPercent,
}: {
  fees: boolean;
  history: Stats[];
  total: Stats;
  p: Period;
  percent: boolean;
  setPercent: (b: boolean) => void;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const { at } = useCursor(),
    field = fees ? "fees" : "usage";
  const title = t(fees ? "costParts" : "tokenParts");
  const fmt = fees ? (v: number) => usd(v) : short;
  const values = (at === null ? total : (history[at] ?? total))[field];
  const amount = sum(values);
  const lines = useMemo(() => {
    const parts = [t("cacheRead"), t("inputPlain"), t("cacheWrite"), t("output")];
    if (field === "fees" && total.fees[4] !== 0) parts.push(t("other"));
    return parts.map((name, i) => ({ name, color: swatches[i], values: history.map((s) => s[field][i]) }));
  }, [field, history, t, total]);
  const options = [t(fees ? "amount" : "volume"), t("share")];
  return (
    <Card className="min-w-0 p-4 md:p-5">
      <div className="sectionHead">
        <CardTitle>{title}</CardTitle>
        <SegmentedControl
          ariaLabel={title}
          options={options}
          value={options[+percent]}
          onChange={(v) => setPercent(v === options[1])}
        />
      </div>
      <Plot
        id={title}
        p={p}
        small
        series={lines}
        kind="bar"
        format={fmt}
        tick={fees ? currencyTick : short}
        percentage={percent}
      />
      <div className="breakdown">
        {lines.map((s, i) => (
          <div key={s.name}>
            <span>
              <i style={{ background: s.color }} />
              {s.name}
            </span>
            <b>{fmt(values[i])}</b>
            <span>{amount ? pct(values[i] / amount) : "—"}</span>
          </div>
        ))}
      </div>
    </Card>
  );
}
function UsageTable({
  scope,
  by,
  setBy,
  analysis,
}: {
  scope: Scope;
  by: string;
  setBy: (s: string) => void;
  analysis: Analysis;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const columns = ["cost", "delta", "calls", "input", "output", "cache", "perCall"].map((k) => t(k));
  const { rows, before, p, show, names, colors } = scope;
  const [expanded, expand] = useState<string[]>([]),
    [sort, sortBy] = useState(0),
    [ascending, setDir] = useState(false);
  const field = by === "key" ? "key" : "model";
  const total = stats(rows);
  const delta = total.nano - stats(before).nano;
  function ranked(a: UsageBucket[], b: UsageBucket[], key: "model" | "key") {
    const old = group(b, key),
      current = group(a, key);
    return [...new Set([...current.keys(), ...old.keys()])]
      .map((id) => {
        const list = current.get(id) ?? [],
          past = old.get(id) ?? [],
          s = stats(list);
        const numbers = [s.cost, s.cost - stats(past).cost, s.calls, s.input, s.output, s.cache, s.cost / s.calls];
        return { name: key === "key" ? (names.get(id) ?? id) : id, id, list, past, key, numbers, nano: s.nano };
      })
      .sort((a, b) => {
        const x = a.numbers[sort],
          y = b.numbers[sort];
        return !isFinite(x) ? 1 : !isFinite(y) ? -1 : ascending ? x - y : y - x;
      });
  }
  const [limit, setLimit] = useState(50);
  const items = ranked(rows, before, field);
  function row(item: (typeof items)[number], child = false, parent?: { id: string; name: string }) {
    const { name, id, list, past, numbers: v } = item,
      open = expanded.includes(id),
      cells = [
        formatNanoUsd(item.nano, 2),
        (v[1] > 0 ? "+" : "") + usd(v[1]),
        num(v[2]),
        short(v[3]),
        short(v[4]),
        isFinite(v[5]) ? pct(v[5]) : "—",
        isFinite(v[6]) ? usd(v[6], 3) : "—",
      ];
    const model = child ? field === "key" : field === "model";
    const toggle = () => expand(open ? expanded.filter((i) => i !== id) : expanded.concat(id));
    return (
      <React.Fragment key={id}>
        <TableRow className={child ? "child bg-muted/30" : ""}>
          <TableCell>
            <div className="flex items-center gap-1 sm:gap-2">
              {!child && (
                <>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-7 min-w-7"
                    aria-label={t("expand", { name })}
                    aria-expanded={open}
                    onClick={toggle}
                  >
                    {open ? <ChevronDown /> : <ChevronRight />}
                  </Button>
                  <i style={{ background: colors.get(id) }} />
                </>
              )}
              {model ? (
                <Button
                  data-model={name}
                  variant="ghost"
                  className="h-9 px-0 hover:bg-transparent"
                  aria-label={t("analyze", { name })}
                  onClick={() => {
                    if (analysis.inspect === id)
                      document.getElementById("experience")?.scrollIntoView({ behavior: "smooth" });
                    else analysis.select(id);
                  }}
                >
                  <ModelBadge model={name} className="max-sm:max-w-44" />
                </Button>
              ) : child ? (
                <code>{name}</code>
              ) : (
                <Button variant="link" className="px-0" onClick={toggle}>
                  {name}
                </Button>
              )}
            </div>
          </TableCell>
          {cells.map((text, i) => (
            <TableCell key={i} className={"col" + i}>
              {i === 0 ? (
                <span className="amount">
                  <span style={{ width: `${total.cost ? (100 * v[0]) / total.cost : 0}%` }} />
                  {text}
                </span>
              ) : i === 2 ? (
                <Button
                  variant="link"
                  className="px-0"
                  onClick={() =>
                    show({
                      title: parent ? parent.name + " / " + name : name,
                      filters: {
                        from: p.from,
                        to: p.to,
                        model: p.model,
                        key: p.key,
                        ...(parent ? { [field]: parent.id } : {}),
                        [item.key]: id,
                      },
                    })
                  }
                >
                  {text}
                </Button>
              ) : (
                text
              )}
            </TableCell>
          ))}
          <TableCell className="mini">
            <Spark color={child ? neutral : colors.get(id)} values={costHistory(list, p)} sync />
          </TableCell>
        </TableRow>
        {!child &&
          open &&
          ranked(list, past, field === "key" ? "model" : "key").map((r) => row(r, true, { name, id }))}
      </React.Fragment>
    );
  }
  return (
    <Card id="details" className="overflow-hidden">
      <CardHeader className="sectionHead flex-row space-y-0 p-4">
        <CardTitle>{t("details")}</CardTitle>
        <SegmentedControl
          ariaLabel={t("groupBy")}
          label={(v) => t(v)}
          options={["model", "key"]}
          value={by === "key" ? by : "model"}
          onChange={(v) => {
            expand([]);
            setBy(v);
          }}
        />
      </CardHeader>
      <Table className="usageTable details">
        <TableHeader>
          <TableRow>
            <TableHead>{t(field === "model" ? "modelLabel" : "keyLabel")}</TableHead>
            {columns.map((name, i) => (
              <TableHead key={i} className={"col" + i}>
                <Button
                  variant="link"
                  className="h-8 gap-1 px-0 text-muted-foreground"
                  onClick={() => {
                    setDir(i === sort ? !ascending : false);
                    sortBy(i);
                  }}
                >
                  {name}
                  {sort === i && (ascending ? <ArrowUp /> : <ArrowDown />)}
                </Button>
              </TableHead>
            ))}
            <TableHead className="mini">{t("costTrend")}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>{items.slice(0, limit).map((x) => row(x))}</TableBody>
        <TableFooter>
          <TableRow>
            <TableCell>{t("total")}</TableCell>
            <TableCell>{formatNanoUsd(total.nano, 2)}</TableCell>
            <TableCell className="col1">
              {delta > 0n ? "+" : ""}
              {formatNanoUsd(delta, 2)}
            </TableCell>
            <TableCell>{num(total.calls)}</TableCell>
            <TableCell className="col3">{short(total.input)}</TableCell>
            <TableCell className="col4">{short(total.output)}</TableCell>
            <TableCell className="col5">{isFinite(total.cache) ? pct(total.cache) : "—"}</TableCell>
            <TableCell className="col6">{usd(total.cost / total.calls, 3)}</TableCell>
            <TableCell className="mini" />
          </TableRow>
        </TableFooter>
      </Table>
      {items.length > limit && (
        <Button className="w-full" variant="ghost" onClick={() => setLimit(limit + 50)}>
          {t("more")}
        </Button>
      )}
    </Card>
  );
}
function Sessions({ items, scope }: { items: PersonalUsage["sessions"]; scope: Scope }) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [more, setMore] = useState(false);
  const { p, names } = scope;
  if (!items.length) return null;
  return (
    <Card id="sessions" className="overflow-hidden">
      <CardHeader className="sectionHead flex-row space-y-0 p-4">
        <div className="row">
          <CardTitle>{t("sessions")}</CardTitle>
          <span className="sub">{t("periodOnly")}</span>
        </div>
        {items.length > 5 && (
          <Button variant="ghost" size="sm" onClick={() => setMore(!more)}>
            {t(more ? "collapse" : "more")}
            <ChevronDown />
          </Button>
        )}
      </CardHeader>
      <Table className="usageTable sessions">
        <TableHeader>
          <TableRow>
            <TableHead>{t("session")}</TableHead>
            <TableHead>{t("keyLabel")}</TableHead>
            <TableHead className="col3">{t("primaryModel")}</TableHead>
            <TableHead className="col4">{t("start")}</TableHead>
            <TableHead className="col6">{t("duration")}</TableHead>
            <TableHead>{t("calls")}</TableHead>
            <TableHead>{t("cost")}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {items.slice(0, more ? 20 : 5).map(({ id, key, model, first, last, calls, cost }) => (
            <TableRow key={JSON.stringify([key, id])}>
              <TableCell>
                <Button
                  variant="link"
                  title={id}
                  className="px-0 text-primary"
                  onClick={() =>
                    scope.show({
                      title: id,
                      filters: { from: p.from, to: p.to, key, model: p.model, session: id },
                    })
                  }
                >
                  <code>{id.length > 12 ? id.slice(0, 10) + "…" : id}</code>
                  <ArrowUpRight className="hidden sm:block" />
                </Button>
              </TableCell>
              <TableCell>{names.get(key)}</TableCell>
              <TableCell className="col3">
                <ModelBadge model={model} />
              </TableCell>
              <TableCell className="col4">{stamp(first)}</TableCell>
              <TableCell className="col6">{t("minutes", { n: Math.ceil((last - first) / minute) })}</TableCell>
              <TableCell>{num(calls)}</TableCell>
              <TableCell>{formatNanoUsd(cost, 2)}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Card>
  );
}
interface AnalyticsProps {
  data: PersonalUsage & { period: UsagePeriod };
  names: Map<string, string>;
  userId: string;
  inspect: string | null;
  select: (id: string | null) => void;
  reset: () => void;
}
export function Analytics({ data, names, userId, inspect, select, reset }: AnalyticsProps) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [by, setBy] = useState("model");
  const [percent, setPercent] = useState(false);
  const [metric, setMetric] = useState(() => {
    try {
      const id = Number(localStorage.getItem("monoize-home-metric"));
      return metrics[id] ? id : 0;
    } catch {
      return 0;
    }
  });
  const [view, setView] = useState("");
  const [dialog, show] = useState<Detail>();
  // The two tables sit below the charts. Defer only their first mount, not
  // subsequent filter updates, so drill-downs always use the visible period.
  const tablesReady = useDeferredValue(true, false);
  const p = useMemo(() => ({ ...data.period, boundaries: data.boundaries }), [data.period, data.boundaries]);
  const { rows, before, history, total, previous } = useMemo(() => {
    const rows = data.buckets.filter((b) => b.bucket >= 0),
      before = data.buckets.filter((b) => b.bucket < 0);
    return { rows, before, history: buckets(rows, p), total: stats(rows), previous: stats(before) };
  }, [data.buckets, p]);
  const colors = useMemo(() => seriesColors(rows, by === "key" ? "key" : "model"), [rows, by]);
  const analysis: Analysis = { inspect, select };
  const scope = { p, rows, before, names, colors, show };
  function chooseMetric(index: number) {
    setMetric(index);
    try {
      localStorage.setItem("monoize-home-metric", String(index));
    } catch {
      /* Private browsing may disable storage. */
    }
  }
  return (
    <>
      {rows.length ? (
        <Linked key={JSON.stringify([p.model, p.key, p.step, history.length, by])}>
          <Overview
            scope={scope}
            totals={total}
            previous={previous}
            history={history}
            by={by}
            setBy={setBy}
            metric={metric}
            selectMetric={chooseMetric}
            view={view}
            setView={setView}
          />
          <div className="pair" id="composition">
            {[false, true].map((fees) => (
              <Breakdown
                key={+fees}
                fees={fees}
                history={history}
                total={total}
                p={p}
                percent={percent}
                setPercent={setPercent}
              />
            ))}
          </div>
          {tablesReady ? (
            <UsageTable scope={scope} by={by} setBy={setBy} analysis={analysis} />
          ) : (
            <Skeleton className="h-72 w-full" />
          )}
        </Linked>
      ) : (
        <EmptyState
          title={t("empty")}
          action={
            <Button variant="outline" onClick={reset}>
              {t("reset")}
            </Button>
          }
        />
      )}
      {inspect !== null && (
        <Experience
          model={inspect}
          keyId={p.key}
          select={select}
          models={data.models}
          names={names}
          userId={userId}
        />
      )}
      {tablesReady && <Sessions scope={scope} items={data.sessions} />}
      {dialog && <UsageDialog detail={dialog} names={names} userId={userId} close={() => show(undefined)} />}
    </>
  );
}
