import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Copy, Download, History } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { QueryError } from "@/components/ui/query-error";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import {
  inviteLink,
  useCodeUses,
  type CodeKind,
  type GrantCode,
} from "@/lib/api-codes";
import { formatDateTime } from "@/lib/format-time";
import { cn } from "@/lib/utils";

export function CodeUsesDialog({
  kind,
  item,
  onClose,
}: {
  kind: CodeKind;
  item: GrantCode;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { data, isLoading, error, isValidating, mutate } = useCodeUses(
    kind,
    item.id,
  );
  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t("codes.uses")}</DialogTitle>
          <DialogDescription className="break-all font-mono">
            {item.code}
          </DialogDescription>
        </DialogHeader>
        {error && (
          <QueryError onRetry={mutate} retrying={isValidating} stale={!!data} />
        )}
        {isLoading && <Skeleton className="h-24 w-full" />}
        {data?.length === 0 ? (
          <EmptyState
            variant="inline"
            icon={<History aria-hidden />}
            title={t("codes.noUses")}
          />
        ) : (
          data && (
            <ul className="min-h-0 divide-y overflow-y-auto scrollbar-gutter-stable rounded-md border px-3 text-sm">
              {data.map(({ user_id, username, created_at }) => (
                <li
                  key={user_id}
                  className="flex flex-wrap items-center justify-between gap-2 py-3"
                >
                  <span className="break-all font-medium">{username}</span>
                  <time
                    className="tabular-nums text-muted-foreground"
                    dateTime={created_at}
                  >
                    {formatDateTime(created_at)}
                  </time>
                </li>
              ))}
            </ul>
          )
        )}
        <DialogFooter className="p-1.5">
          <Button type="button" variant="outline" onClick={onClose}>
            {t("common.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function CreatedCodes({
  kind,
  codes,
  onClose,
}: {
  kind: CodeKind;
  codes: string[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { copy, copied } = useCopyToClipboard();
  const [format, setFormat] = useState<"links" | "codes">("links");
  const [copiedFormat, setCopiedFormat] = useState<string>();
  const showLinks = kind === "invite" && format === "links";
  const lines = showLinks ? codes.map(inviteLink) : codes;
  const text = lines.join("\n");
  const download = () => {
    const link = document.createElement("a");
    link.href = URL.createObjectURL(
      new Blob([text, "\n"], { type: "text/plain;charset=utf-8" }),
    );
    link.download = showLinks ? "invite-links.txt" : `${kind}-codes.txt`;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  };
  const copyLabel = showLinks
    ? t(codes.length === 1 ? "codes.copyOneLink" : "codes.copyAllLinks")
    : t("codes.copyAll");
  const isCopied = copied && copiedFormat === format;

  return (
    <>
      <DialogHeader>
        <DialogTitle>{t("codes.created", { count: codes.length })}</DialogTitle>
        <DialogDescription>
          {t(
            kind === "redemption"
              ? "codes.shareRedemption"
              : showLinks
                ? "codes.shareInviteLinks"
                : "codes.shareInvite",
          )}
        </DialogDescription>
      </DialogHeader>
      {kind === "invite" && (
        <SegmentedControl
          ariaLabel={t("codes.outputFormat")}
          options={["links", "codes"] as const}
          label={(option) => t(`codes.outputFormats.${option}`)}
          value={format}
          onChange={setFormat}
          className="self-start"
        />
      )}
      <Textarea
        readOnly
        wrap={showLinks ? "off" : "soft"}
        aria-label={t(
          showLinks ? "codes.outputFormats.links" : `codes.${kind}`,
        )}
        rows={Math.min(lines.length + 1, 10)}
        className={cn(
          "min-h-14 w-full min-w-0 resize-none font-mono scrollbar-gutter-stable",
          showLinks && "overflow-x-auto whitespace-pre",
        )}
        value={text}
        onFocus={(event) => event.currentTarget.select()}
      />
      <DialogFooter className="p-1.5 sm:flex-wrap">
        <Button type="button" variant="outline" onClick={onClose}>
          {t("common.close")}
        </Button>
        <Button type="button" variant="outline" onClick={download}>
          <Download aria-hidden />
          {t("codes.download")}
        </Button>
        <Button
          type="button"
          autoFocus
          onClick={() => {
            setCopiedFormat(format);
            void copy(text);
          }}
        >
          {isCopied ? <Check aria-hidden /> : <Copy aria-hidden />}
          {isCopied ? t("common.copied") : copyLabel}
        </Button>
      </DialogFooter>
    </>
  );
}
