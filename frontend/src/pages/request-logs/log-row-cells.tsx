import { logStatus } from "./utils";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { CopyButton } from "@/components/ui/copy-button";
import { Info, ScanSearch, Search, TriangleAlert, Zap } from "lucide-react";
import {
  Popover,
  PopoverTrigger,
  PopoverContent,
} from "@/components/ui/popover";
import { useMediaQuery } from "@/hooks/use-media-query";
import { Badge } from "@/components/ui/badge";
import { Root as Tooltip, Trigger as TooltipTrigger } from "@radix-ui/react-tooltip";
import { TooltipContent, TooltipProvider } from "@/components/ui/tooltip";
import { ModelBadge } from "@/components/ModelBadge";
import { cn } from "@/lib/utils";
import { formatDateTime } from "@/lib/format-time";
import type { CatalogMultiplier, RequestLog } from "@/lib/api";
import { describeCondition, describeFactor } from "@/pages/model-pricing/catalog-format";
import {
  formatNanoPerTokenPerMillion,
  formatUsdDecimal,
  isZeroIntegerString,
  normalizeMultiplier,
} from "@/lib/exact-decimal";
import {
  asObject,
  billingValueTranslationKey,
  computeTps,
  formatCachePercentage,
  formatCost,
  formatDuration,
  getDurationMs,
  getTtfbMs,
  readNanoString,
  readNumber,
  readTokenCount,
  readableAffinityTarget,
  retryAttemptRows,
  sameAsciiModelName,
  triedProvidersOf,
  type RetryAttemptRow,
} from "./utils";

const tokenNumber = new Intl.NumberFormat("en-US");

function formatTokenCount(value: number | null | undefined) {
  return value == null ? "-" : tokenNumber.format(value);
}

interface LogRowCellsProps {
  affinityTargetNames: ReadonlyMap<string, string>;
  log: RequestLog;
  isAdmin: boolean;
  showIp: boolean;
  compact?: {
    header: (channel: ReactNode) => ReactNode;
    expanded: boolean;
    showUsage: boolean;
  };
  t: (key: string, options?: Record<string, unknown>) => string;
  onSearchId: (field: "request_id" | "session_id", id: string) => void;
  onOpenCapture: (log: RequestLog) => void;
  onTooltipOpenChange: (tooltipId: string, open: boolean) => void;
}

