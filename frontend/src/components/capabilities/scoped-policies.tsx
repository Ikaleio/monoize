import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/ui/form-cards";
import { ModelPolicyRules } from "@/components/ui/model-policy-rules";
import type { ScopedCapabilityOverride } from "@/lib/api";
import {
  missingEffortTier,
  patchFromDraft,
  type CapabilityPatchDraft,
} from "@/lib/capabilities";
import type { ValidityTracker } from "./capability-controls";
import { CapabilityPatchFields } from "./capability-fields";
import { CapabilityWireQuirks } from "./capability-wire-quirks";

function OverrideFields({
  id,
  rule,
  update,
  validity,
  restricted,
}: {
  id: string;
  rule: ScopedCapabilityOverride;
  update: (next: ScopedCapabilityOverride) => void;
  validity?: ValidityTracker;
  restricted?: boolean;
}) {
  const { t } = useTranslation();
  const { enabled, models, ...patch } = rule;
  const [initial] = useState(patch);
  const [partial, setPartial] =
    useState<CapabilityPatchDraft["effort_budgets"]>();
  const value = partial ? { ...patch, effort_budgets: partial } : patch;
  const invalid = missingEffortTier(value);
  const tracker = useRef(validity);
  useEffect(() => {
    tracker.current = validity;
  }, [validity]);
  useEffect(() => {
    if (!invalid || !tracker.current) return;
    const report = tracker.current(id + "-effort-" + invalid);
    report(false);
    return () => report(true);
  }, [invalid, id]);
  const onChange = (next: CapabilityPatchDraft) => {
    const incomplete = missingEffortTier(next);
    setPartial(incomplete ? next.effort_budgets : undefined);
    const complete = patchFromDraft(
      incomplete ? { ...next, effort_budgets: patch.effort_budgets } : next,
    );
    update(
      models ? { enabled, models, ...complete } : { enabled, ...complete },
    );
  };
  const props = { idPrefix: id, value, onChange, validity };
  if (restricted)
    return (
      <div className="grid gap-4 sm:grid-cols-2">
        <CapabilityWireQuirks {...props} restricted />
      </div>
    );
  return (
    <CapabilityPatchFields
      {...props}
      initialValue={initial}
      showChatPaths
      effortBudgetsError={
        invalid ? t("capabilities.rules.errorEffortBudgets") : undefined
      }
    />
  );
}

export function CapabilityOverridesEditor({
  value,
  onChange,
  validity,
  restricted,
}: {
  value: ScopedCapabilityOverride[];
  onChange: (next: ScopedCapabilityOverride[]) => void;
  validity?: ValidityTracker;
  restricted?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <SectionCard
      title={t("policies.capabilities.title")}
      description={t("policies.capabilities.description")}
    >
      <ModelPolicyRules
        value={value}
        onChange={onChange}
        create={() => ({ enabled: true, models: ["*"] })}
      >
        {(rule, update, id) => (
          <OverrideFields
            id={id}
            rule={rule}
            update={update}
            restricted={restricted}
            validity={validity}
          />
        )}
      </ModelPolicyRules>
    </SectionCard>
  );
}
