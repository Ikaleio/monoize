import { useLocation, useNavigate } from "react-router-dom";
import { useContext, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Key, Plus, SearchX, Trash2 } from "lucide-react";
import { Virtuoso } from "react-virtuoso";
import { toast } from "sonner";
import type { TFunction } from "i18next";
import * as features from "@/features";
import { KeyAccess } from "@/components/service/key-access";
import { revealTransformRule } from "@/components/transforms/transform-layer";
import {
  findFirstInvalidTransformRule,
  formatTransformRuleError,
} from "@/components/transforms/transform-schema";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { CopyButton } from "@/components/ui/copy-button";
import { DataList, DataListHead, DataListHeader } from "@/components/ui/data-list";
import { virtualDataListComponents } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { Label } from "@/components/ui/label";
import { AnimatedButton, PageWrapper, motion } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { useAuth } from "@/hooks/use-auth";
import { useMediaQuery } from "@/hooks/use-media-query";
import type {
  ApiKey,
  ApiKeyCreated,
  CreateApiKeyInput,
  Group,
  TransformRegistryItem,
  UpdateApiKeyInput,
} from "@/lib/api";
import { DashboardApiError } from "@/lib/api";
import { apiErrorParam, toastApiError } from "@/lib/api-error";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import { normalizeMultiplier, usdDecimalToNano } from "@/lib/exact-decimal";
import { resolveKeyEffectiveGroups, resolveUserPermittedGroups } from "@/lib/group-access";
import {
  batchDeleteApiKeysOptimistic,
  createApiKey,
  deleteApiKeyOptimistic,
  updateApiKeyOptimistic,
} from "@/lib/key-mutations";
import { useFileRevision } from "@/lib/service";
import { useApiKeys, useDashboardGroups, useTransformRegistry } from "@/lib/swr";
import { ApiInfoDialogButton } from "@/pages/dashboard/api-info-panel";
import { policyChanges } from "@/lib/request-policies";
import { keyBehaviorInput } from "./api-keys/key-behavior";
import { AdjustBalanceDialog, TransferDialog } from "./api-keys/key-balance-dialogs";
import { KeyFormDialog } from "./api-keys/key-form-dialog";
import {
  displayedKey,
  EMPTY_KEY_FORM,
  endOfLocalDayIso,
  FIELD_ELEMENT_IDS,
  FIELD_ORDER,
  FIELD_TAB,
  formFromKey,
  keyName,
  type KeyDialogTarget,
  type KeyForm,
  type KeyFormErrors,
  type KeyFormTab,
} from "./api-keys/key-form-state";
import { ApiKeyListRow } from "./api-keys/key-list-row";

const SEARCH_LABEL = features.groups ? "apiKeys.searchPlaceholder" : "apiKeys.searchKeys";

function keyMatchesQuery(
  key: ApiKey,
  needle: string,
  groupNameById: ReadonlyMap<string, string>,
  permittedGroups: readonly Group[],
): boolean {
  if (needle === "") return true;
  if (key.name.toLowerCase().includes(needle) || displayedKey(key).toLowerCase().includes(needle)) {
    return true;
  }
  const effectiveGroups = resolveKeyEffectiveGroups(
    key.group_routing_mode ?? "auto",
    key.group_ids ?? [],
    permittedGroups,
  );
  if (
    effectiveGroups.some((group) =>
      (groupNameById.get(group.id) ?? group.name).toLowerCase().includes(needle),
    )
  ) {
    return true;
  }
  if (key.model_limits.some((model) => model.toLowerCase().includes(needle))) {
    return true;
  }
  return key.model_redirects.some(
    (rule) => rule.pattern.toLowerCase().includes(needle) || rule.replace.toLowerCase().includes(needle),
  );
}

/** Wide-mode tracks: name, optional group, key, policies, expiry, optional balance, status, actions. */
function tokenListColumns(showSubAccount: boolean, isAdmin: boolean): string {
  const actionCount = showSubAccount ? (isAdmin ? 4 : 3) : 2;
  const actionsRem = Math.ceil((actionCount * 2.1 + (actionCount - 1) * 0.15) * 2) / 2;
  return [
    "minmax(0,2.2fr)",
    // Without groups there is room for the name of a variable, and for the mark of an expired key.
    ...(features.groups
      ? ["minmax(0,1fr)", "7rem", "7.25rem", "6.75rem"]
      : ["minmax(7rem,1fr)", "7.25rem", "10.5rem"]),
    ...(showSubAccount ? ["5rem"] : []),
    "2.75rem",
    `${actionsRem}rem`,
  ].join(" ");
}