export function LogRowCells({
  affinityTargetNames,
  log,
  isAdmin,
  showIp,
  compact,
  t,
  onSearchId,
  onOpenCapture,
  onTooltipOpenChange,
}: LogRowCellsProps) {
  const rowTooltipIdsRef = useRef<Set<string>>(new Set());
  const tooltipPrefix = log.request_id || log.id;

  const bindTooltipOpenChange = useCallback(
    (suffix: string) => {
      const tooltipId = `${tooltipPrefix}:${suffix}`;
      return (open: boolean) => {
        if (open) rowTooltipIdsRef.current.add(tooltipId);
        else rowTooltipIdsRef.current.delete(tooltipId);
        onTooltipOpenChange(tooltipId, open);
      };
    },
    [onTooltipOpenChange, tooltipPrefix],
  );

  useEffect(() => {
    const tooltipIds = rowTooltipIdsRef.current;
    return () => {
      for (const tooltipId of tooltipIds) {
        onTooltipOpenChange(tooltipId, false);
      }
      tooltipIds.clear();
    };
  }, [onTooltipOpenChange]);

  if (compact && !compact.expanded && !compact.showUsage) {
    return <td>{compact.header(null)}</td>;
  }

  const requestTooltipOpenChange = bindTooltipOpenChange("request");
  const modelTooltipOpenChange = bindTooltipOpenChange("model");
  const tokenTooltipOpenChange = bindTooltipOpenChange("token");
  const channelTooltipOpenChange = bindTooltipOpenChange("channel");
  const durationTooltipOpenChange = bindTooltipOpenChange("duration");
  const inputTooltipOpenChange = bindTooltipOpenChange("input");
  const outputTooltipOpenChange = bindTooltipOpenChange("output");
  const costTooltipOpenChange = bindTooltipOpenChange("cost");

  const internalSourceDisplay =
    !log.api_key?.name && log.request_kind === "playground"
      ? t("requestLogs.playgroundSource")
      : !log.api_key?.name && log.request_kind === "active_probe_connectivity"
        ? t("requestLogs.modelProbe")
        : null;
  const tokenName = internalSourceDisplay || log.api_key?.name;
  const tokenDisplay = tokenName || "-";
  const durationMs = getDurationMs(log);
  const ttfbMs = getTtfbMs(log);
  const duration = formatDuration(durationMs);
  const ttfb = formatDuration(ttfbMs);
  const computedTps = computeTps(log);
  const channelDisplay = log.channel?.name?.trim() || log.channel?.id || null;
  const providerDisplay =
    log.provider?.name?.trim() || log.provider?.id || null;
  const affinityHit = log.affinity?.hit === true;
  const triedProviders = triedProvidersOf(log);
  const hasTriedProviders = triedProviders.length > 0;
  const attemptRows = hasTriedProviders ? retryAttemptRows(log) : [];
  const affinityTargetDisplay = readableAffinityTarget(
    log,
    affinityTargetNames,
  );
  const showUpstreamResponseModel =
    isAdmin &&
    typeof log.upstream_response_model === "string" &&
    log.upstream_response_model.trim() !== "" &&
    !sameAsciiModelName(log.model, log.upstream_response_model);
  const hasModelDetails = Boolean(
    (log.upstream_model && log.upstream_model !== log.model) ||
    showUpstreamResponseModel ||
    (log.provider?.multiplier != null && log.provider.multiplier !== "1") ||
    log.reasoning_effort,
  );
  const costDisplay = formatCost(log.billing?.charge_nano_usd);
  const usageSnapshot = asObject(log.usage);
  const usageInput = asObject(usageSnapshot?.input);
  const usageOutput = asObject(usageSnapshot?.output);
  const billingSnapshot = asObject(log.billing?.breakdown);
  // MP-B6: version 2 breakdowns stay readable; version 3 is the only shape
  // written after the cutover, with flat line items and top-level tiers.
  const isV3Breakdown = billingSnapshot?.version === 3;
  const billingInput = asObject(billingSnapshot?.input);
  const billingOutput = asObject(billingSnapshot?.output);
  const billingTier = asObject(billingSnapshot?.tier);
  const multiplierRaw =
    isV3Breakdown && typeof billingSnapshot?.channel_multiplier === "string"
      ? billingSnapshot.channel_multiplier
      : typeof billingSnapshot?.provider_multiplier === "string"
        ? billingSnapshot.provider_multiplier
        : null;
  const multiplier =
    multiplierRaw != null ? normalizeMultiplier(multiplierRaw) : null;
  const groupBillingRatio =
    isV3Breakdown && typeof billingSnapshot?.group_billing_ratio === "string"
      ? normalizeMultiplier(billingSnapshot.group_billing_ratio)
      : null;
  const tokenLineItems = Array.isArray(billingSnapshot?.token_line_items)
    ? billingSnapshot.token_line_items
        .map(asObject)
        .filter((item): item is Record<string, unknown> => item != null)
    : [];
  const meterLineItems = Array.isArray(billingSnapshot?.meter_line_items)
    ? billingSnapshot.meter_line_items
        .map(asObject)
        .filter((item): item is Record<string, unknown> => item != null)
    : [];
  const toolLineItems = Array.isArray(billingSnapshot?.tool_line_items)
    ? billingSnapshot.tool_line_items
        .map(asObject)
        .filter((item): item is Record<string, unknown> => item != null)
    : [];
  const visibleTokenLineItems = tokenLineItems.filter((item) => {
    const charge = readNanoString(item, "charge_nano");
    const quantity = readNumber(item.quantity);
    return charge !== "0" && quantity !== 0;
  });
  const visibleMeterLineItems = meterLineItems.filter((item) => {
    const charge = readNanoString(item, "charge_nano");
    const quantity = readNumber(item.quantity);
    return charge !== "0" && quantity !== 0;
  });
  const visibleToolLineItems = toolLineItems.filter((item) => {
    const charge = readNanoString(item, "charge_nano");
    const quantity = readNumber(item.quantity);
    return charge !== "0" && quantity !== 0;
  });
  const hasMatrixLineItems =
    visibleTokenLineItems.length > 0 ||
    visibleMeterLineItems.length > 0 ||
    visibleToolLineItems.length > 0;
  const contextTier =
    typeof billingTier?.context_tier === "string" && billingTier.context_tier
      ? billingTier.context_tier
      : null;
  const serviceTier = isV3Breakdown
    ? typeof billingSnapshot?.service_tier === "string" &&
      billingSnapshot.service_tier
      ? billingSnapshot.service_tier
      : null
    : typeof billingTier?.service_tier === "string" && billingTier.service_tier
      ? billingTier.service_tier
      : null;
  const billingMode =
    typeof billingSnapshot?.billing_mode === "string"
      ? billingSnapshot.billing_mode
      : null;
  const pricingModelKey =
    typeof billingSnapshot?.pricing_model_key === "string"
      ? billingSnapshot.pricing_model_key
      : null;
  const origin = asObject(billingSnapshot?.catalog_origin);
  const priceRules = Array.isArray(billingSnapshot?.applied_multipliers)
    ? (billingSnapshot.applied_multipliers as CatalogMultiplier[])
    : [];
  const appliedTierIndex = readNumber(billingSnapshot?.applied_tier_index);
  const freeReason =
    isV3Breakdown && typeof billingSnapshot?.free_reason === "string"
      ? billingSnapshot.free_reason
      : null;
  const unpricedToolClasses =
    isV3Breakdown && Array.isArray(billingSnapshot?.unpriced_tool_classes)
      ? billingSnapshot.unpriced_tool_classes.filter(
          (value): value is string => typeof value === "string",
        )
      : [];
  const isEstimatedBilling = billingSnapshot?.estimated === true;
  const billingExemptionReason =
    typeof billingSnapshot?.exemption_reason === "string"
      ? billingSnapshot.exemption_reason
      : null;
  const isAdminUnpricedExemption =
    billingExemptionReason === "admin_unpriced_model";

  const formatRatePerMillion = (nanoPerToken: string | null) => {
    if (!nanoPerToken) return "-";
    const formatted = formatNanoPerTokenPerMillion(nanoPerToken);
    return formatted === "—" ? "-" : `${formatted}/1M`;
  };
  const localizeBillingValue = (
    dimension: Parameters<typeof billingValueTranslationKey>[0],
    value: unknown,
  ) => {
    if (typeof value !== "string" || !value) return null;
    const translationKey = billingValueTranslationKey(dimension, value);
    return translationKey ? t(translationKey) : value;
  };
  const formatUnitRate = (nanoPerUnit: string | null, unit: unknown) => {
    const rawUnit = typeof unit === "string" && unit ? unit : null;
    const unitLabel =
      localizeBillingValue("unit", rawUnit) ??
      t("requestLogs.billingUnitGeneric");
    return rawUnit === "token"
      ? formatRatePerMillion(nanoPerUnit)
      : `${formatCost(nanoPerUnit)}/${unitLabel}`;
  };
  const formatRateTimesUsage = (
    tokens: number | null,
    rateNano: string | null,
    chargeNano: string | null,
  ) => {
    if (
      tokens == null ||
      !rateNano ||
      !chargeNano ||
      isZeroIntegerString(chargeNano)
    ) {
      return null;
    }
    return `${formatTokenCount(tokens)} × ${formatRatePerMillion(rateNano)} = ${formatCost(chargeNano)}`;
  };
  const formatLineItemDetail = (item: Record<string, unknown>) => {
    const quantity = readNumber(item.quantity);
    const usdPerMillion =
      typeof item.usd_per_1m === "string" ? item.usd_per_1m : null;
    const unitPrice = readNanoString(item, "unit_price_nano");
    const charge = readNanoString(item, "charge_nano");
    if (quantity == null || !charge || isZeroIntegerString(charge)) {
      return null;
    }
    if (usdPerMillion) {
      return `${formatTokenCount(quantity)} × ${formatUsdDecimal(usdPerMillion, 6)}/1M = ${formatCost(charge)}`;
    }
    if (!unitPrice) return null;
    return `${formatTokenCount(quantity)} × ${formatUnitRate(unitPrice, item.unit)} = ${formatCost(charge)}`;
  };
  // MP-B1 v3 line items carry decimal USD rates: `usd_per_1m` for token
  // classes, `usd` (+ `per` for tools) otherwise.
  const formatV3LineItemDetail = (item: Record<string, unknown>) => {
    const quantity = readNumber(item.quantity);
    const charge = readNanoString(item, "charge_nano");
    if (quantity == null || !charge || isZeroIntegerString(charge)) return null;
    if (typeof item.usd_per_1m === "string" && item.usd_per_1m) {
      return `${formatTokenCount(quantity)} × $${item.usd_per_1m}/1M = ${formatCost(charge)}`;
    }
    if (typeof item.usd === "string" && item.usd) {
      const perLabel =
        typeof item.per === "string" && item.per
          ? (localizeBillingValue("toolUnit", item.per) ?? item.per)
          : null;
      const rate = perLabel ? `$${item.usd}/${perLabel}` : `$${item.usd}`;
      return `${formatTokenCount(quantity)} × ${rate} = ${formatCost(charge)}`;
    }
    return null;
  };
  const lineItemDetail = (item: Record<string, unknown>) =>
    isV3Breakdown ? formatV3LineItemDetail(item) : formatLineItemDetail(item);
  const lineItemLabel = (item: Record<string, unknown>) => {
    const usageClass = localizeBillingValue("usageClass", item.usage_class);
    const modality = localizeBillingValue("modality", item.modality);
    const cacheTtl = localizeBillingValue("cacheTtl", item.cache_ttl);
    const itemContextTier = localizeBillingValue(
      "contextTier",
      item.context_tier,
    );
    const itemServiceTier = localizeBillingValue(
      "serviceTier",
      item.service_tier,
    );
    const parts = [
      usageClass,
      modality ? `${t("requestLogs.billingModality")}: ${modality}` : null,
      cacheTtl ? `${t("requestLogs.billingCacheTtl")}: ${cacheTtl}` : null,
      itemContextTier
        ? `${t("requestLogs.contextTier")}: ${itemContextTier}`
        : null,
      itemServiceTier
        ? `${t("requestLogs.serviceTier")}: ${itemServiceTier}`
        : null,
    ].filter((value): value is string => value != null);
    return parts.join(" / ");
  };

  const inputDetailRows: Array<[string, string]> = [];
  const outputDetailRows: Array<[string, string]> = [];

  const inputTotal =
    readTokenCount(usageInput, "total_tokens") ?? log.tokens?.input ?? null;
  const inputUsageUnavailable = inputTotal == null;
  const inputText = readTokenCount(usageInput, "text_tokens");
  const inputCached =
    readTokenCount(usageInput, "cached_tokens") ??
    log.tokens?.cache_read ??
    null;
  const inputCachePercentage = formatCachePercentage(inputCached, inputTotal);
  const inputCacheCreation =
    readTokenCount(usageInput, "cache_creation_tokens") ??
    log.tokens?.cache_creation ??
    null;
  const inputUncached =
    readTokenCount(usageInput, "uncached_tokens") ??
    Math.max(
      (inputTotal ?? 0) - (inputCached ?? 0) - (inputCacheCreation ?? 0),
      0,
    );
  const inputAudio = readTokenCount(usageInput, "audio_tokens");
  const inputImage = readTokenCount(usageInput, "image_tokens");

  const hasInputBreakdown = !!(
    inputCached ||
    inputCacheCreation ||
    inputText ||
    inputAudio ||
    inputImage
  );

  if (inputTotal) {
    inputDetailRows.push([
      t("requestLogs.totalTokens"),
      formatTokenCount(inputTotal),
    ]);
  }
  if (hasInputBreakdown && inputUncached) {
    inputDetailRows.push([
      t("requestLogs.uncachedTokens"),
      formatTokenCount(inputUncached),
    ]);
  }
  if (inputText) {
    inputDetailRows.push([
      t("requestLogs.textTokens"),
      formatTokenCount(inputText),
    ]);
  }
  if (inputCached) {
    inputDetailRows.push([
      t("requestLogs.cachedTokens"),
      formatTokenCount(inputCached),
    ]);
  }
  if (inputCacheCreation) {
    inputDetailRows.push([
      t("requestLogs.cacheCreationTokens"),
      formatTokenCount(inputCacheCreation),
    ]);
  }
  if (inputAudio) {
    inputDetailRows.push([
      t("requestLogs.audioTokens"),
      formatTokenCount(inputAudio),
    ]);
  }
  if (inputImage) {
    inputDetailRows.push([
      t("requestLogs.imageTokens"),
      formatTokenCount(inputImage),
    ]);
  }

  const outputTotal =
    readTokenCount(usageOutput, "total_tokens") ?? log.tokens?.output ?? null;
  const outputUsageUnavailable = outputTotal == null;
  const outputNonReasoning =
    readTokenCount(usageOutput, "non_reasoning_tokens") ??
    Math.max((log.tokens?.output ?? 0) - (log.tokens?.reasoning ?? 0), 0);
  const outputText = readTokenCount(usageOutput, "text_tokens");
  const outputReasoning =
    readTokenCount(usageOutput, "reasoning_tokens") ??
    log.tokens?.reasoning ??
    null;
  const outputAudio = readTokenCount(usageOutput, "audio_tokens");
  const outputImage = readTokenCount(usageOutput, "image_tokens");

  const hasOutputBreakdown = !!(
    outputReasoning ||
    outputText ||
    outputAudio ||
    outputImage
  );

  if (outputTotal) {
    outputDetailRows.push([
      t("requestLogs.totalTokens"),
      formatTokenCount(outputTotal),
    ]);
  }
  if (hasOutputBreakdown && outputNonReasoning) {
    outputDetailRows.push([
      t("requestLogs.nonReasoningTokens"),
      formatTokenCount(outputNonReasoning),
    ]);
  }
  if (outputText) {
    outputDetailRows.push([
      t("requestLogs.textTokens"),
      formatTokenCount(outputText),
    ]);
  }
  if (outputReasoning) {
    outputDetailRows.push([
      t("requestLogs.reasoningTokens"),
      formatTokenCount(outputReasoning),
    ]);
  }
  if (outputAudio) {
    outputDetailRows.push([
      t("requestLogs.audioTokens"),
      formatTokenCount(outputAudio),
    ]);
  }
  if (outputImage) {
    outputDetailRows.push([
      t("requestLogs.imageTokens"),
      formatTokenCount(outputImage),
    ]);
  }

  // FL4a-3: two decimal places, `t/s` unit, no approximation prefix.
  const tpsValue = computedTps ? `${computedTps.value.toFixed(2)} t/s` : null;
  const durationBadge = duration ? (
    <Badge
      variant="secondary"
      className={cn(
        "text-[10px] h-5 px-1 font-mono rounded-md border-0 cursor-default",
        "bg-muted text-muted-foreground",
      )}
    >
      {duration}
    </Badge>
  ) : null;
  const ttfbBadge = ttfb ? (
    <Badge
      variant="secondary"
      className="text-[10px] h-5 px-1 font-mono rounded-md border-info-border bg-info-soft text-info-foreground"
    >
      {ttfb}
    </Badge>
  ) : null;
  const hopCountBadge = hasTriedProviders ? (
    <Badge
      variant="secondary"
      className="text-[10px] h-5 px-1 font-mono rounded-md border-warning-border bg-warning-soft text-warning-foreground"
    >
      {t("requestLogs.retryHopCount", { count: triedProviders.length })}
    </Badge>
  ) : null;
  const streamBadge = log.is_stream ? (
    <Badge
      variant="secondary"
      className="text-[10px] h-5 px-1 font-mono rounded-md border-info-border bg-info-soft text-info-foreground"
    >
      {t("requestLogs.streamBadge")}
    </Badge>
  ) : (
    <Badge
      variant="secondary"
      className="text-[10px] h-5 px-1 font-mono rounded-md border-warning-border bg-warning-soft text-warning-foreground"
    >
      {t("requestLogs.nonStreamBadge")}
    </Badge>
  );
  const timingTooltipContent = (
    <div className="min-w-[150px] space-y-0.5 text-xs">
      {duration && (
        <div className="flex items-center justify-between gap-3">
          <span className="text-muted-foreground">
            {t("requestLogs.duration")}
          </span>
          <span className="font-mono">{duration}</span>
        </div>
      )}
      {ttfb && (
        <div className="flex items-center justify-between gap-3">
          <span className="text-muted-foreground">{t("requestLogs.ttfb")}</span>
          <span className="font-mono">{ttfb}</span>
        </div>
      )}
      {tpsValue && (
        <div className="flex items-center justify-between gap-3">
          <span className="text-muted-foreground">{t("requestLogs.tps")}</span>
          <span className="font-mono">{tpsValue}</span>
        </div>
      )}
      {attemptRows.length > 0 && (
        <div className="border-t border-border/50 pt-1 mt-1">
          <RetryAttemptList rows={attemptRows} t={t} />
        </div>
      )}
    </div>
  );

  const inputUncachedCostDetail = formatRateTimesUsage(
    readTokenCount(billingInput, "billed_uncached_tokens"),
    readNanoString(billingInput, "unit_price_nano"),
    readNanoString(billingInput, "uncached_charge_nano"),
  );
  const inputCachedCostDetail = formatRateTimesUsage(
    readTokenCount(billingInput, "billed_cached_tokens"),
    readNanoString(billingInput, "cached_unit_price_nano"),
    readNanoString(billingInput, "cached_charge_nano"),
  );
  const inputCacheCreationCostDetail = formatRateTimesUsage(
    readTokenCount(billingInput, "billed_cache_creation_tokens"),
    readNanoString(billingInput, "cache_creation_unit_price_nano"),
    readNanoString(billingInput, "cache_creation_charge_nano"),
  );
  const outputTextCostDetail = formatRateTimesUsage(
    readTokenCount(billingOutput, "billed_non_reasoning_tokens"),
    readNanoString(billingOutput, "unit_price_nano"),
    readNanoString(billingOutput, "non_reasoning_charge_nano"),
  );
  const outputReasoningCostDetail = formatRateTimesUsage(
    readTokenCount(billingOutput, "billed_reasoning_tokens"),
    readNanoString(billingOutput, "reasoning_unit_price_nano"),
    readNanoString(billingOutput, "reasoning_charge_nano"),
  );
  const { label: statusLabel, color: statusIndicatorClass } = logStatus(
    log.status,
    t,
  );
  const isFailureRow = log.status === "error" || log.status === "client_gone";
  const showErrorChip =
    isFailureRow && inputUsageUnavailable && outputUsageUnavailable;
  const errorChipText =
    [
      log.error?.http_status != null ? String(log.error.http_status) : null,
      log.error?.code || null,
    ]
      .filter((part): part is string => part != null)
      .join(" · ") || statusLabel;
  const baseCharge = readNanoString(billingSnapshot, "base_charge_nano");
  const visibleBaseCharge =
    baseCharge != null && !isZeroIntegerString(baseCharge) ? baseCharge : null;
  const hasBreakdownContent = !!(
    hasMatrixLineItems ||
    contextTier ||
    serviceTier ||
    inputUncachedCostDetail ||
    inputCachedCostDetail ||
    inputCacheCreationCostDetail ||
    outputTextCostDetail ||
    outputReasoningCostDetail ||
    visibleBaseCharge ||
    multiplier != null ||
    billingMode ||
    pricingModelKey ||
    groupBillingRatio ||
    freeReason ||
    unpricedToolClasses.length > 0 ||
    isAdminUnpricedExemption ||
    (!compact && !billingSnapshot)
  );

  const channel = isAdmin ? (
    <CellTooltip
      onOpenChange={channelTooltipOpenChange}
      triggerClassName={
        compact
          ? "relative z-[1] min-w-0 max-w-full gap-1 text-left text-[13px] text-muted-foreground whitespace-normal [overflow-wrap:anywhere]"
          : "h-4 gap-1 text-[10px] text-muted-foreground"
      }
      trigger={
        <>
          <span className={compact ? "-translate-y-px" : undefined}>
            {compact && (
              <span className="sr-only">{t("requestLogs.channel")} </span>
            )}
            {channelDisplay ?? "-"}
          </span>
          {affinityHit ? (
            <Badge
              variant="secondary"
              className="h-4 shrink-0 rounded-md border-info-border bg-info-soft px-1 text-[10px] font-normal text-info-foreground"
            >
              {t("requestLogs.stickySession")}
            </Badge>
          ) : null}
        </>
      }
    >
      <div className="max-w-[480px] space-y-1 text-xs">
        {attemptRows.length > 0 && (
          <RetryAttemptList rows={attemptRows} t={t} />
        )}
        {providerDisplay && (
          <div>
            {t("requestLogs.modelProvider")}: {providerDisplay}
          </div>
        )}
        {channelDisplay && (
          <div className="flex items-center gap-1">
            <span>
              {t("requestLogs.channel")}: {channelDisplay}
            </span>
            {log.affinity?.hit === true && (
              <Badge
                variant="secondary"
                className="h-4 rounded-md px-1 text-[10px] font-normal"
              >
                {t("requestLogs.affinityHit")}
              </Badge>
            )}
          </div>
        )}
        {affinityTargetDisplay && (
          <div>
            {t("requestLogs.affinityTarget")}: {affinityTargetDisplay}
          </div>
        )}
        {log.session_affinity_value && (
          <div>
            {t("requestLogs.sessionAffinity")}: {log.session_affinity_value}
          </div>
        )}
        {log.upstream_model && log.upstream_model !== log.model && (
          <div>
            {t("requestLogs.upstreamModel")}: {log.upstream_model}
          </div>
        )}
        {showUpstreamResponseModel ? (
          <div>
            {t("requestLogs.upstreamResponseModel")}:{" "}
            {log.upstream_response_model}
          </div>
        ) : null}
      </div>
    </CellTooltip>
  ) : null;

  const modelCell = (!compact || hasModelDetails) && (
    <td className="align-middle whitespace-nowrap md:px-2 md:py-1">
      <span
        className={
          compact
            ? "flex"
            : "inline-flex h-9 flex-col items-start justify-center leading-4"
        }
      >
        <CellTooltip
          onOpenChange={modelTooltipOpenChange}
          triggerClassName={
            compact ? "order-last text-sm text-primary" : "h-5 gap-1"
          }
          trigger={
            compact ? (
              t("requestLogs.modelDetails")
            ) : (
              <>
                <ModelBadge
                  model={log.model}
                  multiplier={log.provider?.multiplier}
                  showDetails={false}
                  truncateModelText={false}
                  className="h-5 min-w-max gap-1.5 border-0 px-0 hover:bg-transparent"
                />
                {showUpstreamResponseModel ? (
                  <span className="font-mono text-[10px] text-warning-foreground">
                    ↳ {log.upstream_response_model}
                  </span>
                ) : null}
              </>
            )
          }
        >
          <div className="min-w-[180px] space-y-0.5 text-xs">
            <div className="flex items-center justify-between gap-3">
              <span>{t("requestLogs.model")}</span>
              <span className="font-mono">{log.model}</span>
            </div>
            {log.upstream_model && log.upstream_model !== log.model && (
              <div className="flex items-center justify-between gap-3">
                <span>{t("requestLogs.upstreamModel")}</span>
                <span className="font-mono">{log.upstream_model}</span>
              </div>
            )}
            {showUpstreamResponseModel ? (
              <div className="flex items-center justify-between gap-3">
                <span>{t("requestLogs.upstreamResponseModel")}</span>
                <span className="font-mono">{log.upstream_response_model}</span>
              </div>
            ) : null}
            {isAdmin && providerDisplay && (
              <div className="flex items-center justify-between gap-3">
                <span>{t("requestLogs.modelProvider")}</span>
                <span>{providerDisplay}</span>
              </div>
            )}
            {log.provider?.multiplier != null &&
              log.provider.multiplier !== "1" && (
                <div className="flex items-center justify-between gap-3">
                  <span>{t("requestLogs.multiplier")}</span>
                  <span className="font-mono">{log.provider.multiplier}x</span>
                </div>
              )}
            {log.reasoning_effort && (
              <div className="flex items-center justify-between gap-3">
                <span>{t("requestLogs.reasoningEffort")}</span>
                <span className="font-mono">{log.reasoning_effort}</span>
              </div>
            )}
          </div>
        </CellTooltip>
        {!compact && channel}
      </span>
    </td>
  );

  const usageClass =
    "text-right text-[13px] leading-5 tabular-nums [overflow-wrap:anywhere]";
  const labelClass = compact?.showUsage
    ? "sr-only"
    : "block text-xs text-muted-foreground";
  const tokenCells = (
    <>
      <td
        data-usage=""
        className={
          compact
            ? cn(usageClass, showErrorChip && "col-span-full text-left")
            : "min-w-32 whitespace-nowrap px-2 py-1 text-right align-middle font-mono text-muted-foreground"
        }
      >
        {compact && !showErrorChip && (
          <span className={labelClass}>{t("requestLogs.input")}</span>
        )}
        {showErrorChip ? (
          <Badge
            variant="secondary"
            className={cn(
              "text-[10px] h-5 px-1 font-mono rounded-md",
              log.status === "client_gone"
                ? "border-warning-border bg-warning-soft text-warning-foreground"
                : "border-error-border bg-error-soft text-error-foreground",
            )}
          >
            {errorChipText}
          </Badge>
        ) : (
          <TokenCount
            rows={inputDetailRows}
            unavailable={
              inputUsageUnavailable ? t("requestLogs.usageUnavailable") : null
            }
            onOpenChange={inputTooltipOpenChange}
            triggerClassName={cn(
              "max-w-full leading-4",
              !compact && inputCached != null && inputCachePercentage
                ? "flex-col items-end"
                : "items-center",
            )}
            trigger={
              <>
                <span
                  className={cn(
                    "text-sm font-medium tabular-nums max-md:text-[13px] md:h-4 md:whitespace-nowrap",
                    inputTotal != null && "text-foreground",
                  )}
                >
                  {formatTokenCount(inputTotal)}
                </span>
                {!compact && inputCached != null && inputCachePercentage ? (
                  <span className="h-4 whitespace-nowrap text-[10px] text-muted-foreground tabular-nums">
                    {formatTokenCount(inputCached)} / {inputCachePercentage}
                  </span>
                ) : null}
              </>
            }
          />
        )}
      </td>

      {(!compact || !showErrorChip) && (
        <td
          data-usage=""
          className={
            compact
              ? usageClass
              : "min-w-24 whitespace-nowrap px-2 py-1 text-right align-middle font-mono text-muted-foreground"
          }
        >
          {compact && (
            <span className={labelClass}>{t("requestLogs.output")}</span>
          )}
          <TokenCount
            rows={outputDetailRows}
            unavailable={
              outputUsageUnavailable ? t("requestLogs.usageUnavailable") : null
            }
            onOpenChange={outputTooltipOpenChange}
            triggerClassName={cn(
              "max-w-full text-sm font-medium tabular-nums max-md:text-[13px]",
              outputTotal != null && "text-foreground",
            )}
            trigger={formatTokenCount(outputTotal)}
          />
        </td>
      )}

      {compact && !showErrorChip && (
        <>
          <td data-usage="" className={usageClass}>
            <span className={labelClass}>
              {t("requestLogs.billingUsageCacheRead")}
            </span>
            <span className="cursor-default">
              {formatTokenCount(inputCached)}
              {inputCachePercentage && (
                <span className="whitespace-nowrap text-xs text-muted-foreground">
                  {" "}
                  ({inputCachePercentage})
                </span>
              )}
            </span>
          </td>
          <td data-usage="" className={usageClass}>
            <span className={labelClass}>
              {t("requestLogs.billingUsageCacheWrite")}
            </span>
            <span className="cursor-default">{formatTokenCount(inputCacheCreation)}</span>
          </td>
        </>
      )}
    </>
  );

  const compactHeader = compact && <td>{compact.header(channel)}</td>;
  if (compact && !compact.expanded) {
    return (
      <>
        {compactHeader}
        {tokenCells}
      </>
    );
  }

  return (
    <>
      {compactHeader}
      {compact && tokenCells}
      <td
        data-pair=""
        className="whitespace-nowrap align-middle font-mono text-muted-foreground md:px-2 md:py-1"
      >
        {compact && (
          <span className="block font-sans text-xs text-muted-foreground">
            {t("requestLogs.requestId")}
          </span>
        )}
        <span className="inline-flex w-full flex-col leading-4">
          {!compact && (
            <span className="h-4 whitespace-nowrap">
              {formatDateTime(log.created_at)}
            </span>
          )}
          <span
            className={cn("flex w-full items-center gap-1", !compact && "h-6")}
          >
            {log.request_id ? (
              <LogIdentifiers
                requestId={log.request_id}
                sessions={log.session_ids}
                onOpenChange={requestTooltipOpenChange}
                onSearch={onSearchId}
                t={t}
                status={
                  !compact && (
                    <span
                      role="img"
                      aria-label={statusLabel}
                      className={cn(
                        "size-1.5 shrink-0 rounded-full",
                        statusIndicatorClass,
                      )}
                    />
                  )
                }
              >
                <div className="space-y-0.5 text-xs">
                  {isFailureRow && (
                    <>
                      {log.error?.http_status != null && (
                        <div>
                          {t("requestLogs.errorStatus")}:{" "}
                          {log.error?.http_status}
                        </div>
                      )}
                      {log.error?.code && (
                        <div>
                          {t("requestLogs.errorCode")}: {log.error.code}
                        </div>
                      )}
                      {log.error?.message && (
                        <div className="whitespace-pre-wrap break-words">
                          {t("requestLogs.errorMessage")}: {log.error.message}
                        </div>
                      )}
                    </>
                  )}
                  {attemptRows.length > 0 && (
                    <div className="mt-1 border-t border-border/50 pt-1">
                      <RetryAttemptList rows={attemptRows} t={t} />
                    </div>
                  )}
                </div>
              </LogIdentifiers>
            ) : (
              <span className="h-4 whitespace-nowrap text-muted-foreground/50">
                -
              </span>
            )}
            {log.has_capture === true && log.request_id ? (
              <button
                type="button"
                aria-label={t("requestLogs.capture.open")}
                aria-haspopup="dialog"
                title={t("requestLogs.capture.open")}
                onClick={() => onOpenCapture(log)}
                className="ml-auto inline-flex size-6 shrink-0 items-center justify-center rounded-md border border-border/60 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <ScanSearch className="h-3.5 w-3.5" />
              </button>
            ) : null}
          </span>
        </span>
      </td>

      {!compact && modelCell}

      {(!compact || tokenName || isAdmin) && (
        <td
          data-pair=""
          className="align-middle leading-4 md:min-w-24 md:whitespace-nowrap md:px-2 md:py-1"
        >
          {compact && (
            <span className="block font-sans text-xs text-muted-foreground">
              {[
                isAdmin && t("requestLogs.username"),
                tokenName && t("requestLogs.tokenName"),
              ]
                .filter(Boolean)
                .join(" / ")}
            </span>
          )}
          <span
            className={cn(
              "inline-flex items-start",
              compact
                ? "max-w-full flex-wrap items-center gap-x-1 whitespace-normal [overflow-wrap:anywhere]"
                : "max-w-24 flex-col",
            )}
          >
            {isAdmin && (
              <span className="max-w-full text-xs font-medium text-foreground md:h-4 md:truncate">
                {log.user?.username || "-"}
              </span>
            )}
            {compact ? (
              tokenName && (
                <span className="text-[13px]">
                  {isAdmin && (
                    <span aria-hidden className="text-muted-foreground">
                      /{" "}
                    </span>
                  )}
                  {tokenName}
                </span>
              )
            ) : (
              <CellTooltip
                onOpenChange={tokenTooltipOpenChange}
                triggerClassName={cn(
                  "h-4 max-w-full",
                  isAdmin
                    ? "text-[10px] text-muted-foreground"
                    : "text-[11px] text-muted-foreground",
                )}
                trigger={
                  <span className="min-w-0 truncate">{tokenDisplay}</span>
                }
              >
                <span className="text-xs">{tokenDisplay}</span>
              </CellTooltip>
            )}
          </span>
        </td>
      )}

      {compact && modelCell}
      <td className="whitespace-nowrap align-middle max-md:flex max-md:items-center max-md:gap-2 md:p-1">
        {compact && (
          <span className="block font-sans text-xs text-muted-foreground">
            {t("requestLogs.duration")}
          </span>
        )}
        <CellTooltip
          onOpenChange={durationTooltipOpenChange}
          triggerClassName="max-w-full gap-1 overflow-x-auto overflow-y-hidden align-middle [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
          trigger={
            <>
              {durationBadge}
              {ttfbBadge}
              {hopCountBadge}
              {streamBadge}
            </>
          }
        >
          {timingTooltipContent}
        </CellTooltip>
      </td>

      {!compact && tokenCells}

      {(!compact || hasBreakdownContent) && (
        <td className="text-right whitespace-nowrap font-mono align-middle md:px-2 md:py-1">
          {hasBreakdownContent ? (
            <CellTooltip
              onOpenChange={costTooltipOpenChange}
              triggerClassName={
                compact ? "font-sans text-sm text-primary" : "align-bottom"
              }
              contentClassName="max-w-[calc(100vw-1.5rem)] sm:max-w-xl"
              trigger={compact ? t("requestLogs.costBreakdown") : costDisplay}
            >
              <div className="w-[32rem] max-w-full space-y-0.5 text-xs">
                {billingMode && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.billingMode")}</span>
                    <span className="font-mono">{billingMode}</span>
                  </div>
                )}
                {pricingModelKey && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.pricingModel")}</span>
                    <span className="font-mono">{pricingModelKey}</span>
                  </div>
                )}
                {origin && typeof origin.provider === "string" && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("modelPricing.source")}</span>
                    <span className="font-mono">{origin.provider} / {String(origin.id)}</span>
                  </div>
                )}
                {typeof billingSnapshot?.priced_at === "string" && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("modelPricing.pricedAt")}</span>
                    <span>{formatDateTime(billingSnapshot.priced_at)}</span>
                  </div>
                )}
                {priceRules.map((rule, i) => (
                  <div key={i} className="flex flex-wrap items-center justify-between gap-2">
                    <span>{describeCondition(rule.when, t)}</span>
                    <span className="font-mono">{describeFactor(rule.factor)}</span>
                  </div>
                ))}
                {appliedTierIndex != null && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.appliedTier")}</span>
                    <span className="font-mono">{appliedTierIndex + 1}</span>
                  </div>
                )}
                {contextTier && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.contextTier")}</span>
                    <span className="font-mono">
                      {localizeBillingValue("contextTier", contextTier)}
                    </span>
                  </div>
                )}
                {serviceTier && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.serviceTier")}</span>
                    <span className="font-mono">
                      {localizeBillingValue("serviceTier", serviceTier)}
                    </span>
                  </div>
                )}
                {visibleTokenLineItems.map((item, index) => {
                  const detail = lineItemDetail(item);
                  if (!detail) return null;
                  return (
                    <div
                      key={`token-${index}`}
                      className="grid gap-0.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center sm:gap-3"
                    >
                      <span className="min-w-0 break-words">
                        {lineItemLabel(item)}
                      </span>
                      <span className="whitespace-nowrap font-mono sm:text-right">
                        {detail}
                      </span>
                    </div>
                  );
                })}
                {visibleMeterLineItems.map((item, index) => {
                  const detail = lineItemDetail(item);
                  if (!detail) return null;
                  return (
                    <div
                      key={`tool-${index}`}
                      className="grid gap-0.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center sm:gap-3"
                    >
                      <span className="min-w-0 break-words">
                        {lineItemLabel(item)}
                      </span>
                      <span className="whitespace-nowrap font-mono sm:text-right">
                        {detail}
                      </span>
                    </div>
                  );
                })}
                {visibleToolLineItems.map((item, index) => {
                  const detail = lineItemDetail(item);
                  if (!detail) return null;
                  return (
                    <div
                      key={`tool-${index}`}
                      className="grid gap-0.5 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-center sm:gap-3"
                    >
                      <span className="min-w-0 break-words">
                        {lineItemLabel(item)}
                      </span>
                      <span className="whitespace-nowrap font-mono sm:text-right">
                        {detail}
                      </span>
                    </div>
                  );
                })}
                {!hasMatrixLineItems && inputUncachedCostDetail && (
                  <div className="flex items-center justify-between gap-3">
                    <span>
                      {t("requestLogs.input")}
                      {inputCachedCostDetail
                        ? ` (${t("requestLogs.uncachedTokens")})`
                        : ""}
                    </span>
                    <span className="font-mono">{inputUncachedCostDetail}</span>
                  </div>
                )}
                {!hasMatrixLineItems && inputCachedCostDetail && (
                  <div className="flex items-center justify-between gap-3">
                    <span>
                      {t("requestLogs.input")} ({t("requestLogs.cachedTokens")})
                    </span>
                    <span className="font-mono">{inputCachedCostDetail}</span>
                  </div>
                )}
                {!hasMatrixLineItems && inputCacheCreationCostDetail && (
                  <div className="flex items-center justify-between gap-3">
                    <span>
                      {t("requestLogs.input")} (
                      {t("requestLogs.cacheCreationTokens")})
                    </span>
                    <span className="font-mono">
                      {inputCacheCreationCostDetail}
                    </span>
                  </div>
                )}
                {!hasMatrixLineItems && outputTextCostDetail && (
                  <div className="flex items-center justify-between gap-3">
                    <span>
                      {t("requestLogs.output")}
                      {outputReasoningCostDetail
                        ? ` (${t("requestLogs.nonReasoningTokens")})`
                        : ""}
                    </span>
                    <span className="font-mono">{outputTextCostDetail}</span>
                  </div>
                )}
                {!hasMatrixLineItems && outputReasoningCostDetail && (
                  <div className="flex items-center justify-between gap-3">
                    <span>
                      {t("requestLogs.output")} (
                      {t("requestLogs.reasoningTokens")})
                    </span>
                    <span className="font-mono">
                      {outputReasoningCostDetail}
                    </span>
                  </div>
                )}
                {visibleBaseCharge && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.baseCost")}</span>
                    <span className="font-mono">
                      {formatCost(visibleBaseCharge)}
                    </span>
                  </div>
                )}
                {multiplier != null && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.multiplier")}</span>
                    <span className="font-mono">{multiplier}x</span>
                  </div>
                )}
                {groupBillingRatio != null && groupBillingRatio !== "1" && (
                  <div className="flex items-center justify-between gap-3">
                    <span>{t("requestLogs.groupBillingRatio")}</span>
                    <span className="font-mono">{groupBillingRatio}x</span>
                  </div>
                )}
                {!billingSnapshot && (
                  <div className="text-muted-foreground">
                    {t("requestLogs.detailsUnavailable")}
                  </div>
                )}
                {freeReason === "unpriced" && (
                  <div className="text-warning text-xs flex items-center gap-1">
                    <Info className="size-3.5 shrink-0" aria-hidden="true" />
                    {t("requestLogs.freeReasonUnpriced")}
                  </div>
                )}
                {freeReason === "missing_usage" && (
                  <div className="text-warning text-xs flex items-center gap-1">
                    <Info className="size-3.5 shrink-0" aria-hidden="true" />
                    {t("requestLogs.freeReasonMissingUsage")}
                  </div>
                )}
                {unpricedToolClasses.length > 0 && (
                  <div className="text-warning text-xs flex items-center gap-1">
                    <TriangleAlert
                      className="size-3.5 shrink-0"
                      aria-hidden="true"
                    />
                    {t("requestLogs.unpricedToolClasses")}:{" "}
                    {unpricedToolClasses.join(", ")}
                  </div>
                )}
                {isEstimatedBilling && (
                  <div className="text-warning text-xs flex items-center gap-1">
                    <Zap className="size-3.5 shrink-0" aria-hidden="true" />
                    {t("requestLogs.estimatedBilling")}
                  </div>
                )}
                {isAdminUnpricedExemption && (
                  <div className="text-warning text-xs flex items-center gap-1">
                    <Info className="size-3.5 shrink-0" aria-hidden="true" />
                    {t("requestLogs.adminUnpricedExemption")}
                  </div>
                )}
                <div className="border-t border-muted pt-2 mt-2">
                  <div className="flex items-center justify-between gap-3">
                    <span className="text-xs text-muted-foreground">
                      {t("requestLogs.totalCost")}
                    </span>
                    <span className="font-mono text-xs">
                      {formatCost(log.billing?.charge_nano_usd)}
                    </span>
                  </div>
                </div>
              </div>
            </CellTooltip>
          ) : (
            <span
              className="inline-flex items-center whitespace-nowrap align-bottom"
              title={costDisplay}
            >
              {costDisplay}
            </span>
          )}
        </td>
      )}

      {(!compact || log.request_ip) && (
        <td className="whitespace-nowrap font-mono text-muted-foreground text-[11px] align-middle max-md:flex max-md:gap-2 md:px-2 md:py-1">
          {compact && (
            <span className="block font-sans text-xs text-muted-foreground">
              {t("requestLogs.requestIp")}
            </span>
          )}
          <span
            className={cn(
              "inline-block align-bottom transition-[filter] duration-150",
              !showIp && "blur-[3px]",
            )}
            title={showIp ? log.request_ip || "-" : undefined}
          >
            {log.request_ip || "-"}
          </span>
        </td>
      )}
    </>
  );
}

