import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { CapabilityOverridesEditor } from "@/components/capabilities/scoped-policies";
import { MediaPolicyEditor } from "@/components/media/media-policy-editor";
import { DownstreamWireEditor } from "@/components/wire/downstream-wire-editor";
import type { ValidityTracker } from "@/components/capabilities/capability-controls";
import { TransformChainEditor } from "@/components/transforms/transform-chain-editor";
import { ListField } from "@/components/ui/list-field";
import type { SystemSettings, TransformRegistryItem } from "@/lib/api";
import type { SettingEntryId } from "./settings-categories";
import { useSettingsRowState } from "./settings-context";
import { SettingBlock, SettingRow, SettingsGroup } from "./settings-layout";
import { SwitchRow } from "./settings-rows";

function usePolicyValidity(entry: SettingEntryId): ValidityTracker {
  const { reportValidity } = useSettingsRowState();
  const invalid = useRef(new Set<string>());
  return (id) => (valid) => {
    if (valid) invalid.current.delete(id);
    else invalid.current.add(id);
    reportValidity(entry, invalid.current.size === 0);
  };
}

export function GlobalPolicies({
  settings,
  registry,
  loading,
  onChange,
}: {
  settings: SystemSettings;
  registry: TransformRegistryItem[];
  loading: boolean;
  onChange: (patch: Partial<SystemSettings>) => void;
}) {
  const { t } = useTranslation();
  const media = usePolicyValidity("global_media_policy");
  const wire = usePolicyValidity("global_downstream_wire");
  const caps = usePolicyValidity("global_capability_overrides");
  return (
    <>
      <SettingsGroup id="transforms.media">
        <SettingBlock id="global_media_policy">
          <MediaPolicyEditor
            value={settings.global_media_policy}
            validity={media}
            onChange={(global_media_policy) =>
              onChange({ global_media_policy })
            }
          />
        </SettingBlock>
      </SettingsGroup>
      <SettingsGroup id="transforms.ssrf">
        <SwitchRow
          id="monoize_ssrf_protection_enabled"
          checked={settings.monoize_ssrf_protection_enabled}
          onCheckedChange={(monoize_ssrf_protection_enabled) =>
            onChange({ monoize_ssrf_protection_enabled })
          }
        />
        <SettingRow id="monoize_ssrf_allowlist">
          <ListField
            id="monoize_ssrf_allowlist"
            value={settings.monoize_ssrf_allowlist ?? []}
            onValueChange={(monoize_ssrf_allowlist) =>
              onChange({ monoize_ssrf_allowlist })
            }
            placeholder="100.64.0.0/10, 127.0.0.1:9000, *.minio.internal"
            className="font-mono text-sm"
          />
        </SettingRow>
      </SettingsGroup>
      <SettingsGroup id="transforms.wire">
        <SettingBlock id="global_downstream_wire">
          <DownstreamWireEditor
            value={settings.global_downstream_wire}
            validity={wire}
            onChange={(global_downstream_wire) =>
              onChange({ global_downstream_wire })
            }
          />
        </SettingBlock>
      </SettingsGroup>
      <SettingsGroup id="transforms.capabilities">
        <SettingBlock id="global_capability_overrides">
          <CapabilityOverridesEditor
            value={settings.global_capability_overrides}
            validity={caps}
            onChange={(global_capability_overrides) =>
              onChange({ global_capability_overrides })
            }
          />
        </SettingBlock>
      </SettingsGroup>
      <SettingsGroup
        id="transforms"
        footer={t("settings.globalTransformsHelp")}
      >
        <SettingBlock id="global_transforms">
          <TransformChainEditor
            layer="global"
            value={settings.global_transforms}
            registry={registry}
            loading={loading}
            onChange={(global_transforms) => onChange({ global_transforms })}
          />
        </SettingBlock>
      </SettingsGroup>
    </>
  );
}
