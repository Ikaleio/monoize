import { useTranslation } from "react-i18next";
import React, { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Cursor, useCursor } from "./cursor";
import { monotone, niceStep, type Point } from "./curve";
import { label, pct, short, sum, timeTicks, type Period } from "./utils";
import { ModelIcon } from "@/components/ModelIcon";

export type Line = { name: string; color: string; values: number[]; isModel?: boolean };
export function Linked({ children }: { children: React.ReactNode }) {
  const [position, set] = useState({ at: null as number | null, source: "" });
  return (
    <Cursor.Provider
      value={{
        ...position,
        move: (at, source) => set((old) => (old.at === at && old.source === source ? old : { at, source })),
      }}
    >
      {children}
    </Cursor.Provider>
  );
}
function paths(values: number[], x: (i: number) => number, y: (v: number) => number) {
  const runs: Point[][] = [];
  values.forEach((v, i) => {
    if (!isFinite(v)) return;
    if (!i || !isFinite(values[i - 1])) runs.push([]);
    runs.at(-1)!.push([x(i), y(v)]);
  });
  return runs;
}
export function Spark({
  values,
  color = "currentColor",
  sync = false,
}: {
  values: number[];
  color?: string;
  sync?: boolean;
}) {
  const { at } = useCursor();
  const w = 208,
    h = 30;
  const all = values.filter(Number.isFinite),
    low = Math.min(...all),
    high = Math.max(...all);
  const x = (i: number) => (i * w) / Math.max(1, values.length - 1),
    y = (v: number) => (high === low ? h * 0.5 : h - 2 - ((h - 4) * (v - low)) / (high - low));
  return (
    <svg className="spark" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
      {paths(values, x, y).map((run, i) =>
        run.length === 1 ? (
          <circle key={i} cx={run[0][0]} cy={run[0][1]} r={1.65} fill={color} />
        ) : (
          <path
            key={i}
            d={monotone(run)}
            stroke={color}
            fill="none"
            strokeWidth={1.4}
            vectorEffect="non-scaling-stroke"
          />
        ),
      )}
      {sync && at !== null && isFinite(values[at]) && <circle cx={x(at)} cy={y(values[at])} r="3" fill={color} />}
    </svg>
  );
}
export function Legend({
  series,
  hidden,
  toggle,
}: {
  series: Line[];
  hidden: string[];
  toggle: (s: string) => void;
}) {
  return (
    <div className="legend">
      {series.map((s) => (
        <button key={s.name} aria-pressed={!hidden.includes(s.name)} onClick={() => toggle(s.name)}>
          <i style={{ background: s.color }} />
          {s.isModel && <ModelIcon model={s.name} className="size-3.5 shrink-0" />}
          {s.name}
        </button>
      ))}
    </div>
  );
}
type PlotProps = {
  id: string;
  series: Line[];
  kind?: "bar" | "area" | "line";
  percentage?: boolean;
  ratio?: boolean;
  small?: boolean;
  format?: (n: number) => string;
  tick?: (n: number) => string;
  open?: (i: number) => void;
} & ({ p: Period; axis?: never } | { axis: (i: number, full: boolean) => string; p?: never });
export function Plot({
  id,
  series,
  p,
  kind = "area",
  percentage = false,
  ratio = false,
  small = false,
  format = short,
  tick = short,
  open,
  axis,
}: PlotProps) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const { at, source, move } = useCursor();
  useLayoutEffect(() => {
    const el = box.current!;
    const measure = () => setWidth(el.clientWidth);
    measure();
    const r = new ResizeObserver(measure);
    r.observe(el);
    return () => r.disconnect();
  }, []);
  const n = series[0]?.values.length ?? 0,
    bar = kind === "bar",
    stack = kind !== "line";
  const h = small ? 139 : width < 540 ? 197 : 244;
  const w = Math.max(1, width - (small ? 48 : 58) - 3),
    top = 9;
  const x = useCallback(
    (i: number) => 3 + (bar ? ((i + 0.5) * w) / n : n === 1 ? w / 2 : (i * w) / (n - 1)),
    [bar, w, n],
  );
  const title = (i: number, full = false) => (axis ? axis(i, full) : label(p, i, full));
  const spacing = small ? 78 : 110;
  const index = at !== null && at < n ? at : null;
  const graph = useMemo(() => {
    const floor = Array<number>(n).fill(0),
      totals = floor.map((_, i) => sum(series.map((s) => s.values[i] || 0)));
    const layers = series.map((s) => {
      const low = floor.slice(),
        values = s.values.map((v, i) => (percentage && totals[i] ? v / totals[i] : v));
      const high = values.map((v, i) => (stack ? (floor[i] += v) : v));
      return { ...s, values, low, high };
    });
    const data = layers.flatMap((s) => s.high).filter(Number.isFinite);
    const gap = percentage
      ? 0.25
      : ratio
        ? Math.min(0.25, niceStep(Math.max(0.002, 1 - Math.min(1, ...data)) / 4))
        : niceStep(Math.max(0, ...data) / 4);
    const high = percentage || ratio ? 1 : gap * Math.max(1, Math.ceil(Math.max(0, ...data) / gap - 1e-9));
    const count = percentage || ratio ? 4 : Math.round(high / gap),
      low = ratio ? 1 - gap * 4 : 0;
    const y = (v: number) => top + (h - top) * (1 - (v - low) / (high - low));
    const ticks = Array.from({ length: count + 1 }, (_, i) => low + i * gap);
    const slots = Math.min(n, Math.max(2, Math.min(7, Math.floor(w / spacing) + 1)));
    const positions = p
      ? timeTicks(p, slots)
      : Array.from({ length: slots }, (_, i) => Math.round(((n - 1) * i) / Math.max(1, slots - 1)));
    const bw = Math.min(14, (w / n) * (n > 70 ? 0.76 : 0.62));
    // One stroked path per series instead of a DOM node for each segment of every bar.
    const content =
      w <= 1 ? null : bar ? (
        layers.map((layer) => (
          <path
            key={layer.name}
            stroke={layer.color}
            strokeWidth={bw}
            opacity=".82"
            fill="none"
            d={layer.high
              .map((v, i) =>
                v === layer.low[i] ? "" : `M${x(i).toFixed(2)} ${y(v).toFixed(2)}V${y(layer.low[i]).toFixed(2)}`,
              )
              .join("")}
          />
        ))
      ) : (
        <>
          {stack &&
            layers.map((s) => (
              <path
                key={s.name}
                d={
                  monotone(s.high.map((v, i): Point => [x(i), y(v)])) +
                  monotone(s.low.map((v, i): Point => [x(i), y(v)]).reverse(), false) +
                  "Z"
                }
                fill={s.color}
                fillOpacity={series.length === 1 ? 0.105 : 0.22}
              />
            ))}
          {[...layers].reverse().map((s) => (
            <g key={s.name}>
              {paths(s.high, x, y).map((run, i) =>
                run.length === 1 ? (
                  <circle key={i} cx={run[0][0]} cy={run[0][1]} r={2} fill={s.color} />
                ) : (
                  <path
                    key={i}
                    d={monotone(run)}
                    fill="none"
                    stroke={s.color}
                    strokeWidth={stack ? 1.55 : 1.8}
                    strokeLinecap="round"
                  />
                ),
              )}
            </g>
          ))}
        </>
      );
    return { layers, totals, ticks, positions, y, gap, content };
  }, [series, w, h, n, bar, stack, spacing, x, percentage, ratio, p]);
  const select = (e: React.PointerEvent | React.MouseEvent) =>
    Math.min(
      n - 1,
      Math.max(
        0,
        Math.round(
          ((e.clientX - box.current!.getBoundingClientRect().left - 3) / w) * (bar ? n : n - 1) - (bar ? 0.5 : 0),
        ),
      ),
    );
  const px = x(index ?? 0),
    tipW = Math.min(256, width - 6);
  const clear = () => move(null, "");
  return (
    <div
      className={"plot" + (open ? " clickable" : "")}
      ref={box}
      role="slider"
      tabIndex={0}
      aria-label={id}
      aria-valuemin={0}
      aria-valuemax={n - 1}
      aria-valuenow={index ?? n - 1}
      aria-valuetext={title(index ?? n - 1, true)}
      onPointerMove={(e) => {
        if (e.pointerType === "mouse" || e.buttons) move(select(e), id);
      }}
      onPointerDown={(e) => move(select(e), id)}
      onPointerLeave={clear}
      onBlur={clear}
      onClick={(e) => {
        if (open && e.detail > 0) open(select(e));
      }}
      onKeyDown={(e) => {
        const current = index ?? n - 1;
        const next = (
          { ArrowLeft: current - 1, ArrowRight: current + 1, Home: 0, End: n - 1 } as Record<string, number>
        )[e.key];
        if (next != null) {
          e.preventDefault();
          move(Math.max(0, Math.min(n - 1, next)), id);
        } else if (e.key === "Escape") clear();
        else if (e.key === "Enter" && open) open(current);
      }}
    >
      <svg width="100%" height={h + 29} aria-hidden="true">
        {graph.ticks.map((v, i) => (
          <g key={i}>
            <line x1={3} x2={w + 3} y1={graph.y(v)} y2={graph.y(v)} stroke="var(--edge)" opacity={i ? 0.66 : 1} />
            <text x={w + 11} y={graph.y(v) + 4}>
              {percentage ? pct(v, 0) : ratio ? pct(v, graph.gap < 0.01 ? 2 : 0) : tick(v)}
            </text>
          </g>
        ))}
        {graph.positions.map((i) => (
          <text key={i} y={h + 22} x={x(i)} textAnchor={x(i) < 25 ? "start" : x(i) > w - 22 ? "end" : "middle"}>
            {title(i)}
          </text>
        ))}
        {graph.content}
        {index !== null && (
          <g className="cursor" style={{ transform: `translateX(${px}px)` }}>
            <line y1={top} y2={h} stroke="currentColor" strokeOpacity=".55" strokeDasharray="3 3" />
            {!bar &&
              graph.layers.map(
                (s) =>
                  isFinite(s.high[index]) && (
                    <circle
                      key={s.name}
                      cy={graph.y(s.high[index])}
                      r="4"
                      fill={s.color}
                      stroke="var(--surface)"
                      strokeWidth="2"
                    />
                  ),
              )}
          </g>
        )}
      </svg>
      {index !== null && source === id && (
        <div
          className="tooltip"
          style={{ width: tipW, left: px + tipW + 14 < width ? px + 14 : Math.max(0, px - tipW - 14) }}
        >
          <code>{title(index, true)}</code>
          {graph.layers.map((s) => (
            <div key={s.name}>
              <i style={{ background: s.color }} />
              {s.isModel && <ModelIcon model={s.name} className="size-3.5 shrink-0" />}
              {s.name}
              <b>
                {!isFinite(s.values[index]) ? "—" : percentage ? pct(s.values[index]) : format(s.values[index])}
              </b>
            </div>
          ))}
          {stack && series.length > 1 && (
            <div className="tipTotal">
              {t("total")}
              <b>{format(graph.totals[index])}</b>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
