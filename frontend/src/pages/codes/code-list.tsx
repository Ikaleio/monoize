import { useMemo } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Check, History, Link, Pencil, Power, Trash2 } from "lucide-react";
import { CopyButton } from "@/components/ui/copy-button";
import {
  DataList,
  DataListActions,
  DataListBody,
  DataListCell,
  DataListDetails,
  DataListHead,
  DataListHeader,
  DataListRow,
} from "@/components/ui/data-list";
import { RowAction } from "@/components/ui/row-action";
import { StatusBadge, type StatusVariant } from "@/components/ui/status";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import {
  formatCodeExpiry,
  inviteLink,
  type CodeKind,
  type GrantCode,
} from "@/lib/api-codes";
import { formatDateTime } from "@/lib/format-time";
import { formatPlanDuration } from "@/lib/plan-duration";
import { useDashboardGroups } from "@/lib/swr";

const variants: Record<GrantCode["status"], StatusVariant> = {
  active: "success",
  expired: "warning",
  used_up: "info",
  disabled: "destructive",
};

export type CodeAction = "edit" | "toggle" | "uses" | "delete";

interface RowActions {
  kind: CodeKind;
  pending: boolean;
  onAction: (action: CodeAction, item: GrantCode) => void;
}

export function CodeList({
  items,
  ...actions
}: RowActions & { items: GrantCode[] }) {
  const { t } = useTranslation();
  const { data } = useDashboardGroups(actions.kind === "invite");
  const groups = useMemo(
    () => new Map(data?.map((group) => [group.id, group.name])),
    [data],
  );
  const actionsWidth = actions.kind === "invite" ? "10rem" : "8rem";

  return (
    <DataList
      columns={`11rem minmax(0,1.7fr) 4.25rem 5.5rem 4.5rem minmax(0,1.3fr) ${actionsWidth}`}
    >
      <DataListHeader>
        <DataListHead>{t("codes.code")}</DataListHead>
        <DataListHead>{t("codes.grant")}</DataListHead>
        <DataListHead align="end">{t("codes.used")}</DataListHead>
        <DataListHead>{t("codes.expires")}</DataListHead>
        <DataListHead>{t("common.status")}</DataListHead>
        <DataListHead>{t("codes.note")}</DataListHead>
        <DataListHead align="end">{t("common.actions")}</DataListHead>
      </DataListHeader>
      <DataListBody aria-label={t(`codes.${actions.kind}`)}>
        {items.map((item) => (
          <CodeRow key={item.id} item={item} groups={groups} {...actions} />
        ))}
      </DataListBody>
    </DataList>
  );
}

function summarizeGrant(
  item: GrantCode,
  groups: Map<string, string>,
  t: TFunction,
) {
  const plan = item.plan_name || (item.plan_id && t("codes.removedPlan"));
  const duration = item.plan_duration_seconds;
  const creditText =
    item.credit_nano_usd !== "0" ? `${item.credit_usd} USD` : "";
  const planText =
    plan && duration
      ? `${plan} (${formatPlanDuration(duration, t)})`
      : plan || "";
  const groupsText = (item.group_ids ?? [])
    .map((id) => groups.get(id) ?? id)
    .join(", ");
  const primary = creditText || planText || groupsText || t("codes.signUpOnly");
  const secondary = creditText
    ? [planText, groupsText].filter(Boolean).join(" · ")
    : planText
      ? groupsText
      : "";
  const summary = [primary, secondary].filter(Boolean).join(" · ");
  return { primary, secondary, summary };
}

function CodeRowActions({
  item,
  kind,
  pending,
  onAction,
}: RowActions & { item: GrantCode }) {
  const { t } = useTranslation();
  const { copy, copied } = useCopyToClipboard();
  return (
    <DataListActions className="[@container(min-width:56rem)]:gap-0 [@container(min-width:56rem)]:[&_button]:size-8">
      {kind === "invite" && (
        <RowAction
          label={t("codes.copyLink")}
          onClick={() => void copy(inviteLink(item.code))}
        >
          {copied ? <Check aria-hidden /> : <Link aria-hidden />}
        </RowAction>
      )}
      <RowAction label={t("codes.uses")} onClick={() => onAction("uses", item)}>
        <History aria-hidden />
      </RowAction>
      <RowAction
        disabled={pending}
        label={t(item.enabled ? "codes.disable" : "codes.enable")}
        onClick={() => onAction("toggle", item)}
      >
        <Power aria-hidden />
      </RowAction>
      <RowAction
        disabled={pending}
        label={t("common.editItem", { name: item.code })}
        onClick={() => onAction("edit", item)}
      >
        <Pencil aria-hidden />
      </RowAction>
      <RowAction
        destructive
        disabled={pending}
        label={t("common.deleteItem", { name: item.code })}
        onClick={() => onAction("delete", item)}
      >
        <Trash2 aria-hidden />
      </RowAction>
    </DataListActions>
  );
}

function CodeRow({
  item,
  groups,
  kind,
  pending,
  onAction,
}: RowActions & {
  item: GrantCode;
  groups: Map<string, string>;
}) {
  const { t } = useTranslation();
  const { code, status, expires_at: expires } = item;
  const grant = summarizeGrant(item, groups, t);
  const limit = item.max_users ?? item.max_uses;
  const usage = `${item.used_count} / ${limit ?? "∞"}`;
  const statusBadge = (
    <StatusBadge variant={variants[status]}>
      {t(`codes.status.${status}`)}
    </StatusBadge>
  );
  const copyButton = (
    <CopyButton
      value={code}
      label={t("codes.copyCode", { code })}
      className="md:size-7"
    />
  );

  return (
    <DataListRow>
      <DataListDetails
        title={<span className="font-mono">{code}</span>}
        subtitle={`${usage} · ${grant.summary}`}
        value={statusBadge}
        trailing={copyButton}
      >
        <DataListCell primary className="hidden items-center gap-1 md:flex">
          <code className="min-w-0 select-all truncate" title={code}>
            {code}
          </code>
          {copyButton}
        </DataListCell>
        <DataListCell label={t("codes.grant")}>
          <div className="min-w-0">
            <span className="block truncate" title={grant.primary}>
              {grant.primary}
            </span>
            {grant.secondary && (
              <span
                className="block truncate text-muted-foreground"
                title={grant.secondary}
              >
                {grant.secondary}
              </span>
            )}
          </div>
        </DataListCell>
        <DataListCell
          label={t("codes.used")}
          align="end"
          className="tabular-nums [overflow-wrap:anywhere]"
        >
          {usage}
        </DataListCell>
        <DataListCell label={t("codes.expires")} className="tabular-nums">
          {expires ? (
            <time dateTime={expires} title={formatDateTime(expires)}>
              {formatCodeExpiry(expires, t("apiKeys.noExpiry"))}
            </time>
          ) : (
            t("apiKeys.noExpiry")
          )}
        </DataListCell>
        <DataListCell label={t("common.status")} className="max-md:hidden">
          {statusBadge}
        </DataListCell>
        <DataListCell label={t("codes.note")}>
          <span
            className="line-clamp-2 [overflow-wrap:anywhere]"
            title={item.note || undefined}
          >
            {item.note || "—"}
          </span>
        </DataListCell>
        <CodeRowActions
          item={item}
          kind={kind}
          pending={pending}
          onAction={onAction}
        />
      </DataListDetails>
    </DataListRow>
  );
}
