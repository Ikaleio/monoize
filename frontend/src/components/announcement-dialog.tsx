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

function atBottom(element: HTMLElement) {
  return element.clientHeight > 0 && element.scrollHeight - element.scrollTop - element.clientHeight <= 1;
}

export default function AnnouncementDialog({
  item,
  onConfirm,
}: {
  item: Announcement;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const viewport = useRef<HTMLDivElement>(null);
  const [body, setBody] = useState<HTMLDivElement | null>(null);
  const [canConfirm, setCanConfirm] = useState(false);

  useEffect(() => {
    const box = viewport.current;
    if (!box || !body) return;
    // Images, fonts and viewport changes can change the scroll range after first paint.
    const observer = new ResizeObserver(() => setCanConfirm(atBottom(box)));
    observer.observe(box);
    observer.observe(body);
    return () => observer.disconnect();
  }, [body]);

  return (
    <AlertDialog open>
      <AlertDialogContent
        className="max-h-[92dvh] max-w-2xl p-4 sm:p-6"
        onEscapeKeyDown={(event) => event.preventDefault()}
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          viewport.current?.focus();
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle className="[overflow-wrap:anywhere]">{item.title}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("announcements.published", { time: formatDateTime(item.publish_at_ms) })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <div
          ref={viewport}
          tabIndex={0}
          role="region"
          aria-label={item.title}
          onScroll={(event) => setCanConfirm(atBottom(event.currentTarget))}
          className="min-h-16 max-h-[56dvh] overflow-y-auto overscroll-contain rounded-md border p-4 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <div ref={setBody}>
            <AnnouncementBody content={item.content} />
          </div>
        </div>
        <div className="flex shrink-0 items-center justify-end gap-4">
          <span role="status" className="mr-auto text-xs text-muted-foreground">
            {!canConfirm && t("announcements.scroll")}
          </span>
          <Button
            disabled={!canConfirm}
            onClick={() => {
              if (viewport.current && atBottom(viewport.current)) onConfirm();
            }}
          >
            {t("announcements.confirm")}
          </Button>
        </div>
      </AlertDialogContent>
    </AlertDialog>
  );
}
