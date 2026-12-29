import { lazy, Suspense, useEffect } from "react";
import { useTranslation } from "react-i18next";
import useSWR from "swr";
import * as features from "@/features";
import { useAuth } from "@/hooks/use-auth";
import { refreshAnnouncements, useAnnouncementTime, withServerTime } from "@/hooks/use-announcements";
import { api, DashboardApiError } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { userGroupScopeKey } from "@/lib/group-access";
import { Skeleton } from "@/components/ui/skeleton";

const AnnouncementDialog = lazy(() =>
  features.announcements ? import("@/components/announcement-dialog") : Promise.reject(),
);

export function AnnouncementPrompt() {
  const { user } = useAuth();
  const { t } = useTranslation();
  const { data, mutate } = useSWR(
    user ? ["announcements", "pending", user.id, userGroupScopeKey(user)] : null,
    () => withServerTime(api.pendingAnnouncement()),
    { refreshInterval: 60_000 },
  );
  const item = data?.item;
  const now = useAnnouncementTime(
    data,
    [data?.next_publish_at_ms, item?.expires_at_ms],
    refreshAnnouncements,
  );

  useEffect(() => {
    if (!user?.id || typeof EventSource === "undefined") return;
    let events: EventSource | null = null;
    const open = () => {
      if (events) return;
      events = api.announcementEvents();
      // Re-sync on connection as changes may have occurred while disconnected.
      events.onopen = events.onmessage = () => void refreshAnnouncements();
    };
    const close = () => {
      events?.close();
      events = null;
    };
    open();
    // Browsers keep a page for the back button after the user left it. With HTTP/1.1, the streams of
    // six such pages would take every connection to this host.
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", open);
    return () => {
      window.removeEventListener("pagehide", close);
      window.removeEventListener("pageshow", open);
      close();
    };
  }, [user?.id]);

  if (!user || !item || (item.expires_at_ms !== null && item.expires_at_ms <= now)) return null;

  async function confirm() {
    if (!item || !data) return;
    const cleared = { ...data, item: null };
    try {
      await mutate(
        async () => {
          await api.acknowledgeAnnouncement(item);
          return cleared;
        },
        { optimisticData: cleared, rollbackOnError: true, revalidate: true },
      );
    } catch (error) {
      if (!(error instanceof DashboardApiError && error.code === "announcement_unavailable")) {
        toastApiError(error, t);
      }
      void mutate();
    }
  }

  return (
    <Suspense
      fallback={
        <Skeleton className="fixed left-1/2 top-1/2 z-50 h-48 w-80 -translate-x-1/2 -translate-y-1/2" />
      }
    >
      <AnnouncementDialog key={[user.id, item.id, item.revision].join(":")} item={item} onConfirm={confirm} />
    </Suspense>
  );
}
