import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import { AnnouncementBody } from "@/components/announcement-body";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogCancel,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { QueryError } from "@/components/ui/query-error";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import type { AnnouncementRow, CreateAnnouncement } from "@/lib/api";
import { formatDateTime } from "@/lib/format-time";
import { useDashboardGroups, useUsers } from "@/lib/swr";

function Recipients({
  groupIds,
  userIds,
  onGroups,
  onUsers,
}: {
  groupIds: string[];
  userIds: string[];
  onGroups: (ids: string[]) => void;
  onUsers: (ids: string[]) => void;
}) {
  const { t } = useTranslation();
  const groups = useDashboardGroups();
  const users = useUsers();
  const [search, setSearch] = useState("");
  const query = search.trim().toLowerCase();
  const names = new Map(users.data?.map((user) => [user.id, user.username]));
  const matches = users.data?.filter(
    (user) => user.username.toLowerCase().includes(query) || user.id.toLowerCase().includes(query),
  );
  const remove = (id: string) => onUsers(userIds.filter((value) => value !== id));
  return (
    <div className="space-y-3 rounded-md border p-3">
      <p className="text-xs text-muted-foreground">{t("announcements.recipientHint")}</p>
      <fieldset className="min-w-0 space-y-2">
        <legend className="text-sm font-medium">{t("nav.groups")}</legend>
        {groups.error ? (
          <QueryError onRetry={groups.mutate} />
        ) : (
          <GroupMultiSelect
            groups={groups.data ?? []}
            loading={!groups.data}
            value={groupIds}
            onChange={onGroups}
          />
        )}
      </fieldset>
      <div className="space-y-2">
        <Label htmlFor="recipient-search">{t("announcements.users")}</Label>
        {userIds.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {userIds.map((id) => (
              <Button key={id} type="button" variant="secondary" size="sm" onClick={() => remove(id)}>
                {names.get(id) ?? id} <X aria-hidden="true" />
              </Button>
            ))}
          </div>
        )}
        <Input
          id="recipient-search"
          type="search"
          placeholder={t("announcements.search")}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        {users.error ? (
          <QueryError onRetry={users.mutate} />
        ) : !matches ? (
          <Skeleton className="h-28" />
        ) : (
          <div className="max-h-40 overflow-y-auto scrollbar-gutter-stable rounded-md border p-1">
            {matches.length === 0 && (
              <p className="p-2 text-sm text-muted-foreground">{t("common.noMatchesTitle")}</p>
            )}
            {matches.map((user) => (
              <label
                key={user.id}
                className="flex cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-sm hover:bg-accent"
              >
                <Checkbox
                  checked={userIds.includes(user.id)}
                  onCheckedChange={(checked) => (checked ? onUsers([...userIds, user.id]) : remove(user.id))}
                />
                <span className="truncate">{user.username}</span>
                <span className="ml-auto truncate text-xs text-muted-foreground">
                  {(user.group_ids ?? [])
                    .map((id) => groups.data?.find((group) => group.id === id)?.name)
                    .filter(Boolean)
                    .join(", ")}
                </span>
              </label>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function localMinute(ms: number | null | undefined) {
  return ms == null ? "" : formatDateTime(ms).slice(0, 16).replace(" ", "T");
}

function publicationTime(value: string, original: number | null | undefined) {
  if (!value) return null;
  // Keep the seconds and original time zone offset when the field was not edited.
  if (original != null && value === localMinute(original)) return original;
  return new Date(value).getTime();
}

function sameIds(ids: string[], original: string[] = []) {
  const selected = new Set(ids);
  return selected.size === original.length && original.every((id) => selected.has(id));
}

export function AnnouncementEditor({
  initial,
  now,
  onClose,
  onSave,
}: {
  initial?: AnnouncementRow;
  now: number;
  onClose: () => void;
  onSave: (input: CreateAnnouncement) => Promise<void>;
}) {
  const { t } = useTranslation();
  const item = initial?.announcement;
  const [title, setTitle] = useState(item?.title ?? "");
  const [content, setContent] = useState(item?.content ?? "");
  const [publish, setPublish] = useState(() => localMinute(item?.publish_at_ms));
  const [expires, setExpires] = useState(() => localMinute(item?.expires_at_ms));
  const [scope, setScope] = useState<"everyone" | "targeted">(
    initial?.site_wide === false ? "targeted" : "everyone",
  );
  const [groupIds, setGroupIds] = useState(initial?.group_ids ?? []);
  const [userIds, setUserIds] = useState(initial?.user_ids ?? []);
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const siteWide = scope === "everyone";
  const publishMs = publicationTime(publish, item?.publish_at_ms);
  const expiresMs = publicationTime(expires, item?.expires_at_ms);
  const dirty =
    title.trim() !== (item?.title ?? "") ||
    content.trim() !== (item?.content ?? "") ||
    publishMs !== (item?.publish_at_ms ?? null) ||
    expiresMs !== (item?.expires_at_ms ?? null) ||
    siteWide !== (initial?.site_wide ?? true) ||
    (!siteWide && (!sameIds(groupIds, initial?.group_ids) || !sameIds(userIds, initial?.user_ids)));
  const invalidEnd = expiresMs !== null && !(expiresMs > (publishMs ?? now));
  const valid =
    dirty &&
    title.trim() &&
    content.trim() &&
    (publishMs === null ? !item : Number.isFinite(publishMs)) &&
    !invalidEnd &&
    (siteWide || groupIds.length || userIds.length);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!valid || busy) return;
    setBusy(true);
    try {
      await onSave({
        title: title.trim(),
        content: content.trim(),
        publish_at_ms: publishMs,
        expires_at_ms: expiresMs,
        site_wide: siteWide,
        group_ids: siteWide ? [] : groupIds,
        user_ids: siteWide ? [] : userIds,
      });
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent className="max-h-[92dvh] max-w-2xl" dirty={!busy && dirty}>
        <DialogHeader>
          <DialogTitle>{t(item ? "announcements.edit" : "announcements.create")}</DialogTitle>
          <DialogDescription>
            {t("announcements.scheduleHint", { zone: Intl.DateTimeFormat().resolvedOptions().timeZone })}
            {item && (
              <span className="mt-1 block font-medium text-foreground">{t("announcements.editHint")}</span>
            )}
          </DialogDescription>
        </DialogHeader>
        <form
          onSubmit={submit}
          onKeyDown={(event) => {
            if (event.key === "Enter" && event.target instanceof HTMLInputElement && !event.nativeEvent.isComposing) {
              event.preventDefault();
            }
          }}
          className="flex min-h-0 flex-col gap-4"
        >
          <div className="space-y-4 overflow-y-auto scrollbar-gutter-stable px-1 pb-1">
            <div className="space-y-2">
              <Label htmlFor="announcement-title">{t("announcements.title")}</Label>
              <Input
                id="announcement-title"
                required
                maxLength={160}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
              />
            </div>
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <Label htmlFor="announcement-content">{t("announcements.content")}</Label>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={!content && !preview}
                  onClick={() => setPreview(!preview)}
                >
                  {t(preview ? "common.edit" : "announcements.preview")}
                </Button>
              </div>
              {preview ? (
                <div className="max-h-64 min-h-36 overflow-y-auto scrollbar-gutter-stable rounded-md border p-3">
                  <AnnouncementBody content={content.trim()} />
                </div>
              ) : (
                <Textarea
                  id="announcement-content"
                  required
                  maxLength={50000}
                  className="min-h-36 font-mono"
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                />
              )}
            </div>
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="min-w-0 space-y-2">
                <Label htmlFor="publish-at">
                  {t(item ? "announcements.publishAt" : "announcements.publishAtOptional")}
                </Label>
                <Input
                  type="datetime-local"
                  id="publish-at"
                  required={!!item}
                  value={publish}
                  onChange={(e) => setPublish(e.target.value)}
                />
              </div>
              <div className="min-w-0 space-y-2">
                <Label htmlFor="expires-at">{t("announcements.expiresAt")}</Label>
                <Input
                  type="datetime-local"
                  id="expires-at"
                  value={expires}
                  aria-invalid={invalidEnd}
                  onChange={(e) => setExpires(e.target.value)}
                />
              </div>
            </div>
            {invalidEnd && (
              <p role="alert" className="text-sm">
                {t("announcements.invalidEnd")}
              </p>
            )}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-sm font-medium">{t("announcements.audience")}</span>
              <SegmentedControl
                value={scope}
                options={["everyone", "targeted"] as const}
                onChange={setScope}
                ariaLabel={t("announcements.audience")}
                label={(option) => t("announcements." + option)}
              />
            </div>
            {!siteWide && (
              <Recipients groupIds={groupIds} userIds={userIds} onGroups={setGroupIds} onUsers={setUserIds} />
            )}
          </div>
          <DialogFooter>
            <DialogCancel disabled={busy} />
            <Button type="submit" disabled={!valid || busy}>
              {t(busy ? "common.saving" : item ? "common.saveChanges" : publishMs !== null && publishMs > now ? "announcements.schedule" : "announcements.publish")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
