import { useId, useMemo, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ChevronRight,
  GripVertical,
  Pencil,
  Trash2,
} from "lucide-react";
import { AnimatePresence } from "framer-motion";
import * as features from "@/features";
import { GroupsBadge } from "@/components/GroupsBadge";
import { motion } from "@/components/ui/motion";
import { RowAction } from "@/components/ui/row-action";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useMediaQuery } from "@/hooks/use-media-query";
import type { ModelMetadataRecord, MonoizeChannel, Provider } from "@/lib/api";
import { cn } from "@/lib/utils";
import { PROVIDER_COLUMNS } from "./columns";
import { ProviderExpandedPanel } from "./ProviderExpandedPanel";
import { ProviderProtocolTiles } from "./ProtocolBadges";
import { effectiveChannelStatus } from "./shared";

const ROW_GRID = `grid cursor-pointer grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 px-3 py-2.5 transition-colors hover:bg-muted/30 md:gap-x-4 md:px-4 ${PROVIDER_COLUMNS}`;

type ProviderCardProps = {
  provider: Provider;
  channels: MonoizeChannel[];
  expanded: boolean;
  onExpand: (id: string) => void;
  index: number;
  /** How many providers have an order. They come first, and only they can move. */
  total: number;
  /** The active profile, when it does not use this provider. */
  skippedBy?: string;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
  onMove?: (from: number, to: number) => void;
  onToggle: (provider: Provider, enabled: boolean) => void;
  onToggleChannel: (
    provider: Provider,
    channel: MonoizeChannel,
    enabled: boolean,
  ) => void;
  canDrag: boolean;
  dragging?: boolean;
  onDragStart: (providerId: string) => void;
  onDrop: (providerId: string) => void;
  onDragEnd: () => void;
  modelMetadataById: ReadonlyMap<string, ModelMetadataRecord>;
  globalProbeModel?: string | null;
  globalProbeStream?: boolean;
  highlightChannelId: string | null;
};

function summarizeProviderMeta(provider: Provider, channels: MonoizeChannel[]) {
  const modelCount = new Set(
    channels.flatMap((channel) => Object.keys(channel.models ?? {})),
  ).size;
  let healthyChannels = 0;
  let unhealthyChannels = 0;
  for (const channel of channels) {
    const status = effectiveChannelStatus(
      channel.enabled,
      channel.weight,
      channel._health_status ?? "healthy",
    );
    if (status === "healthy") healthyChannels++;
    else if (status === "unhealthy") unhealthyChannels++;
  }
  const unpricedSet = new Set(provider.unpriced_model_ids ?? []);
  const statuses = provider.model_runtime_statuses ?? [];
  const attentionModelCount =
    statuses.filter(
      (status) =>
        status.availability_status !== "healthy" ||
        status.pricing_status !== "complete",
    ).length || unpricedSet.size;
  const unavailableModelCount = statuses.filter(
    (status) => status.availability_status === "unavailable",
  ).length;
  return {
    modelCount,
    healthyChannels,
    unhealthyChannels,
    unpricedSet,
    attentionModelCount,
    unavailableModelCount,
  };
}

function ProviderRowActions({
  provider,
  index,
  total,
  onMove,
  onEdit,
  onDelete,
}: {
  provider: Provider;
  index: number;
  total: number;
  onMove?: (from: number, to: number) => void;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center justify-end gap-0.5">
      {total > 1 && onMove ? (
        <>
          <RowAction
            label={t("groups.moveUpItem", { name: provider.name })}
            disabled={index === 0 || index >= total}
            onClick={() => onMove(index, index - 1)}
          >
            <ArrowUp />
          </RowAction>
          <RowAction
            label={t("groups.moveDownItem", { name: provider.name })}
            disabled={index >= total - 1}
            onClick={() => onMove(index, index + 1)}
          >
            <ArrowDown />
          </RowAction>
          <Separator orientation="vertical" className="mx-0.5 h-5" />
        </>
      ) : null}
      <RowAction
        label={t("common.editItem", { name: provider.name })}
        onClick={() => onEdit(provider)}
      >
        <Pencil />
      </RowAction>
      <RowAction
        label={t("common.deleteItem", { name: provider.name })}
        onClick={() => onDelete(provider)}
        destructive
      >
        <Trash2 />
      </RowAction>
    </div>
  );
}

