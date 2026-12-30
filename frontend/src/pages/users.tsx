import { useContext, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  KeyRound,
  Plus,
  SearchX,
  User as UserIcon,
} from "lucide-react";
import { Virtuoso } from "react-virtuoso";
import { toast } from "sonner";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataList, DataListHead, DataListHeader } from "@/components/ui/data-list";
import { virtualDataListComponents } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { NumberField } from "@/components/ui/number-field";
import { AnimatedButton, PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Skeleton } from "@/components/ui/skeleton";
import { StatusBadge } from "@/components/ui/status";
import { useAuth } from "@/hooks/use-auth";
import { useSearchParamState } from "@/hooks/use-search-param-state";
import { DashboardApiError, type User } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import {
  formatNanoUsd,
  formatUsdDecimal,
  isSignedIntegerString,
} from "@/lib/exact-decimal";
import { formatDateTime } from "@/lib/format-time";
import {
  assignUserBillingPlanSubscriptionOptimistic,
  deleteUserOptimistic,
  revokeUserBillingPlanSubscriptionOptimistic,
  updateUserOptimistic,
  useBillingPlans,
  useDashboardGroups,
  usePublicSettings,
  useUserApiKeys,
  useUserBillingPlanSubscription,
  useUsers,
} from "@/lib/swr";
import { cn } from "@/lib/utils";
import { UserFormDialog, type UserDialogTarget } from "./users/user-form-dialog";
import { UserListRow } from "./users/user-list-row";

const DURATION_UNIT_SECONDS = {
  minutes: 60,
  hours: 3_600,
  days: 86_400,
} as const;

type DurationUnit = keyof typeof DURATION_UNIT_SECONDS;

function parseDurationSeconds(value: number, unit: DurationUnit): number | null {
  const seconds = value * DURATION_UNIT_SECONDS[unit];
  return Number.isNaN(new Date(Date.now() + seconds * 1000).getTime()) ? null : seconds;
}

interface PlanDialogProps {
  user: User | null;
  onClose: () => void;
  onChanged: () => void;
}

