import type { ComponentType } from "react";
import { useTranslation } from "react-i18next";
import Anthropic from "@lobehub/icons/es/Anthropic/components/Mono";
import Google from "@lobehub/icons/es/Google/components/Mono";
import OpenAI from "@lobehub/icons/es/OpenAI/components/Mono";
import OpenRouter from "@lobehub/icons/es/OpenRouter/components/Mono";
import Replicate from "@lobehub/icons/es/Replicate/components/Mono";
import {
  ArrowLeftRight,
  GitBranch,
  Image,
  MessageSquare,
  Reply,
  Shuffle,
  Zap,
  type LucideIcon,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { HoverPopover } from "@/components/ui/hover-popover";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import type { MonoizeChannel, ProviderType } from "@/lib/api";
import { cn } from "@/lib/utils";
import { PROVIDER_TYPE_CONFIG } from "./shared";

const MAX_INLINE_PROTOCOLS = 3;

/** Official isometric cube mark from typesafe.ai for System One channels. */
function TypeSafeAiIcon({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 16.487 24"
      fill="currentColor"
      className={className}
      aria-hidden="true"
    >
      <path d="M 12.756 2.928 L 12.756 7.067 L 16.486 9.487 L 16.487 18.652 L 8.244 24 L 3.732 21.073 L 3.732 16.82 L 0 14.399 L 0 5.35 L 0.355 5.118 L 8.244 0 Z M 5.94 20.65 L 8.242 22.144 L 14.275 18.227 L 11.975 16.735 Z M 9.022 10.332 L 9.022 14.4 L 5.29 16.822 L 5.29 19.216 L 11.197 15.383 L 11.197 8.921 Z M 12.756 15.384 L 14.928 16.794 L 14.928 10.332 L 12.756 8.922 Z M 2.21 13.976 L 4.511 15.47 L 6.812 13.976 L 4.512 12.485 Z M 1.559 6.193 L 1.559 12.544 L 3.731 11.134 L 3.731 7.066 L 7.464 4.643 L 7.464 2.36 L 1.56 6.193 Z M 5.291 11.132 L 7.463 12.542 L 7.463 10.332 L 5.292 8.921 L 5.292 11.132 Z M 5.94 7.487 L 8.244 8.981 L 10.544 7.488 L 8.244 5.994 Z M 9.024 4.643 L 11.196 6.054 L 11.196 3.774 L 9.024 2.359 Z" />
    </svg>
  );
}

type ProtocolVariantKey =
  | Exclude<ProviderType, "responses">
  | "responses_http"
  | "responses_ws_std"
  | "responses_ws_codex"
  | "responses_ws_delta"
  | "responses_ws_codex_delta"
  | "responses_ws_mux";

type ProtocolGlyphSpec =
  | {
      kind: "single";
      icon: ComponentType<{ className?: string }>;
      label: string;
      path: string;
    }
  | {
      kind: "badged";
      brand: ComponentType<{ className?: string }>;
      badge: LucideIcon;
      label: string;
      path: string;
    };

const PROTOCOL_SPECS: Record<ProtocolVariantKey, ProtocolGlyphSpec> = {
  urp: { kind: "single", ...PROVIDER_TYPE_CONFIG.urp },
  chat_completion: {
    kind: "badged",
    brand: OpenAI,
    badge: MessageSquare,
    label: "Chat Completion",
    path: PROVIDER_TYPE_CONFIG.chat_completion.path,
  },
  responses_http: {
    kind: "badged",
    brand: OpenAI,
    badge: Reply,
    label: "Responses",
    path: "/v1/responses",
  },
  responses_ws_std: {
    kind: "badged",
    brand: OpenAI,
    badge: ArrowLeftRight,
    label: "Responses (WS)",
    path: "wss://…/v1/responses",
  },
  responses_ws_codex: {
    kind: "badged",
    brand: OpenAI,
    badge: ArrowLeftRight,
    label: "Responses (WS Codex)",
    path: "wss://…/v1/responses · codex",
  },
  responses_ws_delta: {
    kind: "badged",
    brand: OpenAI,
    badge: Zap,
    label: "Responses (WS · Auto Prefix)",
    path: "wss://…/v1/responses · delta",
  },
  responses_ws_codex_delta: {
    kind: "badged",
    brand: OpenAI,
    badge: Zap,
    label: "Responses (WS Codex · Auto Prefix)",
    path: "wss://…/v1/responses · codex · delta",
  },
  responses_ws_mux: {
    kind: "badged",
    brand: OpenAI,
    badge: Shuffle,
    label: "Responses (WS Multiplex)",
    path: "wss://…/v1/responses · mux",
  },
  messages: {
    kind: "single",
    icon: Anthropic,
    label: "Messages",
    path: PROVIDER_TYPE_CONFIG.messages.path,
  },
  gemini: {
    kind: "single",
    icon: Google,
    label: "Gemini",
    path: PROVIDER_TYPE_CONFIG.gemini.path,
  },
  openai_image: {
    kind: "badged",
    brand: OpenAI,
    badge: Image,
    label: "OpenAI Image",
    path: PROVIDER_TYPE_CONFIG.openai_image.path,
  },
  openrouter_image: {
    kind: "badged",
    brand: OpenRouter,
    badge: Image,
    label: "OpenRouter Image",
    path: PROVIDER_TYPE_CONFIG.openrouter_image.path,
  },
  replicate: {
    kind: "single",
    icon: Replicate,
    label: "Replicate",
    path: PROVIDER_TYPE_CONFIG.replicate.path,
  },
  system_one: {
    kind: "single",
    icon: TypeSafeAiIcon,
    label: "System One",
    path: PROVIDER_TYPE_CONFIG.system_one.path,
  },
  openai_decisions: {
    kind: "badged",
    brand: OpenAI,
    badge: GitBranch,
    label: "OpenAI Decisions",
    path: PROVIDER_TYPE_CONFIG.openai_decisions.path,
  },
  openrouter_decisions: {
    kind: "badged",
    brand: OpenRouter,
    badge: GitBranch,
    label: "OpenRouter Decisions",
    path: PROVIDER_TYPE_CONFIG.openrouter_decisions.path,
  },
};

/** Resolve a Channel's protocol variant, reflecting Responses HTTP, WS, Codex, auto-prefix delta, and multiplex. */
function resolveChannelProtocolVariant(
  channel: Pick<
    MonoizeChannel,
    "provider_type" | "websocket_supported" | "responses"
  >,
): ProtocolVariantKey {
  if (channel.provider_type !== "responses") return channel.provider_type;
  const opts = channel.responses;
  if (opts?.transport === "http") return "responses_http";
  const usesWs =
    opts?.transport === "prefer_ws" ||
    opts?.dialect === "codex" ||
    opts?.multiplex === true ||
    opts?.auto_prefix === true ||
    channel.websocket_supported === true;
  if (!usesWs) return "responses_http";
  if (opts?.multiplex) return "responses_ws_mux";
  if (opts?.auto_prefix) {
    return opts.dialect === "codex"
      ? "responses_ws_codex_delta"
      : "responses_ws_delta";
  }
  return opts?.dialect === "codex" ? "responses_ws_codex" : "responses_ws_std";
}

function ProtocolGlyph({ variant }: { variant: ProtocolVariantKey }) {
  const spec = PROTOCOL_SPECS[variant];
  if (spec.kind === "single") {
    const Icon = spec.icon;
    return <Icon className="size-3.5" aria-hidden="true" />;
  }
  const Brand = spec.brand;
  const CornerBadge = spec.badge;
  return (
    <>
      <Brand
        className="size-3.5 -translate-x-[1.5px] -translate-y-px opacity-85"
        aria-hidden="true"
      />
      <span
        className="pointer-events-none absolute -bottom-px -right-px inline-flex size-[13px] items-center justify-center rounded-[4px] border border-border bg-card text-foreground shadow-2xs"
        aria-hidden="true"
      >
        <CornerBadge className="size-[8.5px]" strokeWidth={2.2} />
      </span>
    </>
  );
}

/** Single monochrome square protocol icon tile with tooltip showing variant label and endpoint. */
export function ProtocolIconTile({
  channel,
  className,
}: {
  channel: Pick<
    MonoizeChannel,
    "provider_type" | "websocket_supported" | "responses"
  >;
  className?: string;
}) {
  const variant = resolveChannelProtocolVariant(channel);
  const spec = PROTOCOL_SPECS[variant];
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          aria-label={spec.label}
          className={cn(
            "relative inline-flex size-6 shrink-0 items-center justify-center rounded-md border bg-muted/60 text-foreground/90 transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            className,
          )}
        >
          <ProtocolGlyph variant={variant} />
        </span>
      </TooltipTrigger>
      <TooltipContent side="top" className="space-y-0.5 text-xs">
        <p className="font-medium">{spec.label}</p>
        <p className="font-mono text-[11px] opacity-75">{spec.path}</p>
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * Monochrome square protocol tiles for the Providers row:
 * up to 3 square tiles inline + a `+N` overflow tile; hover or click opens compact breakdown.
 */
export function ProviderProtocolTiles({
  channels,
}: {
  channels: MonoizeChannel[];
}) {
  const { t } = useTranslation();
  const entries = Array.from(
    channels
      .reduce((acc, channel) => {
        const key = resolveChannelProtocolVariant(channel);
        acc.set(key, (acc.get(key) ?? 0) + 1);
        return acc;
      }, new Map<ProtocolVariantKey, number>())
      .entries(),
  ).sort(([a], [b]) =>
    PROTOCOL_SPECS[a].label.localeCompare(PROTOCOL_SPECS[b].label),
  );

  if (entries.length === 0) {
    return <span className="text-xs text-muted-foreground">—</span>;
  }

  const visible = entries.slice(0, MAX_INLINE_PROTOCOLS);
  const overflow = entries.length - visible.length;

  return (
    <HoverPopover
      align="start"
      contentClassName="w-68 p-1.5"
      trigger={
        <button
          type="button"
          className="inline-flex items-center gap-1.5 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={t("providers.protocolsCount", { count: entries.length })}
        >
          {visible.map(([variant]) => (
            <span
              key={variant}
              className="relative inline-flex size-6 shrink-0 items-center justify-center rounded-md border bg-muted/60 text-foreground/90 transition-colors hover:border-foreground/30 hover:bg-muted"
            >
              <ProtocolGlyph variant={variant} />
            </span>
          ))}
          {overflow > 0 ? (
            <span className="inline-flex h-6 min-w-6 shrink-0 items-center justify-center rounded-md border bg-card px-1 font-mono text-[11px] font-medium tabular-nums text-muted-foreground transition-colors hover:border-foreground/30 hover:text-foreground">
              +{overflow}
            </span>
          ) : null}
        </button>
      }
    >
      <div className="mb-1 flex items-center justify-between border-b px-1.5 pb-1">
        <span className="text-[11px] font-medium text-muted-foreground">
          {t("providers.protocolsColumn")}
        </span>
        <span className="text-[11px] tabular-nums text-muted-foreground">
          {entries.length}
        </span>
      </div>
      <div className="max-h-64 space-y-1 overflow-y-auto pr-0.5">
        {entries.map(([variant, count]) => {
          const spec = PROTOCOL_SPECS[variant];
          return (
            <div
              key={variant}
              className="flex items-center gap-3 rounded px-1.5 py-1 transition-colors hover:bg-muted/50"
            >
              <span className="relative inline-flex size-6 shrink-0 items-center justify-center rounded border bg-muted/60 text-foreground/90">
                <ProtocolGlyph variant={variant} />
              </span>
              <div className="min-w-0 flex-1 leading-tight">
                <p className="truncate text-xs font-medium">{spec.label}</p>
                <p className="truncate font-mono text-[10px] text-muted-foreground">
                  {spec.path}
                </p>
              </div>
              <Badge
                variant="secondary"
                className="shrink-0 px-1 py-0 text-[10px] tabular-nums"
              >
                {count}
              </Badge>
            </div>
          );
        })}
      </div>
    </HoverPopover>
  );
}