function CreatedKeyBanner({ createdKey, onDismiss }: { createdKey: ApiKeyCreated; onDismiss: () => void }) {
  const { t } = useTranslation();
  return (
    <motion.div
      initial={{ opacity: 0, y: 20, scale: 0.95 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      transition={{ type: "spring", stiffness: 300, damping: 25 }}
    >
      <Card className="border-success-border bg-success-soft">
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-success-foreground">
            <Key className="size-5" aria-hidden="true" />
            {t("apiKeys.apiKeyCreated")}
          </CardTitle>
        </CardHeader>
        <CardContent className="space-y-2">
          <div className="flex items-center gap-2">
            <code className="min-w-0 flex-1 break-all rounded-lg border bg-muted px-3 py-2 text-sm">
              {createdKey.key}
            </code>
            <CopyButton value={createdKey.key} />
          </div>
          <Button variant="ghost" size="sm" onClick={onDismiss}>
            {t("common.dismiss")}
          </Button>
        </CardContent>
      </Card>
    </motion.div>
  );
}

function keyFormErrors(
  form: KeyForm,
  context: {
    mode: KeyDialogTarget["mode"];
    expiryDaysValid: boolean;
    canManageSystem: boolean;
    transformRegistry: TransformRegistryItem[];
  },
  t: TFunction,
  language: string,
): { errors: KeyFormErrors; transformIndex: number | null } {
  const { mode, canManageSystem, transformRegistry } = context;
  const errors: KeyFormErrors = {};
  if (!form.name.trim()) errors.name = t("apiKeys.nameRequired");
  if (mode === "create" && !form.expiryNever && (!context.expiryDaysValid || !form.expiresInDays)) {
    errors.expiry = t("apiKeys.expiresInDaysInvalid");
  }
  if (mode === "edit" && !form.expiryNever && !form.expiryDate) {
    errors.expiry = t("apiKeys.expiryDateRequired");
  }
  if (features.groups && form.groupRoutingMode === "custom" && form.groupIds.length === 0) {
    errors.groups = t("apiKeys.groupsRequired");
  }
  if (
    features.billing &&
    mode === "create" &&
    canManageSystem &&
    form.subAccountEnabled &&
    usdDecimalToNano(form.initialBalanceUsd) === null
  ) {
    errors.initialBalance = t("apiKeys.initialBalanceInvalid");
  }
  if (features.prices && form.maxMultiplier.trim() && normalizeMultiplier(form.maxMultiplier) == null) {
    errors.maxMultiplier = t("apiKeys.maxMultiplierInvalid");
  }
  const invalidRule = canManageSystem
    ? findFirstInvalidTransformRule(form.transforms, transformRegistry)
    : null;
  if (invalidRule) {
    errors.transforms = formatTransformRuleError(
      invalidRule,
      form.transforms,
      transformRegistry,
      t,
      language,
    );
  }
  return { errors, transformIndex: invalidRule?.index ?? null };
}

/** The fields that creating and updating a key have in common. `initial` is the form of the saved key. */
function sharedKeyInput(form: KeyForm, initial: KeyForm | undefined, canManageSystem: boolean) {
  return {
    name: form.name.trim(),
    ...(features.billing && { sub_account_enabled: form.subAccountEnabled }),
    model_limits: form.modelLimits,
    ip_whitelist: form.ipWhitelist,
    ...(features.groups && {
      group_routing_mode: form.groupRoutingMode,
      group_ids: form.groupRoutingMode === "custom" ? form.groupIds : [],
    }),
    model_redirects: form.modelRedirects.filter((rule) => rule.pattern.trim() && rule.replace.trim()),
    ...keyBehaviorInput(form),
    ...policyChanges(form.policies, initial?.policies),
    ...(canManageSystem ? { transforms: form.transforms } : {}),
  };
}

function clearFormErrors(prev: KeyFormErrors, patch: Partial<KeyForm>): KeyFormErrors {
  const next = { ...prev };
  if ("name" in patch) delete next.name;
  if ("expiryDate" in patch || "expiryNever" in patch || "expiresInDays" in patch) {
    delete next.expiry;
  }
  if ("initialBalanceUsd" in patch) delete next.initialBalance;
  if ("groupIds" in patch || "useUserGroup" in patch) delete next.groups;
  if ("maxMultiplier" in patch) delete next.maxMultiplier;
  if ("transforms" in patch) delete next.transforms;
  return next;
}

interface ApiKeysTableProps {
  keys: ApiKey[];
  visibleKeys: ApiKey[];
  query: string;
  onQueryChange: (value: string) => void;
  allVisibleSelected: boolean;
  selectedKeys: string[];
  onToggleSelectAll: () => void;
  listColumns: string;
  showSubAccountColumn: boolean;
  scrollParent: HTMLElement | null;
  compact: boolean;
  nowMs: number;
  canManageSystem: boolean;
  permittedGroups: Group[];
  onToggleSelect: (id: string) => void;
  onToggleEnabled: (key: ApiKey) => void;
  onTransfer: (key: ApiKey) => void;
  onAdjust: (key: ApiKey) => void;
  onEdit: (key: ApiKey, tab?: KeyFormTab) => void;
  onDelete: (key: ApiKey) => void;
}

function ApiKeysTable(props: ApiKeysTableProps) {
  const { t } = useTranslation();
  const { keys, visibleKeys, selectedKeys } = props;
  return (
    <DataTableShell
      toolbar={
        keys.length > 0 ? (
          <>
            <div className="flex min-w-0 flex-1 items-center gap-2 md:flex-none md:gap-3">
              <div className="flex h-9 items-center gap-2">
                <Checkbox
                  id="api-keys-select-all"
                  className="relative max-md:after:absolute max-md:after:-inset-2"
                  checked={
                    props.allVisibleSelected ? true : selectedKeys.length > 0 ? "indeterminate" : false
                  }
                  disabled={visibleKeys.length === 0}
                  onCheckedChange={props.onToggleSelectAll}
                />
                <Label htmlFor="api-keys-select-all" className="shrink-0 font-normal max-[359px]:sr-only">
                  {t("apiKeys.selectAll")}
                </Label>
              </div>
              <TableToolbarSearch
                value={props.query}
                onChange={(event) => props.onQueryChange(event.target.value)}
                placeholder={t(SEARCH_LABEL)}
                aria-label={t(SEARCH_LABEL)}
                containerClassName="min-w-0 flex-1 md:w-72 md:flex-none"
              />
            </div>
            <p className="text-sm tabular-nums text-muted-foreground max-md:text-xs">
              {t("apiKeys.keyCount", { count: visibleKeys.length })}
            </p>
          </>
        ) : undefined
      }
      isEmpty={keys.length === 0}
      emptyState={
        <EmptyState icon={<Key className="size-10" aria-hidden="true" />} title={t("apiKeys.noKeysTitle")} />
      }
    >
      {visibleKeys.length === 0 ? (
        <EmptyState
          variant="inline"
          icon={<SearchX className="size-8" aria-hidden="true" />}
          title={t("apiKeys.noMatchesTitle")}
        />
      ) : (
        <DataList columns={props.listColumns} dense>
          <DataListHeader>
            <DataListHead className="pl-7">{t("common.name")}</DataListHead>
            {features.groups && <DataListHead>{t("apiKeys.groupColumn")}</DataListHead>}
            <DataListHead>{t("apiKeys.keyPrefix")}</DataListHead>
            <DataListHead>{t("apiKeys.policiesColumn")}</DataListHead>
            <DataListHead>{t("apiKeys.expires")}</DataListHead>
            {features.billing && props.showSubAccountColumn ? (
              <DataListHead align="end">{t("apiKeys.balance")}</DataListHead>
            ) : null}
            <DataListHead>{t("common.status")}</DataListHead>
            <DataListHead align="end">{t("common.actions")}</DataListHead>
          </DataListHeader>
          {props.scrollParent ? (
            <Virtuoso
              customScrollParent={props.scrollParent}
              data={visibleKeys}
              context={{ label: t("apiKeys.title") }}
              computeItemKey={(_index, key) => key.id}
              components={virtualDataListComponents}
              itemContent={(_index, key) => (
                <ApiKeyListRow
                  apiKey={key}
                  compact={props.compact}
                  selected={selectedKeys.includes(key.id)}
                  expired={key.expires_at != null && new Date(key.expires_at).getTime() < props.nowMs}
                  showSubAccountColumn={props.showSubAccountColumn}
                  canManageSystem={props.canManageSystem}
                  permittedGroups={props.permittedGroups}
                  onToggleSelect={props.onToggleSelect}
                  onToggleEnabled={props.onToggleEnabled}
                  onTransfer={props.onTransfer}
                  onAdjust={props.onAdjust}
                  onEdit={props.onEdit}
                  onDelete={props.onDelete}
                />
              )}
            />
          ) : null}
        </DataList>
      )}
    </DataTableShell>
  );
}

export function ApiKeysPage() {
  const compact = useMediaQuery("(max-width: 767px)");
  const { t, i18n } = useTranslation();
  const { user: currentUser } = useAuth();
  const { data, error, isLoading, isValidating, mutate } = useApiKeys();
  const keys = useMemo(() => data ?? [], [data]);
  const { data: groups = [], isLoading: groupsLoading } = useDashboardGroups();
  const canManageSystem = currentUser?.role === "admin" || currentUser?.role === "super_admin";
  // /transforms/registry is admin-only; skip it for non-admins to avoid a 403 loop.
  const { data: transformRegistry = [], isLoading: transformRegistryLoading } = useTransformRegistry({
    isPaused: () => !canManageSystem,
  });
  const apiKeyTransformRegistry = useMemo(
    () => transformRegistry.filter((item) => item.supported_scopes.includes("api_key")),
    [transformRegistry],
  );
  const location = useLocation();
  const navigate = useNavigate();
  const [dialogTarget, setDialogTarget] = useState<KeyDialogTarget | null>(() =>
    location.state?.createKey ? { mode: "create" } : null,
  );
  useEffect(() => {
    if (location.state?.createKey) void navigate(location.pathname, { replace: true, state: null });
  }, [location, navigate]);

  const revision = useFileRevision();
  // The state of the file when the form opened, so that a save cannot undo a later edit by hand.
  const formRevision = useRef<string | undefined>(undefined);
  const [form, setForm] = useState<KeyForm>(EMPTY_KEY_FORM);
  const [initialForm, setInitialForm] = useState<KeyForm>(EMPTY_KEY_FORM);
  const [activeTab, setActiveTab] = useState<KeyFormTab>("general");
  const [formErrors, setFormErrors] = useState<KeyFormErrors>({});
  const [expiryDaysValid, setExpiryDaysValid] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [createdKey, setCreatedKey] = useState<ApiKeyCreated | null>(null);
  const [selectedKeys, setSelectedKeys] = useState<string[]>([]);
  const [deleteTarget, setDeleteTarget] = useState<ApiKey | null>(null);
  const [batchDeleteOpen, setBatchDeleteOpen] = useState(false);
  const [transferKey, setTransferKey] = useState<ApiKey | null>(null);
  const [adjustKey, setAdjustKey] = useState<ApiKey | null>(null);
  const [query, setQuery] = useState<string>(location.state?.search ?? "");
  const [nowMs] = useState(() => Date.now());
  const scrollParent = useContext(DashboardScrollParentContext);

  const needle = query.trim().toLowerCase();
  const permittedGroups = useMemo(
    () => resolveUserPermittedGroups(currentUser, groups),
    [currentUser, groups],
  );
  const groupNameById = useMemo(() => new Map(groups.map((group) => [group.id, group.name])), [groups]);
  const visibleKeys = useMemo(
    () => keys.filter((key) => keyMatchesQuery(key, needle, groupNameById, permittedGroups)),
    [keys, needle, groupNameById, permittedGroups],
  );
  const showSubAccountColumn = features.billing && keys.some((key) => key.sub_account_enabled);
  const listColumns = tokenListColumns(showSubAccountColumn, canManageSystem);

  const openDialog = (target: KeyDialogTarget, next: KeyForm, tab: KeyFormTab = "general") => {
    setForm(next);
    setInitialForm(next);
    setActiveTab(tab);
    setFormErrors({});
    setExpiryDaysValid(true);
    formRevision.current = revision;
    setDialogTarget(target);
  };

  const openCreate = () => openDialog({ mode: "create" }, EMPTY_KEY_FORM, "general");
  const openEdit = (key: ApiKey, tab: KeyFormTab = "general") =>
    openDialog({ mode: "edit", key }, formFromKey(key), tab);

  const showErrors = (errors: KeyFormErrors, transformIndex: number | null = null) => {
    setFormErrors(errors);
    const first = FIELD_ORDER.find((field) => errors[field]);
    if (!first) return;
    setActiveTab(FIELD_TAB[first]);
    requestAnimationFrame(() => {
      if (first === "transforms" && transformIndex !== null) {
        revealTransformRule("apiKey", transformIndex);
      } else {
        document.getElementById(FIELD_ELEMENT_IDS[first])?.focus();
      }
    });
  };

  const handleSubmit = async () => {
    if (!dialogTarget) return;
    const { errors, transformIndex } = keyFormErrors(
      form,
      { mode: dialogTarget.mode, expiryDaysValid, canManageSystem, transformRegistry: apiKeyTransformRegistry },
      t,
      i18n.language,
    );
    if (Object.keys(errors).length > 0) {
      showErrors(errors, transformIndex);
      return;
    }
    setFormErrors({});
    setSubmitting(true);
    try {
      const maxMultiplier = form.maxMultiplier.trim()
        ? (normalizeMultiplier(form.maxMultiplier) ?? undefined)
        : undefined;
      const base = formRevision.current ?? revision;
      const shared = sharedKeyInput(form, dialogTarget.mode === "edit" ? initialForm : undefined, canManageSystem);
      if (dialogTarget.mode === "create") {
        const initialBalance = usdDecimalToNano(form.initialBalanceUsd);
        const input: CreateApiKeyInput = {
          ...shared,
          max_multiplier: maxMultiplier,
          expires_in_days: form.expiryNever ? undefined : (form.expiresInDays ?? undefined),
          ...(canManageSystem && form.subAccountEnabled && initialBalance !== null
            ? { sub_account_balance_nano_usd: initialBalance.toString() }
            : {}),
        };
        setCreatedKey(await createApiKey(input, base));
      } else {
        const initialMax = initialForm.maxMultiplier.trim()
          ? (normalizeMultiplier(initialForm.maxMultiplier) ?? null)
          : null;
        const nextMax = maxMultiplier ?? null;
        const expiryChanged =
          form.expiryNever !== initialForm.expiryNever ||
          (!form.expiryNever && form.expiryDate !== initialForm.expiryDate);
        const input: UpdateApiKeyInput = {
          ...shared,
          ...(nextMax !== initialMax ? { max_multiplier: nextMax } : {}),
          ...(expiryChanged
            ? { expires_at: form.expiryNever ? null : endOfLocalDayIso(form.expiryDate) }
            : {}),
        };
        await updateApiKeyOptimistic(dialogTarget.key.id, input, keys, base);
        toast.success(t("apiKeys.updateSuccess"));
      }
      setDialogTarget(null);
    } catch (err) {
      // The error says that the latest state is loaded, so the next attempt is based on that.
      if (err instanceof DashboardApiError && err.code === "config_conflict") formRevision.current = undefined;
      const param = apiErrorParam(err);
      if (param === "expires_in_days" || param === "expires_at") {
        showErrors({ expiry: t("apiKeys.expiresInDaysInvalid") });
      } else {
        toastApiError(
          err,
          t,
          t(dialogTarget.mode === "create" ? "apiKeys.failedCreate" : "apiKeys.failedUpdate"),
        );
      }
    } finally {
      setSubmitting(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    try {
      await deleteApiKeyOptimistic(deleteTarget.id, keys, revision);
      setSelectedKeys((prev) => prev.filter((id) => id !== deleteTarget.id));
    } catch (err) {
      toastApiError(err, t, t("apiKeys.failedDelete"));
    }
  };

  const confirmBatchDelete = async () => {
    try {
      await batchDeleteApiKeysOptimistic(selectedKeys, keys, revision);
      setSelectedKeys([]);
    } catch (err) {
      toastApiError(err, t, t("apiKeys.failedBatchDelete"));
    }
  };

  const handleToggleEnabled = async (key: ApiKey) => {
    try {
      await updateApiKeyOptimistic(key.id, { enabled: !key.enabled }, keys, revision);
    } catch (err) {
      toastApiError(err, t, t("apiKeys.failedUpdate"));
    }
  };

  const toggleSelectKey = (id: string) => {
    setSelectedKeys((prev) =>
      prev.includes(id) ? prev.filter((selectedId) => selectedId !== id) : [...prev, id],
    );
  };

  const allVisibleSelected =
    visibleKeys.length > 0 && visibleKeys.every((key) => selectedKeys.includes(key.id));

  const toggleSelectAll = () => {
    setSelectedKeys(allVisibleSelected ? [] : visibleKeys.map((key) => key.id));
  };

  const handleQueryChange = (value: string) => {
    setQuery(value);
    const nextNeedle = value.trim().toLowerCase();
    setSelectedKeys((prev) =>
      prev.filter((id) =>
        keys.some((key) => key.id === id && keyMatchesQuery(key, nextNeedle, groupNameById, permittedGroups)),
      ),
    );
  };

  if (isLoading) {
    return (
      <PageWrapper className="space-y-6">
        <TablePageSkeleton headerActions={2} />
      </PageWrapper>
    );
  }

  return (
    <PageWrapper className="space-y-3 md:space-y-6">
      <PageHeader
        title={t("apiKeys.title")}
        actions={
          <>
            {selectedKeys.length > 0 ? (
              <Button
                variant="destructive"
                aria-label={t("apiKeys.batchDelete")}
                className="max-md:size-11"
                onClick={() => setBatchDeleteOpen(true)}
              >
                <Trash2 data-icon="inline-start" aria-hidden="true" />
                <span className="max-md:sr-only">{t("apiKeys.batchDelete")}</span>
              </Button>
            ) : null}
            <ApiInfoDialogButton />
            <AnimatedButton>
              <Button onClick={openCreate} className="max-[359px]:size-11">
                <Plus data-icon="inline-start" aria-hidden="true" />
                <span className="max-[359px]:sr-only">{t("apiKeys.createKey")}</span>
              </Button>
            </AnimatedButton>
          </>
        }
      />

      {error ? <QueryError onRetry={mutate} retrying={isValidating} stale={data !== undefined} /> : null}

      {createdKey ? <CreatedKeyBanner createdKey={createdKey} onDismiss={() => setCreatedKey(null)} /> : null}

      {features.fileKeys && data !== undefined ? <KeyAccess hasKeys={keys.length > 0} /> : null}

      {data !== undefined ? (
        <ApiKeysTable
          keys={keys}
          visibleKeys={visibleKeys}
          query={query}
          onQueryChange={handleQueryChange}
          allVisibleSelected={allVisibleSelected}
          selectedKeys={selectedKeys}
          onToggleSelectAll={toggleSelectAll}
          listColumns={listColumns}
          showSubAccountColumn={showSubAccountColumn}
          scrollParent={scrollParent}
          compact={compact}
          nowMs={nowMs}
          canManageSystem={canManageSystem}
          permittedGroups={permittedGroups}
          onToggleSelect={toggleSelectKey}
          onToggleEnabled={handleToggleEnabled}
          onTransfer={setTransferKey}
          onAdjust={setAdjustKey}
          onEdit={openEdit}
          onDelete={setDeleteTarget}
        />
      ) : null}

      <KeyFormDialog
        target={dialogTarget}
        activeTab={activeTab}
        onActiveTabChange={setActiveTab}
        form={form}
        initialForm={initialForm}
        errors={formErrors}
        onExpiryDaysValidityChange={setExpiryDaysValid}
        onFormChange={(patch) => {
          setForm((prev) => ({ ...prev, ...patch }));
          setFormErrors((prev) => clearFormErrors(prev, patch));
        }}
        onOpenChange={(open) => {
          if (!open) setDialogTarget(null);
        }}
        onSubmit={() => void handleSubmit()}
        submitting={submitting}
        canManageSystem={canManageSystem}
        permittedGroups={permittedGroups}
        groups={groups}
        groupsLoading={groupsLoading}
        transformRegistry={apiKeyTransformRegistry}
        transformRegistryLoading={transformRegistryLoading}
      />

      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("apiKeys.confirmDeleteTitle")}
        description={t("apiKeys.confirmDelete", { name: deleteTarget && keyName(deleteTarget, t) })}
        onConfirm={confirmDelete}
      />

      <ConfirmDeleteDialog
        open={batchDeleteOpen}
        onOpenChange={setBatchDeleteOpen}
        title={t("apiKeys.confirmBatchDelete", { count: selectedKeys.length })}
        description={t("apiKeys.confirmBatchDeleteDesc")}
        onConfirm={confirmBatchDelete}
      />

      {features.billing && (
        <>
          <TransferDialog apiKey={transferKey} onClose={() => setTransferKey(null)} />

          <AdjustBalanceDialog
            apiKey={adjustKey}
            keys={keys}
            onClose={() => setAdjustKey(null)}
            onReload={() => mutate()}
          />
        </>
      )}
    </PageWrapper>
  );
}
