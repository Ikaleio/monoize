import { useMemo, useRef, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { ModelMultiSelect } from "@/components/models/model-multi-select";
import type { ValidityTracker } from "@/components/capabilities/capability-controls";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { NumberField } from "@/components/ui/number-field";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type {
  ApiKeyGroupRoutingMode,
  Group,
  TransformRegistryItem,
} from "@/lib/api";
import { usdDecimalToNano } from "@/lib/exact-decimal";
import { sortGroupsForMode } from "@/lib/group-access";
import { useMarketplaceModels } from "@/lib/swr";
import { RoutingBehaviorTab } from "./key-behavior-fields";
import {
  countTabPolicies,
  localDatePlusDays,
  type KeyDialogTarget,
  type KeyForm,
  type KeyFormErrors,
  type KeyFormTab,
} from "./key-form-state";

const EXPIRY_MODES = ["never", "date"] as const;
const GROUP_MODES: readonly ApiKeyGroupRoutingMode[] = [
  "auto",
  "lowest_price",
  "custom",
];
const EXPIRY_PRESETS = [7, 30, 90] as const;

interface GeneralTabProps {
  isCreate: boolean;
  form: KeyForm;
  errors: KeyFormErrors;
  canManageSystem: boolean;
  permittedGroups: Group[];
  groups: Group[];
  groupsLoading: boolean;
  onExpiryDaysValidityChange: (valid: boolean) => void;
  onFormChange: (patch: Partial<KeyForm>) => void;
}

function KeyExpirySection({
  isCreate,
  form,
  error,
  onExpiryDaysValidityChange,
  onFormChange,
}: {
  isCreate: boolean;
  form: KeyForm;
  error?: string;
  onExpiryDaysValidityChange: (valid: boolean) => void;
  onFormChange: (patch: Partial<KeyForm>) => void;
}) {
  const { t } = useTranslation();
  return (
    <SectionCard
      title={t("apiKeys.expirySection")}
      description={t("apiKeys.expirySectionHelp")}
      control={
        <SegmentedControl
          value={form.expiryNever ? "never" : "date"}
          options={EXPIRY_MODES}
          ariaLabel={t("apiKeys.expirySection")}
          onChange={(mode) => {
            if (mode === "never") {
              onFormChange({ expiryNever: true, expiresInDays: null });
            } else {
              onFormChange({
                expiryNever: false,
                expiresInDays: form.expiresInDays ?? 30,
                expiryDate: form.expiryDate || localDatePlusDays(30),
              });
            }
          }}
          label={(mode) =>
            t(
              mode === "never"
                ? "apiKeys.expiryNever"
                : "apiKeys.expirySetDate",
            )
          }
        />
      }
    >
      {!form.expiryNever ? (
        <div className="space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            {isCreate ? (
              <NumberField
                id="key-expires"
                className="w-44"
                value={form.expiresInDays}
                onValueChange={(expiresInDays) =>
                  onFormChange({ expiresInDays })
                }
                onValidityChange={onExpiryDaysValidityChange}
                min={1}
                unit={t("apiKeys.daysUnit")}
              />
            ) : (
              <Input
                id="key-expires"
                type="date"
                className="w-auto"
                value={form.expiryDate}
                aria-invalid={error ? true : undefined}
                onChange={(event) =>
                  onFormChange({ expiryDate: event.target.value })
                }
              />
            )}
            {EXPIRY_PRESETS.map((days) => (
              <Button
                key={days}
                type="button"
                variant="outline"
                size="sm"
                onClick={() =>
                  onFormChange(
                    isCreate
                      ? { expiresInDays: days }
                      : { expiryDate: localDatePlusDays(days) },
                  )
                }
              >
                +{days}d
              </Button>
            ))}
          </div>
          <p className="text-sm text-muted-foreground">
            {t(
              isCreate ? "apiKeys.expiresInDaysHelp" : "apiKeys.expiryDateHelp",
            )}
          </p>
          {error ? <FieldError>{error}</FieldError> : null}
        </div>
      ) : null}
    </SectionCard>
  );
}

