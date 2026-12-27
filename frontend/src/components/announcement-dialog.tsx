import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { AnnouncementBody } from "@/components/announcement-body";
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import type { Announcement } from "@/lib/api";
import { formatDateTime } from "@/lib/format-time";

// Height of the pinned button bar: text behind it has not been read yet.
const FOOTER_PX = 72;

export default function AnnouncementDialog({
  item,
  onConfirm,
}: {
  item: Announcement;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDivElement>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const [end, setEnd] = useState<HTMLDivElement | null>(null);
  const [canConfirm, setCanConfirm] = useState(false);

  useEffect(() => {
    if (!end || canConfirm) return;
    // The parent remounts this dialog for each recipient and revision.
    // Phones scroll the whole dialog, wider screens the text box; the observer covers both.
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) setCanConfirm(true);
      },
      { root: dialog.current, rootMargin: `0px 0px -${FOOTER_PX}px` },
    );
    observer.observe(end);
    return () => observer.disconnect();
  }, [end, canConfirm]);

  return (
    <AlertDialog open>
      <AlertDialogContent
        ref={dialog}
        className="max-h-[92dvh] max-w-2xl p-4 sm:p-6"
        onEscapeKeyDown={(event) => event.preventDefault()}
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          viewport.current?.focus({ preventScroll: true });
        }}
      >
        <AlertDialogHeader className="max-md:text-left">
          <AlertDialogTitle className="[overflow-wrap:anywhere] max-md:text-base">{item.title}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("announcements.published", { time: formatDateTime(item.publish_at_ms) })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <div
          ref={viewport}
          tabIndex={0}
          role="region"
          aria-label={item.title}
          className="rounded-md focus-visible:outline-none md:max-h-[56dvh] md:min-h-16 md:overflow-y-auto md:overscroll-contain md:border md:p-4 md:focus-visible:ring-1 md:focus-visible:ring-ring"
        >
          <AnnouncementBody content={item.content} />
          <div ref={setEnd} />
        </div>
        <div className="sticky -bottom-4 -mx-4 -mb-4 flex shrink-0 items-center justify-end gap-4 bg-background px-4 pb-4 max-md:border-t max-md:pt-3 sm:-bottom-6 sm:-mx-6 sm:-mb-6 sm:px-6 sm:pb-6">
          <span role="status" className="mr-auto text-xs text-muted-foreground">
            {!canConfirm && t("announcements.scroll")}
          </span>
          <Button className="max-md:h-11" disabled={!canConfirm} onClick={onConfirm}>
            {t("announcements.confirm")}
          </Button>
        </div>
      </AlertDialogContent>
    </AlertDialog>
  );
}
