import { useTranslation } from "react-i18next";
import { FieldError } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { MAX_EXTRA_HEADERS } from "./payload";

export function ChannelExtraHeaders({
  value,
  headers,
  count,
  error,
  onChange,
}: {
  value: string;
  headers: Record<string, string> | null | undefined;
  count: number;
  error?: string;
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  const id = "channel-extra_headers";
  const passthrough = headers?.["*"] !== undefined;
  const toggle = (enabled: boolean) => {
    const next = { ...headers };
    if (enabled) next["*"] = "true";
    else delete next["*"];
    onChange(Object.keys(next).length ? JSON.stringify(next, null, 2) : "");
  };

  return (
    <div className="flex min-w-0 flex-col gap-2 sm:col-span-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Label htmlFor={id}>{t("providers.editor.extraHeaders")}</Label>
        <Label
          htmlFor={`${id}-all`}
          className="flex items-center gap-2 text-xs"
        >
          {t("providers.editor.passThroughHeaders")}
          <Switch
            id={`${id}-all`}
            checked={passthrough}
            disabled={
              headers === undefined ||
              (!passthrough && count >= MAX_EXTRA_HEADERS)
            }
            onCheckedChange={toggle}
          />
        </Label>
      </div>
      <Textarea
        id={id}
        aria-invalid={Boolean(error) || undefined}
        aria-describedby={error ? `${id}-error` : `${id}-hint`}
        value={value}
        rows={8}
        spellCheck={false}
        placeholder={t("providers.editor.extraHeadersPlaceholder")}
        className="font-mono text-xs"
        onChange={(event) => onChange(event.target.value)}
      />
      <p
        id={`${id}-hint`}
        className="text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]"
      >
        {t("providers.editor.extraHeadersHint")}
      </p>
      {error && <FieldError id={`${id}-error`}>{error}</FieldError>}
    </div>
  );
}
