import type { StaticImageData } from "next/image";
import Image from "next/image";
import Link from "next/link";
import claudeCode from "@lobehub/icons-static-svg/icons/claudecode.svg";
import codex from "@lobehub/icons-static-svg/icons/codex.svg";
import deepseek from "@lobehub/icons-static-svg/icons/deepseek.svg";
import anthropic from "@lobehub/icons-static-svg/icons/anthropic.svg";
import gemini from "@lobehub/icons-static-svg/icons/gemini.svg";
import openai from "@lobehub/icons-static-svg/icons/openai.svg";
import openCode from "@lobehub/icons-static-svg/icons/opencode.svg";
import type { ConversionContent } from "@/lib/home-content";

interface Endpoint {
  name: string;
  protocol: string;
  icon: StaticImageData;
}

const clients: Endpoint[] = [
  { name: "Codex", protocol: "Responses", icon: codex },
  { name: "Claude Code", protocol: "Messages", icon: claudeCode },
  { name: "OpenCode", protocol: "Chat Completions", icon: openCode },
  { name: "GenAI SDK", protocol: "Gemini", icon: gemini },
];

const upstreams: Endpoint[] = [
  { name: "OpenAI", protocol: "Responses", icon: openai },
  { name: "Anthropic", protocol: "Messages", icon: anthropic },
  { name: "DeepSeek", protocol: "Chat Completions", icon: deepseek },
  { name: "Gemini", protocol: "Gemini", icon: gemini },
];

/** Vertical center of each row in the 100-unit drawing between the two lists. */
const rows = clients.map((_, row) => ((row + 0.5) / clients.length) * 100);
const lines = rows.flatMap((y) => [
  `M0 ${y}C30 ${y} 20 50 50 50`,
  `M50 50C80 50 70 ${y} 100 ${y}`,
]);

/** Every client format reaches every upstream format through one gateway. */
export function Conversion({
  content,
  endpointsUrl,
}: {
  content: ConversionContent;
  endpointsUrl: string;
}) {
  return (
    <figure className="flex flex-col rounded-xl border border-black/10 bg-fd-background p-4 text-fd-foreground shadow-2xl shadow-black/25 sm:p-6 dark:border-white/10">
      <h2 className="font-display text-xl font-semibold">{content.title}</h2>
      <p className="mt-1 text-sm text-pretty text-fd-muted-foreground">
        {content.text}
      </p>

      <div className="mt-5 grid flex-1 grid-cols-[auto_minmax(3rem,1fr)_auto] gap-x-2">
        <EndpointList label={content.clients} items={clients} />
        <div className="relative mt-7">
          <svg
            aria-hidden
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            className="absolute inset-0 size-full fill-none"
          >
            {lines.map((d) => (
              <path
                key={d}
                d={d}
                vectorEffect="non-scaling-stroke"
                className="stroke-fd-border"
              />
            ))}
            {lines.map((d) => (
              <path
                key={d}
                d={d}
                vectorEffect="non-scaling-stroke"
                className="conversion-flow stroke-fd-primary stroke-2"
              />
            ))}
          </svg>
          <div className="absolute top-1/2 left-1/2 w-max -translate-1/2 rounded-lg border bg-fd-background p-2">
            <Image
              src="/monoize.svg"
              alt="Monoize"
              width={24}
              height={24}
              className="max-w-none"
            />
          </div>
        </div>
        <EndpointList label={content.upstreams} items={upstreams} />
      </div>

      <figcaption className="mt-5 border-t pt-4 text-sm leading-relaxed text-pretty text-fd-muted-foreground">
        {content.caption}{" "}
        <Link
          href={endpointsUrl}
          className="inline-block font-medium text-fd-primary underline underline-offset-4"
        >
          {content.link}
        </Link>
      </figcaption>
    </figure>
  );
}

function EndpointList({ label, items }: { label: string; items: Endpoint[] }) {
  return (
    <div className="flex flex-col">
      <p className="h-7 text-sm text-fd-muted-foreground">{label}</p>
      <ul className="grid flex-1 auto-rows-fr">
        {items.map((item) => (
          <li key={item.name} className="flex items-center gap-2.5 py-2">
            {/* The logos are single-color, so a mask lets them follow the text color. */}
            <span
              aria-hidden
              className="size-5 shrink-0 bg-current mask-contain mask-center mask-no-repeat"
              style={{ maskImage: `url(${item.icon.src})` }}
            />
            <span className="leading-tight">
              <span className="block text-sm font-medium">{item.name}</span>
              <span className="text-xs text-fd-muted-foreground">
                {item.protocol}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
