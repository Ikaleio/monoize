import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowRightLeft,
  Bug,
  Cable,
  FileSearch,
  Gauge,
  Globe,
  Layers,
  Settings2,
  ShieldOff,
  type LucideIcon,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import type { ApiKey } from "@/lib/api";
import type { KeyFormTab } from "./key-form-state";

type PolicyCategory = "access" | "routing" | "behavior";

interface PolicySummaryItem {
  key: string;
  category: PolicyCategory;
  tab: KeyFormTab;
  icon: LucideIcon;
  title: string;
  value: string;
  detail: string;
}

const MAX_INLINE_TILES = 3;

function summarizeList(
  values: readonly string[],
  limit: number,
  moreLabel: (n: number) => string,
) {
  if (values.length <= limit) return values.join(", ");
  return `${values.slice(0, limit).join(", ")} ${moreLabel(values.length - limit)}`;
}

function collectPolicyItems(
  apiKey: ApiKey,
  t: (key: string, opts?: Record<string, unknown>) => string,
): PolicySummaryItem[] {
  const more = (count: number) => t("apiKeys.policyMoreCount", { count });
  const items: PolicySummaryItem[] = [];

  if (apiKey.model_limits_enabled && apiKey.model_limits.length > 0) {
    items.push({
      key: "model-limits",
      category: "access",
      tab: "access",
      icon: Layers,
      title: t("apiKeys.allowedModels"),
      value: String(apiKey.model_limits.length),
      detail: summarizeList(apiKey.model_limits, 3, more),
    });
  }
  if (apiKey.ip_whitelist.length > 0) {
    items.push({
      key: "ip-whitelist",
      category: "access",
      tab: "access",
      icon: Globe,
      title: t("apiKeys.ipWhitelist"),
      value: String(apiKey.ip_whitelist.length),
      detail: summarizeList(apiKey.ip_whitelist, 3, more),
    });
  }
  if (apiKey.max_multiplier != null) {
    items.push({
      key: "max-multiplier",
      category: "routing",
      tab: "routing",
      icon: Gauge,
      title: t("apiKeys.maxMultiplier"),
      value: `≤${apiKey.max_multiplier}×`,
      detail: t("apiKeys.policyMaxMultiplierDetail", {
        value: apiKey.max_multiplier,
      }),
    });
  }
  if (apiKey.responses_ws_mode === "force_named") {
    items.push({
      key: "responses-ws",
      category: "routing",
      tab: "routing",
      icon: Cable,
      title: t("apiKeys.responsesWsMode"),
      value: t("apiKeys.responsesWsModeForceNamed"),
      detail: t("apiKeys.responsesWsModeForceNamedHelp"),
    });
  }
  if (apiKey.model_redirects.length > 0) {
    items.push({
      key: "model-redirects",
      category: "routing",
      tab: "routing",
      icon: ArrowRightLeft,
      title: t("apiKeys.modelRedirects"),
      value: String(apiKey.model_redirects.length),
      detail: summarizeList(
        apiKey.model_redirects.map(
          (rule) => `${rule.pattern} → ${rule.replace}`,
        ),
        2,
        more,
      ),
    });
  }
  if (apiKey.request_capture_mode !== "off") {
    const abnormal = apiKey.request_capture_mode === "capture-only-abnormal";
    items.push({
      key: "request-capture",
      category: "behavior",
      tab: "routing",
      icon: abnormal ? Bug : FileSearch,
      title: t("apiKeys.requestCaptureMode"),
      value: `${t(abnormal ? "apiKeys.requestCaptureModeAbnormal" : "apiKeys.requestCaptureModeAll")} · ${apiKey.request_capture_retention}`,
      detail: t(
        abnormal
          ? "apiKeys.requestCaptureModeAbnormalHelp"
          : "apiKeys.requestCaptureModeAllHelp",
      ),
    });
  }
  if (apiKey.reasoning_envelope_enabled === false) {
    items.push({
      key: "reasoning-envelope",
      category: "behavior",
      tab: "routing",
      icon: ShieldOff,
      title: t("apiKeys.reasoningEnvelopeEnabled"),
      value: t("apiKeys.requestCaptureModeOff"),
      detail: t("apiKeys.policyEnvelopeOffDetail"),
    });
  }
  if (apiKey.transforms.length > 0) {
    items.push({
      key: "transforms",
      category: "behavior",
      tab: "routing",
      icon: Settings2,
      title: t("transforms.titleApiKey"),
      value: String(apiKey.transforms.length),
      detail: summarizeList(
        apiKey.transforms.map((rule) => rule.transform),
        2,
        more,
      ),
    });
  }
  return items;
}

