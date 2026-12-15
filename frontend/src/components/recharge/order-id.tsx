import { useTranslation } from "react-i18next";
import { CopyButton } from "@/components/ui/copy-button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

export function OrderId({ id, errorCode, full }: { id: string; errorCode?: string | null; full?: boolean }) {
  const { t } = useTranslation();
  return (
    <span className="inline-flex min-w-0 items-center gap-1">
      {full ? (
        <span className="break-all font-mono">{id}</span>
      ) : (
        <Popover>
          <PopoverTrigger asChild>
            <button
              type="button"
              className="min-h-11 rounded-sm font-mono text-muted-foreground underline decoration-dotted underline-offset-4 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring sm:min-h-0"
            >
              {id.slice(0, 8)}
            </button>
          </PopoverTrigger>
          <PopoverContent className="w-fit max-w-[min(26rem,90vw)] break-all p-3 font-mono text-sm">
            {id}
            {errorCode && <p className="text-error-foreground">{errorCode}</p>}
          </PopoverContent>
        </Popover>
      )}
      <CopyButton value={id} label={t("wallet.copyOrderId")} />
    </span>
  );
}
