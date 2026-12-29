import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, Layers, Loader2, Radio, Search, Zap } from "lucide-react";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { toast } from "sonner";
import { mutate } from "swr";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  api,
  type ModelMetadataRecord,
  type MonoizeChannel,
  type Provider,
} from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { SWR_KEYS } from "@/lib/swr";
import { cn } from "@/lib/utils";
import {
  channelTestFailureHttpLabel,
  useChannelTests,
} from "./channel-test-context";
import {
  ChannelRuntimeStatus,
  ProviderModelRuntimeBadge,
} from "./ProviderRuntimeStatus";
import { ProtocolIconTile } from "./ProtocolBadges";
import { resolveQuickTestModel } from "./shared";

const CHANNEL_ROW_HEIGHT = 44;
const COMPACT_CHANNEL_ROW_HEIGHT = 84;
const MODEL_FILTER_THRESHOLD = 12;

interface ChannelRowItemProps {
  provider: Provider;
  channel: MonoizeChannel;
  weightText: string;
  quickModel: string | null;
  testing: boolean;
  highlighted: boolean;
  revealRef?: (row: HTMLDivElement | null) => void;
  onQuickTest: (channel: MonoizeChannel, model: string) => void;
  onOpenSelectTest: (channel: MonoizeChannel) => void;
  onToggleChannel: (
    provider: Provider,
    channel: MonoizeChannel,
    enabled: boolean,
  ) => void;
}

function ChannelRowItem({
  provider,
  channel,
  weightText,
  quickModel,
  testing,
  highlighted,
  revealRef,
  onQuickTest,
  onOpenSelectTest,
  onToggleChannel,
}: ChannelRowItemProps) {
  const { t } = useTranslation();
  return (
    <div
      ref={revealRef}
      className={cn(
        "grid h-[84px] grid-cols-[minmax(0,1fr)_auto_auto] content-center items-center gap-x-2 gap-y-1 border-b border-border/50 px-2.5 text-sm transition-colors last:border-b-0 hover:bg-muted/40 sm:h-auto sm:min-h-[44px] sm:content-normal sm:grid-cols-[5.75rem_minmax(0,1fr)_10.5rem_8.5rem_2.75rem] sm:gap-3 sm:px-3 sm:py-1.5",
        highlighted && "bg-primary/5",
      )}
    >
      <div className="col-start-1 row-start-2 flex min-w-0 items-center gap-2 sm:contents">
        <div className="flex shrink-0 items-center sm:col-start-1 sm:row-start-1">
          <ChannelRuntimeStatus
            channel={channel}
            perModelCircuitBreak={provider.per_model_circuit_break}
          />
        </div>
        <span className="line-clamp-3 min-w-0 text-xs leading-tight tabular-nums text-muted-foreground sm:col-start-3 sm:leading-4 sm:row-start-1 sm:-my-1 sm:block sm:truncate sm:py-1 sm:text-right sm:[text-box:trim-both_cap_alphabetic]">
          {weightText}
        </span>
      </div>
      <div className="col-span-2 col-start-1 row-start-1 flex min-w-0 items-center gap-2 sm:col-span-1 sm:col-start-2">
        <ProtocolIconTile
          channel={channel}
          className="size-6 max-sm:after:absolute max-sm:after:-inset-1.5"
        />
        <span className="min-w-0 truncate py-1 -my-1 font-typed font-medium text-foreground [text-box:trim-both_cap_alphabetic] sm:max-w-[12rem] sm:shrink-0">
          {channel.name}
        </span>
        <span
          className="hidden min-w-0 truncate py-1 -my-1 font-mono text-xs text-muted-foreground [text-box:trim-both_cap_alphabetic] sm:inline"
          title={channel.base_url}
        >
          {channel.base_url}
        </span>
      </div>

      <div className="col-span-2 col-start-2 row-start-2 flex justify-end sm:col-span-1 sm:col-start-4 sm:row-start-1">
        <span className="inline-flex h-9 items-center overflow-hidden rounded-md border bg-background sm:h-7">
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="flex h-full cursor-pointer items-center gap-1.5 whitespace-nowrap border-r px-2 text-xs font-medium transition-colors hover:bg-muted/80 disabled:pointer-events-none disabled:opacity-50 max-[359px]:px-3 sm:px-2.5"
                disabled={testing || !quickModel}
                onClick={() => quickModel && onQuickTest(channel, quickModel)}
              >
                {testing ? (
                  <Loader2 className="size-3 animate-spin" aria-hidden="true" />
                ) : (
                  <Zap className="size-3" aria-hidden="true" />
                )}
                <span className="max-[359px]:sr-only">
                  {t("providers.quickTest")}
                </span>
              </button>
            </TooltipTrigger>
            <TooltipContent>
              {quickModel
                ? t("providers.quickTestModel", { model: quickModel })
                : t("providers.quickTestNoModel")}
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="flex h-full w-9 cursor-pointer items-center justify-center transition-colors hover:bg-muted/80 sm:w-6"
                aria-label={t("providers.testSelectModels")}
                onClick={() => onOpenSelectTest(channel)}
              >
                <ChevronDown
                  className="size-3.5 text-muted-foreground"
                  aria-hidden="true"
                />
              </button>
            </TooltipTrigger>
            <TooltipContent>{t("providers.testSelectModels")}</TooltipContent>
          </Tooltip>
        </span>
      </div>

      <div className="col-start-3 row-start-1 flex justify-end sm:col-start-5">
        <Switch
          className="max-sm:relative max-sm:after:absolute max-sm:after:-inset-x-1 max-sm:after:-inset-y-2"
          aria-label={t("providers.channelEnabledAria", {
            name: channel.name,
          })}
          checked={channel.enabled}
          onCheckedChange={(value) => onToggleChannel(provider, channel, value)}
        />
      </div>
    </div>
  );
}

