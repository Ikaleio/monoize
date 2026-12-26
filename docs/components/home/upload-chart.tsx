import Link from "next/link";
import { cn } from "@/lib/cn";
import type { ChartContent } from "@/lib/home-content";
import measurement from "@/lib/upload-measurement.json";

const { full, delta } = measurement;
const max = 280_000;
const ticks = [0, 100_000, 200_000];

const kilobytes = (bytes: number) => `${Math.round(bytes / 1000)} KB`;
const megabytes = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;
const sum = (values: number[]) =>
  values.reduce((total, value) => total + value, 0);

/** Bytes sent upstream on every round of one measured task. The numbers come from artifacts/landing-measurement. */
export function UploadChart({
  content,
  setupUrl,
}: {
  content: ChartContent;
  setupUrl: string;
}) {
  const series = [
    {
      label: content.full,
      value: megabytes(sum(full)),
      swatch: "bg-fd-foreground/15",
    },
    {
      label: content.delta,
      value: megabytes(sum(delta)),
      swatch: "bg-fd-primary",
    },
  ];

  return (
    <figure className="flex flex-col rounded-xl border border-black/10 bg-fd-background p-4 text-fd-foreground shadow-2xl shadow-black/25 sm:p-6 dark:border-white/10">
      <div className="flex flex-col justify-between gap-x-12 gap-y-5 sm:flex-row sm:items-start">
        <div className="max-w-sm">
          <h2 className="font-display text-xl font-semibold">
            {content.title}
          </h2>
          <p className="mt-1 text-sm text-pretty text-fd-muted-foreground">
            {content.text}
          </p>
        </div>
        <dl className="flex shrink-0 gap-x-8">
          {series.map((item) => (
            <div key={item.label} className="flex flex-col-reverse justify-end">
              <dt className="flex items-center gap-2 text-sm text-fd-muted-foreground">
                <span
                  className={cn("size-2.5 shrink-0 rounded-[3px]", item.swatch)}
                />
                {item.label}
              </dt>
              <dd className="font-display text-2xl font-semibold tabular-nums sm:text-3xl">
                {item.value}
              </dd>
            </div>
          ))}
        </dl>
      </div>

      <div className="relative mt-6 min-h-52 flex-1 sm:min-h-60" aria-hidden>
        {ticks.map((tick) => (
          <div
            key={tick}
            className="absolute inset-x-0 border-t border-fd-border"
            style={{ bottom: `${(tick / max) * 100}%` }}
          >
            {tick > 0 && (
              <span className="absolute start-0 top-1 text-xs text-fd-muted-foreground tabular-nums">
                {kilobytes(tick)}
              </span>
            )}
          </div>
        ))}
        <div className="absolute inset-0 flex items-end gap-px ps-12 sm:gap-1 sm:ps-16">
          {full.map((bytes, round) => (
            <div
              key={round}
              className="group relative flex h-full flex-1 items-end"
            >
              <div
                className="chart-bar absolute inset-x-0 bottom-0 rounded-t-[2px] bg-fd-foreground/15 transition-colors group-hover:bg-fd-foreground/30"
                style={{
                  height: `${(bytes / max) * 100}%`,
                  animationDelay: `${round * 25}ms`,
                }}
              />
              <div
                className="chart-bar absolute inset-x-0 bottom-0 rounded-t-[2px] bg-fd-primary"
                style={{
                  height: `${(delta[round] / max) * 100}%`,
                  animationDelay: `${round * 25}ms`,
                }}
              />
            </div>
          ))}
        </div>
      </div>
      <div className="mt-2 flex justify-between ps-12 text-xs text-fd-muted-foreground sm:ps-16">
        <span>{content.firstRound}</span>
        <span>{content.lastRound.replace("{n}", String(full.length))}</span>
      </div>

      <figcaption className="mt-5 border-t pt-4 text-sm leading-relaxed text-pretty text-fd-muted-foreground">
        {content.caption}{" "}
        <Link
          href={setupUrl}
          className="inline-block font-medium text-fd-primary underline underline-offset-4"
        >
          {content.setup}
        </Link>
      </figcaption>
    </figure>
  );
}
