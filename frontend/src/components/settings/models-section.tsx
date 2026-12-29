import { useTranslation } from "react-i18next";

import { ModelMultiSelect } from "@/components/models/model-multi-select";
import type { SystemSettings } from "@/lib/api";
import { ModelRedirectsEditor } from "./model-redirects-editor";
import { SettingBlock, SettingsGroup } from "./settings-layout";
import { SuffixMapEditor } from "./suffix-map-editor";
import type { SuffixRow } from "./suffix-rows";

interface ModelsSectionProps {
  settings: SystemSettings;
  onChange: (updates: Partial<SystemSettings>) => void;
  availableModelIds: string[];
  modelsLoading: boolean;
  modelsError?: unknown;
  onRetryModels: () => unknown;
  suffixRows: SuffixRow[];
  onSuffixRowsChange: (rows: SuffixRow[]) => void;
  /** Redirect rule that the server refused. */
  redirectErrorIndex?: number;
  disabled: boolean;
}

/** Codex model picker, reasoning suffixes, and global model redirects. */
export function ModelsSection({
  settings,
  onChange,
  availableModelIds,
  modelsLoading,
  modelsError,
  onRetryModels,
  suffixRows,
  onSuffixRowsChange,
  redirectErrorIndex,
  disabled,
}: ModelsSectionProps) {
  const { t } = useTranslation();
  return (
    <>
      <SettingsGroup id="models.codex">
        <SettingBlock id="codex_model_ids">
          <div className="flex flex-col gap-4">
            <ModelMultiSelect
              value={settings.codex_model_ids ?? []}
              options={availableModelIds}
              loading={modelsLoading}
              error={modelsError}
              onRetry={onRetryModels}
              onChange={(codex_model_ids) => onChange({ codex_model_ids })}
              label={t("settings.codexModelsLegend")}
            />
            <p className="text-pretty text-sm leading-6 text-muted-foreground">
              {t("settings.codexModelsCompatibilityHelp")}
            </p>
          </div>
        </SettingBlock>
      </SettingsGroup>
      <SettingsGroup id="models.suffix">
        <SettingBlock id="reasoning_suffix_map">
          <SuffixMapEditor
            rows={suffixRows}
            onRowsChange={onSuffixRowsChange}
          />
        </SettingBlock>
      </SettingsGroup>
      <SettingsGroup id="models.redirects">
        <SettingBlock id="global_model_redirects">
          <ModelRedirectsEditor
            value={settings.global_model_redirects ?? []}
            disabled={disabled}
            emptyText={t("settings.globalModelRedirectsEmpty")}
            serverErrorIndex={redirectErrorIndex}
            onChange={(global_model_redirects) =>
              onChange({ global_model_redirects })
            }
          />
        </SettingBlock>
      </SettingsGroup>
    </>
  );
}