function ProviderTrafficCell({
  provider,
  formatter,
}: {
  provider: Provider;
  formatter: Intl.NumberFormat;
}) {
  const { t } = useTranslation();
  const rpm =
    provider.live_usage == null
      ? "—"
      : formatter.format(provider.live_usage.rpm);
  const tpm =
    provider.live_usage == null
      ? "—"
      : formatter.format(provider.live_usage.tpm);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div
          tabIndex={0}
          role="group"
          aria-label={t("providers.liveUsageLabel", { name: provider.name })}
          className="inline-flex cursor-help flex-col items-end font-mono text-xs leading-4 text-muted-foreground tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <span>
            <span className="text-foreground">{rpm}</span>{" "}
            {t("providers.liveRpm")}
          </span>
          <span>
            <span className="text-foreground">{tpm}</span>{" "}
            {t("providers.liveTpm")}
          </span>
        </div>
      </TooltipTrigger>
      <TooltipContent
        align="end"
        className="max-w-[min(24rem,calc(100vw-2rem))]"
      >
        {t("providers.liveUsageHelp")}
      </TooltipContent>
    </Tooltip>
  );
}

function ProviderRowMainButton({
  provider,
  channels,
  expanded,
  contentId,
  meta,
  retryLabel,
  quiet,
  onExpand,
}: {
  provider: Provider;
  channels: MonoizeChannel[];
  expanded: boolean;
  /** No request goes to this provider. */
  quiet: boolean;
  contentId: string;
  meta: ReturnType<typeof summarizeProviderMeta>;
  retryLabel: string;
  onExpand: (id: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex min-w-0 items-start gap-2">
      <button
        type="button"
        aria-expanded={expanded}
        aria-controls={expanded ? contentId : undefined}
        onClick={() => onExpand(provider.id)}
        className="flex h-6 shrink-0 items-center rounded-sm text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        aria-label={provider.name}
      >
        <motion.span
          animate={{ rotate: expanded ? 90 : 0 }}
          transition={{ duration: 0.15 }}
          className="block"
        >
          <ChevronRight className="size-4" aria-hidden="true" />
        </motion.span>
      </button>
      <div className="min-w-0 flex-1">
        <div className="flex min-h-6 flex-wrap items-center gap-1.5">
          <button
            type="button"
            aria-expanded={expanded}
            aria-controls={expanded ? contentId : undefined}
            onClick={() => onExpand(provider.id)}
            // Trim font half-leading to cap-height / alphabetic baseline for optical centering;
            // py-1 -my-1 expands the overflow:hidden clip box so descenders and CJK strokes are not clipped.
            className={cn(
              "truncate rounded-sm py-1 -my-1 text-left font-typed text-sm font-semibold tracking-tight hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [text-box:trim-both_cap_alphabetic]",
              quiet && "text-muted-foreground",
            )}
          >
            {provider.name}
          </button>
          <ProviderProtocolTiles channels={channels} />
          {meta.attentionModelCount > 0 ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <span
                  tabIndex={0}
                  onClick={(event) => event.stopPropagation()}
                  aria-label={t("providers.modelsRequireAttention", {
                    count: meta.attentionModelCount,
                  })}
                  className={cn(
                    "inline-flex size-6 shrink-0 items-center justify-center rounded-md border transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    meta.unavailableModelCount > 0
                      ? "border-destructive/40 bg-destructive/10 text-error-foreground"
                      : "border-warning/40 bg-warning/10 text-warning-foreground",
                  )}
                >
                  <AlertTriangle className="size-3.5" aria-hidden="true" />
                </span>
              </TooltipTrigger>
              <TooltipContent side="top" className="text-xs">
                {meta.unavailableModelCount === 0
                  ? t("providers.modelsRequireAttention", {
                      count: meta.attentionModelCount,
                    })
                  : t("providers.modelAttentionSummary", {
                      count: meta.attentionModelCount,
                      unavailable: meta.unavailableModelCount,
                    })}
              </TooltipContent>
            </Tooltip>
          ) : null}
        </div>
        <button
          type="button"
          tabIndex={-1}
          onClick={() => onExpand(provider.id)}
          className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-left text-xs text-muted-foreground"
        >
          <span className="tabular-nums">
            {t("providers.channelHealthSummary", {
              healthy: meta.healthyChannels,
              total: channels.length,
            })}
          </span>
          {meta.unhealthyChannels > 0 ? (
            <span className="tabular-nums text-error-foreground">
              ·{" "}
              {t("providers.unhealthyChannelsCount", {
                count: meta.unhealthyChannels,
              })}
            </span>
          ) : null}
          <span className="tabular-nums">
            · {t("providers.modelCount", { count: meta.modelCount })}
          </span>
          <span className="hidden sm:inline">· {retryLabel}</span>
        </button>
      </div>
    </div>
  );
}

