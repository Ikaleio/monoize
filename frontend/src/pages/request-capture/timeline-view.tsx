import { useContext, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { Hourglass } from "lucide-react";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import type { CaptureCall, CaptureDetail } from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";
import { JsonTree } from "./json-tree";
import { EmptyNote, GapNote, MissingNote } from "./notices";
import { Stepper } from "./stepper";
import { JsonText } from "./text-value";
import {
  buildTimeline,
  framePreview,
  type Side,
  type TimelineRow,
} from "./timeline";

const seconds = (ms: number) => `${(ms / 1000).toFixed(3)} s`;
const shortSeconds = (ms: number) => (ms / 1000).toFixed(1);

const isMark = ({ kind }: TimelineRow) =>
  kind === "gap" || kind === "pause" || kind === "omitted" || kind === "end";

/** One moment: the time, then one column per side. Narrow screens put both sides into one column. */
function Line({
  t,
  side,
  twoSides,
  children,
}: {
  t: number;
  /** Without a side the content belongs to both. */
  side?: Side;
  twoSides: boolean;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "grid grid-cols-[4.75rem_minmax(0,1fr)] items-start gap-x-2 border-b px-3 py-1",
        twoSides && "md:grid-cols-[4.75rem_minmax(0,1fr)_minmax(0,1fr)]",
      )}
    >
      <span className="pt-1 text-right font-mono text-xs tabular-nums text-muted-foreground">
        {seconds(t)}
      </span>
      <div
        className={cn(
          "min-w-0",
          twoSides && !side && "md:col-span-2",
          twoSides && side === "client" && "md:col-start-3",
        )}
      >
        {children}
      </div>
    </div>
  );
}

interface FrameLineProps {
  row: Extract<TimelineRow, { kind: "frame" }>;
  twoSides: boolean;
  open: boolean;
  onToggle: () => void;
}

function FrameLine({ row, twoSides, open, onToggle }: FrameLineProps) {
  const { t } = useTranslation();
  const preview = framePreview(row.frame);
  return (
    <>
      <Line t={row.t} side={row.side} twoSides={twoSides}>
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={open}
          className={cn(
            "flex w-full min-w-0 items-baseline gap-2 rounded-sm px-1.5 py-1 text-left text-xs hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
            open && "bg-accent",
          )}
        >
          {twoSides ? (
            <span
              className={cn(
                "shrink-0 font-medium md:sr-only",
                row.side === "upstream" ? "text-info" : "text-foreground",
              )}
            >
              {t(`capture.side.${row.side}`)}
            </span>
          ) : null}
          {preview.label ? (
            <span className="max-w-[60%] shrink-0 truncate font-mono text-muted-foreground">
              {preview.label}
            </span>
          ) : null}
          <span
            className={cn(
              "truncate whitespace-pre font-mono",
              !preview.content && "text-muted-foreground",
            )}
          >
            {preview.json ? <JsonText text={preview.text} /> : preview.text}
          </span>
        </button>
      </Line>
      {open ? (
        <div className="border-b bg-muted/40 px-3 py-2 font-mono text-xs leading-relaxed">
          {row.frame.event ? (
            <p className="pl-4 text-muted-foreground [overflow-wrap:anywhere]">
              event: {row.frame.event}
            </p>
          ) : null}
          <JsonTree value={row.frame.data} openDepth={8} />
        </div>
      ) : null}
    </>
  );
}