function LogIdentifiers({
  requestId,
  sessions,
  onOpenChange,
  onSearch,
  status,
  t,
  children,
}: {
  requestId: string;
  sessions?: string[];
  onOpenChange: (open: boolean) => void;
  onSearch: LogRowCellsProps["onSearchId"];
  status: ReactNode;
  t: LogRowCellsProps["t"];
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const hovering = useRef(false);
  const closeTimer = useRef<number | undefined>(undefined);
  const cancelClose = () => window.clearTimeout(closeTimer.current);
  useEffect(() => () => window.clearTimeout(closeTimer.current), []);

  const change = (next: boolean) => {
    cancelClose();
    setOpen(next);
    onOpenChange(next);
  };

  // The content is portaled. Let the pointer cross the trigger boundary
  // without dismissing the controls or moving focus on hover.
  const leave = () => {
    cancelClose();
    if (hovering.current) {
      closeTimer.current = window.setTimeout(() => change(false), 180);
    }
  };

  function row(field: "request_id" | "session_id", id: string) {
    return (
      <div key={id} className="flex min-w-0 items-center gap-1">
        <button
          type="button"
          className="flex min-h-7 min-w-0 flex-1 items-center justify-between gap-1 rounded-sm text-left hover:bg-accent hover:text-primary focus-visible:ring-2 focus-visible:ring-ring max-md:min-h-9"
          aria-label={t("requestLogs.searchById", { id })}
          onClick={() => {
            change(false);
            onSearch(field, id);
          }}
        >
          <span className="break-all font-mono text-xs">{id}</span>
          <Search
            aria-hidden
            className="size-3.5 shrink-0 text-muted-foreground"
          />
        </button>
        <CopyButton
          className="size-9 min-h-9 min-w-9 md:size-7 md:min-h-7 md:min-w-7"
          value={id}
          label={t("requestLogs.copyId", { id })}
        />
      </div>
    );
  }
  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (next) hovering.current = false;
        change(next);
      }}
    >
      <PopoverTrigger asChild>
        <button
          type="button"
          className="inline-flex items-center gap-1 rounded-sm underline decoration-dotted underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring max-md:min-h-7"
          aria-label={t("requestLogs.inspectId", { id: requestId })}
          onPointerEnter={(event) => {
            if (event.pointerType !== "mouse") return;
            cancelClose();
            if (!open) {
              hovering.current = true;
              change(true);
            }
          }}
          onPointerLeave={leave}
          onClick={(event) => {
            if (!open || !hovering.current) return;
            event.preventDefault();
            hovering.current = false;
            cancelClose();
          }}
        >
          {requestId.slice(0, 8)}
          {status}
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        sideOffset={0}
        collisionPadding={12}
        onPointerEnter={cancelClose}
        onPointerLeave={leave}
        onOpenAutoFocus={(event) => {
          if (hovering.current) event.preventDefault();
        }}
        onCloseAutoFocus={(event) => {
          if (hovering.current) event.preventDefault();
        }}
        className="max-h-[70dvh] w-[23rem] max-w-[calc(100vw-1.5rem)] overflow-auto px-2.5 py-1.5 text-sm [overflow-wrap:anywhere]"
      >
        <div className="grid grid-cols-[auto_minmax(0,1fr)] items-start gap-x-2 max-[389px]:grid-cols-1">
          <span className="text-xs leading-7 text-muted-foreground max-md:leading-9 max-[389px]:leading-5">
            {t("requestLogs.requestId")}
          </span>
          {row("request_id", requestId)}
          {!!sessions?.length && (
            <>
              <span className="text-xs leading-7 text-muted-foreground max-md:leading-9 max-[389px]:leading-5">
                {t("requestLogs.sessionIds")}
              </span>
              <div className="min-w-0">
                {sessions.map((id) => row("session_id", id))}
              </div>
            </>
          )}
        </div>
        {children}
      </PopoverContent>
    </Popover>
  );
}