const CATEGORY_ORDER: readonly PolicyCategory[] = [
  "access",
  "routing",
  "behavior",
];

interface ApiKeyPolicyBadgesProps {
  apiKey: ApiKey;
  empty?: ReactNode;
  onEditPolicies?: (tab: KeyFormTab) => void;
}

function PolicyCategorySection({
  label,
  items,
}: {
  label: string;
  items: readonly PolicySummaryItem[];
}) {
  return (
    <div className="space-y-1">
      <div className="px-0.5 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">
        {label} ({items.length})
      </div>
      <div className="flex flex-col gap-1">
        {items.map((item) => {
          const Icon = item.icon;
          return (
            <div
              key={item.key}
              className="flex items-start gap-2 rounded-md border bg-background px-2.5 py-2"
            >
              <span className="mt-0.5 inline-flex size-[22px] shrink-0 items-center justify-center rounded border bg-secondary/70 text-foreground">
                <Icon className="size-3" aria-hidden="true" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-medium text-foreground">
                    {item.title}
                  </span>
                  <Badge
                    variant="secondary"
                    className="shrink-0 px-1.5 py-0 text-[11px] tabular-nums"
                  >
                    {item.value}
                  </Badge>
                </div>
                <p className="mt-0.5 break-words text-xs text-muted-foreground">
                  {item.detail}
                </p>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}

/**
 * Renders active key policies as monochrome square Lucide icon tiles with a
 * grouped scrollable summary popover.
 */
export function ApiKeyPolicyBadges({
  apiKey,
  empty = <span className="text-muted-foreground">—</span>,
  onEditPolicies,
}: ApiKeyPolicyBadgesProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const items = collectPolicyItems(apiKey, t);

  if (items.length === 0) return empty;

  const visible =
    items.length <= MAX_INLINE_TILES + 1
      ? items
      : items.slice(0, MAX_INLINE_TILES);
  const overflow = items.length - visible.length;
  const firstTab: KeyFormTab = items.some((item) => item.tab === "access")
    ? "access"
    : "routing";

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          aria-label={t("apiKeys.activePolicies", { count: items.length })}
          className="inline-flex items-center gap-1 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          {visible.map((item) => {
            const Icon = item.icon;
            return (
              <span
                key={item.key}
                title={`${item.title}: ${item.value}`}
                className="inline-flex size-[26px] shrink-0 items-center justify-center rounded-md border bg-secondary/70 text-foreground transition-colors hover:bg-card"
              >
                <Icon className="size-3.5" aria-hidden="true" />
              </span>
            );
          })}
          {overflow > 0 ? (
            <span
              title={t("apiKeys.policyMoreCount", { count: overflow })}
              className="inline-flex size-[26px] shrink-0 items-center justify-center rounded-md border bg-card font-mono text-[11px] font-semibold tabular-nums text-muted-foreground"
            >
              +{overflow}
            </span>
          ) : null}
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-[360px] max-w-[calc(100vw-2rem)] p-2.5"
      >
        <div className="mb-2 border-b pb-2 text-xs font-medium text-muted-foreground">
          {t("apiKeys.activePolicies", { count: items.length })}
        </div>
        <div className="flex max-h-72 flex-col gap-2.5 overflow-y-auto pr-0.5">
          {CATEGORY_ORDER.map((category) => {
            const groupItems = items.filter(
              (item) => item.category === category,
            );
            if (groupItems.length === 0) return null;
            return (
              <PolicyCategorySection
                key={category}
                label={t(`apiKeys.policyCategory.${category}`)}
                items={groupItems}
              />
            );
          })}
        </div>
        {onEditPolicies ? (
          <div className="mt-2 flex justify-end border-t pt-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                setOpen(false);
                onEditPolicies(firstTab);
              }}
            >
              {t("apiKeys.editPolicies")}
            </Button>
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  );
}