function ModelsSection({
  provider,
  modelEntries,
  modelMetadataById,
  unpricedModelIdSet,
}: {
  provider: Provider;
  modelEntries: string[];
  modelMetadataById: ReadonlyMap<string, ModelMetadataRecord>;
  unpricedModelIdSet: ReadonlySet<string>;
}) {
  const { t } = useTranslation();
  const [modelFilter, setModelFilter] = useState("");
  const modelRuntimeStatusById = useMemo(
    () =>
      new Map(
        provider.model_runtime_statuses?.map((status) => [
          status.model,
          status,
        ]),
      ),
    [provider.model_runtime_statuses],
  );
  const filteredModels = useMemo(() => {
    const needle = modelFilter.trim().toLowerCase();
    if (!needle) return modelEntries;
    return modelEntries.filter((model) => model.toLowerCase().includes(needle));
  }, [modelEntries, modelFilter]);

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Layers
            className="size-3.5 text-muted-foreground"
            aria-hidden="true"
          />
          <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            {t("providers.modelsSection")}
          </h4>
          <Badge
            variant="secondary"
            className="px-1.5 py-0 text-[11px] tabular-nums"
          >
            {filteredModels.length !== modelEntries.length
              ? `${filteredModels.length}/${modelEntries.length}`
              : modelEntries.length}
          </Badge>
        </div>
        {modelEntries.length > MODEL_FILTER_THRESHOLD ? (
          <div className="relative w-full sm:w-48">
            <Search
              className="pointer-events-none absolute left-2 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
            />
            <Input
              value={modelFilter}
              onChange={(event) => setModelFilter(event.target.value)}
              placeholder={t("providers.searchModels")}
              aria-label={t("providers.searchModels")}
              className="h-8 bg-background pl-7 text-xs sm:h-7"
            />
          </div>
        ) : null}
      </div>
      <div className="max-h-40 overflow-y-auto rounded-lg border border-border/60 bg-card/80 p-2.5">
        {filteredModels.length === 0 ? (
          <p className="py-2 text-center text-xs text-muted-foreground">
            {t("common.noMatchesTitle")}
          </p>
        ) : (
          <div className="flex flex-wrap gap-1.5">
            {filteredModels.map((model) => (
              <div key={model} className="min-w-0 max-w-full shrink-0">
                <ProviderModelRuntimeBadge
                  model={model}
                  metadata={modelMetadataById.get(model)}
                  status={modelRuntimeStatusById.get(model)}
                  highlightUnpriced={unpricedModelIdSet.has(model)}
                />
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

export interface ProviderExpandedPanelProps {
  provider: Provider;
  channels: MonoizeChannel[];
  compact: boolean;
  modelMetadataById: ReadonlyMap<string, ModelMetadataRecord>;
  unpricedModelIdSet: ReadonlySet<string>;
  globalProbeModel?: string | null;
  globalProbeStream?: boolean;
  highlightChannelId: string | null;
  onToggleChannel: (
    provider: Provider,
    channel: MonoizeChannel,
    enabled: boolean,
  ) => void;
  mobileActions?: ReactNode;
}

async function runChannelQuickTest(
  provider: Provider,
  channel: MonoizeChannel,
  model: string,
  t: ReturnType<typeof useTranslation>["t"],
) {
  try {
    const result = await api.testChannel(provider.id, channel.id);
    if (result.success) {
      toast.success(
        t("providers.quickTestPassed", {
          channel: channel.name,
          ms: result.latency_ms,
        }),
        { description: result.model ?? model },
      );
      return;
    }
    const title = t("providers.quickTestFailed", { channel: channel.name });
    const httpLabel = channelTestFailureHttpLabel(
      t,
      result.http_status,
      result.stream,
    );
    toast.error(httpLabel ? `${title} · ${httpLabel}` : title, {
      description: result.error ?? result.model ?? model,
    });
  } catch (error) {
    toastApiError(
      error,
      t,
      t("providers.quickTestFailed", { channel: channel.name }),
    );
  }
}

function formatChannelWeight(
  channel: MonoizeChannel,
  totalWeight: number,
  t: ReturnType<typeof useTranslation>["t"],
): string {
  const models = t("providers.modelCount", {
    count: Object.keys(channel.models ?? {}).length,
  });
  const share =
    channel.enabled && channel.weight > 0 && totalWeight > 0
      ? Math.round((channel.weight / totalWeight) * 100)
      : null;
  const weight =
    share == null
      ? t("providers.weightValue", { weight: channel.weight })
      : t("providers.weightShare", {
          weight: channel.weight,
          percent: share,
        });
  return `${models} · ${weight}`;
}

function ChannelsSection({
  provider,
  channels,
  compact,
  totalWeight,
  globalProbeModel,
  highlightChannelId,
  highlightIndex,
  channelListRef,
  revealChannel,
  quickTestingChannelId,
  onQuickTest,
  onOpenSelectTest,
  onToggleChannel,
}: {
  provider: Provider;
  channels: MonoizeChannel[];
  compact: boolean;
  totalWeight: number;
  globalProbeModel?: string | null;
  highlightChannelId: string | null;
  highlightIndex: number;
  channelListRef: React.RefObject<VirtuosoHandle | null>;
  revealChannel: (row: HTMLDivElement | null) => void;
  quickTestingChannelId: string | null;
  onQuickTest: (channel: MonoizeChannel, model: string) => void;
  onOpenSelectTest: (channel: MonoizeChannel, models: string[]) => void;
  onToggleChannel: (
    provider: Provider,
    channel: MonoizeChannel,
    enabled: boolean,
  ) => void;
}) {
  const { t } = useTranslation();
  const listHeight = compact
    ? Math.min(channels.length * COMPACT_CHANNEL_ROW_HEIGHT, 288)
    : Math.min(channels.length * CHANNEL_ROW_HEIGHT, 220);

  return (
    <div className="space-y-2">
      <div className="flex items-center gap-2">
        <Radio className="size-3.5 text-muted-foreground" aria-hidden="true" />
        <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {t("providers.channelsSection")}
        </h4>
        <Badge
          variant="secondary"
          className="px-1.5 py-0 text-[11px] tabular-nums"
        >
          {channels.length}
        </Badge>
      </div>
      <div className="overflow-hidden rounded-lg border border-border/60 bg-card/80">
        <Virtuoso
          ref={channelListRef}
          initialTopMostItemIndex={
            highlightIndex >= 0 ? { index: highlightIndex, align: "center" } : 0
          }
          style={{ height: listHeight }}
          fixedItemHeight={
            compact ? COMPACT_CHANNEL_ROW_HEIGHT : CHANNEL_ROW_HEIGHT
          }
          data={channels}
          computeItemKey={(_index, channel) => channel.id}
          itemContent={(_index, channel) => {
            const models = Object.keys(channel.models ?? {}).sort();
            return (
              <ChannelRowItem
                provider={provider}
                channel={channel}
                weightText={formatChannelWeight(channel, totalWeight, t)}
                quickModel={
                  resolveQuickTestModel(channel, provider, globalProbeModel) ??
                  null
                }
                testing={quickTestingChannelId === channel.id}
                highlighted={highlightChannelId === channel.id}
                revealRef={
                  highlightChannelId === channel.id ? revealChannel : undefined
                }
                onQuickTest={onQuickTest}
                onOpenSelectTest={(target) => onOpenSelectTest(target, models)}
                onToggleChannel={onToggleChannel}
              />
            );
          }}
        />
      </div>
    </div>
  );
}

export function ProviderExpandedPanel({
  provider,
  channels,
  compact,
  modelMetadataById,
  unpricedModelIdSet,
  globalProbeModel,
  globalProbeStream,
  highlightChannelId,
  onToggleChannel,
  mobileActions,
}: ProviderExpandedPanelProps) {
  const { t } = useTranslation();
  const { openTest } = useChannelTests();
  const channelListRef = useRef<VirtuosoHandle>(null);
  const [quickTestingChannelId, setQuickTestingChannelId] = useState<
    string | null
  >(null);
  const highlightIndex = highlightChannelId
    ? channels.findIndex((channel) => channel.id === highlightChannelId)
    : -1;
  const revealChannel = useCallback((row: HTMLDivElement | null) => {
    row?.scrollIntoView({ block: "nearest" });
  }, []);

  useEffect(() => {
    if (highlightIndex >= 0) {
      channelListRef.current?.scrollToIndex({
        index: highlightIndex,
        align: "center",
      });
    }
  }, [highlightIndex]);

  const modelEntries = useMemo(
    () =>
      Array.from(
        new Set(
          channels.flatMap((channel) => Object.keys(channel.models ?? {})),
        ),
      ).sort(),
    [channels],
  );
  const totalWeight = useMemo(
    () =>
      provider.channels.reduce(
        (sum, channel) =>
          sum + (channel.enabled && channel.weight > 0 ? channel.weight : 0),
        0,
      ),
    [provider.channels],
  );

  const handleQuickTest = async (channel: MonoizeChannel, model: string) => {
    setQuickTestingChannelId(channel.id);
    try {
      await runChannelQuickTest(provider, channel, model, t);
    } finally {
      setQuickTestingChannelId(null);
      mutate(SWR_KEYS.PROVIDERS);
    }
  };

  return (
    <div className="flex flex-col gap-3.5 border-t bg-muted/20 px-3 py-3 md:gap-4 md:py-3.5 md:pl-14 md:pr-5">
      {mobileActions}
      <ChannelsSection
        provider={provider}
        channels={channels}
        compact={compact}
        totalWeight={totalWeight}
        globalProbeModel={globalProbeModel}
        highlightChannelId={highlightChannelId}
        highlightIndex={highlightIndex}
        channelListRef={channelListRef}
        revealChannel={revealChannel}
        quickTestingChannelId={quickTestingChannelId}
        onQuickTest={handleQuickTest}
        onOpenSelectTest={(target, models) =>
          openTest({
            providerId: provider.id,
            providerName: provider.name,
            channelId: target.id,
            channelName: target.name,
            providerType: target.provider_type,
            modelOverrides: target.model_overrides,
            initialStream:
              target.active_probe_stream_override ??
              provider.active_probe_stream_override ??
              globalProbeStream ??
              true,
            models,
          })
        }
        onToggleChannel={onToggleChannel}
      />

      <ModelsSection
        provider={provider}
        modelEntries={modelEntries}
        modelMetadataById={modelMetadataById}
        unpricedModelIdSet={unpricedModelIdSet}
      />
    </div>
  );
}
