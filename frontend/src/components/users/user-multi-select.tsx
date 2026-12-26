import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { Search, SearchX, Users, X } from "lucide-react";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { EmptyState } from "@/components/ui/empty-state";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import type { User } from "@/lib/api";
import { getGravatarUrl } from "@/lib/utils";

const USER_ROW_HEIGHT = 44;
const LIST_MAX_HEIGHT = 200;

export interface UserMultiSelectProps {
  /** Selected user IDs explicitly granted access. */
  value: string[];
  users: User[];
  loading?: boolean;
  disabled?: boolean;
  onChange: (userIds: string[]) => void;
}

function SelectedUserChips({
  value,
  userById,
  disabled,
  onRemove,
}: {
  value: string[];
  userById: Map<string, User>;
  disabled?: boolean;
  onRemove: (userId: string) => void;
}) {
  const { t } = useTranslation();
  if (value.length === 0) return null;
  return (
    <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto rounded-md border bg-background p-2">
      {value.map((userId) => {
        const user = userById.get(userId);
        const label = user?.username ?? `${userId.slice(0, 8)}…`;
        return (
          <Badge
            key={userId}
            variant="secondary"
            className="gap-1 py-0.5 pl-2 pr-1 text-xs font-normal"
          >
            <span className="max-w-[10rem] truncate">{label}</span>
            {!disabled ? (
              <button
                type="button"
                aria-label={t("common.deleteItem", { name: label })}
                onClick={() => onRemove(userId)}
                className="rounded-sm p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
              >
                <X className="size-3" aria-hidden="true" />
              </button>
            ) : null}
          </Badge>
        );
      })}
    </div>
  );
}

function UserCheckRow({
  checkboxId,
  user,
  checked,
  disabled,
  onToggle,
}: {
  checkboxId: string;
  user: User;
  checked: boolean;
  disabled?: boolean;
  onToggle: (checked: boolean) => void;
}) {
  return (
    <div className="flex h-[44px] items-center gap-2.5 border-b px-3 last:border-b-0 hover:bg-muted/50">
      <Checkbox
        id={checkboxId}
        checked={checked}
        disabled={disabled}
        onCheckedChange={(state) => onToggle(state === true)}
      />
      <label
        htmlFor={checkboxId}
        className="flex min-w-0 flex-1 cursor-pointer items-center gap-2"
      >
        <Avatar className="size-6 shrink-0">
          {user.email ? (
            <AvatarImage
              src={getGravatarUrl(user.email, 48) ?? undefined}
              alt={user.username}
            />
          ) : null}
          <AvatarFallback className="text-[11px]">
            {user.username[0]?.toUpperCase() ?? "U"}
          </AvatarFallback>
        </Avatar>
        <span className="truncate text-sm font-medium">{user.username}</span>
        {user.email ? (
          <span className="truncate text-xs text-muted-foreground">
            {user.email}
          </span>
        ) : null}
      </label>
    </div>
  );
}

function UserListBox({
  idPrefix,
  query,
  onQueryChange,
  standardUsers,
  filtered,
  selectedSet,
  disabled,
  onToggle,
}: {
  idPrefix: string;
  query: string;
  onQueryChange: (value: string) => void;
  standardUsers: User[];
  filtered: User[];
  selectedSet: Set<string>;
  disabled?: boolean;
  onToggle: (userId: string, checked: boolean) => void;
}) {
  const { t } = useTranslation();
  const listHeight = Math.min(
    filtered.length * USER_ROW_HEIGHT,
    LIST_MAX_HEIGHT,
  );
  return (
    <div className="overflow-hidden rounded-lg border bg-background">
      <div className="flex items-center gap-2 border-b bg-card px-2.5 py-2">
        <Search
          className="size-4 shrink-0 text-muted-foreground"
          aria-hidden="true"
        />
        <Input
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder={t("groups.searchUsersPlaceholder")}
          aria-label={t("groups.searchUsersPlaceholder")}
          className="h-7 border-0 bg-transparent p-0 text-sm shadow-none focus-visible:ring-0"
          disabled={disabled}
          autoComplete="off"
        />
      </div>
      {standardUsers.length === 0 ? (
        <EmptyState
          variant="inline"
          icon={<Users className="size-6" aria-hidden="true" />}
          title={t("groups.noStandardUsers")}
        />
      ) : filtered.length === 0 ? (
        <EmptyState
          variant="inline"
          icon={<SearchX className="size-6" aria-hidden="true" />}
          title={t("users.noMatchesTitle")}
        />
      ) : (
        <Virtuoso
          style={{ height: listHeight }}
          fixedItemHeight={USER_ROW_HEIGHT}
          data={filtered}
          computeItemKey={(_, user) => user.id}
          itemContent={(index, user) => (
            <UserCheckRow
              checkboxId={`${idPrefix}-${index}`}
              user={user}
              checked={selectedSet.has(user.id)}
              disabled={disabled}
              onToggle={(checked) => onToggle(user.id, checked)}
            />
          )}
        />
      )}
    </div>
  );
}

/**
 * Searchable, virtualized multi-select user picker used by private groups
 * to authorize multiple users in one dialog.
 */
export function UserMultiSelect({
  value,
  users,
  loading,
  disabled,
  onChange,
}: UserMultiSelectProps) {
  const { t } = useTranslation();
  const idPrefix = useId();
  const [query, setQuery] = useState("");
  const standardUsers = useMemo(
    () => users.filter((user) => user.role === "user"),
    [users],
  );
  const userById = useMemo(
    () => new Map(users.map((user) => [user.id, user])),
    [users],
  );
  const selectedSet = useMemo(() => new Set(value), [value]);
  const needle = query.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      standardUsers.filter(
        (user) =>
          !needle ||
          user.username.toLowerCase().includes(needle) ||
          (user.email ?? "").toLowerCase().includes(needle),
      ),
    [standardUsers, needle],
  );

  const toggle = (userId: string, checked: boolean) => {
    if (checked) {
      if (!selectedSet.has(userId)) onChange([...value, userId]);
    } else {
      onChange(value.filter((entry) => entry !== userId));
    }
  };

  if (loading) {
    return (
      <div className="space-y-2">
        <Skeleton className="h-9 w-full rounded-md" />
        <Skeleton className="h-28 w-full rounded-md" />
      </div>
    );
  }

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
        <span className="tabular-nums">
          {t("groups.authorizedUsersSelected", { count: value.length })}
        </span>
        {value.length > 0 && !disabled ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-6 px-2 text-xs"
            onClick={() => onChange([])}
          >
            {t("modelSelect.clear")}
          </Button>
        ) : null}
      </div>
      <SelectedUserChips
        value={value}
        userById={userById}
        disabled={disabled}
        onRemove={(userId) => toggle(userId, false)}
      />
      <UserListBox
        idPrefix={idPrefix}
        query={query}
        onQueryChange={setQuery}
        standardUsers={standardUsers}
        filtered={filtered}
        selectedSet={selectedSet}
        disabled={disabled}
        onToggle={toggle}
      />
    </div>
  );
}
