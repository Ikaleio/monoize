import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRightLeft, Coins, Pencil, Trash2 } from "lucide-react";
import * as features from "@/features";
import { GroupsBadge } from "@/components/GroupsBadge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { CopyButton } from "@/components/ui/copy-button";
import {
  DataListActions,
  DataListCell,
  DataListDetails,
} from "@/components/ui/data-list";
import { StatusBadge } from "@/components/ui/status";
import { Switch } from "@/components/ui/switch";
import type { ApiKey, Group } from "@/lib/api";
import { formatUsdDecimal } from "@/lib/exact-decimal";
import { formatDate } from "@/lib/format-time";
import { resolveKeyEffectiveGroups } from "@/lib/group-access";
import { cn } from "@/lib/utils";
import { displayedKey, keyName, type KeyFormTab } from "./key-form-state";
import { ApiKeyPolicyBadges } from "./key-policy-badges";

const WIDE_ONLY = "hidden [@container(min-width:56rem)]:block";
const NARROW_ONLY = "[@container(min-width:56rem)]:hidden";

interface RowActionsProps {
  apiKey: ApiKey;
  canManageSystem: boolean;
  onTransfer: (key: ApiKey) => void;
  onAdjust: (key: ApiKey) => void;
  onEdit: (key: ApiKey, tab?: KeyFormTab) => void;
  onDelete: (key: ApiKey) => void;
}

function ApiKeyRowActions({
  apiKey,
  canManageSystem,
  onTransfer,
  onAdjust,
  onEdit,
  onDelete,
}: RowActionsProps) {
  const { t } = useTranslation();
  const name = keyName(apiKey, t);
  return (
    <>
      {features.billing && apiKey.sub_account_enabled ? (
        <Button
          variant="ghost"
          size="icon"
          className="size-11 touch-manipulation sm:size-8"
          title={t("apiKeys.transferBalance")}
          aria-label={t("apiKeys.transferBalanceItem", { name: apiKey.name })}
          onClick={() => onTransfer(apiKey)}
        >
          <ArrowRightLeft />
        </Button>
      ) : null}
      {features.billing && apiKey.sub_account_enabled && canManageSystem ? (
        <Button
          variant="ghost"
          size="icon"
          className="size-11 touch-manipulation sm:size-8"
          title={t("apiKeys.adjustBalance")}
          aria-label={t("apiKeys.adjustBalanceItem", { name: apiKey.name })}
          onClick={() => onAdjust(apiKey)}
        >
          <Coins />
        </Button>
      ) : null}
      <Button
        variant="ghost"
        size="icon"
        className="size-11 touch-manipulation sm:size-8"
        aria-label={t("common.editItem", { name })}
        onClick={() => onEdit(apiKey)}
      >
        <Pencil />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="size-11 touch-manipulation sm:size-8"
        aria-label={t("common.deleteItem", { name })}
        onClick={() => onDelete(apiKey)}
      >
        <Trash2 className="text-error-foreground" />
      </Button>
    </>
  );
}

interface RowCellPieces {
  apiKey: ApiKey;
  compact: boolean;
  selected: boolean;
  expired: boolean;
  showSubAccountColumn: boolean;
  hasGroups: boolean;
  groupBadge: ReactNode;
  keyPrefix: ReactNode;
  expiry: ReactNode;
  subAccountBalance: ReactNode;
  enabledSwitch: ReactNode;
  actions: ReactNode;
  onToggleSelect: (id: string) => void;
  onEdit: (key: ApiKey, tab?: KeyFormTab) => void;
}

function ApiKeyRowCells(p: RowCellPieces) {
  const { t } = useTranslation();
  const name = keyName(p.apiKey, t);
  return (
    <>
      <DataListCell primary className="max-md:hidden">
        <div className="flex min-w-0 items-center gap-3">
          {!p.compact ? (
            <Checkbox
              checked={p.selected}
              aria-label={name}
              onCheckedChange={() => p.onToggleSelect(p.apiKey.id)}
            />
          ) : null}
          <span
            className={cn(
              "min-w-0 flex-1 truncate font-medium",
              (!p.apiKey.enabled || p.expired) && "text-muted-foreground",
            )}
            title={name}
          >
            {name}
          </span>
          {!p.compact ? (
            <span className={cn("shrink-0", NARROW_ONLY)}>
              {p.enabledSwitch}
            </span>
          ) : null}
        </div>
      </DataListCell>
      <DataListCell
        className={cn(
          "col-span-full flex flex-wrap items-center gap-x-3 gap-y-1.5",
          NARROW_ONLY,
        )}
      >
        <div className="flex min-w-0 flex-[1_1_14rem] flex-wrap items-center gap-x-3 gap-y-1.5">
          {p.hasGroups ? p.groupBadge : null}
          {!p.compact ? p.keyPrefix : null}
          <ApiKeyPolicyBadges
            apiKey={p.apiKey}
            empty={null}
            onEditPolicies={(tab) => p.onEdit(p.apiKey, tab)}
          />
          {!p.compact ? p.expiry : null}
          {features.billing && p.apiKey.sub_account_enabled ? (
            <span className="whitespace-nowrap">
              <span className="text-muted-foreground">
                {t("apiKeys.subAccountEnabled")}{" "}
              </span>
              {p.subAccountBalance}
            </span>
          ) : null}
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {p.actions}
        </div>
      </DataListCell>
      {features.groups && (
        <DataListCell label={t("apiKeys.groupColumn")} className={WIDE_ONLY}>
          {p.groupBadge}
        </DataListCell>
      )}
      <DataListCell label={t("apiKeys.keyPrefix")} className={WIDE_ONLY}>
        {p.keyPrefix}
      </DataListCell>
      <DataListCell label={t("apiKeys.policiesColumn")} className={WIDE_ONLY}>
        <ApiKeyPolicyBadges
          apiKey={p.apiKey}
          onEditPolicies={(tab) => p.onEdit(p.apiKey, tab)}
        />
      </DataListCell>
      <DataListCell label={t("apiKeys.expires")} className={WIDE_ONLY}>
        {p.expiry}
      </DataListCell>
      {features.billing && p.showSubAccountColumn ? (
        <DataListCell
          label={t("apiKeys.subAccountEnabled")}
          align="end"
          className={WIDE_ONLY}
        >
          {p.apiKey.sub_account_enabled ? (
            p.subAccountBalance
          ) : (
            <span className="text-muted-foreground">—</span>
          )}
        </DataListCell>
      ) : null}
      <DataListCell label={t("common.status")} className={WIDE_ONLY}>
        {p.enabledSwitch}
      </DataListCell>
      <DataListActions className="hidden [@container(min-width:56rem)]:flex">
        {p.actions}
      </DataListActions>
    </>
  );
}

