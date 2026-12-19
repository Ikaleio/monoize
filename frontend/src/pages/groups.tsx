import { useContext, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Virtuoso } from "react-virtuoso";
import { Boxes, Plus, SearchX } from "lucide-react";
import { toast } from "sonner";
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
import { Button, buttonVariants } from "@/components/ui/button";
import { DataList, DataListHead, DataListHeader } from "@/components/ui/data-list";
import { virtualDataListComponents } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { AnimatedButton, PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { useMediaQuery } from "@/hooks/use-media-query";
import { DashboardApiError, type Group } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import { normalizeMultiplier } from "@/lib/exact-decimal";
import {
  createGroupOptimistic,
  deleteGroupOptimistic,
  reorderGroupsOptimistic,
  updateGroupOptimistic,
  useBillingPlans,
  useDashboardGroups,
  useUsers,
} from "@/lib/swr";
import {
  GroupFormDialog,
  type GroupFormField,
  type GroupFormState,
} from "./groups/group-form-dialog";
import { GroupListRow } from "./groups/group-list-row";

const EMPTY_FORM: GroupFormState = {
  name: "",
  description: "",
  billing_ratio: "1",
  user_selectable: false,
  authorized_user_ids: [],
};

export function GroupsPage() {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = useDashboardGroups();
  const { data: usersData, isLoading: usersLoading } = useUsers();
  const groups = useMemo(() => data ?? [], [data]);
  const users = useMemo(() => usersData ?? [], [usersData]);
  const { data: plans = [] } = useBillingPlans();

  const [dialogOpen, setDialogOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<Group | null>(null);
  const [form, setForm] = useState<GroupFormState>(EMPTY_FORM);
  const [initialForm, setInitialForm] = useState<GroupFormState>(EMPTY_FORM);
  const [errors, setErrors] = useState<Partial<Record<GroupFormField, string>>>({});
  const [deleteTarget, setDeleteTarget] = useState<Group | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [reordering, setReordering] = useState(false);
  const [draggingGroupId, setDraggingGroupId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const scrollParent = useContext(DashboardScrollParentContext);

  const authorizedIdsByGroup = useMemo(() => {
    const map = new Map<string, string[]>();
    for (const user of users) {
      if (user.role !== "user") continue;
      for (const groupId of user.group_ids ?? []) {
        const list = map.get(groupId);
        if (list) list.push(user.id);
        else map.set(groupId, [user.id]);
      }
    }
    return map;
  }, [users]);

  const needle = query.trim().toLowerCase();
  const isFiltered = needle.length > 0;
  const visibleGroups = useMemo(
    () =>
      isFiltered
        ? groups.filter(
            (group) =>
              group.name.toLowerCase().includes(needle) ||
              group.description.toLowerCase().includes(needle),
          )
        : groups,
    [groups, isFiltered, needle],
  );
  const indexById = useMemo(
    () => new Map(groups.map((group, idx) => [group.id, idx])),
    [groups],
  );
  const canDrag =
    useMediaQuery("(pointer: fine)") && groups.length > 1 && !isFiltered;
  const dirty =
    dialogOpen && JSON.stringify(form) !== JSON.stringify(initialForm);
  const blockingPlans = deleteTarget
    ? plans.filter(
        (plan) =>
          plan.group_ids.length === 1 && plan.group_ids[0] === deleteTarget.id,
      )
    : [];

  const openDialog = (group: Group | null) => {
    const next: GroupFormState = group
      ? {
          name: group.name,
          description: group.description,
          billing_ratio: group.billing_ratio,
          user_selectable: group.user_selectable,
          authorized_user_ids:
            group.authorized_user_ids ?? authorizedIdsByGroup.get(group.id) ?? [],
        }
      : EMPTY_FORM;
    setEditTarget(group);
    setForm(next);
    setInitialForm(next);
    setErrors({});
    setDialogOpen(true);
  };

  const updateField = <K extends keyof GroupFormState>(
    key: K,
    value: GroupFormState[K],
  ) => {
    setForm((previous) => ({ ...previous, [key]: value }));
    setErrors((previous) => ({ ...previous, [key]: undefined }));
  };

  const handleServerError = (saveError: Error) => {
    if (
      saveError instanceof DashboardApiError &&
      saveError.code === "group_name_exists"
    ) {
      setErrors({ name: t("apiErrors.group_name_exists") });
      return;
    }
    if (
      saveError instanceof DashboardApiError &&
      saveError.code === "invalid_group_name"
    ) {
      setErrors({ name: t("groups.invalidName") });
      return;
    }
    toastApiError(
      saveError,
      t,
      t(editTarget ? "groups.updateFailed" : "groups.createFailed"),
    );
  };

  const handleSubmit = async () => {
    if (saving) return;
    const next: Partial<Record<GroupFormField, string>> = {};
    const name = form.name.trim();
    if (!name || name.length > 64) next.name = t("groups.invalidName");
    const description = form.description.trim();
    if (description.length > 256)
      next.description = t("groups.invalidDescription");
    const billingRatio = normalizeMultiplier(form.billing_ratio);
    if (billingRatio === null)
      next.billing_ratio = t("groups.invalidBillingRatio");
    setErrors(next);
    if (Object.keys(next).length > 0 || billingRatio === null) return;

    const payload = {
      name,
      description,
      billing_ratio: billingRatio,
      user_selectable: form.user_selectable,
      ...(form.user_selectable
        ? {}
        : { authorized_user_ids: form.authorized_user_ids }),
    };

    setSaving(true);
    try {
      if (editTarget) {
        await updateGroupOptimistic(
          editTarget.id,
          payload,
          groups,
          handleServerError,
        );
        toast.success(t("groups.updateSuccess"));
      } else {
        await createGroupOptimistic(payload, groups, handleServerError);
        toast.success(t("groups.createSuccess"));
      }
      setDialogOpen(false);
    } catch {
      // handled by optimistic helper
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget || blockingPlans.length > 0) return;
    setDeleting(true);
    try {
      await deleteGroupOptimistic(deleteTarget.id, groups, (deleteError) =>
        toastApiError(deleteError, t, t("groups.deleteFailed")),
      );
      setDeleteTarget(null);
    } catch {
      // toast already shown
    } finally {
      setDeleting(false);
    }
  };

  const applyReorder = async (orderedGroups: Group[]) => {
    if (reordering) return;
    setReordering(true);
    try {
      await reorderGroupsOptimistic(
        orderedGroups.map((group) => group.id),
        groups,
        (reorderError) =>
          toastApiError(reorderError, t, t("groups.reorderFailed")),
      );
    } catch {
      // rolled back and toasted
    } finally {
      setDraggingGroupId(null);
      setReordering(false);
    }
  };

  const moveGroup = async (from: number, to: number) => {
    if (to < 0 || to >= groups.length || from === to || reordering) return;
    const next = [...groups];
    const [group] = next.splice(from, 1);
    next.splice(to, 0, group);
    await applyReorder(next);
  };

  const handleDrop = async (targetGroupId: string) => {
    if (!draggingGroupId || draggingGroupId === targetGroupId || reordering) {
      setDraggingGroupId(null);
      return;
    }
    const next = [...groups];
    const from = next.findIndex((group) => group.id === draggingGroupId);
    const to = next.findIndex((group) => group.id === targetGroupId);
    if (from < 0 || to < 0) return setDraggingGroupId(null);
    const [group] = next.splice(from, 1);
    next.splice(to, 0, group);
    await applyReorder(next);
  };

  if (isLoading) {
    return (
      <PageWrapper>
        <TablePageSkeleton rows={5} columns={5} headerActions={1} />
      </PageWrapper>
    );
  }

  return (
    <PageWrapper className="space-y-6">
      <PageHeader
        title={t("groups.title")}
        actions={
          <AnimatedButton>
            <Button onClick={() => openDialog(null)}>
              <Plus data-icon="inline-start" aria-hidden="true" />
              {t("groups.create")}
            </Button>
          </AnimatedButton>
        }
      />

      {error ? (
        <QueryError
          onRetry={mutate}
          retrying={isValidating}
          stale={data !== undefined}
        />
      ) : null}

      {data !== undefined ? (
        <DataTableShell
          toolbar={
            groups.length > 0 ? (
              <>
                <TableToolbarSearch
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder={t("groupPicker.searchPlaceholder")}
                  aria-label={t("groupPicker.searchPlaceholder")}
                  containerClassName="min-w-0 flex-1 md:w-72 md:flex-none"
                />
                <p className="text-sm tabular-nums text-muted-foreground">
                  {t("groups.count", { count: visibleGroups.length })}
                </p>
              </>
            ) : undefined
          }
          isEmpty={groups.length === 0}
          emptyState={
            <EmptyState
              icon={<Boxes className="size-10" aria-hidden="true" />}
              title={t("groups.emptyTitle")}
              description={t("groups.emptyDescription")}
            />
          }
        >
          {visibleGroups.length === 0 ? (
            <EmptyState
              variant="inline"
              icon={<SearchX className="size-8" aria-hidden="true" />}
              title={t("groupPicker.noMatches")}
            />
          ) : (
            <DataList columns="5rem minmax(0,1fr) 8.5rem 8.5rem 10rem" dense>
              <DataListHeader>
                <DataListHead>{t("groups.position")}</DataListHead>
                <DataListHead>{t("groups.nameAndDescription")}</DataListHead>
                <DataListHead align="end" className="pr-4">
                  {t("groups.billingRatio")}
                </DataListHead>
                <DataListHead>{t("groups.visibility")}</DataListHead>
                <DataListHead align="end">{t("common.actions")}</DataListHead>
              </DataListHeader>
              {scrollParent ? (
                <Virtuoso
                  customScrollParent={scrollParent}
                  data={visibleGroups}
                  context={{ label: t("groups.title") }}
                  computeItemKey={(_index, group) => group.id}
                  components={virtualDataListComponents}
                  itemContent={(_rowIndex, group) => (
                    <GroupListRow
                      group={group}
                      authorizedCount={
                        (
                          group.authorized_user_ids ??
                          authorizedIdsByGroup.get(group.id) ??
                          []
                        ).length
                      }
                      positionIndex={indexById.get(group.id) ?? 0}
                      totalGroups={groups.length}
                      canDrag={canDrag}
                      isFiltered={isFiltered}
                      reordering={reordering}
                      dragging={draggingGroupId === group.id}
                      onDragStart={setDraggingGroupId}
                      onDragEnd={() => setDraggingGroupId(null)}
                      onDrop={(id) => void handleDrop(id)}
                      onToggleUserSelectable={(target, checked) =>
                        void updateGroupOptimistic(
                          target.id,
                          { user_selectable: checked },
                          groups,
                          (toggleError) =>
                            toastApiError(
                              toggleError,
                              t,
                              t("groups.updateFailed"),
                            ),
                        ).catch(() => undefined)
                      }
                      onMove={(from, to) => void moveGroup(from, to)}
                      onEdit={openDialog}
                      onDelete={setDeleteTarget}
                    />
                  )}
                />
              ) : null}
            </DataList>
          )}
        </DataTableShell>
      ) : null}

      <GroupFormDialog
        open={dialogOpen}
        editTarget={editTarget}
        form={form}
        errors={errors}
        dirty={dirty}
        saving={saving}
        users={users}
        usersLoading={usersLoading}
        onOpenChange={setDialogOpen}
        onUpdateField={updateField}
        onSubmit={() => void handleSubmit()}
      />

      <AlertDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open && !deleting) setDeleteTarget(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("groups.deleteTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("groups.deleteDescription", { name: deleteTarget?.name })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {blockingPlans.length > 0 ? (
            <div
              role="alert"
              className="space-y-2 rounded-md border border-error-border bg-error-soft p-3 text-sm"
            >
              <p className="text-error-foreground">
                {t("groups.deleteBlockedByPlans")}
              </p>
              <ul className="list-disc pl-5">
                {blockingPlans.map((plan) => (
                  <li key={plan.id}>{plan.name}</li>
                ))}
              </ul>
              <Link
                to="/dashboard/plans"
                className="text-primary underline-offset-4 hover:underline"
              >
                {t("groups.goToPlans")}
              </Link>
            </div>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleting}>
              {t("common.cancel")}
            </AlertDialogCancel>
            <AlertDialogAction
              className={buttonVariants({ variant: "destructive" })}
              disabled={deleting || blockingPlans.length > 0}
              onClick={(event) => {
                event.preventDefault();
                void handleDelete();
              }}
            >
              {t("common.delete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </PageWrapper>
  );
}
