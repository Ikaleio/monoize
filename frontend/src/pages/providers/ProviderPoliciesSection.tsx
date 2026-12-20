import { useTranslation } from "react-i18next";
import { CapabilityOverridesEditor } from "@/components/capabilities/scoped-policies";
import { MediaPolicyEditor } from "@/components/media/media-policy-editor";
import { DownstreamWireEditor } from "@/components/wire/downstream-wire-editor";
import type { ValidityTracker } from "@/components/capabilities/capability-controls";
import { TransformChainEditor } from "@/components/transforms/transform-chain-editor";
import { FieldError } from "@/components/ui/field";
import type { TransformRegistryItem } from "@/lib/api";
import { SectionHeading, type ProviderForm } from "./shared";

export function ProviderPoliciesSection({
  form,
  onChange,
  registry,
  loading,
  error,
  validity,
}: {
  form: ProviderForm;
  onChange: (patch: Partial<ProviderForm>) => void;
  registry: TransformRegistryItem[];
  loading?: boolean;
  error?: string;
  validity: ValidityTracker;
}) {
  const { t } = useTranslation();
  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 p-4 sm:p-6">
      <SectionHeading
        title={t("providers.editor.transformsTitle")}
        description={t("providers.editor.transformsDescription")}
      />
      <MediaPolicyEditor
        value={form.media_policy}
        validity={validity}
        onChange={(media_policy) => onChange({ media_policy })}
      />
      <DownstreamWireEditor
        value={form.downstream_wire}
        validity={validity}
        onChange={(downstream_wire) => onChange({ downstream_wire })}
      />
      <CapabilityOverridesEditor
        value={form.capability_overrides}
        validity={validity}
        onChange={(capability_overrides) => onChange({ capability_overrides })}
      />
      {error && <FieldError>{error}</FieldError>}
      <TransformChainEditor
        layer="provider"
        value={form.transforms}
        registry={registry}
        loading={loading}
        onChange={(transforms) => onChange({ transforms })}
      />
    </div>
  );
}