function ProviderPositionCell({
  provider,
  index,
  skippedBy,
  canDrag,
  onDragStart,
  onDragEnd,
}: {
  provider: Provider;
  index: number;
  skippedBy?: string;
  canDrag: boolean;
  onDragStart: (providerId: string) => void;
  onDragEnd: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="hidden items-center gap-1.5 md:flex">
      {canDrag ? (
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              draggable
              onDragStart={(event) => {
                event.dataTransfer.effectAllowed = "move";
                event.dataTransfer.setData("text/plain", provider.id);
                onDragStart(provider.id);
              }}
              onDragEnd={onDragEnd}
              aria-label={t("providers.dragHandle", {
                name: provider.name,
              })}
              className="cursor-grab rounded-sm p-0.5 text-muted-foreground/50 transition-colors hover:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <GripVertical className="size-4" aria-hidden="true" />
            </button>
          </TooltipTrigger>
          <TooltipContent>{t("providers.dragHint")}</TooltipContent>
        </Tooltip>
      ) : (
        <span className="inline-block w-5" aria-hidden="true" />
      )}
      {skippedBy === undefined ? (
        <span className="font-mono text-xs tabular-nums text-muted-foreground">
          {index + 1}
        </span>
      ) : (
        <Tooltip>
          <TooltipTrigger asChild>
            <span
              tabIndex={0}
              role="img"
              aria-label={t("profiles.skipped", { name: skippedBy })}
              className="rounded-sm text-xs text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              —
            </span>
          </TooltipTrigger>
          <TooltipContent>
            {t("profiles.skipped", { name: skippedBy })}
          </TooltipContent>
        </Tooltip>
      )}
    </div>
  );
}

function ProviderGroupsAndMobileTraffic({
  provider,
  formatter,
}: {
  provider: Provider;
  formatter: Intl.NumberFormat;
}) {
  const { t } = useTranslation();
  const hasTraffic =
    (provider.live_usage?.rpm ?? 0) > 0 || (provider.live_usage?.tpm ?? 0) > 0;
  return (
    <div
      className={cn(
        "col-span-2 row-start-2 flex items-center justify-between gap-2 pl-6 md:col-span-1 md:row-start-auto md:justify-start md:pl-0",
        // The traffic has its own column from `md` up, so nothing would be left here.
        !features.groups && "md:hidden",
      )}
    >
      {!features.groups ? null : provider.group_ids.length > 0 ? (
        <GroupsBadge groupIds={provider.group_ids} />
      ) : (
        <span className="text-xs text-muted-foreground">—</span>
      )}
      {hasTraffic ? (
        <span className="shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground md:hidden">
          {formatter.format(provider.live_usage?.rpm ?? 0)}{" "}
          {t("providers.liveRpm")} ·{" "}
          {formatter.format(provider.live_usage?.tpm ?? 0)}{" "}
          {t("providers.liveTpm")}
        </span>
      ) : null}
    </div>
  );
}

function isRowToggleIgnored(target: HTMLElement | null): boolean {
  return Boolean(
    target?.closest(
      'button, a, input, [role="switch"], [role="button"], [data-no-row-toggle]',
    ),
  );
}