function TokenCount({
  rows,
  unavailable,
  trigger,
  triggerClassName,
  onOpenChange,
}: {
  rows: Array<[string, string]>;
  unavailable: string | null;
  trigger: ReactNode;
  triggerClassName: string;
  onOpenChange: (open: boolean) => void;
}) {
  if (!unavailable && rows.length <= 1) {
    return (
      <span className={cn("inline-flex cursor-default", triggerClassName)}>{trigger}</span>
    );
  }
  return (
    <CellTooltip
      trigger={trigger}
      triggerClassName={triggerClassName}
      onOpenChange={onOpenChange}
    >
      <div className="min-w-[220px] space-y-0.5 text-xs">
        {unavailable ? (
          <div className="text-muted-foreground">{unavailable}</div>
        ) : (
          rows.map(([label, value]) => (
            <div
              key={label}
              className="flex items-center justify-between gap-3"
            >
              <span>{label}</span>
              <span className="font-mono">{value}</span>
            </div>
          ))
        )}
      </div>
    </CellTooltip>
  );
}

const PressToOpen = createContext(false);

// Subscribe once for the table. Touch cells use a popover, so desktop cells
// can use the Radix trigger without another pointer query per tooltip.
export function LogTooltipProvider({ children }: { children: ReactNode }) {
  const pressToOpen = useMediaQuery("(max-width: 767px), (pointer: coarse)");
  return (
    <PressToOpen value={pressToOpen}>
      <TooltipProvider delayDuration={200} skipDelayDuration={0}>
        {children}
      </TooltipProvider>
    </PressToOpen>
  );
}

