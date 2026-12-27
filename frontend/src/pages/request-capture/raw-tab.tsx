import { useContext, useDeferredValue, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { Check, Copy, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import { toastApiError } from "@/lib/api-error";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import { formatBytes } from "@/lib/format-bytes";
import { loadCaptureText } from "@/lib/request-captures";
import {
  clipOf,
  type CaptureCall,
  type CaptureDetail,
  type CaptureLane,
  type Clip,
  type Json,
} from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";
import { JsonLeaf, JsonName } from "./json-tree";
import { EmptyNote, GapNote, MissingNote } from "./notices";
import {
  hasClip,
  laneText,
  rawRows,
  rowText,
  type JsonLine,
  type RawRow,
} from "./raw-rows";
import { SearchContext } from "./search-context";
import { Stepper } from "./stepper";
import { Marked, TextValue } from "./text-value";
import { useCaptureTarget } from "./use-capture-view";

/** JSON on one line. Only for frames, which are known to be small here. */
function InlineJson({ value }: { value: Json }) {
  if (value === null || typeof value !== "object" || clipOf(value)) {
    return <JsonLeaf value={value} escaped />;
  }
  const array = Array.isArray(value);
  return (
    <>
      {array ? "[" : "{"}
      {Object.entries(value).map(([key, item], index) => (
        <span key={key}>
          {index > 0 ? ", " : null}
          {array ? null : <JsonName name={key} />}
          <InlineJson value={item} />
        </span>
      ))}
      {array ? "]" : "}"}
    </>
  );
}

/** The data of a frame that is no JSON stays the text that it was. */
function FrameData({ data }: { data: Json }) {
  if (typeof data === "string" || clipOf(data))
    return <TextValue value={data as string | Clip} />;
  return <InlineJson value={data} />;
}

function FrameTime({ t }: { t: number }) {
  return (
    <span className="mr-2 select-none tabular-nums text-muted-foreground">
      {(t / 1000).toFixed(3)} s
    </span>
  );
}

function LineRow({ line }: { line: JsonLine }) {
  return (
    <div
      style={{ paddingLeft: `${line.indent * 2}ch` }}
      className="[overflow-wrap:anywhere]"
    >
      {line.name === null ? null : <JsonName name={line.name} />}
      {"bracket" in line.value ? (
        <span className="text-muted-foreground">{line.value.bracket}</span>
      ) : (
        <JsonLeaf value={line.value.leaf} escaped />
      )}
      {line.comma ? "," : null}
    </div>
  );
}

function RowContent({ row }: { row: RawRow }) {
  const { t } = useTranslation();
  switch (row.kind) {
    case "line":
      return <LineRow line={row} />;
    case "head":
    case "frame":
      return (
        <div
          className={cn(
            "[overflow-wrap:anywhere]",
            row.kind === "frame" ? "border-b py-1" : "pt-1",
          )}
        >
          <FrameTime t={row.frame.t} />
          {row.frame.event ? (
            <span className="mr-2 font-semibold">
              <Marked text={row.frame.event} />
            </span>
          ) : null}
          {row.kind === "frame" ? <FrameData data={row.frame.data} /> : null}
        </div>
      );
    case "gap":
      return <GapNote gap={row.gap} className="my-1 rounded-md font-sans" />;
    case "omitted":
      return (
        <MissingNote className="my-1 rounded-md font-sans">
          {t("capture.timeline.omitted", { count: row.count })}
        </MissingNote>
      );
    case "end":
      return (
        <MissingNote className="my-1 rounded-md font-sans">
          {t("capture.incomplete.description")}
        </MissingNote>
      );
  }
}

function CopyLane({
  detail,
  lane,
  call,
}: {
  detail: CaptureDetail;
  lane: CaptureLane;
  call: CaptureCall | null;
}) {
  const { t } = useTranslation();
  const target = useCaptureTarget();
  const { copied, copy } = useCopyToClipboard();
  const [loading, setLoading] = useState(false);
  const copyAll = async () => {
    setLoading(true);
    try {
      const text = await laneText(
        detail,
        lane,
        call,
        (ref) => loadCaptureText(target, ref),
        {
          notRecorded: (clip) =>
            `[${t("capture.text.omitted", { size: formatBytes(clip.chars) })}]`,
          gap: (gap) =>
            `[${t(`capture.gap.${gap.lane}`, { count: gap.segments, size: formatBytes(gap.bytes) })}]`,
          omitted: (count) => `[${t("capture.timeline.omitted", { count })}]`,
          end: `[${t("capture.incomplete.description")}]`,
        },
      );
      await copy(text);
    } catch (error) {
      toastApiError(error, t);
    } finally {
      setLoading(false);
    }
  };
  return (
    <Button
      type="button"
      variant="outline"
      disabled={loading}
      onClick={() => void copyAll()}
    >
      {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
      {t(loading ? "common.loading" : copied ? "common.copied" : "common.copy")}
    </Button>
  );
}

function rowHasClip(row: RawRow): boolean {
  if (row.kind === "line")
    return "leaf" in row.value && clipOf(row.value.leaf) !== null;
  return row.kind === "frame" && hasClip(row.frame.data);
}

interface LaneViewProps {
  detail: CaptureDetail;
  lane: CaptureLane;
  call: CaptureCall | null;
  query: string;
}

function LaneView({ detail, lane, call, query }: LaneViewProps) {
  const { t } = useTranslation();
  const scrollParent = useContext(DashboardScrollParentContext);
  const list = useRef<VirtuosoHandle>(null);
  const rows = useMemo(() => rawRows(detail, lane, call), [detail, lane, call]);
  const clipped = useMemo(() => rows.some(rowHasClip), [rows]);
  const searching = query !== "";
  const texts = useMemo(
    () => (searching ? rows.map((row) => rowText(row).toLowerCase()) : []),
    [rows, searching],
  );
  const matches = useMemo(() => {
    const needle = query.toLowerCase();
    return texts.flatMap((text, index) =>
      text.includes(needle) ? [index] : [],
    );
  }, [texts, query]);
  // A position belongs to one search. The next search starts before its first match again.
  const [at, setAt] = useState({ query, position: null as number | null });
  const position =
    at.query === query && at.position !== null && at.position < matches.length
      ? at.position
      : null;
  const goTo = (next: number) => {
    setAt({ query, position: next });
    list.current?.scrollToIndex({ index: matches[next], align: "center" });
  };
  const current = position === null ? -1 : matches[position];

  return (
    <SearchContext.Provider value={query}>
      {searching ? (
        <div className="sticky -top-1 z-10 flex flex-wrap items-center justify-between gap-2 rounded-t-lg border-b bg-muted px-3 py-1 md:top-0">
          <span className="text-xs text-muted-foreground">
            {clipped ? t("capture.raw.clipped") : null}
          </span>
          <Stepper
            label={t("capture.raw.matches")}
            position={position}
            total={matches.length}
            onChange={goTo}
          />
        </div>
      ) : null}
      {rows.length === 0 ? (
        <EmptyNote>{t("capture.raw.empty")}</EmptyNote>
      ) : null}
      {rows.length > 0 && scrollParent ? (
        <div className="py-2 font-mono text-xs leading-relaxed">
          <Virtuoso
            ref={list}
            customScrollParent={scrollParent}
            data={rows}
            increaseViewportBy={400}
            itemContent={(index, row) => (
              <div className={cn("px-3", index === current && "bg-accent")}>
                <RowContent row={row} />
              </div>
            )}
          />
        </div>
      ) : null}
    </SearchContext.Provider>
  );
}

interface RawTabProps {
  detail: CaptureDetail;
  call: CaptureCall | null;
  lanes: CaptureLane[];
  lane: CaptureLane;
  onLane: (lane: CaptureLane) => void;
}

/** One stored part of the capture as it is, without any interpretation. */
export function RawTab({ detail, call, lanes, lane, onLane }: RawTabProps) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const search = useDeferredValue(query.trim());
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          value={lane}
          onValueChange={(value) => onLane(value as CaptureLane)}
        >
          <SelectTrigger className="sm:w-64" aria-label={t("capture.raw.part")}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {lanes.map((value) => (
              <SelectItem key={value} value={value}>
                {t(`capture.lane.${value}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="relative min-w-0 flex-[1_1_12rem]">
          <Search
            aria-hidden="true"
            className="absolute left-3 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input
            type="search"
            className="pl-9"
            value={query}
            placeholder={t("capture.raw.search")}
            aria-label={t("capture.raw.search")}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
        <CopyLane
          key={`${lane}${call?.number}`}
          detail={detail}
          lane={lane}
          call={call}
        />
      </div>
      <div className="rounded-lg border bg-card">
        <LaneView
          key={`${lane}${call?.number}`}
          detail={detail}
          lane={lane}
          call={call}
          query={search}
        />
      </div>
    </div>
  );
}