function ProviderExpandedDrawer(
  props: ProviderCardProps & {
    contentId: string;
    compact: boolean;
    retryLabel: string;
    unpricedModelIdSet: ReadonlySet<string>;
  },
) {
  return (
    <AnimatePresence initial={false}>
      {props.expanded ? (
        <motion.div
          id={props.contentId}
          initial={{ height: 0, opacity: 0 }}
          animate={{ height: "auto", opacity: 1 }}
          exit={{ height: 0, opacity: 0 }}
          transition={{ duration: 0.18, ease: "easeInOut" }}
          style={{ overflow: "hidden" }}
        >
          <ProviderExpandedPanel
            provider={props.provider}
            channels={props.channels}
            compact={props.compact}
            modelMetadataById={props.modelMetadataById}
            unpricedModelIdSet={props.unpricedModelIdSet}
            globalProbeModel={props.globalProbeModel}
            globalProbeStream={props.globalProbeStream}
            highlightChannelId={props.highlightChannelId}
            onToggleChannel={props.onToggleChannel}
            mobileActions={
              <div className="flex items-center justify-between gap-2 border-b border-border/60 pb-2.5 md:hidden">
                <span className="min-w-0 truncate font-mono text-xs tabular-nums text-muted-foreground">
                  #{props.index + 1} · {props.retryLabel}
                </span>
                <ProviderRowActions
                  provider={props.provider}
                  index={props.index}
                  total={props.total}
                  onMove={props.onMove}
                  onEdit={props.onEdit}
                  onDelete={props.onDelete}
                />
              </div>
            }
          />
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}

function useWholeNumbers() {
  const { i18n } = useTranslation();
  return useMemo(
    () =>
      new Intl.NumberFormat(i18n.resolvedLanguage ?? i18n.language, {
        maximumFractionDigits: 0,
      }),
    [i18n.resolvedLanguage, i18n.language],
  );
}

export function ProviderCard(props: ProviderCardProps) {
  const {
    provider,
    channels,
    expanded,
    onExpand,
    index,
    total,
    skippedBy,
    onEdit,
    onDelete,
    onMove,
    onToggle,
    dragging,
    onDragStart,
    onDrop,
    onDragEnd,
  } = props;
  const { t } = useTranslation();
  const compact = useMediaQuery("(max-width: 639px)");
  const contentId = useId();
  const numberFormatter = useWholeNumbers();
  const skipped = skippedBy !== undefined;
  const quiet = !provider.enabled || skipped;
  const canDrag = props.canDrag && !skipped;
  const meta = useMemo(
    () => summarizeProviderMeta(provider, channels),
    [provider, channels],
  );
  const retryLabel =
    provider.max_retries < 0
      ? t("providers.retryAllChannels")
      : t("providers.retryAtMost", { count: provider.max_retries + 1 });

  const handleRowClick = (event: MouseEvent<HTMLDivElement>) => {
    if (!isRowToggleIgnored(event.target as HTMLElement | null)) {
      onExpand(provider.id);
    }
  };

  return (
    <TooltipProvider delayDuration={300}>
      <div
        className={cn(
          "border-b bg-card transition-colors last:border-b-0",
          dragging && "opacity-50",
          quiet && "bg-muted/15",
        )}
        onDragOver={(event) => {
          if (canDrag) event.preventDefault();
        }}
        onDrop={(event) => {
          if (!canDrag) return;
          event.preventDefault();
          onDrop(provider.id);
        }}
      >
        <div onClick={handleRowClick} className={ROW_GRID}>
          <ProviderPositionCell
            provider={provider}
            index={index}
            skippedBy={skippedBy}
            canDrag={canDrag}
            onDragStart={onDragStart}
            onDragEnd={onDragEnd}
          />
          <div className="col-start-1 row-start-1 min-w-0 md:col-start-auto md:row-start-auto">
            <ProviderRowMainButton
              provider={provider}
              channels={channels}
              expanded={expanded}
              contentId={contentId}
              meta={meta}
              retryLabel={retryLabel}
              quiet={quiet}
              onExpand={onExpand}
            />
          </div>
          <ProviderGroupsAndMobileTraffic
            provider={provider}
            formatter={numberFormatter}
          />
          <div className="hidden justify-end md:flex">
            <ProviderTrafficCell
              provider={provider}
              formatter={numberFormatter}
            />
          </div>
          <div className="col-start-2 row-start-1 flex items-center justify-end self-start pt-0.5 md:col-start-auto md:row-start-auto md:justify-center md:self-center md:pt-0">
            <Switch
              aria-label={t("providers.providerEnabledAria", {
                name: provider.name,
              })}
              checked={provider.enabled}
              onCheckedChange={(value) => onToggle(provider, value)}
            />
          </div>
          <div className="hidden md:block">
            <ProviderRowActions
              provider={provider}
              index={index}
              total={total}
              onMove={onMove}
              onEdit={onEdit}
              onDelete={onDelete}
            />
          </div>
        </div>
        <ProviderExpandedDrawer
          {...props}
          contentId={contentId}
          compact={compact}
          retryLabel={retryLabel}
          unpricedModelIdSet={meta.unpricedSet}
        />
      </div>
    </TooltipProvider>
  );
}
