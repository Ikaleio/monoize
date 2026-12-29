import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { toastShellError } from "@/components/service/shell-error";
import { useTheme } from "@/hooks/use-theme";
import { setLanguage, SUPPORTED_LANGUAGES } from "@/i18n";
import { apiErrorMessage } from "@/lib/api-error";
import { saveListen, shortPath, useService, type Service } from "@/lib/service";
import {
  openConfigFile,
  preferredLanguage,
  savePreferences,
  useShell,
  type Preferences,
} from "@/lib/shell";
import type { ThemePreference } from "@/lib/theme";
import { SettingRow, SettingsGroup } from "./settings-layout";
import { SwitchRow } from "./settings-rows";

const THEMES: ThemePreference[] = ["system", "light", "dark"];

function ListenRow({ service }: { service: Service }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const listen = draft?.trim() ?? service.listen;
  const save = async (event: FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await saveListen(listen, service.revision);
      setDraft(null);
    } catch (reason) {
      setError(apiErrorMessage(reason, t));
    } finally {
      setSaving(false);
    }
  };
  return (
    <SettingRow id="app_listen">
      <form
        noValidate
        className="flex gap-2"
        onSubmit={(event) => void save(event)}
      >
        <Input
          id="app_listen"
          className="min-w-0 flex-1 font-mono"
          autoComplete="off"
          spellCheck={false}
          aria-invalid={error !== null || undefined}
          value={draft ?? service.listen}
          onChange={(event) => setDraft(event.target.value)}
        />
        {listen !== service.listen && (
          <Button type="submit" disabled={saving || listen === ""}>
            {t(saving ? "common.saving" : "common.save")}
          </Button>
        )}
      </form>
      {error && <FieldError className="mt-2">{error}</FieldError>}
    </SettingRow>
  );
}

/** The window and its service. Each choice applies at once, except for the address. */
export function AppSection() {
  const { t } = useTranslation();
  const { preferences } = useShell();
  const { setTheme } = useTheme();
  const { data: service } = useService();

  const save = async (patch: Partial<Preferences>) => {
    const next = { ...preferences, ...patch };
    try {
      await savePreferences(next);
      if (patch.theme) setTheme(patch.theme);
      if (patch.language) setLanguage(preferredLanguage(next));
    } catch (error) {
      toastShellError(error, t);
    }
  };

  return (
    <SettingsGroup id="app">
      <SettingRow id="app_language">
        <Select
          value={preferences.language}
          onValueChange={(language) =>
            void save({ language: language as Preferences["language"] })
          }
        >
          <SelectTrigger id="app_language">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="system">
              {t("settings.systemLanguage")}
            </SelectItem>
            {SUPPORTED_LANGUAGES.map((language) => (
              <SelectItem key={language} value={language}>
                {t(`language.${language}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow id="app_theme">
        <Select
          value={preferences.theme}
          onValueChange={(theme) =>
            void save({ theme: theme as ThemePreference })
          }
        >
          <SelectTrigger id="app_theme">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {THEMES.map((theme) => (
              <SelectItem key={theme} value={theme}>
                {t(`theme.${theme}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      <SwitchRow
        id="app_login"
        checked={preferences.login}
        onCheckedChange={(login) => void save({ login })}
      />
      {service && <ListenRow service={service} />}
      {service && (
        <SettingRow id="app_config_file">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <span
              title={service.config_path}
              className="min-w-0 flex-1 basis-40 truncate font-mono text-xs text-muted-foreground"
            >
              {shortPath(service.config_path)}
            </span>
            <Button
              id="app_config_file"
              type="button"
              variant="outline"
              onClick={() =>
                openConfigFile().catch((error) => toastShellError(error, t))
              }
            >
              {t("service.openFile")}
            </Button>
          </div>
        </SettingRow>
      )}
    </SettingsGroup>
  );
}
