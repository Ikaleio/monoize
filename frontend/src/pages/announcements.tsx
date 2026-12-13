import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Bell, ChevronDown, Pencil, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import useSWR from "swr";
import { AnnouncementBody } from "@/components/announcement-body";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { useAuth } from "@/hooks/use-auth";
import { refreshAnnouncements, useAnnouncementTime, withServerTime } from "@/hooks/use-announcements";
import { api, type Announcement, type AnnouncementRow, type CreateAnnouncement } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { formatDateTime } from "@/lib/format-time";
import { AnnouncementEditor } from "./announcement-editor";

function status(item: Announcement, now: number) {
  if (now < item.publish_at_ms) return "scheduled";
  return item.expires_at_ms !== null && item.expires_at_ms <= now ? "expired" : "active";
}

function AnnouncementCard({
  row,
  now,
  onEdit,
  onDelete,
}: {
  row: AnnouncementRow;
  now: number;
  onEdit?: (row: AnnouncementRow) => void;
  onDelete?: (item: Announcement) => void;
}) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const item = row.announcement;
  const state = status(item, now);
  return (
    <article className="rounded-lg border bg-card text-card-foreground shadow-sm">
      <div className="flex items-center gap-1 pr-2">
        <button
          type="button"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
          className="group flex min-w-0 flex-1 items-center gap-3 rounded-lg p-4 text-left hover:bg-muted/40 focus-visible:ring-2 focus-visible:ring-ring"
        >
          <div className="min-w-0 flex-1 space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              {onDelete && (
                <Badge variant={state === "active" ? "default" : "outline"}>
                  {t("announcements." + state)}
                </Badge>
              )}
              <span className="font-semibold [overflow-wrap:anywhere]">{item.title}</span>
            </div>
            <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums text-muted-foreground">
              <span>{t("announcements.published", { time: formatDateTime(item.publish_at_ms) })}</span>
              {onDelete && (
                <>
                  <span>
                    {item.expires_at_ms === null
                      ? t("announcements.permanent")
                      : t("announcements.ends", { time: formatDateTime(item.expires_at_ms) })}
                  </span>
                  <span>
                    {row.site_wide
                      ? t("announcements.everyone")
                      : t("announcements.counts", { groups: row.group_count, users: row.user_count })}
                  </span>
                </>
              )}
            </div>
          </div>
          <ChevronDown
            aria-hidden="true"
            className="size-4 shrink-0 text-muted-foreground transition-transform group-aria-expanded:rotate-180"
          />
        </button>
        {onEdit && (
          <Button
            variant="ghost"
            size="icon"
            disabled={!item.id}
            aria-label={t("common.editItem", { name: item.title })}
            onClick={() => onEdit(row)}
          >
            <Pencil aria-hidden="true" />
          </Button>
        )}
        {onDelete && (
          <Button
            variant="ghost"
            size="icon"
            disabled={!item.id}
            aria-label={t("common.deleteItem", { name: item.title })}
            onClick={() => onDelete(item)}
          >
            <Trash2 aria-hidden="true" />
          </Button>
        )}
      </div>
      {expanded && (
        <div
          role="region"
          aria-label={item.title}
          tabIndex={0}
          className="max-h-[min(50dvh,28rem)] overflow-y-auto border-t p-4 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        >
          <AnnouncementBody content={item.content} />
        </div>
      )}
    </article>
  );
}

export default function AnnouncementsPage({ admin = false }: { admin?: boolean }) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const [editor, setEditor] = useState<AnnouncementRow | "new" | null>(null);
  const [toDelete, setToDelete] = useState<Announcement | null>(null);
  const { data, error, mutate, isValidating } = useSWR(
    user ? ["announcements", admin ? "manage" : "history", user.id, user.group_id] : null,
    () => withServerTime(api.listAnnouncements(admin)),
    { refreshInterval: 60_000 },
  );
  const items = data?.items ?? [];
  const now = useAnnouncementTime(
    data,
    items.flatMap(({ announcement }) => [announcement.publish_at_ms, announcement.expires_at_ms]),
  );
  const rows = admin ? items : items.filter(({ announcement }) => status(announcement, now) === "active");

  async function save(input: CreateAnnouncement) {
    if (!data || !editor) return;
    const current = editor === "new" ? null : editor.announcement;
    const { site_wide, group_ids, user_ids, ...fields } = input;
    const upsert = ({ id, revision }: Pick<Announcement, "id" | "revision">) => {
      const next: AnnouncementRow = {
        announcement: { ...fields, id, revision },
        site_wide,
        group_ids,
        user_ids,
        group_count: group_ids.length,
        user_count: user_ids.length,
      };
      return {
        ...data,
        items: current ? items.map((row) => (row.announcement.id === id ? next : row)) : [next, ...items],
      };
    };
    try {
      await mutate(
        async () => {
          const result = current
            ? await api.updateAnnouncement(current, input)
            : await api.createAnnouncement(input);
          return upsert(result);
        },
        {
          optimisticData: upsert({ id: current?.id ?? "", revision: (current?.revision ?? 0) + 1 }),
          rollbackOnError: true,
          revalidate: false,
        },
      );
      setEditor(null);
      toast.success(t("announcements.saved"));
      void refreshAnnouncements();
    } catch (error) {
      toastApiError(error, t);
      void mutate();
    }
  }

  async function remove() {
    if (!data || !toDelete) return;
    const updated = { ...data, items: items.filter(({ announcement }) => announcement.id !== toDelete.id) };
    try {
      await mutate(
        async () => {
          await api.deleteAnnouncement(toDelete.id);
          return updated;
        },
        { optimisticData: updated, rollbackOnError: true, revalidate: false },
      );
      void refreshAnnouncements();
    } catch (error) {
      toastApiError(error, t);
    }
  }

  return (
    <PageWrapper className="space-y-6">
      <PageHeader
        title={t(admin ? "nav.manageAnnouncements" : "nav.announcements")}
        actions={
          admin && (
            <Button disabled={!data} onClick={() => setEditor("new")}>
              <Plus aria-hidden="true" />
              {t("announcements.create")}
            </Button>
          )
        }
      />
      {error && <QueryError onRetry={mutate} stale={Boolean(data)} retrying={isValidating} />}
      {!data && !error && (
        <div className="space-y-3">
          <Skeleton className="h-24" />
          <Skeleton className="h-24" />
        </div>
      )}
      {data && !rows.length && (
        <EmptyState icon={<Bell className="size-8" aria-hidden="true" />} title={t("announcements.empty")} />
      )}
      <div className="space-y-3">
        {rows.map((row) => (
          <AnnouncementCard
            key={[row.announcement.id, row.announcement.revision].join(":")}
            row={row}
            now={now}
            onEdit={admin ? setEditor : undefined}
            onDelete={admin ? setToDelete : undefined}
          />
        ))}
      </div>
      {admin && editor && (
        <AnnouncementEditor
          initial={editor === "new" ? undefined : editor}
          onClose={() => setEditor(null)}
          onSave={save}
        />
      )}
      {admin && (
        <ConfirmDeleteDialog
          open={Boolean(toDelete)}
          onOpenChange={(open) => {
            if (!open) setToDelete(null);
          }}
          title={t("announcements.delete")}
          description={t("announcements.deleteHint", { title: toDelete?.title })}
          onConfirm={remove}
        />
      )}
    </PageWrapper>
  );
}