export interface ApiKeyListRowProps extends RowActionsProps {
  compact: boolean;
  selected: boolean;
  expired: boolean;
  showSubAccountColumn: boolean;
  permittedGroups: Group[];
  onToggleSelect: (id: string) => void;
  onToggleEnabled: (key: ApiKey) => void;
}

/** Single row of the API keys DataList (responsive wide + narrow layouts). */
export function ApiKeyListRow(props: ApiKeyListRowProps) {
  const { t } = useTranslation();
  const { apiKey, expired } = props;
  const name = keyName(apiKey, t);
  const routingMode = apiKey.group_routing_mode ?? "auto";
  const effectiveGroupIds = resolveKeyEffectiveGroups(
    routingMode,
    apiKey.group_ids ?? [],
    props.permittedGroups,
  ).map((group) => group.id);
  const groupBadge = (
    <GroupsBadge
      groupIds={effectiveGroupIds}
      routingMode={routingMode}
      variant="secondary"
    />
  );
  const keyPrefix = (
    <span className="inline-flex min-w-0 max-w-full items-center gap-1 align-middle">
      <code className="truncate text-muted-foreground">
        {displayedKey(apiKey)}
      </code>
      {apiKey.key ? <CopyButton value={apiKey.key} /> : null}
    </span>
  );
  const expiry = (
    <span className="inline-flex items-center gap-2 whitespace-nowrap">
      <span className={cn("tabular-nums", expired && "text-muted-foreground")}>
        {apiKey.expires_at
          ? formatDate(apiKey.expires_at)
          : t("apiKeys.noExpiry")}
      </span>
      {expired ? (
        <StatusBadge variant="warning">{t("apiKeys.expired")}</StatusBadge>
      ) : null}
    </span>
  );
  const subAccountBalance = (
    <span className="tabular-nums">
      {formatUsdDecimal(apiKey.sub_account_balance_usd, 2)}
    </span>
  );
  const enabledSwitch = (
    <Switch
      className="align-middle"
      checked={apiKey.enabled}
      aria-label={t("common.enableItem", { name })}
      onCheckedChange={() => props.onToggleEnabled(apiKey)}
    />
  );
  const actions = (
    <ApiKeyRowActions
      apiKey={apiKey}
      canManageSystem={props.canManageSystem}
      onTransfer={props.onTransfer}
      onAdjust={props.onAdjust}
      onEdit={props.onEdit}
      onDelete={props.onDelete}
    />
  );

  return (
    <DataListDetails
      leading={
        <Checkbox
          className="relative after:absolute after:-inset-2"
          checked={props.selected}
          aria-label={name}
          onCheckedChange={() => props.onToggleSelect(apiKey.id)}
        />
      }
      title={
        <span
          className={cn(
            (!apiKey.enabled || expired) && "text-muted-foreground",
          )}
        >
          {name}
        </span>
      }
      subtitle={
        <>
          {displayedKey(apiKey)} · {expiry}
        </>
      }
      trailing={
        <>
          {apiKey.key ? (
            <CopyButton
              value={apiKey.key}
              label={`${t("common.copy")} ${name}`}
            />
          ) : null}
          {enabledSwitch}
        </>
      }
    >
      <ApiKeyRowCells
        apiKey={apiKey}
        compact={props.compact}
        selected={props.selected}
        expired={expired}
        showSubAccountColumn={props.showSubAccountColumn}
        hasGroups={effectiveGroupIds.length > 0}
        groupBadge={groupBadge}
        keyPrefix={keyPrefix}
        expiry={expiry}
        subAccountBalance={subAccountBalance}
        enabledSwitch={enabledSwitch}
        actions={actions}
        onToggleSelect={props.onToggleSelect}
        onEdit={props.onEdit}
      />
    </DataListDetails>
  );
}
