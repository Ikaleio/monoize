import Apple from "@lobehub/icons/es/Apple/components/Mono";
import Google from "@lobehub/icons/es/Google/components/Color";
import Github from "@lobehub/icons/es/Github/components/Mono";
import { KeyRound } from "lucide-react";
import telegram from "@/assets/oauth/telegram.svg";
import linuxdo from "@/assets/oauth/linuxdo.png";
import type { Identity, ProviderId } from "@/lib/oauth";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";

/** Provider marks shared by the sign-in screen, linked accounts and administration. */
export function OAuthBrand({
  id,
  size = 20,
}: {
  id: ProviderId;
  size?: number;
}) {
  if (id === "linuxdo" || id === "telegram") {
    return (
      <img
        alt=""
        src={id === "linuxdo" ? linuxdo : telegram}
        width={size}
        height={size}
        className="shrink-0"
      />
    );
  }
  if (id === "oidc")
    return <KeyRound size={size} className="shrink-0" aria-hidden />;
  const Mark = { apple: Apple, google: Google, github: Github }[id];
  return <Mark size={size} aria-hidden />;
}

export function IdentityMark({ identity }: { identity: Identity }) {
  return (
    <Avatar className="size-9">
      {identity.picture && (
        <AvatarImage
          alt=""
          referrerPolicy="no-referrer"
          src={identity.picture}
        />
      )}
      <AvatarFallback className="bg-muted/60">
        <OAuthBrand id={identity.provider} />
      </AvatarFallback>
    </Avatar>
  );
}