/**
 * Request-log detail tooltip with a focusable button trigger (keyboard and
 * touch activation) and a viewport-bounded portal body.
 */
function CellTooltip({
  onOpenChange,
  trigger,
  triggerClassName,
  contentClassName,
  children,
}: {
  onOpenChange: (open: boolean) => void;
  trigger: ReactNode;
  triggerClassName?: string;
  contentClassName?: string;
  children: ReactNode;
}) {
  const pressToOpen = useContext(PressToOpen);
  const [open, setOpen] = useState(false);
  const handleOpenChange = (next: boolean) => {
    setOpen(next);
    onOpenChange(next);
  };
  if (pressToOpen) {
    return (
      <Popover open={open} onOpenChange={handleOpenChange}>
        <PopoverTrigger asChild>
          <button
            type="button"
            className={cn(
              "inline-flex items-center rounded-sm decoration-dotted underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring",
              triggerClassName,
              "max-md:min-h-7 underline",
            )}
          >
            {trigger}
          </button>
        </PopoverTrigger>
        <PopoverContent
          className={cn(
            "max-h-[70dvh] w-fit max-w-[calc(100vw-1.5rem)] overflow-auto p-3 text-sm [overflow-wrap:anywhere]",
            contentClassName,
          )}
        >
          {children}
        </PopoverContent>
      </Popover>
    );
  }
  return (
    <Tooltip open={open} onOpenChange={handleOpenChange}>
      <TooltipTrigger
        type="button"
        aria-expanded={open}
        onClick={() => handleOpenChange(true)}
        className={cn(
          "inline-flex cursor-default items-center whitespace-nowrap border-0 bg-transparent p-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          triggerClassName,
        )}
      >
        {trigger}
      </TooltipTrigger>
      {open && <TooltipContent className={contentClassName}>{children}</TooltipContent>}
    </Tooltip>
  );
}

function RetryAttemptList({
  rows,
  t,
}: {
  rows: RetryAttemptRow[];
  t: (key: string, options?: Record<string, unknown>) => string;
}) {
  return (
    <div className="space-y-1">
      <div className="font-medium">{t("requestLogs.retryChain")}</div>
      {rows.map((row, index) => (
        <div key={`${row.label}-${index}`} className="break-words">
          <span className="font-mono">{row.label}</span>
          {row.durationMs != null && (
            <span className="font-mono text-muted-foreground">
              {" "}
              {formatDuration(row.durationMs)}
            </span>
          )}
          {row.outcome === "served" ? (
            <span className="text-success">
              {" "}
              {t("requestLogs.retryHopServed")}
            </span>
          ) : (
            <>
              {row.upstreamStatus != null && (
                <span className="text-muted-foreground">
                  {" "}
                  {row.upstreamStatus}
                </span>
              )}
              {row.error && (
                <div className="text-muted-foreground whitespace-pre-wrap">
                  {row.error}
                </div>
              )}
            </>
          )}
        </div>
      ))}
    </div>
  );
}