function KeyRoutingGroupSection({
  form,
  error,
  permittedGroups,
  groups,
  groupsLoading,
  onFormChange,
}: {
  form: KeyForm;
  error?: string;
  permittedGroups: Group[];
  groups: Group[];
  groupsLoading: boolean;
  onFormChange: (patch: Partial<KeyForm>) => void;
}) {
  const { t } = useTranslation();
  const permittedIds = useMemo(
    () => new Set(permittedGroups.map((group) => group.id)),
    [permittedGroups],
  );
  const autoPreview = useMemo(
    () =>
      form.groupRoutingMode === "custom"
        ? []
        : sortGroupsForMode(permittedGroups, form.groupRoutingMode),
    [permittedGroups, form.groupRoutingMode],
  );

  return (
    <SectionCard
      title={t("apiKeys.routingGroup")}
      titleId="key-groups-label"
      description={t(
        form.groupRoutingMode === "auto"
          ? "apiKeys.groupModeAutoHelp"
          : form.groupRoutingMode === "lowest_price"
            ? "apiKeys.groupModeLowestCostHelp"
            : "apiKeys.groupModeCustomHelp",
      )}
      control={
        <SegmentedControl
          value={form.groupRoutingMode}
          options={GROUP_MODES}
          ariaLabel={t("apiKeys.routingGroup")}
          onChange={(mode) => {
            onFormChange({
              groupRoutingMode: mode,
              ...(mode === "custom" &&
              form.groupIds.length === 0 &&
              permittedGroups[0]
                ? { groupIds: [permittedGroups[0].id] }
                : {}),
            });
          }}
          label={(mode) =>
            t(
              mode === "auto"
                ? "apiKeys.groupModeAuto"
                : mode === "lowest_price"
                  ? "apiKeys.groupModeLowestCost"
                  : "apiKeys.groupModeCustom",
            )
          }
        />
      }
    >
      {form.groupRoutingMode !== "custom" ? (
        autoPreview.length > 0 ? (
          <div className="flex flex-wrap items-center gap-1.5 rounded-lg border bg-muted/30 p-2">
            {autoPreview.slice(0, 6).map((group, idx) => (
              <span
                key={group.id}
                className="inline-flex h-6 max-w-full items-center gap-1.5 rounded-md border bg-card px-2 text-xs leading-none"
              >
                <span className="text-box-trim shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
                  {idx + 1}
                </span>
                <span
                  className="text-box-trim max-w-[9rem] truncate py-1 font-medium"
                  title={group.name}
                >
                  {group.name}
                </span>
                <span className="text-box-trim shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
                  {group.billing_ratio}×
                </span>
              </span>
            ))}
            {autoPreview.length > 6 ? (
              <span className="inline-flex h-6 items-center rounded-md border bg-card px-2 font-mono text-[11px] leading-none tabular-nums text-muted-foreground">
                <span className="text-box-trim">+{autoPreview.length - 6}</span>
              </span>
            ) : null}
          </div>
        ) : (
          <p className="text-xs text-muted-foreground">
            {t("groupsBadge.noGroups")}
          </p>
        )
      ) : (
        <div
          id="key-groups"
          tabIndex={-1}
          aria-labelledby="key-groups-label"
          className="space-y-2"
        >
          <GroupMultiSelect
            value={form.groupIds}
            groups={groups}
            loading={groupsLoading}
            sortable
            optionFilter={(group) => permittedIds.has(group.id)}
            onChange={(groupIds) => onFormChange({ groupIds })}
          />
          {error ? <FieldError>{error}</FieldError> : null}
        </div>
      )}
    </SectionCard>
  );
}

