import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import * as DropdownMenuPrimitive from "@radix-ui/react-dropdown-menu";
import { AnimatePresence, motion } from "framer-motion";
import { Languages, Monitor, Moon, Sun } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuPortal,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { AnimatedButton, springs } from "@/components/ui/motion";
import { useTheme } from "@/hooks/use-theme";
import { getCurrentLanguage, setLanguage, SUPPORTED_LANGUAGES, type SupportedLanguage } from "@/i18n";
import type { ThemePreference } from "@/lib/theme";

const THEMES: ThemePreference[] = ["light", "dark", "system"];

const ICON_TRIGGER_CLASS = "size-11 touch-manipulation sm:size-9";

/** Radio items for every supported language; names are native in all locales. */
export function LanguageRadioGroup() {
  const { t } = useTranslation();
  return (
    <DropdownMenuRadioGroup
      value={getCurrentLanguage()}
      onValueChange={(value) => setLanguage(value as SupportedLanguage)}
    >
      {SUPPORTED_LANGUAGES.map((code) => (
        <DropdownMenuRadioItem key={code} value={code}>
          {t(`language.${code}`)}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  );
}

/**
 * Language dropdown. The default trigger is an outline button naming the current
 * language; `iconOnly` renders the compact ghost icon button used on the login page.
 */
export function LanguageDropdown({ iconOnly = false }: { iconOnly?: boolean }) {
  const { t } = useTranslation();
  const current = t(`language.${getCurrentLanguage()}`);
  const ariaLabel = `${t("language.switchLanguage")}: ${current}`;
  return (
    <DropdownMenu>
      {iconOnly ? (
        <AnimatedButton>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className={ICON_TRIGGER_CLASS}
              title={t("language.switchLanguage")}
              aria-label={ariaLabel}
            >
              <Languages aria-hidden="true" />
            </Button>
          </DropdownMenuTrigger>
        </AnimatedButton>
      ) : (
        <DropdownMenuTrigger asChild>
          <Button type="button" variant="outline" aria-label={ariaLabel}>
            {current}
          </Button>
        </DropdownMenuTrigger>
      )}
      <DropdownMenuContent align="end">
        <LanguageRadioGroup />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/**
 * Theme dropdown with light, dark and system options. The default trigger is an outline
 * button naming the preference; `iconOnly` renders the compact ghost icon button used on
 * the login page.
 */
export function ThemeDropdown({ iconOnly = false }: { iconOnly?: boolean }) {
  const { t } = useTranslation();
  const { theme, resolvedTheme, setTheme } = useTheme();
  const ariaLabel = `${t("theme.toggle")}: ${t(`theme.${theme}`)}`;
  return (
    <DropdownMenu>
      {iconOnly ? (
        <AnimatedButton>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className={ICON_TRIGGER_CLASS}
              title={t("theme.toggle")}
              aria-label={ariaLabel}
            >
              <AnimatePresence mode="wait">
                <motion.div
                  key={resolvedTheme}
                  initial={{ rotate: -90, opacity: 0 }}
                  animate={{ rotate: 0, opacity: 1 }}
                  exit={{ rotate: 90, opacity: 0 }}
                  transition={{ duration: 0.15 }}
                >
                  {resolvedTheme === "dark" ? (
                    <Moon className="h-5 w-5" aria-hidden="true" />
                  ) : (
                    <Sun className="h-5 w-5" aria-hidden="true" />
                  )}
                </motion.div>
              </AnimatePresence>
            </Button>
          </DropdownMenuTrigger>
        </AnimatedButton>
      ) : (
        <DropdownMenuTrigger asChild>
          <Button type="button" variant="outline" aria-label={ariaLabel}>
            {t(`theme.${theme}`)}
          </Button>
        </DropdownMenuTrigger>
      )}
      <DropdownMenuContent align="end">
        <DropdownMenuRadioGroup
          value={theme}
          onValueChange={(value) => setTheme(value as ThemePreference)}
        >
          {THEMES.map((value) => (
            <DropdownMenuRadioItem key={value} value={value}>
              {t(`theme.${value}`)}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Theme pill whose options are menu radio items, so arrow keys reach them. */
export function ThemeMenuRow({
  value: theme,
  onChange,
}: {
  value: ThemePreference;
  onChange: (theme: ThemePreference) => void;
}) {
  const { t } = useTranslation();

  const themes = [
    { value: "light", icon: Sun, label: t("theme.light") },
    { value: "dark", icon: Moon, label: t("theme.dark") },
    { value: "system", icon: Monitor, label: t("theme.system") },
  ] as const;

  return (
    <div className="flex items-center justify-between gap-2 px-2 py-1.5">
      <span className="text-sm text-muted-foreground">{t("theme.toggle")}</span>
      <DropdownMenuRadioGroup
        value={theme}
        onValueChange={(value) => onChange(value as ThemePreference)}
        aria-label={t("theme.toggle")}
        className="relative flex h-8 items-center rounded-full bg-muted p-1"
      >
        {themes.map((item) => {
          const Icon = item.icon;
          const isActive = theme === item.value;
          return (
            <DropdownMenuPrimitive.RadioItem
              key={item.value}
              value={item.value}
              onSelect={(event) => event.preventDefault()}
              className={`relative z-10 flex h-6 w-8 items-center justify-center rounded-full transition-colors ${
                isActive ? "text-foreground" : "text-muted-foreground hover:text-foreground"
              }`}
              title={item.label}
              aria-label={item.label}
            >
              {isActive && (
                <motion.div
                  layoutId="theme-toggle-indicator"
                  className="absolute inset-0 rounded-full bg-background shadow-sm"
                  transition={springs.snappy}
                />
              )}
              <Icon className="relative z-10 h-3.5 w-3.5" aria-hidden="true" />
            </DropdownMenuPrimitive.RadioItem>
          );
        })}
      </DropdownMenuRadioGroup>
    </div>
  );
}

/** The language row of a menu. The choices, `children`, open beside it, or stay `inline`. */
export function LanguageMenuRow({
  current,
  inline,
  children,
}: {
  current: string;
  inline: boolean;
  children: ReactNode;
}) {
  const { t } = useTranslation();

  if (inline) {
    return (
      <DropdownMenuGroup>
        <DropdownMenuLabel className="font-normal text-muted-foreground">
          {t("userSettings.language")}
        </DropdownMenuLabel>
        {children}
      </DropdownMenuGroup>
    );
  }

  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>
        <Languages data-icon="inline-start" aria-hidden="true" />
        <span className="flex-1">{t("userSettings.language")}</span>
        <span className="text-xs text-muted-foreground">{current}</span>
      </DropdownMenuSubTrigger>
      <DropdownMenuPortal>
        <DropdownMenuSubContent>{children}</DropdownMenuSubContent>
      </DropdownMenuPortal>
    </DropdownMenuSub>
  );
}
