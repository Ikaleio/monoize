import { useState } from "react";
import { FileText, Loader2, Pencil, Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toastShellError } from "@/components/service/shell-error";
import { useProfileSwitch } from "@/components/service/use-profile-switch";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataTableShell } from "@/components/ui/data-table-shell";
import {
  HeaderCell,
  NameCell,
  NoAction,
  TableHeader,
  TableRow,
} from "@/components/ui/grid-table";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { RowAction } from "@/components/ui/row-action";
import { StatusBadge } from "@/components/ui/status";
import { useKeptDialog } from "@/hooks/use-kept-dialog";
import { toastApiError } from "@/lib/api-error";
import {
  deleteProfile,
  saveProfile,
  useProfiles,
  useService,
  type Profile,
} from "@/lib/service";
import { openConfigFile } from "@/lib/shell";
import { useProviders } from "@/lib/swr";
import { ProfileDialog } from "./profiles/profile-dialog";

const COLUMNS = "minmax(0,1fr) 5rem 10.5rem";

/** The actions of a profile. The order of the Providers page has none, and neither has one only the file can hold. */
function ProfileActions({
  profile,
  onEdit,
  onDelete,
}: {
  profile: Profile | null;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  if (!profile) {
    return (
      <>
        <NoAction />
        <NoAction />
      </>
    );
  }
  const { name } = profile;
  if (!profile.editable) {
    return (
      <>
        <RowAction
          label={t("profiles.fileOnly", { name })}
          onClick={() =>
            openConfigFile().catch((error) => toastShellError(error, t))
          }
        >
          <FileText />
        </RowAction>
        <NoAction />
      </>
    );
  }
  return (
    <>
      <RowAction label={t("common.editItem", { name })} onClick={onEdit}>
        <Pencil />
      </RowAction>
      <RowAction
        destructive
        label={t("common.deleteItem", { name })}
        onClick={onDelete}
      >
        <Trash2 />
      </RowAction>
    </>
  );
}

/** One order of providers. Without a profile it is that of the Providers page. */
function ProfileRow({
  profile,
  order,
  active,
  disabled,
  pending,
  onUse,
  onEdit,
  onDelete,
}: {
  profile: Profile | null;
  /** The providers in words. */
  order: string;
  active: boolean;
  /** Another switch is on its way. */
  disabled: boolean;
  pending: boolean;
  onUse: () => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  const label = profile?.name ?? t("profiles.all");
  return (
    <TableRow columns={COLUMNS}>
      <NameCell name={label} detail={order} typed={profile !== null} />
      <div role="cell" className="flex">
        {active && (
          <StatusBadge variant="success">{t("profiles.active")}</StatusBadge>
        )}
      </div>
      <div role="cell" className="flex items-center justify-end gap-0.5">
        {!active && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="mr-1.5"
            disabled={disabled}
            aria-label={t("profiles.useItem", { name: label })}
            onClick={onUse}
          >
            {pending && <Loader2 className="animate-spin" aria-hidden />}
            {t("profiles.use")}
          </Button>
        )}
        <ProfileActions profile={profile} onEdit={onEdit} onDelete={onDelete} />
      </div>
    </TableRow>
  );
}

export function ProfilesPage() {
  const { t } = useTranslation();
  const profiles = useProfiles();
  const providers = useProviders();
  const service = useService();
  const { switching, switchTo } = useProfileSwitch();
  const [deleting, setDeleting] = useState<string | null>(null);
  const editor = useKeptDialog<Profile | null>(null);

  const queries = [profiles, providers, service];
  const failed = queries.some((query) => query.error);
  const retry = () => Promise.all(queries.map((query) => query.mutate()));
  if (!profiles.data || !providers.data || !service.data) {
    return failed ? (
      <PageWrapper className="space-y-6">
        <PageHeader title={t("nav.profiles")} />
        <QueryError onRetry={retry} />
      </PageWrapper>
    ) : (
      <TablePageSkeleton
        rows={4}
        columns={3}
        showToolbar={false}
        headerActions={1}
      />
    );
  }

  const { active_profile: active, revision } = service.data;
  const names = new Map(
    providers.data.map((provider) => [provider.id, provider.name]),
  );
  const rows = [
    { name: null, order: t("profiles.allHint"), profile: null },
    ...profiles.data.map((profile) => ({
      name: profile.name,
      order: profile.providers.map((id) => names.get(id) ?? id).join(" → "),
      profile,
    })),
  ];
  return (
    <PageWrapper className="flex min-w-0 flex-col gap-4 md:gap-6">
      <PageHeader
        title={t("nav.profiles")}
        description={t("profiles.hint")}
        actions={
          <Button
            disabled={providers.data.length === 0}
            onClick={() => editor.show(null)}
          >
            <Plus data-icon="inline-start" aria-hidden="true" />
            {t("profiles.add")}
          </Button>
        }
      />
      {failed && <QueryError stale onRetry={retry} />}
      <DataTableShell role="table" aria-label={t("nav.profiles")}>
        <TableHeader columns={COLUMNS}>
          <HeaderCell>{t("profiles.name")}</HeaderCell>
          <HeaderCell>{t("common.status")}</HeaderCell>
          <HeaderCell align="end">{t("common.actions")}</HeaderCell>
        </TableHeader>
        {rows.map(({ name, order, profile }) => (
          <ProfileRow
            key={name ?? ""}
            profile={profile}
            order={order}
            active={name === active}
            disabled={switching !== undefined}
            pending={switching === name}
            onUse={() => void switchTo(name)}
            onEdit={() => editor.show(profile)}
            onDelete={() => setDeleting(name)}
          />
        ))}
      </DataTableShell>
      <ProfileDialog
        key={editor.key}
        open={editor.open}
        profile={editor.item}
        providers={providers.data}
        onSave={(name, order) =>
          saveProfile(
            editor.item?.name ?? null,
            { name, providers: order },
            revision,
          )
        }
        onClose={editor.close}
      />
      <ConfirmDeleteDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title={t("profiles.deleteTitle")}
        description={t("profiles.deleteHint", { name: deleting })}
        onConfirm={async () => {
          if (deleting === null) return;
          await deleteProfile(deleting, revision).catch((error) =>
            toastApiError(error, t),
          );
        }}
      />
    </PageWrapper>
  );
}
