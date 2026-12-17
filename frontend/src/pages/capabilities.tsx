import { useState } from "react";
import { useTranslation } from "react-i18next";
import { FlaskConical, ListChecks, Tags, Wrench } from "lucide-react";
import { ModifiedDot } from "@/components/ui/modified-dot";
import { PageWrapper, motion, transitions } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useSearchParamState } from "@/hooks/use-search-param-state";
import { AliasesTab } from "./capabilities/AliasesTab";
import { CapabilityRulesTab } from "./capabilities/CapabilityRulesTab";
import { ProtocolPoliciesTab } from "./capabilities/ProtocolPoliciesTab";
import { ResolverTestTab } from "./capabilities/ResolverTestTab";

const TABS = ["rules", "aliases", "policies", "resolver"] as const;
type CapabilitiesTab = (typeof TABS)[number];

/** /dashboard/capabilities: model capability rules, aliases, protocol policies, and the live resolver. */
export function CapabilitiesPage() {
  const { t } = useTranslation();
  const [tab, setTab] = useSearchParamState<CapabilitiesTab>("tab", "rules", TABS);
  const [policiesDirty, setPoliciesDirty] = useState(false);

  return (
    <PageWrapper instant className="flex min-h-0 flex-1 flex-col gap-6">
      <motion.div
        className="max-md:hidden"
        initial={{ opacity: 0, y: -10 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
      >
        <PageHeader title={t("capabilities.title")} description={t("capabilities.description")} />
      </motion.div>

      <Tabs value={tab} onValueChange={(value) => setTab(value as CapabilitiesTab)} className="flex min-h-0 flex-1 flex-col gap-2 md:gap-4">
        <TabsList className="h-auto max-w-full flex-wrap justify-start gap-y-1 max-sm:grid max-sm:grid-cols-2 max-sm:[&>button]:whitespace-normal max-sm:[&>button]:px-1 sm:self-start">
          <TabsTrigger value="rules">
            <ListChecks className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("capabilities.tabs.rules")}
          </TabsTrigger>
          <TabsTrigger value="aliases">
            <Tags className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("capabilities.tabs.aliases")}
          </TabsTrigger>
          <TabsTrigger
            value="policies"
            aria-label={policiesDirty ? t("capabilities.tabs.policiesUnsaved") : undefined}
          >
            <Wrench className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("capabilities.tabs.policies")}
            {policiesDirty ? <ModifiedDot className="ml-2" /> : null}
          </TabsTrigger>
          <TabsTrigger value="resolver">
            <FlaskConical className="mr-2 size-4 shrink-0 max-sm:hidden" aria-hidden="true" />
            {t("capabilities.tabs.resolver")}
          </TabsTrigger>
        </TabsList>

        <motion.div
          className="flex min-h-0 flex-1 flex-col"
          initial={{ opacity: 0, y: 20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ delay: 0.1, ...transitions.normal }}
        >
          <TabsContent value="rules" className="mt-0 min-h-0 flex-1 flex-col data-[state=active]:flex">
            <CapabilityRulesTab />
          </TabsContent>
          <TabsContent value="aliases" className="mt-0 min-h-0 flex-1 flex-col data-[state=active]:flex">
            <AliasesTab />
          </TabsContent>
          {/* Kept mounted: the policy draft and the resolver input survive tab switches. */}
          <TabsContent value="policies" forceMount className="mt-0 data-[state=inactive]:hidden">
            <ProtocolPoliciesTab onDirtyChange={setPoliciesDirty} />
          </TabsContent>
          <TabsContent value="resolver" forceMount className="mt-0 data-[state=inactive]:hidden">
            <ResolverTestTab />
          </TabsContent>
        </motion.div>
      </Tabs>
    </PageWrapper>
  );
}