/** BP-UI6..BP-UI8: immediate-effect subscription management, separate from the edit form. */
function PlanDialog({ user, onClose, onChanged }: PlanDialogProps) {
  const { t } = useTranslation();
  const { user: currentUser } = useAuth();
  const {
    data: billingPlans = [],
    isLoading: billingPlansLoading,
    error: billingPlansError,
    mutate: revalidateBillingPlans,
  } = useBillingPlans();
  const {
    data: subscription,
    isLoading: subscriptionLoading,
    error: subscriptionError,
    mutate: revalidateSubscription,
  } = useUserBillingPlanSubscription(user?.id ?? null);
  const [selectedPlanId, setSelectedPlanId] = useState("");
  const [durationValue, setDurationValue] = useState(30);
  const [durationValid, setDurationValid] = useState(true);
  const [durationUnit, setDurationUnit] = useState<DurationUnit>("days");
  const [saving, setSaving] = useState(false);
  const [confirmation, setConfirmation] = useState<"replace" | "revoke" | null>(null);
  const [openedFor, setOpenedFor] = useState<User | null>(null);
  if (user !== openedFor) {
    setOpenedFor(user);
    setSelectedPlanId("");
    setDurationValue(30);
    setDurationValid(true);
    setDurationUnit("days");
    setConfirmation(null);
  }
  const selectedPlan = billingPlans.find((plan) => plan.id === selectedPlanId) ?? null;
  const durationSeconds = parseDurationSeconds(durationValue, durationUnit);
  const isSelf = user?.id === currentUser?.id;

  const errorMessage = (error: unknown) => {
    if (error instanceof DashboardApiError) {
      if (error.code === "plan_not_available") return t("users.planUnavailable");
      if (error.code === "forbidden") return t("users.planForbidden");
      if (error.code === "not_found") return t("users.planUserMissing");
    }
    return t("users.planUpdateFailed");
  };

  const assign = async () => {
    if (!user || !selectedPlan || !durationValid || durationSeconds === null) return;
    setSaving(true);
    try {
      await assignUserBillingPlanSubscriptionOptimistic(
        user.id,
        selectedPlan,
        durationSeconds,
        subscription,
        isSelf,
      );
      toast.success(t(subscription ? "users.planReplaced" : "users.planAssigned"));
      setSelectedPlanId("");
      setDurationValue(30);
      setDurationUnit("days");
      setConfirmation(null);
      onChanged();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const revoke = async () => {
    if (!user) return;
    setSaving(true);
    try {
      await revokeUserBillingPlanSubscriptionOptimistic(user.id, subscription, isSelf);
      toast.success(t("users.planRemoved"));
      setConfirmation(null);
      onChanged();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <Dialog
        open={user !== null}
        onOpenChange={(open) => {
          if (!open) onClose();
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("users.planDialogTitle", { name: user?.username })}</DialogTitle>
            <DialogDescription>{t("users.subscriptionHelp")}</DialogDescription>
          </DialogHeader>
          {subscriptionLoading || billingPlansLoading ? (
            <div className="flex flex-col gap-3" aria-label={t("common.loading")}>
              <Skeleton className="h-16 w-full" />
              <div className="grid gap-3 sm:grid-cols-2">
                <Skeleton className="h-9 w-full" />
                <Skeleton className="h-9 w-full" />
              </div>
            </div>
          ) : subscriptionError || billingPlansError ? (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" />
              <AlertTitle>{t("users.planLoadFailed")}</AlertTitle>
              <AlertDescription className="flex flex-col items-start gap-3">
                <p>{t("users.planLoadFailedHelp")}</p>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => void Promise.all([revalidateSubscription(), revalidateBillingPlans()])}
                >
                  {t("common.retry")}
                </Button>
              </AlertDescription>
            </Alert>
          ) : (
            <div className="flex flex-col gap-4">
              <div className="break-words text-sm font-medium">
                {subscription?.plan_name ?? t("users.noActivePlan")}
                {subscription && (
                  <FieldDescription>
                    {t("users.planExpires", { date: formatDateTime(subscription.expires_at) })}
                  </FieldDescription>
                )}
              </div>
              {billingPlans.length === 0 ? (
                <FieldDescription>{t("users.noPlansAvailable")}</FieldDescription>
              ) : (
                <FieldGroup className="gap-3 sm:grid sm:grid-cols-2">
                  <Field>
                    <FieldLabel htmlFor="plan-select">{t("users.choosePlan")}</FieldLabel>
                    <Select value={selectedPlanId} onValueChange={setSelectedPlanId} disabled={saving}>
                      <SelectTrigger id="plan-select">
                        <SelectValue placeholder={t("users.choosePlanPlaceholder")} />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectGroup>
                          {billingPlans.map((plan) => (
                            <SelectItem key={plan.id} value={plan.id}>
                              {plan.name}
                              {plan.listed ? "" : ` · ${t("users.planUnlisted")}`}
                            </SelectItem>
                          ))}
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="plan-duration">{t("users.chooseDuration")}</FieldLabel>
                    <div className="grid grid-cols-[minmax(0,1fr)_7.5rem] gap-2">
                      <NumberField
                        id="plan-duration"
                        min={1}
                        value={durationValue}
                        onValueChange={(value) => {
                          if (value !== null) setDurationValue(value);
                        }}
                        onValidityChange={setDurationValid}
                        disabled={saving}
                      />
                      <Select
                        value={durationUnit}
                        onValueChange={(value) => setDurationUnit(value as DurationUnit)}
                        disabled={saving}
                      >
                        <SelectTrigger aria-label={t("users.durationUnit")}>
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="minutes">{t("users.durationMinutes")}</SelectItem>
                          <SelectItem value="hours">{t("users.durationHours")}</SelectItem>
                          <SelectItem value="days">{t("users.durationDays")}</SelectItem>
                        </SelectContent>
                      </Select>
                    </div>
                    {durationValid && durationSeconds === null && (
                      <FieldError>{t("users.durationInvalid")}</FieldError>
                    )}
                  </Field>
                </FieldGroup>
              )}
              <DialogFooter>
                {subscription && (
                  <Button
                    type="button"
                    variant="outline"
                    className="text-error-foreground hover:text-error-foreground"
                    disabled={saving}
                    onClick={() => setConfirmation("revoke")}
                  >
                    {t("users.removePlan")}
                  </Button>
                )}
                {billingPlans.length > 0 && (
                  <Button
                    type="button"
                    disabled={!selectedPlan || !durationValid || durationSeconds === null || saving}
                    onClick={() => {
                      if (subscription) setConfirmation("replace");
                      else void assign();
                    }}
                  >
                    {saving
                      ? t("common.saving")
                      : t(subscription ? "users.replacePlan" : "users.assignPlan")}
                  </Button>
                )}
              </DialogFooter>
            </div>
          )}
        </DialogContent>
      </Dialog>

      <AlertDialog open={confirmation !== null} onOpenChange={(open) => !open && setConfirmation(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t(confirmation === "revoke" ? "users.removePlanTitle" : "users.replacePlanTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t(
                confirmation === "revoke" ? "users.removePlanDescription" : "users.replacePlanDescription",
                { current: subscription?.plan_name, replacement: selectedPlan?.name },
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={saving}>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              disabled={saving}
              className={confirmation === "revoke" ? buttonVariants({ variant: "destructive" }) : undefined}
              onClick={(event) => {
                event.preventDefault();
                if (confirmation === "revoke") void revoke();
                else void assign();
              }}
            >
              {saving
                ? t("common.saving")
                : t(confirmation === "revoke" ? "users.removePlan" : "users.replacePlan")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** UP15: read-only list of another user's API keys. */
function UserKeysSheet({
  user,
  openedAt,
  onClose,
}: {
  user: User | null;
  /** Time the sheet was opened; expiry is judged against it (render stays pure). */
  openedAt: number;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = useUserApiKeys(user?.id ?? null);

  return (
    <Sheet open={user !== null} onOpenChange={(open) => { if (!open) onClose(); }}>
      <SheetContent side="right" className="flex flex-col gap-4 overflow-y-auto scrollbar-gutter-stable max-sm:w-[calc(100%-2rem)] max-sm:p-4 max-sm:[&>div]:h-auto">
        <SheetHeader className="max-sm:mb-4">
          <SheetTitle className="max-sm:px-10 [overflow-wrap:anywhere]">{t("users.keysTitle", { name: user?.username })}</SheetTitle>
          <SheetDescription>{t("users.keysDescription")}</SheetDescription>
        </SheetHeader>
        {error ? (
          <QueryError onRetry={() => void mutate()} retrying={isValidating} stale={data !== undefined} />
        ) : null}
        {isLoading ? (
          <div className="flex flex-col gap-2" aria-label={t("common.loading")}>
            <Skeleton className="h-14 w-full" />
            <Skeleton className="h-14 w-full" />
            <Skeleton className="h-14 w-full" />
          </div>
        ) : data && data.length === 0 ? (
          <EmptyState
            variant="inline"
            icon={<KeyRound className="size-8" aria-hidden="true" />}
            title={t("users.keysEmpty")}
          />
        ) : data ? (
          <ul className="flex flex-col divide-y rounded-lg border">
            {data.map((key) => {
              const expired = key.expires_at != null && new Date(key.expires_at).getTime() < openedAt;
              return (
                <li key={key.id} className="flex min-w-0 items-start justify-between gap-3 p-3 text-sm">
                  <div className="min-w-0">
                    <p
                      className={cn("truncate font-medium", (!key.enabled || expired) && "text-muted-foreground")}
                      title={key.name}
                    >
                      {key.name}
                    </p>
                    <div className="flex min-w-0 items-center gap-1">
                      <code className="truncate text-muted-foreground">{key.key_prefix}…</code>
                    </div>
                  </div>
                  <div className="flex shrink-0 flex-col items-end gap-1">
                    {expired ? (
                      <StatusBadge variant="warning">{t("apiKeys.expired")}</StatusBadge>
                    ) : key.enabled ? (
                      <StatusBadge variant="success">{t("common.enabled")}</StatusBadge>
                    ) : (
                      <Badge variant="secondary">{t("common.disabled")}</Badge>
                    )}
                    {key.sub_account_enabled ? (
                      <span className="tabular-nums">{formatUsdDecimal(key.sub_account_balance_usd, 2)}</span>
                    ) : (
                      <span className="whitespace-nowrap text-muted-foreground">{t("apiKeys.usesAccountBalance")}</span>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        ) : null}
      </SheetContent>
    </Sheet>
  );
}

/** UP16: disabling another user states how many keys stop working. */
function DisableUserDialog({
  user,
  onCancel,
  onConfirm,
}: {
  user: User | null;
  onCancel: () => void;
  onConfirm: (user: User) => void;
}) {
  const { t } = useTranslation();
  const { data: keys } = useUserApiKeys(user?.id ?? null);

  return (
    <AlertDialog open={user !== null} onOpenChange={(open) => { if (!open) onCancel(); }}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("users.disableTitle", { name: user?.username })}</AlertDialogTitle>
          <AlertDialogDescription>
            {keys
              ? t("users.disableDescription", { name: user?.username, count: keys.length })
              : t("users.disableDescriptionNoCount", { name: user?.username })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction
            className={buttonVariants({ variant: "destructive" })}
            onClick={() => {
              if (user) onConfirm(user);
            }}
          >
            {t("users.disableConfirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export function UsersPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { user: currentUser } = useAuth();
  const { data, error, isLoading, isValidating, mutate } = useUsers();
  const { data: settings } = usePublicSettings();
  const { data: groups = [] } = useDashboardGroups();
  const groupNameById = useMemo(
    () => new Map(groups.map((group) => [group.id, group.name])),
    [groups],
  );
  const users = useMemo(() => data ?? [], [data]);
  const scrollParent = useContext(DashboardScrollParentContext);
  const [urlQuery, setUrlQuery] = useSearchParamState<string>("q", "");
  // The router applies search-param writes asynchronously; binding the input to the URL
  // drops keystrokes typed before the previous write lands, so the input owns a draft.
  const [query, setQueryDraft] = useState(urlQuery);
  const setQuery = (next: string) => {
    setQueryDraft(next);
    setUrlQuery(next);
  };
  const needle = query.trim().toLowerCase();
  const visibleUsers = useMemo(
    () =>
      users.filter(
        (user) =>
          needle === ""
          || user.username.toLowerCase().includes(needle)
          || (user.email ?? "").toLowerCase().includes(needle)
          || (user.group_ids ?? []).some((id) =>
            (groupNameById.get(id) ?? "").toLowerCase().includes(needle),
          ),
      ),
    [users, needle, groupNameById],
  );
  const todayTotals = useMemo(() => {
    let calls = 0;
    let cost = 0n;
    for (const user of visibleUsers) {
      calls += user.today_calls ?? 0;
      const raw = user.today_cost_nano_usd ?? "0";
      if (isSignedIntegerString(raw)) cost += BigInt(raw);
    }
    return { calls, cost };
  }, [visibleUsers]);
  const [dialogTarget, setDialogTarget] = useState<UserDialogTarget | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<User | null>(null);
  const [planUser, setPlanUser] = useState<User | null>(null);
  const [keysUser, setKeysUser] = useState<User | null>(null);
  const [keysOpenedAt, setKeysOpenedAt] = useState(0);
  const [disableTarget, setDisableTarget] = useState<User | null>(null);

  const setEnabled = async (user: User, enabled: boolean) => {
    try {
      await updateUserOptimistic(user.id, { enabled }, users);
    } catch (error) {
      toastApiError(error, t, t("users.failedUpdate"));
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    try {
      await deleteUserOptimistic(deleteTarget.id, users);
    } catch (error) {
      toastApiError(error, t, t("users.failedDelete"));
    }
  };

  const canEdit = (user: User) =>
    currentUser?.role === "super_admin" || user.id === currentUser?.id || user.role === "user";

  const canDelete = (user: User) =>
    user.id !== currentUser?.id && user.role !== "super_admin" && canEdit(user);

  if (isLoading) {
    return (
      <PageWrapper className="space-y-6">
        <TablePageSkeleton headerActions={1} />
      </PageWrapper>
    );
  }

  return (
    <PageWrapper className="space-y-6">
      <PageHeader
        title={t("users.title")}
        actions={
          <AnimatedButton>
            <Button onClick={() => setDialogTarget({ mode: "create" })}>
              <Plus data-icon="inline-start" aria-hidden="true" />
              {t("users.addUser")}
            </Button>
          </AnimatedButton>
        }
      />

      {error ? <QueryError onRetry={mutate} retrying={isValidating} stale={data !== undefined} /> : null}

      {data !== undefined ? (
        <DataTableShell
          toolbar={
            users.length > 0 ? (
              <>
                <TableToolbarSearch
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder={t("users.searchPlaceholder")}
                  aria-label={t("users.searchPlaceholder")}
                  containerClassName="w-full sm:min-w-[14rem] sm:flex-1 md:w-72 md:flex-none"
                />
                <p className="ml-auto text-sm tabular-nums text-muted-foreground max-md:text-xs">
                  {t("users.usersTotal", { count: visibleUsers.length })}
                  {" · "}
                  {t("users.todaySummary", {
                    spend: formatNanoUsd(todayTotals.cost, 2),
                    calls: todayTotals.calls.toLocaleString(),
                  })}
                </p>
              </>
            ) : undefined
          }
          isEmpty={users.length === 0}
          emptyState={
            <EmptyState
              icon={<UserIcon className="size-10" aria-hidden="true" />}
              title={t("users.allUsers")}
              description={t("users.noUsers")}
            />
          }
        >
          {visibleUsers.length === 0 ? (
            <EmptyState
              variant="inline"
              icon={<SearchX className="size-8" aria-hidden="true" />}
              title={t("users.noMatchesTitle")}
            />
          ) : (
            <DataList columns="minmax(9rem,1.35fr) 7.75rem 6rem 6.5rem minmax(7.5rem,1fr) 7.25rem 3.25rem 4.75rem">
              <DataListHeader>
                <DataListHead>{t("users.user")}</DataListHead>
                <DataListHead>{t("users.role")}</DataListHead>
                <DataListHead align="end">{t("users.balance")}</DataListHead>
                <DataListHead align="end" className="pr-4">
                  {t("users.today")}
                </DataListHead>
                <DataListHead>{t("users.plan")}</DataListHead>
                <DataListHead>
                  {t("common.created")} / {t("users.lastLogin")}
                </DataListHead>
                <DataListHead>{t("common.status")}</DataListHead>
                <DataListHead align="end">{t("common.actions")}</DataListHead>
              </DataListHeader>
              {scrollParent && (
                <Virtuoso
                  customScrollParent={scrollParent}
                  data={visibleUsers}
                  context={{ label: t("users.title") }}
                  computeItemKey={(_index, user) => user.id}
                  components={virtualDataListComponents}
                  itemContent={(_index, user) => (
                    <UserListRow
                      user={user}
                      isSelf={user.id === currentUser?.id}
                      editable={canEdit(user)}
                      emailEnabled={!!settings?.email_enabled}
                      deletable={canDelete(user)}
                      onEdit={(target) => setDialogTarget({ mode: "edit", user: target })}
                      onEnable={(target) => void setEnabled(target, true)}
                      onRequestDisable={setDisableTarget}
                      onViewLogs={(target) =>
                        navigate(`/dashboard/logs?username=${encodeURIComponent(target.username)}`)
                      }
                      onViewKeys={(target) => {
                        setKeysOpenedAt(Date.now());
                        setKeysUser(target);
                      }}
                      onManagePlan={setPlanUser}
                      onDelete={setDeleteTarget}
                    />
                  )}
                />
              )}
            </DataList>
          )}
        </DataTableShell>
      ) : null}

      <UserFormDialog
        target={dialogTarget}
        onClose={() => setDialogTarget(null)}
        users={users}
        reloadUsers={() => mutate()}
      />

      <PlanDialog user={planUser} onClose={() => setPlanUser(null)} onChanged={() => void mutate()} />

      <UserKeysSheet user={keysUser} openedAt={keysOpenedAt} onClose={() => setKeysUser(null)} />

      <DisableUserDialog
        user={disableTarget}
        onCancel={() => setDisableTarget(null)}
        onConfirm={(user) => {
          setDisableTarget(null);
          void setEnabled(user, false);
        }}
      />

      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("users.deleteTitle")}
        description={t("users.confirmDelete", { name: deleteTarget?.username })}
        onConfirm={confirmDelete}
      />
    </PageWrapper>
  );
}
