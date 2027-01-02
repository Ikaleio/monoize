import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router-dom";
import { SearchX } from "lucide-react";
import { toast } from "sonner";

import * as features from "@/features";
import { TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { PageWrapper, motion, transitions } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { QueryError } from "@/components/ui/query-error";
import { useReducedMotionPreference } from "@/hooks/use-reduced-motion";
import { useSearchParamState } from "@/hooks/use-search-param-state";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { apiErrorParam, toastApiError } from "@/lib/api-error";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import { useProviders, useSettings, patchSettingsOptimistic, useTransformRegistry } from "@/lib/swr";
import type { Provider, SystemSettings } from "@/lib/api";
import { GlobalPolicies } from "@/components/settings/global-policies";
import { OAuthSection } from "@/components/settings/oauth-section";
import { revealTransformRule } from "@/components/transforms/transform-layer";
import { findFirstInvalidTransformRule, formatTransformRuleError } from "@/components/transforms/transform-schema";
import {
  classificationInputId,
  createClassificationRow,
  parseClassificationRows,
  type ClassificationRow,
} from "@/components/settings/failure-classification-rows";
import {
  duplicateSuffixRowIds,
  suffixMapToRows,
  suffixRowsToMap,
  type SuffixRow,
} from "@/components/settings/suffix-rows";
import { isRedirectPatternInvalid } from "@/components/settings/redirect-pattern";
import {
  SETTINGS_CATEGORIES,
  SETTINGS_CATEGORY_IDS,
  categoryOfGroup,
  findSettingEntry,
  getSettingEntry,
  type SettingsCategory,
  type SettingsCategoryId,
} from "@/components/settings/settings-categories";
import { SettingsRowStateContext, type SettingsFieldError } from "@/components/settings/settings-context";
import {
  diffSettings,
  highRiskChanges,
  isBlankRedirect,
  resolveSettingParam,
  settingEntryLabel,
  settingsDeepEqual,
  settingsPatch,
  type HighRiskChange,
} from "@/components/settings/settings-diff";
import {
  SettingsSearchContext,
  matchSettingEntries,
  normalizeSettingsQuery,
} from "@/components/settings/settings-search";
import {
  SettingsBody,
  SettingsCategorySection,
} from "@/components/settings/settings-layout";
import { SettingsCategoryNav } from "@/components/settings/settings-category-nav";
import { SettingsSaveBar } from "@/components/settings/settings-save-bar";
import { SettingsPageSkeleton } from "@/components/settings/settings-skeleton";
import { AppSection } from "@/components/settings/app-section";
import { SiteSection } from "@/components/settings/site-section";
import { AccessSection } from "@/components/settings/access-section";
import { MailSection } from "@/components/settings/mail-section";
import { mailValidationMessage } from "@/components/settings/mail-entries";
import { ModelsSection } from "@/components/settings/models-section";
import { RoutingSection } from "@/components/settings/routing-section";
import { BillingSection } from "@/components/settings/billing-section";
import { PrivacySection } from "@/components/settings/privacy-section";
import { NodePicker } from "@/components/settings/node-picker";
import { ServerGroup } from "@/components/settings/server-group";
import { SettingsLinks } from "@/components/settings/settings-links";
import { SettingsRiskDialog } from "@/components/settings/settings-risk-dialog";
import { useServerSettings } from "@/components/settings/use-server-settings";

const HIGHLIGHT_MS = 2000;

/** Models of all enabled channels, sorted. */
function servedModelIds(providers: Provider[]): string[] {
  const channels = providers
    .filter((provider) => provider.enabled)
    .flatMap((provider) => provider.channels)
    .filter((channel) => channel.enabled && channel.weight > 0);
  return [...new Set(channels.flatMap((channel) => Object.keys(channel.models)))].sort();
}

function useInvalidSettings() {
  const [invalidEntryIds, setInvalidEntryIds] = useState<ReadonlySet<string>>(new Set());
  const reportValidity = useCallback((entryId: string, valid: boolean) => {
    setInvalidEntryIds((previous) => {
      if (previous.has(entryId) !== valid) return previous;
      const next = new Set(previous);
      if (valid) next.delete(entryId);
      else next.add(entryId);
      return next;
    });
  }, []);
  return { invalidEntryIds, reportValidity };
}

export function SettingsPage() {
  const { t, i18n } = useTranslation();
  const { data: settings, isLoading, isValidating, mutate } = useSettings();
  const {
    data: providers,
    error: providersError,
    isLoading: providersLoading,
    mutate: mutateProviders,
  } = useProviders();
  const { data: transformRegistry = [], isLoading: transformRegistryLoading } = useTransformRegistry();
  const scrollParent = useContext(DashboardScrollParentContext);
  const reduceMotion = useReducedMotionPreference();
  const contentRef = useRef<HTMLDivElement>(null);
  const [localSettings, setLocalSettings] = useState<SystemSettings | null>(null);
  // SSU-20: draft rows, because blank and duplicate rows cannot be stored in the map.
  const [suffixRows, setSuffixRows] = useState<SuffixRow[] | null>(null);
  const [classificationRows, setClassificationRows] = useState<ClassificationRow[] | null>(null);
  const [saving, setSaving] = useState(false);
  const [activeCategory, setActiveCategory] = useSearchParamState<SettingsCategoryId>(
    "category",
    SETTINGS_CATEGORY_IDS[0],
    SETTINGS_CATEGORY_IDS,
  );
  const [searchParams, setSearchParams] = useSearchParams();
  const settingParam = searchParams.get("setting");
  const [query, setQuery] = useState("");
  const [fieldError, setFieldError] = useState<SettingsFieldError | null>(null);
  const { invalidEntryIds, reportValidity } = useInvalidSettings();
  const [jump, setJump] = useState<{
    id: string;
    focus: boolean;
    transformRuleIndex?: number;
    focusId?: string;
  } | null>(null);
  const [highlight, setHighlight] = useState<{ id: string } | null>(null);
  const [pendingRisks, setPendingRisks] = useState<HighRiskChange[] | null>(null);
  // Remounting the content on discard and save drops raw NumberField text and blur state.
  const [draftGeneration, setDraftGeneration] = useState(0);
  const server = useServerSettings();
  const [advancedOpen, setAdvancedOpen] = useState(false);

  // Use local state if user has made changes, otherwise use SWR data
  const currentSettings = localSettings ?? settings;
  const serverSuffixMap = currentSettings?.reasoning_suffix_map;
  const initialSuffixRows = useMemo(() => suffixMapToRows(serverSuffixMap), [serverSuffixMap]);
  const renderedSuffixRows = suffixRows ?? initialSuffixRows;
  const serverClassificationRules = settings?.monoize_failure_classification_rules;
  const initialClassificationRows = useMemo(
    () => (serverClassificationRules ?? []).map(createClassificationRow),
    [serverClassificationRules],
  );
  const classificationDraft = useMemo(
    () => classificationRows && parseClassificationRows(classificationRows),
    [classificationRows],
  );
  const classificationInvalid = classificationDraft?.rules === null;
  const changes = useMemo(
    () =>
      settings && (localSettings || suffixRows || classificationDraft)
        ? diffSettings(
            settings,
            localSettings ?? settings,
            suffixRows ? suffixRows.length : null,
            classificationDraft,
            t,
          )
        : [],
    [settings, localSettings, suffixRows, classificationDraft, t],
  );
  const allChanges = [
    ...changes,
    ...server.drafts.flatMap((draft) => draft.changeList),
  ];
  const dirty = allChanges.length > 0;
  const guard = useUnsavedChangesGuard(dirty);
  const globalTransformRegistry = transformRegistry.filter((item) => item.supported_scopes.includes("global"));
  const availableCodexModelIds = useMemo(() => servedModelIds(providers ?? []), [providers]);

  const normalizedQuery = normalizeSettingsQuery(query);
  const search = useMemo(
    () => (normalizedQuery ? matchSettingEntries(normalizedQuery, t) : null),
    [normalizedQuery, t],
  );

  // SSU-10: keep the top of the content column visible after it is replaced.
  const revealContentTop = () => {
    const content = contentRef.current;
    if (!scrollParent || !content) return;
    const offset = content.getBoundingClientRect().top - scrollParent.getBoundingClientRect().top;
    if (offset < 0) scrollParent.scrollTo({ top: scrollParent.scrollTop + offset });
  };

  const handleQueryChange = (next: string) => {
    // Entering or leaving search mode replaces the whole content column.
    if (!normalizedQuery !== !normalizeSettingsQuery(next)) revealContentTop();
    setQuery(next);
  };

  const serverLoaded = server.selected.data !== undefined && server.local.data !== undefined;
  // SSU-9b: the category param commits asynchronously through the router, so the jump
  // stays pending until the target row is in the DOM.
  useEffect(() => {
    if (!jump) return;
    const row = document.getElementById(`setting-${jump.id}`);
    if (!row) return;
    const targetControl = jump.focusId ? document.getElementById(jump.focusId) : null;
    if (jump.transformRuleIndex !== undefined) {
      revealTransformRule("global", jump.transformRuleIndex);
    } else {
      (targetControl ?? row).scrollIntoView({ block: "center", behavior: reduceMotion ? "auto" : "smooth" });
    }
    if (jump.focus) {
      (targetControl ?? row.querySelector<HTMLElement>("input, textarea, button"))?.focus({ preventScroll: true });
    }
    setHighlight({ id: jump.id });
    setJump(null);
  }, [jump, activeCategory, normalizedQuery, isLoading, advancedOpen, serverLoaded, reduceMotion]);

  useEffect(() => {
    if (!highlight) return;
    const timer = window.setTimeout(() => setHighlight(null), HIGHLIGHT_MS);
    return () => window.clearTimeout(timer);
  }, [highlight]);

  useEffect(() => {
    if (!settingParam) return;
    const entry = findSettingEntry(settingParam);
    const category = entry ? categoryOfGroup(entry.group) : null;
    setSearchParams(
      (current) => {
        const next = new URLSearchParams(current);
        next.delete("setting");
        if (category === SETTINGS_CATEGORY_IDS[0]) next.delete("category");
        else if (category) next.set("category", category);
        return next;
      },
      { replace: true },
    );
    if (!entry) return;
    if (entry.advanced) setAdvancedOpen(true);
    setJump({ id: entry.id, focus: false });
  }, [settingParam, setSearchParams]);

  const jumpToSetting = (
    id: string,
    options: { focus?: boolean; transformRuleIndex?: number; focusId?: string } = {},
  ) => {
    const entry = findSettingEntry(id);
    if (!entry) return;
    if (search && !search.entryIds.has(id)) setQuery("");
    if (entry.advanced) setAdvancedOpen(true);
    setActiveCategory(categoryOfGroup(entry.group));
    setJump({ id, focus: false, ...options });
  };

  const handleSelectCategory = (id: SettingsCategoryId) => {
    setActiveCategory(id);
    if (search) {
      document.getElementById(`settings-category-${id}`)?.scrollIntoView({
        block: "start",
        behavior: reduceMotion ? "auto" : "smooth",
      });
    } else {
      revealContentTop();
    }
  };

  const handleChange = (updates: Partial<SystemSettings>) => {
    if (!currentSettings) return;
    setFieldError(null);
    const next = { ...currentSettings, ...updates };
    setLocalSettings(settings && settingsDeepEqual(next, settings) ? null : next);
  };

  const handleSuffixRowsChange = (rows: SuffixRow[]) => {
    setSuffixRows(rows);
    handleChange({ reasoning_suffix_map: suffixRowsToMap(rows) });
  };

  const handleClassificationRowsChange = (rows: ClassificationRow[]) => {
    setClassificationRows(rows);
    setFieldError(null);
  };

  const resetDraft = () => {
    setLocalSettings(null);
    setSuffixRows(null);
    setClassificationRows(null);
    setFieldError(null);
    setDraftGeneration((generation) => generation + 1);
  };

  const discardAll = () => {
    resetDraft();
    server.discard();
  };

  const saveSite = async () => {
    if (!currentSettings || !settings) return false;
    if (changes.length === 0) return true;
    // SSU-28: the server indexes the rules it received, not the draft rows.
    const sentRedirectRows = (currentSettings.global_model_redirects ?? []).flatMap((rule, row) =>
      isBlankRedirect(rule) ? [] : [row],
    );
    const patch = settingsPatch(settings, {
      ...currentSettings,
      global_model_redirects: (currentSettings.global_model_redirects ?? []).filter((rule) => !isBlankRedirect(rule)),
      monoize_failure_classification_rules: classificationDraft?.rules ?? settings.monoize_failure_classification_rules,
    });
    try {
      // A draft of only blank rows has nothing to send.
      if (Object.keys(patch).length > 0) await patchSettingsOptimistic(patch);
      resetDraft();
      mutate();
      return true;
    } catch (error) {
      const param = apiErrorParam(error);
      const resolved = param ? resolveSettingParam(param) : null;
      if (!resolved) {
        toastApiError(error, t, t("settings.failedSave"));
      } else {
        const redirectIndex =
          resolved.redirectIndex === undefined ? undefined : sentRedirectRows[resolved.redirectIndex];
        const { classificationRule } = resolved;
        const message =
          redirectIndex !== undefined
            ? t("settings.invalidRedirectRule", { index: redirectIndex + 1 })
            : (mailValidationMessage(error, currentSettings, settings.smtp_host, t) ??
              t("settings.invalidSettingValue", { label: settingEntryLabel(getSettingEntry(resolved.entryId), t) }));
        setFieldError({ entryId: resolved.entryId, message, redirectIndex, classificationRule });
        toast.error(message);
        // The redirect editor focuses its own row.
        jumpToSetting(resolved.entryId, {
          focus: redirectIndex === undefined,
          focusId: classificationRule && classificationInputId(classificationRule.index, classificationRule.field),
        });
      }
      return false;
    }
  };

  // Each part drops its own draft once it is stored, so a failure keeps only the rest.
  const persist = async () => {
    setPendingRisks(null);
    setSaving(true);
    try {
      if ((await saveSite()) && (await server.save())) toast.success(t("settings.saved"));
    } finally {
      setSaving(false);
    }
  };

  const handleSave = () => {
    if (!currentSettings || !settings || classificationInvalid) return;
    const transformRules = currentSettings.global_transforms ?? [];
    const invalidRule = findFirstInvalidTransformRule(transformRules, globalTransformRegistry);
    if (invalidRule) {
      const message = formatTransformRuleError(invalidRule, transformRules, globalTransformRegistry, t, i18n.language);
      toast.error(message);
      setFieldError({ entryId: "global_transforms", message });
      jumpToSetting("global_transforms", { transformRuleIndex: invalidRule.index });
      return;
    }
    const risks = [
      ...highRiskChanges(settings, currentSettings, t),
      ...server.drafts.flatMap((draft) => draft.risks),
    ];
    if (risks.length > 0) {
      setPendingRisks(risks);
      return;
    }
    void persist();
  };

  const header = <PageHeader title={t("settings.title")} />;

  if (isLoading) {
    return (
      <PageWrapper>
        <SettingsPageSkeleton />
      </PageWrapper>
    );
  }

  if (!currentSettings) {
    return (
      <PageWrapper className="flex min-w-0 flex-col gap-6">
        {header}
        <QueryError onRetry={() => mutate()} retrying={isValidating} />
      </PageWrapper>
    );
  }

  const renderCategoryContent = (id: SettingsCategoryId) => {
    switch (id) {
      case "app":
        return features.shell && <AppSection />;
      case "site":
        return features.accounts && (
          <SiteSection
            settings={currentSettings}
            onChange={handleChange}
            availableModelIds={availableCodexModelIds}
            modelsLoading={providersLoading}
            modelsError={providersError}
            onRetryModels={() => void mutateProviders()}
          />
        );
      case "access":
        return features.accounts && (
          <>
            <AccessSection settings={currentSettings} onChange={handleChange} server={server.local} />
            <OAuthSection />
          </>
        );
      case "mail":
        return features.accounts && (
          <MailSection
            settings={currentSettings} storedHost={settings?.smtp_host} onChange={handleChange}
            onFieldError={(entryId, message) => setFieldError({ entryId, message })}
            saving={saving} invalidPort={invalidEntryIds.has("smtp_port")}
          />
        );
      case "models":
        return (
          <ModelsSection
            settings={currentSettings}
            onChange={handleChange}
            availableModelIds={availableCodexModelIds}
            modelsLoading={providersLoading}
            modelsError={providersError}
            onRetryModels={() => mutateProviders()}
            suffixRows={renderedSuffixRows}
            onSuffixRowsChange={handleSuffixRowsChange}
            redirectErrorIndex={fieldError?.redirectIndex}
            disabled={saving}
          />
        );
      case "transforms":
        return (
          <GlobalPolicies
            settings={currentSettings}
            registry={globalTransformRegistry}
            loading={transformRegistryLoading}
            onChange={handleChange}
          />
        );
      case "routing":
        return (
          <RoutingSection
            settings={currentSettings}
            onChange={handleChange}
            classificationRows={classificationRows ?? initialClassificationRows}
            classificationErrors={classificationDraft?.errors}
            onClassificationChange={handleClassificationRowsChange}
            saving={saving}
          />
        );
      case "billing":
        return features.prices && <BillingSection settings={currentSettings} onChange={handleChange} />;
      case "privacy":
        return <PrivacySection settings={currentSettings} onChange={handleChange} />;
      default:
        return features.serverSettings && (
          <ServerGroup
            id={id}
            server={server.selected}
            advancedOpen={advancedOpen}
            onAdvancedOpenChange={setAdvancedOpen}
          />
        );
    }
  };

  const nodeData = server.selected.data;
  const nodePicker = features.serverSettings && nodeData && !nodeData.sqlite && (
    <NodePicker
      data={nodeData}
      disabled={server.dirty || saving}
      onSelect={server.selectNode}
      onAdd={(node) => {
        server.selectNode(node);
        setQuery("");
        setActiveCategory("server.nodes");
      }}
    />
  );

  // The picker applies to all server categories, so a list of them shows it once, on top.
  const renderCategories = (categories: SettingsCategory[]) => {
    const firstServer = categories.find((category) => category.section === "server");
    return categories.map((category) => (
      <SettingsCategorySection searching={Boolean(search)} key={category.id} category={category}>
        {category === firstServer && nodePicker}
        {renderCategoryContent(category.id)}
      </SettingsCategorySection>
    ));
  };

  const hasDuplicateSuffix = duplicateSuffixRowIds(renderedSuffixRows).size > 0;
  const errorCategories = (() => {
    const ids = new Set<SettingsCategoryId>();
    for (const id of [...invalidEntryIds, ...server.invalidIds]) {
      const entry = findSettingEntry(id);
      if (entry) ids.add(categoryOfGroup(entry.group));
    }
    if (fieldError) {
      const entry = findSettingEntry(fieldError.entryId);
      if (entry) ids.add(categoryOfGroup(entry.group));
    }
    if (classificationInvalid) ids.add("routing");
    if (
      hasDuplicateSuffix ||
      (currentSettings.global_model_redirects ?? []).some((rule) => isRedirectPatternInvalid(rule.pattern))
    ) {
      ids.add("models");
    }
    return ids;
  })();
  const blockedReason =
    invalidEntryIds.size > 0 || hasDuplicateSuffix || classificationInvalid
      ? t("settings.saveBlockedInvalid")
      : server.blockedReason;

  let content;
  if (!search) {
    const category = SETTINGS_CATEGORIES.find((item) => item.id === activeCategory)!;
    content = (
      <motion.div
        key={category.id}
        initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 8 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
      >
        {renderCategories([category])}
      </motion.div>
    );
  } else {
    content = (
      <div className="flex flex-col gap-4">
        <p aria-live="polite" className="text-sm text-muted-foreground">
          {t("settings.searchResultCount", { count: search.entryIds.size + search.links.length })}
        </p>
        {search.links.length > 0 && <SettingsLinks links={search.links} />}
        {search.entryIds.size === 0 && search.links.length === 0 && (
          <EmptyState
            icon={<SearchX className="size-6" aria-hidden="true" />}
            title={t("settings.searchNoMatchTitle")}
          />
        )}
        <div className="flex flex-col gap-10">
          {renderCategories(SETTINGS_CATEGORIES.filter((category) => search.countByCategory.has(category.id)))}
        </div>
      </div>
    );
  }

  return (
    <PageWrapper className="flex min-w-0 flex-col gap-6">
      <SettingsBody
        contentRef={contentRef}
        header={header}
        aside={
          <>
            <TableToolbarSearch
              type="search"
              value={query}
              onChange={(event) => handleQueryChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") handleQueryChange("");
              }}
              placeholder={t("settings.searchPlaceholder")}
              aria-label={t("settings.searchPlaceholder")}
              autoComplete="off"
              containerClassName="sm:w-full"
            />
            <SettingsCategoryNav
              activeId={activeCategory}
              matchCounts={search?.countByCategory ?? null}
              errorCategories={errorCategories}
              onSelect={handleSelectCategory}
            />
          </>
        }
      >
        <SettingsSearchContext.Provider value={search?.entryIds ?? null}>
          <SettingsRowStateContext.Provider value={{ highlightId: highlight?.id ?? null, fieldError, reportValidity }}>
            <div key={draftGeneration} className="min-w-0">{content}</div>
          </SettingsRowStateContext.Provider>
        </SettingsSearchContext.Provider>
        <SettingsSaveBar
          open={dirty || saving}
          saving={saving}
          changes={allChanges}
          blockedReason={blockedReason}
          error={server.error}
          onDiscard={discardAll}
          onSave={handleSave}
          onJump={(id) => jumpToSetting(id, { focus: true })}
        />
      </SettingsBody>
      <SettingsRiskDialog
        risks={pendingRisks}
        onCancel={() => setPendingRisks(null)}
        onConfirm={() => void persist()}
      />
      {guard}
    </PageWrapper>
  );
}