function GeneralTab(props: GeneralTabProps) {
  const { t } = useTranslation();
  const initialBalanceNano = usdDecimalToNano(props.form.initialBalanceUsd);

  return (
    <div className="space-y-4">
      <div className="space-y-2">
        <Label htmlFor="key-name">{t("common.name")}</Label>
        <Input
          id="key-name"
          value={props.form.name}
          aria-invalid={props.errors.name ? true : undefined}
          onChange={(event) => props.onFormChange({ name: event.target.value })}
          placeholder={t("apiKeys.namePlaceholder")}
        />
        {props.errors.name ? (
          <FieldError>{props.errors.name}</FieldError>
        ) : null}
      </div>

      <KeyExpirySection
        isCreate={props.isCreate}
        form={props.form}
        error={props.errors.expiry}
        onExpiryDaysValidityChange={props.onExpiryDaysValidityChange}
        onFormChange={props.onFormChange}
      />

      <KeyRoutingGroupSection
        form={props.form}
        error={props.errors.groups}
        permittedGroups={props.permittedGroups}
        groups={props.groups}
        groupsLoading={props.groupsLoading}
        onFormChange={props.onFormChange}
      />

      <SwitchField
        id="key-sub-account"
        label={t("apiKeys.subAccountEnabled")}
        description={t("apiKeys.subAccountHelp")}
        checked={props.form.subAccountEnabled}
        onCheckedChange={(subAccountEnabled) =>
          props.onFormChange({ subAccountEnabled })
        }
      />

      {props.isCreate &&
      props.canManageSystem &&
      props.form.subAccountEnabled ? (
        <div className="space-y-2">
          <Label htmlFor="key-initial-balance">
            {t("apiKeys.initialBalance")}
          </Label>
          <Input
            id="key-initial-balance"
            type="text"
            inputMode="decimal"
            value={props.form.initialBalanceUsd}
            aria-invalid={props.errors.initialBalance ? true : undefined}
            onChange={(event) =>
              props.onFormChange({ initialBalanceUsd: event.target.value })
            }
            placeholder="0.00"
          />
          <p className="text-sm tabular-nums text-muted-foreground">
            {initialBalanceNano !== null
              ? t("apiKeys.initialBalanceNano", {
                  nano: initialBalanceNano.toString(),
                })
              : t("apiKeys.initialBalanceHelp")}
          </p>
          {props.errors.initialBalance ? (
            <FieldError>{props.errors.initialBalance}</FieldError>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

interface AccessTabProps {
  form: KeyForm;
  active: boolean;
  onFormChange: (patch: Partial<KeyForm>) => void;
}

function AccessTab({ form, active, onFormChange }: AccessTabProps) {
  const { t } = useTranslation();
  const {
    data: marketplaceModels,
    error: marketplaceError,
    isLoading: marketplaceLoading,
    mutate: reloadMarketplace,
  } = useMarketplaceModels({ isPaused: () => !active });

  const modelOptions = useMemo(
    () => (marketplaceModels ?? []).map((record) => record.model_id),
    [marketplaceModels],
  );
  const modelProviders = useMemo(
    () =>
      new Map(
        (marketplaceModels ?? []).map((record) => [
          record.model_id,
          record.models_dev_provider ?? null,
        ]),
      ),
    [marketplaceModels],
  );

  return (
    <div className="space-y-5">
      <div className="space-y-2">
        <Label>{t("apiKeys.allowedModels")}</Label>
        <ModelMultiSelect
          value={form.modelLimits}
          options={modelOptions}
          modelProviders={modelProviders}
          loading={marketplaceLoading}
          error={marketplaceError}
          onRetry={() => reloadMarketplace()}
          onChange={(modelLimits) => onFormChange({ modelLimits })}
          allowCustom
          label={t("apiKeys.allowedModels")}
        />
        <p className="text-sm text-muted-foreground">
          {t("apiKeys.modelsEmptyHelp")}
        </p>
      </div>

      <div className="space-y-2">
        <Label htmlFor="key-ip-whitelist">{t("apiKeys.ipWhitelist")}</Label>
        <ListField
          id="key-ip-whitelist"
          value={form.ipWhitelist}
          onValueChange={(ipWhitelist) => onFormChange({ ipWhitelist })}
          placeholder="192.168.1.1, 10.0.0.0/8"
        />
        <p className="text-sm text-muted-foreground">{t("apiKeys.ipHelp")}</p>
      </div>
    </div>
  );
}

export interface KeyFormDialogProps {
  target: KeyDialogTarget | null;
  activeTab: KeyFormTab;
  onActiveTabChange: (tab: KeyFormTab) => void;
  form: KeyForm;
  initialForm: KeyForm;
  errors: KeyFormErrors;
  onExpiryDaysValidityChange: (valid: boolean) => void;
  onFormChange: (patch: Partial<KeyForm>) => void;
  onOpenChange: (open: boolean) => void;
  onSubmit: () => void;
  submitting: boolean;
  canManageSystem: boolean;
  permittedGroups: Group[];
  groups: Group[];
  groupsLoading: boolean;
  transformRegistry: TransformRegistryItem[];
  transformRegistryLoading: boolean;
}

/** Unified 3-tab create/edit dialog for API keys (General / Access / Routing & Behavior). */
function usePolicyValidity() {
  const invalid = useRef(new Set<string>());
  const validity: ValidityTracker = (id) => (valid) => {
    if (valid) invalid.current.delete(id);
    else invalid.current.add(id);
  };
  const blocked = () => {
    const first = invalid.current.values().next().value;
    if (!first) return false;
    const input = document.getElementById(first);
    for (
      let el = input?.closest("details");
      el;
      el = el.parentElement?.closest("details")
    )
      el.open = true;
    input?.focus();
    return true;
  };

  return { blocked, validity };
}

export function KeyFormDialog(props: KeyFormDialogProps) {
  const { t } = useTranslation();
  const isCreate = props.target?.mode === "create";
  const dirty =
    JSON.stringify(props.form) !== JSON.stringify(props.initialForm);
  const counts = countTabPolicies(props.form);
  const { blocked, validity } = usePolicyValidity();

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!blocked()) props.onSubmit();
  };

  return (
    <Dialog open={props.target !== null} onOpenChange={props.onOpenChange}>
      <DialogContent
        aria-describedby={undefined}
        dirty={dirty}
        className="max-h-[calc(100dvh-2rem)] overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-3xl"
      >
        <form
          noValidate
          onSubmit={handleSubmit}
          className="flex min-h-0 flex-col"
        >
          <DialogHeader className="shrink-0 border-b px-6 py-4">
            <DialogTitle>
              {t(isCreate ? "apiKeys.createApiKey" : "apiKeys.editApiKey")}
              {!isCreate && props.target?.mode === "edit" ? (
                <span className="font-normal text-muted-foreground">
                  {" "}
                  · {props.target.key.name}
                </span>
              ) : null}
            </DialogTitle>
          </DialogHeader>

          <Tabs
            value={props.activeTab}
            onValueChange={(value) =>
              !blocked() && props.onActiveTabChange(value as KeyFormTab)
            }
            className="flex min-h-0 flex-1 flex-col"
          >
            <div className="shrink-0 overflow-x-auto border-b bg-muted/40 px-3 py-2 sm:px-6">
              <TabsList className="h-9 max-sm:[&_button]:px-2 max-sm:[&_button]:text-xs">
                <TabsTrigger value="general">
                  {t("apiKeys.tabs.general")}
                </TabsTrigger>
                {(["access", "routing"] as const).map((tab) => (
                  <TabsTrigger key={tab} value={tab} className="gap-1.5">
                    {t(`apiKeys.tabs.${tab}`)}
                    {counts[tab] > 0 && (
                      <span className="rounded-full bg-secondary px-1.5 font-mono text-[11px] tabular-nums text-muted-foreground">
                        {counts[tab]}
                      </span>
                    )}
                  </TabsTrigger>
                ))}
              </TabsList>
            </div>

            {/* The key gives each tab a scroller of its own that starts at the top. `relative`
                keeps Radix's hidden native inputs inside it; otherwise they overflow the
                clipped dialog frame, which focus then scrolls out of place. */}
            <div
              key={props.activeTab}
              className="relative min-h-0 flex-1 overflow-y-auto scrollbar-gutter-stable px-3 py-4 sm:px-6"
            >
              <TabsContent value="general" className="mt-0">
                <GeneralTab
                  isCreate={isCreate}
                  form={props.form}
                  errors={props.errors}
                  canManageSystem={props.canManageSystem}
                  permittedGroups={props.permittedGroups}
                  groups={props.groups}
                  groupsLoading={props.groupsLoading}
                  onExpiryDaysValidityChange={props.onExpiryDaysValidityChange}
                  onFormChange={props.onFormChange}
                />
              </TabsContent>
              <TabsContent value="access" className="mt-0">
                <AccessTab
                  form={props.form}
                  active={props.target !== null && props.activeTab === "access"}
                  onFormChange={props.onFormChange}
                />
              </TabsContent>
              <TabsContent value="routing" className="mt-0">
                <RoutingBehaviorTab
                  validity={validity}
                  form={props.form}
                  errors={props.errors}
                  canManageSystem={props.canManageSystem}
                  transformRegistry={props.transformRegistry}
                  transformRegistryLoading={props.transformRegistryLoading}
                  onFormChange={props.onFormChange}
                />
              </TabsContent>
            </div>
          </Tabs>

          <DialogFooter className="shrink-0 flex-row justify-end border-t px-6 py-4 max-sm:py-3">
            <DialogCancel />
            <Button type="submit" disabled={props.submitting}>
              {isCreate
                ? t(props.submitting ? "common.creating" : "common.create")
                : t(props.submitting ? "common.saving" : "common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
