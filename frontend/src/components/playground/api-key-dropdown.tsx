import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { SelectorTrigger } from "./selector-trigger";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Skeleton } from "@/components/ui/skeleton";
import type { ApiKey } from "@/lib/api";
import { isEligibleKey } from "./auth";

interface ApiKeyDropdownProps {
  value: string;
  onChange: (apiKeyId: string) => void;
  apiKeys: ApiKey[];
  isLoading: boolean;
  resolvedKeyId: string | null;
}

export function ApiKeyDropdown({
  value,
  onChange,
  apiKeys,
  isLoading,
  resolvedKeyId,
}: ApiKeyDropdownProps) {
  const { t } = useTranslation();
  const eligibleKeys = useMemo(
    () => apiKeys.filter((key) => isEligibleKey(key)),
    [apiKeys],
  );
  const selectedKey = apiKeys.find((key) => key.id === value);
  const selectedLabel = value
    ? selectedKey?.name ?? t("playground.apiKey")
    : t("playground.apiKeyBuiltIn");

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <SelectorTrigger
          aria-label={`${t("playground.apiKey")}: ${selectedLabel}`}
          className="max-w-[10rem]"
          icon={<KeyRound aria-hidden="true" />}
        >
          {selectedLabel}
        </SelectorTrigger>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        side="top"
        sideOffset={8}
        align="start"
        collisionPadding={16}
        className="max-h-[min(18rem,var(--radix-dropdown-menu-content-available-height))] w-[min(20rem,calc(100vw-2rem))]"
      >
        <DropdownMenuLabel>{t("playground.apiKey")}</DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuRadioGroup value={value} onValueChange={onChange}>
          <DropdownMenuRadioItem value="">
            <span className="min-w-0 flex-1 truncate">
              {t("playground.apiKeyBuiltIn")}
            </span>
          </DropdownMenuRadioItem>
          {eligibleKeys.map((key) => (
            <DropdownMenuRadioItem key={key.id} value={key.id}>
              <span className="min-w-0 flex-1 truncate">{key.name}</span>
              <span className="shrink-0 font-mono text-sm text-muted-foreground">
                {key.key_prefix}…
              </span>
              {key.id === resolvedKeyId && (
                <Badge variant="secondary">{t("playground.activeKey")}</Badge>
              )}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {isLoading && (
          <div className="flex flex-col gap-1 px-2 py-1" aria-hidden="true">
            <Skeleton className="h-6 w-full" />
            <Skeleton className="h-6 w-4/5" />
          </div>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
