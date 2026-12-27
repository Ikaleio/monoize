import { useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import { OptionalSelectField } from "@/components/capabilities/capability-controls";
import { Button } from "@/components/ui/button";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type { IpVersion } from "@/lib/api";
import type { ChannelRow } from "./shared";

const IP_VERSIONS: readonly IpVersion[] = ["ipv4", "ipv6"];

type Egress = Pick<ChannelRow, "proxy_url" | "ip_version">;

/** How the connections of a Channel leave the node. */
export function ChannelEgressFields({
  value,
  proxyError,
  onChange,
}: {
  value: Egress;
  proxyError?: string;
  onChange: (patch: Partial<Egress>) => void;
}) {
  const { t } = useTranslation();
  const [visible, setVisible] = useState(false);
  const id = "channel-proxy_url";

  return (
    <>
      <div className="flex min-w-0 flex-col gap-2 sm:col-span-2">
        <Label htmlFor={id}>{t("providers.editor.egressProxy")}</Label>
        <div className="relative">
          <Input
            id={id}
            type={visible ? "text" : "password"}
            value={value.proxy_url}
            placeholder="socks5h://user:password@proxy.example:1080"
            autoComplete="off"
            spellCheck={false}
            aria-invalid={Boolean(proxyError) || undefined}
            aria-describedby={proxyError ? `${id}-error` : `${id}-hint`}
            className="pr-11 font-mono"
            onChange={(event) => onChange({ proxy_url: event.target.value })}
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="absolute right-0 top-1/2 size-9 -translate-y-1/2 touch-manipulation"
            aria-label={t(
              visible
                ? "providers.editor.hideEgressProxy"
                : "providers.editor.showEgressProxy",
            )}
            onClick={() => setVisible((current) => !current)}
          >
            {visible ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
          </Button>
        </div>
        <p id={`${id}-hint`} className="text-xs text-muted-foreground">
          {t("providers.editor.egressProxyHint")}
        </p>
        {proxyError && <FieldError id={`${id}-error`}>{proxyError}</FieldError>}
      </div>
      <OptionalSelectField
        id="channel-ip_version"
        label={t("providers.editor.ipVersion")}
        hint={t("providers.editor.ipVersionHint")}
        value={value.ip_version ?? undefined}
        options={IP_VERSIONS}
        optionLabel={(version) => t(`providers.editor.${version}Only`)}
        unsetLabel={t("providers.editor.ipVersionAuto")}
        onChange={(version) => onChange({ ip_version: version ?? null })}
      />
    </>
  );
}
