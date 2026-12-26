import Link from "next/link";
import { buttonVariants } from "fumadocs-ui/components/ui/button";
import { cn } from "@/lib/cn";
import type { HeroContent } from "@/lib/home-content";
import { Conversion } from "./conversion";
import { RunCommand } from "./run-command";
import { UploadChart } from "./upload-chart";

export function Hero({
  content,
  startUrl,
  endpointsUrl,
  setupUrl,
}: {
  content: HeroContent;
  startUrl: string;
  endpointsUrl: string;
  setupUrl: string;
}) {
  return (
    <section className="relative isolate pt-10 md:pt-14">
      {/* The color ends partway down the figures, so the cards hang over its edge. */}
      <div className="absolute inset-x-0 top-0 bottom-24 -z-10 bg-brand md:bottom-48" />
      <div className="mx-auto max-w-(--fd-layout-width) px-4 text-white">
        <h1 className="font-display text-4xl leading-tight font-semibold break-keep text-balance sm:text-5xl sm:leading-tight lg:text-6xl lg:leading-tight not-[:lang(en)]:-ms-[0.05em]">
          {content.title}
        </h1>
        <div className="mt-5 flex flex-wrap items-end justify-between gap-x-12 gap-y-7">
          <p className="max-w-2xl text-pretty text-white/80 sm:text-lg sm:leading-relaxed">
            {content.description}
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <Link
              href={startUrl}
              className={cn(
                buttonVariants({ variant: "ghost" }),
                "bg-white px-4 py-2.5 text-brand hover:bg-white/90 hover:text-brand",
              )}
            >
              {content.start}
            </Link>
            <RunCommand copyLabel={content.copy} />
          </div>
        </div>
        <div className="mt-10 grid gap-5 md:mt-12 lg:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]">
          <Conversion
            content={content.conversion}
            endpointsUrl={endpointsUrl}
          />
          <UploadChart content={content.chart} setupUrl={setupUrl} />
        </div>
      </div>
    </section>
  );
}
