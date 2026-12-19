import { useTranslation } from "react-i18next";
import {
  CalendarClock,
  Ellipsis,
  KeyRound,
  Pencil,
  ScrollText,
  Shield,
  ShieldCheck,
  Trash2,
  User as UserIcon,
} from "lucide-react";
import { UserGroupAccessBadge } from "@/components/GroupsBadge";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DataListActions,
  DataListCell,
  DataListDetails,
} from "@/components/ui/data-list";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { RowAction } from "@/components/ui/row-action";
import { Switch } from "@/components/ui/switch";
import type { User } from "@/lib/api";
import { formatNanoUsd, formatUsdDecimal } from "@/lib/exact-decimal";
import { formatDate } from "@/lib/format-time";
import { cn, getGravatarUrl } from "@/lib/utils";

const roleIcons = {
  super_admin: ShieldCheck,
  admin: Shield,
  user: UserIcon,
};

// Visual weight follows authority: super_admin strongest, admin secondary, user outline.
const roleVariants = {
  super_admin: "default" as const,
  admin: "secondary" as const,
  user: "outline" as const,
};

export interface UserListRowProps {
  user: User;
  isSelf: boolean;
  editable: boolean;
  deletable: boolean;
  onEdit: (user: User) => void;
  onEnable: (user: User) => void;
  onRequestDisable: (user: User) => void;
  onViewLogs: (user: User) => void;
  onViewKeys: (user: User) => void;
  onManagePlan: (user: User) => void;
  onDelete: (user: User) => void;
}

function UserRowActions({
  user,
  editable,
  deletable,
  onEdit,
  onViewLogs,
  onViewKeys,
  onManagePlan,
  onDelete,
}: Omit<UserListRowProps, "isSelf" | "onEnable" | "onRequestDisable">) {
  const { t } = useTranslation();
  return (
    <DataListActions>
      {editable ? (
        <RowAction
          label={t("common.editItem", { name: user.username })}
          onClick={() => onEdit(user)}
        >
          <Pencil />
        </RowAction>
      ) : null}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={`${t("common.actions")} · ${user.username}`}
          >
            <Ellipsis />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onSelect={() => onViewLogs(user)}>
            <ScrollText />
            {t("users.viewLogs")}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => onViewKeys(user)}>
            <KeyRound />
            {t("users.viewKeys")}
          </DropdownMenuItem>
          {editable ? (
            <DropdownMenuItem onSelect={() => onManagePlan(user)}>
              <CalendarClock />
              {t("users.managePlan")}
            </DropdownMenuItem>
          ) : null}
          {deletable ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                className="text-error-foreground focus:text-error-foreground"
                onSelect={() => onDelete(user)}
              >
                <Trash2 />
                {t("common.delete")}
              </DropdownMenuItem>
            </>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
    </DataListActions>
  );
}

function UserIdentityCell({ user }: { user: User }) {
  return (
    <DataListCell primary>
      <div className="flex min-w-0 items-center gap-2.5 whitespace-nowrap">
        <Avatar className="size-8 shrink-0">
          {user.email ? (
            <AvatarImage
              src={getGravatarUrl(user.email, 64) ?? undefined}
              alt={user.username}
            />
          ) : null}
          <AvatarFallback>{user.username[0].toUpperCase()}</AvatarFallback>
        </Avatar>
        <div className="flex min-w-0 flex-col items-start gap-1 whitespace-normal">
          <span
            className={cn(
              "truncate font-medium",
              !user.enabled && "text-muted-foreground",
            )}
            title={user.username}
          >
            {user.username}
          </span>
          <div className="flex max-w-full flex-wrap items-center gap-1">
            <UserGroupAccessBadge user={user} />
          </div>
        </div>
      </div>
    </DataListCell>
  );
}

/** Single row in the Users DataList with balanced two-line columns and unclipped role badge. */
export function UserListRow(props: UserListRowProps) {
  const { t } = useTranslation();
  const { user, isSelf, editable } = props;
  const RoleIcon = roleIcons[user.role];
  const balance = user.balance_unlimited
    ? t("users.unlimited")
    : formatUsdDecimal(user.balance_usd, 2);

  return (
    <DataListDetails
      title={
        <>
          {user.username}
          {!user.enabled ? (
            <span className="ml-2 text-muted-foreground">
              {t("common.disabled")}
            </span>
          ) : null}
        </>
      }
      subtitle={t("users.todaySummary", {
        spend: formatNanoUsd(user.today_cost_nano_usd, 2),
        calls: (user.today_calls ?? 0).toLocaleString(),
      })}
      value={
        <>
          <span className="sr-only">{t("users.balance")} </span>
          {balance}
        </>
      }
    >
      <UserIdentityCell user={user} />
      <DataListCell label={t("users.role")}>
        <Badge variant={roleVariants[user.role]} className="gap-1 px-2">
          <RoleIcon className="size-3 shrink-0" aria-hidden="true" />
          {t(`roles.${user.role}`)}
        </Badge>
      </DataListCell>
      <DataListCell label={t("users.balance")} align="end">
        <span className="tabular-nums">{balance}</span>
      </DataListCell>
      <DataListCell label={t("users.today")} align="end" className="pr-4">
        <span className="block tabular-nums">
          {formatNanoUsd(user.today_cost_nano_usd, 2)}
        </span>
        <span className="block text-xs tabular-nums text-muted-foreground">
          {t("users.callsCount", { count: user.today_calls ?? 0 })}
        </span>
      </DataListCell>
      <DataListCell label={t("users.plan")}>
        {user.active_plan_name ? (
          <>
            <span
              className="block truncate font-medium"
              title={user.active_plan_name}
            >
              {user.active_plan_name}
            </span>
            {user.active_plan_expires_at ? (
              <span className="block text-xs tabular-nums text-muted-foreground">
                {t("users.planUntil", {
                  date: formatDate(user.active_plan_expires_at),
                })}
              </span>
            ) : null}
          </>
        ) : (
          <span className="text-muted-foreground">—</span>
        )}
      </DataListCell>
      <DataListCell label={`${t("common.created")} / ${t("users.lastLogin")}`}>
        <span
          className="block text-xs tabular-nums text-muted-foreground"
          title={t("common.created")}
        >
          {formatDate(user.created_at)}
        </span>
        <span
          className="block text-xs tabular-nums text-foreground/80"
          title={t("users.lastLogin")}
        >
          {user.last_login_at
            ? formatDate(user.last_login_at)
            : t("common.never")}
        </span>
      </DataListCell>
      <DataListCell label={t("common.status")}>
        <Switch
          className="align-middle"
          checked={user.enabled}
          aria-label={t("common.enableItem", { name: user.username })}
          title={isSelf ? t("users.cannotDisableSelf") : undefined}
          aria-describedby={isSelf ? `user-self-disable-${user.id}` : undefined}
          onCheckedChange={(enabled) => {
            if (enabled) props.onEnable(user);
            else props.onRequestDisable(user);
          }}
          disabled={!editable || isSelf}
        />
        {isSelf ? (
          <span id={`user-self-disable-${user.id}`} className="sr-only">
            {t("users.cannotDisableSelf")}
          </span>
        ) : null}
      </DataListCell>
      <UserRowActions
        user={user}
        editable={editable}
        deletable={props.deletable}
        onEdit={props.onEdit}
        onViewLogs={props.onViewLogs}
        onViewKeys={props.onViewKeys}
        onManagePlan={props.onManagePlan}
        onDelete={props.onDelete}
      />
    </DataListDetails>
  );
}
