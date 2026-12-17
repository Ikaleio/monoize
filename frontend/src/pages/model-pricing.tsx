import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CircleDollarSign, CloudDownload, Hammer, SearchX, Users } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { ModifiedDot } from "@/components/ui/modified-dot";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { PageWrapper, motion, transitions } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { useSearchParamState } from "@/hooks/use-search-param-state";
import { useModelPrices, useUnpricedModels } from "@/lib/swr";
import { ModelPricingTab } from "./model-pricing/ModelPricingTab";
import { Link } from "react-router-dom";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { PricingEditorDialog } from "./model-pricing/PricingEditorDialog";
import type { PricingEditorTarget } from "./model-pricing/shared";
import { ToolPricesTab } from "./model-pricing/ToolPricesTab";
import { UpstreamSyncTab } from "./model-pricing/UpstreamSyncTab";

const TABS = ["pricing", "unpriced", "tools", "sync"] as const;
type PricingTab = (typeof TABS)[number];

// /dashboard/models pricing console (model-pricing.spec.md MP-UI1): exactly
// four tabs, in this order; the selected tab lives in `?tab=`.
export function ModelPricingPage() {
  const { t } = useTranslation();
  const [tab, setTab] = useSearchParamState<PricingTab>("tab", "pricing", TABS);
  const { data: unpriced } = useUnpricedModels();
  const unpricedCount = unpriced?.models.length ?? 0;
  const [toolsDirty, setToolsDirty] = useState(false);
  const [syncDirty, setSyncDirty] = useState(false);
  const leaveGuard = useUnsavedChangesGuard(toolsDirty || syncDirty);
  const [search, setSearch] = useState({ pricing: "", unpriced: "" });
  const [target, setTarget] = useState<PricingEditorTarget | null>(null);
  const { data: records = [] } = useModelPrices();

  return (
    <PageWrapper instant className="flex min-h-0 flex-1 flex-col gap-6">
      {leaveGuard}
      <PricingEditorDialog
        target={target}
        onOpenChange={(open) => {
          if (!open) setTarget(null);
        }}
        onTargetChange={setTarget}
        records={records}
      />
      <motion.div
        className="max-md:hidden"
        initial={{ opacity: 0, y: -10 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
      >
        <PageHeader
          className="max-sm:flex-nowrap"
          title={t("modelPricing.title")}
          actions={
            <Link className="text-sm text-primary hover:underline max-[359px]:size-11 max-[359px]:justify-center" to="/dashboard/groups">
              <Users className="size-4 min-[360px]:hidden" aria-hidden />
              <span className="max-[359px]:sr-only">{t("modelPricing.groupPricing")}</span>
            </Link>
          }
        />
      </motion.div>

      <Tabs value={tab} onValueChange={(value) => setTab(value as PricingTab)} className="flex min-h-0 flex-1 flex-col gap-2 md:gap-4">
        <TabsList className="h-auto max-w-full flex-wrap justify-start gap-y-1 max-sm:grid max-sm:grid-cols-2 max-sm:[&>button]:whitespace-normal max-sm:[&>button]:px-1 sm:self-start">
          <TabsTrigger value="pricing">
            <CircleDollarSign className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("modelPricing.tabs.modelPricing")}
          </TabsTrigger>
          <TabsTrigger
            value="unpriced"
            aria-label={
              unpricedCount > 0
                ? t("modelPricing.tabs.unpricedModelsCount", { count: unpricedCount })
                : undefined
            }
          >
            <SearchX className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("modelPricing.tabs.unpricedModels")}
            {unpricedCount > 0 ? (
              <Badge variant="secondary" className="ml-2 tabular-nums" aria-hidden="true">
                {unpricedCount}
              </Badge>
            ) : null}
          </TabsTrigger>
          <TabsTrigger
            value="tools"
            aria-label={toolsDirty ? t("modelPricing.tabs.toolPricesUnsaved") : undefined}
          >
            <Hammer className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("modelPricing.tabs.toolPrices")}
            {toolsDirty ? <ModifiedDot className="ml-2" /> : null}
          </TabsTrigger>
          <TabsTrigger
            value="sync"
            aria-label={
              syncDirty ? `${t("modelPricing.tabs.upstreamSync")} · ${t("settings.unsavedChanges")}` : undefined
            }
          >
            <CloudDownload className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("modelPricing.tabs.upstreamSync")}
            {syncDirty && <ModifiedDot className="ml-2" />}
          </TabsTrigger>
        </TabsList>

        <motion.div
          className="flex min-h-0 flex-1 flex-col"
          initial={{ opacity: 0, y: 20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ delay: 0.1, ...transitions.normal }}
        >
          {(["pricing", "unpriced"] as const).map((kind) => (
            <TabsContent key={kind} value={kind} className="mt-0 min-h-0 flex-1 flex-col data-[state=active]:flex">
              <ModelPricingTab
                kind={kind}
                search={search[kind]}
                setSearch={(value) => setSearch((previous) => ({ ...previous, [kind]: value }))}
                setEditorTarget={setTarget}
              />
            </TabsContent>
          ))}
          {/* MP-UI5a: kept mounted so an unsaved tool-price draft survives tab switches. */}
          <TabsContent value="tools" forceMount className="mt-0 data-[state=inactive]:hidden">
            <ToolPricesTab onDirtyChange={setToolsDirty} />
          </TabsContent>
          <TabsContent value="sync" forceMount className="mt-0 data-[state=inactive]:hidden">
            <UpstreamSyncTab onDirtyChange={setSyncDirty} />
          </TabsContent>
        </motion.div>
      </Tabs>
    </PageWrapper>
  );
}
