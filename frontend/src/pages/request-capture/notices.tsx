import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { TriangleAlert } from "lucide-react";
import { formatBytes } from "@/lib/format-bytes";
import type { CaptureGap, CaptureHeader } from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";

/** Something that is missing from the recording. */
export function MissingNote({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex gap-2 border border-dashed border-warning-border bg-warning-soft px-3 py-2 text-xs text-warning-foreground",
        className,
      )}
    >
      <TriangleAlert aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
      <span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
    </div>
  );
}

export function GapNote({
  gap,
  className,
}: {
  gap: CaptureGap;
  className?: string;
}) {
  const { t } = useTranslation();
  return (
    <MissingNote className={className}>
      <span className="font-medium">
        {t(`capture.gap.${gap.lane}`, {
          count: gap.segments,
          size: formatBytes(gap.bytes),
        })}
      </span>{" "}
      {t(`capture.gap.${gap.reason}`)}
    </MissingNote>
  );
}

export function GapNotes({ gaps }: { gaps: CaptureGap[] }) {
  return gaps.map((gap, index) => (
    <GapNote key={index} gap={gap} className="rounded-md" />
  ));
}

/** One side of a request or response. */
export function SidePanel({
  title,
  aside,
  children,
}: {
  title: string;
  aside?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="min-w-0 overflow-clip rounded-lg border bg-card">
      <h3 className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/30 px-3 py-2 text-sm font-medium">
        {title}
        {aside}
      </h3>
      {children}
    </section>
  );
}

export function EmptyNote({ children }: { children: ReactNode }) {
  return (
    <p className="px-3 py-6 text-center text-sm text-muted-foreground">
      {children}
    </p>
  );
}

function HeaderList({ headers }: { headers: CaptureHeader[] }) {
  const { t } = useTranslation();
  if (headers.length === 0)
    return <EmptyNote>{t("capture.headers.none")}</EmptyNote>;
  return (
    <dl className="divide-y font-mono text-xs">
      {headers.map(([name, value], index) => (
        <div
          key={index}
          className="grid gap-x-3 px-3 py-1.5 sm:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]"
        >
          <dt className="text-muted-foreground [overflow-wrap:anywhere]">
            {name}
          </dt>
          <dd className="[overflow-wrap:anywhere]">
            {value ?? (
              <span className="font-sans italic text-muted-foreground">
                {t("capture.headers.hidden")}
              </span>
            )}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export interface HeaderSide {
  title: string;
  headers: CaptureHeader[];
}

/** The headers of both sides, folded until somebody needs them. */
export function HeadersSection({
  of,
  sides,
}: {
  of: "request" | "response";
  sides: HeaderSide[];
}) {
  const { t } = useTranslation();
  return (
    <details className="rounded-lg border bg-card">
      <summary className="cursor-pointer rounded-lg px-3 py-2 text-sm font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
        {t(`capture.headers.${of}`)}
      </summary>
      <div
        className={cn(
          "grid border-t max-md:divide-y",
          sides.length > 1 && "md:grid-cols-2 md:divide-x",
        )}
      >
        {sides.map(({ title, headers }) => (
          <div key={title} className="min-w-0">
            <h4 className="border-b bg-muted/30 px-3 py-1.5 text-xs font-medium">
              {title}
            </h4>
            <HeaderList headers={headers} />
          </div>
        ))}
      </div>
    </details>
  );
}