function MarkLine({
  row,
  twoSides,
}: {
  row: Exclude<TimelineRow, { kind: "frame" }>;
  twoSides: boolean;
}) {
  const { t } = useTranslation();
  switch (row.kind) {
    case "attempt":
      return (
        <Line t={row.t} twoSides={twoSides}>
          <p className="px-1.5 py-1 text-xs font-medium">
            {t("capture.timeline.attempt", { number: row.number })}
          </p>
        </Line>
      );
    case "pause":
      return (
        <Line t={row.t} twoSides={twoSides}>
          <p className="flex items-center gap-2 rounded-md bg-info-soft px-2.5 py-2 text-xs font-medium text-info-foreground">
            <Hourglass aria-hidden="true" className="size-3.5 shrink-0" />
            {t(
              row.hasGap
                ? "capture.timeline.pauseWithGap"
                : "capture.timeline.pause",
              {
                seconds: shortSeconds(row.until - row.t),
              },
            )}
          </p>
        </Line>
      );
    case "gap":
      return (
        <Line t={row.t} side={row.side} twoSides={twoSides}>
          <GapNote gap={row.gap} className="rounded-md" />
        </Line>
      );
    case "omitted":
      return (
        <Line t={row.t} side={row.side} twoSides={twoSides}>
          <MissingNote className="rounded-md">
            {t("capture.timeline.omitted", { count: row.count })}
          </MissingNote>
        </Line>
      );
    case "end":
      return (
        <Line t={row.t} twoSides={twoSides}>
          <MissingNote className="rounded-md">
            {t("capture.incomplete.description")}
          </MissingNote>
        </Line>
      );
  }
}

interface TimelineViewProps {
  detail: CaptureDetail;
  call: CaptureCall | null;
  twoSides: boolean;
}

/** Everything that came from the upstream and went to the client, in the order of time. */
export function TimelineView({ detail, call, twoSides }: TimelineViewProps) {
  const { t } = useTranslation();
  const scrollParent = useContext(DashboardScrollParentContext);
  const list = useRef<VirtuosoHandle>(null);
  const rows = useMemo(() => buildTimeline(detail, call), [detail, call]);
  const marks = useMemo(
    () => rows.flatMap((row, index) => (isMark(row) ? [index] : [])),
    [rows],
  );
  const [mark, setMark] = useState<number | null>(null);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());

  const toggle = (id: string) => {
    const next = new Set(open);
    if (!next.delete(id)) next.add(id);
    setOpen(next);
  };
  const goTo = (position: number) => {
    setMark(position);
    list.current?.scrollToIndex({ index: marks[position], align: "center" });
  };

  return (
    <section className="rounded-lg border bg-card">
      <div className="sticky -top-1 z-10 rounded-t-lg border-b bg-card md:top-0">
        <div className="flex min-h-11 flex-wrap items-center justify-between gap-x-2 px-3 py-1.5">
          <h3 className="text-sm font-medium">{t("capture.timeline.title")}</h3>
          {marks.length > 0 ? (
            <Stepper
              label={t("capture.timeline.marks")}
              position={mark}
              total={marks.length}
              onChange={goTo}
            />
          ) : null}
        </div>
        {twoSides ? (
          <div className="hidden grid-cols-[4.75rem_minmax(0,1fr)_minmax(0,1fr)] gap-x-2 border-t bg-muted px-3 py-1.5 text-xs font-medium text-muted-foreground md:grid">
            <span className="text-right">{t("capture.timeline.time")}</span>
            <span className="px-1.5">{t("capture.answer.fromUpstream")}</span>
            <span className="px-1.5">{t("capture.answer.toClient")}</span>
          </div>
        ) : null}
      </div>
      <div>
        {rows.length === 0 ? (
          <EmptyNote>{t("capture.answer.nothing")}</EmptyNote>
        ) : null}
        {rows.length > 0 && scrollParent ? (
          <Virtuoso
            ref={list}
            customScrollParent={scrollParent}
            data={rows}
            increaseViewportBy={400}
            itemContent={(index, row) => (
              <div
                className={cn(
                  mark !== null && marks[mark] === index && "bg-accent",
                )}
              >
                {row.kind === "frame" ? (
                  <FrameLine
                    row={row}
                    twoSides={twoSides}
                    open={open.has(row.id)}
                    onToggle={() => toggle(row.id)}
                  />
                ) : (
                  <MarkLine row={row} twoSides={twoSides} />
                )}
              </div>
            )}
          />
        ) : null}
      </div>
    </section>
  );
}
