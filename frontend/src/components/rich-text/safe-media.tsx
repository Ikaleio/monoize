import { useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import type { ExtraProps } from "streamdown/core";
import { ExternalLink, ImageIcon, ImageOff } from "lucide-react";

const addressOf = (url: string | undefined) => {
  const address = url && URL.canParse(url) ? new URL(url) : null;
  return address && /^(?:https?|mailto):$/.test(address.protocol)
    ? address
    : null;
};

/** Names the host beside the link, because the text can claim to lead anywhere. */
export function SafeLink({ href, children }: ComponentProps<"a"> & ExtraProps) {
  const address = addressOf(href);
  if (!address) return <span title={href}>{children}</span>;
  const place = address.host || address.pathname;
  const isNamed = typeof children === "string" && children.includes(place);
  return (
    <>
      <a
        href={address.href}
        title={address.href}
        target="_blank"
        rel="noopener noreferrer nofollow"
      >
        {children}
      </a>
      {isNamed ? null : (
        <span className="ml-1 text-xs text-muted-foreground">
          <ExternalLink
            aria-hidden="true"
            className="mr-0.5 inline size-3 align-[-1px]"
          />
          {place}
        </span>
      )}
    </>
  );
}

/** Says so when the image cannot be shown, because the desktop app and some servers refuse it. */
export function RemoteImage({ src, alt }: ComponentProps<"img"> & ExtraProps) {
  const { t } = useTranslation();
  const [isBroken, setBroken] = useState(false);
  const address = addressOf(src);
  if (!address || isBroken)
    return (
      <span title={src} className="text-xs text-muted-foreground">
        <ImageOff aria-hidden="true" className="mr-1 inline size-3.5" />
        {alt || t("richText.noImage")}
      </span>
    );
  return (
    <img
      src={address.href}
      alt={alt}
      referrerPolicy="no-referrer"
      onError={() => setBroken(true)}
    />
  );
}

/** Loading a remote image tells its server who is reading, so that takes a click. */
export function SafeImage({ src, alt }: ComponentProps<"img"> & ExtraProps) {
  const { t } = useTranslation();
  const [isWanted, setWanted] = useState(false);
  const address = addressOf(src);
  if (isWanted || !address) return <RemoteImage src={src} alt={alt} />;
  return (
    <button
      type="button"
      title={src}
      onClick={() => setWanted(true)}
      className="my-1 inline-flex max-w-full items-center gap-2 rounded-md border border-dashed bg-muted/40 px-3 py-2 text-left text-xs text-muted-foreground hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <ImageIcon aria-hidden="true" className="size-4 shrink-0" />
      <span className="min-w-0 [overflow-wrap:anywhere]">
        {alt ? <span className="block text-foreground">{alt}</span> : null}
        {t("richText.loadImage", { host: address.host })}
      </span>
    </button>
  );
}
