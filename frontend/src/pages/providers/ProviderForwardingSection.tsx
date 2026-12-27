import { useTranslation } from "react-i18next";
import { CapabilityField } from "@/components/capabilities/capability-controls";
import { FieldError } from "@/components/ui/field";
import { SwitchField } from "@/components/ui/form-cards";
import { ListField } from "@/components/ui/list-field";
import { SectionHeading } from "./SectionHeading";
import type { ProviderForm } from "./shared";

const LISTS = [
  {
    list: "allowed",
    label: "forwardAllowed",
    hint: "forwardAllowedHint",
    placeholder: "provider, plugins",
  },
  {
    list: "blocked",
    label: "forwardBlocked",
    hint: "forwardBlockedHint",
    placeholder: "trace, provider.order",
  },
] as const;

/** Exceptions for request fields that Monoize does not process itself. */
export function ProviderForwardingSection({
  value,
  errors,
  onChange,
}: {
  value: ProviderForm["forwarding"];
  errors: Record<string, string>;
  onChange: (value: ProviderForm["forwarding"]) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6 p-4 sm:p-6">
      <SectionHeading
        title={t("providers.editor.protocolTitle")}
        description={t("providers.editor.protocolDescription")}
      />
      <div className="grid grid-cols-1 gap-5 rounded-xl border bg-card p-4 sm:p-5">
        {LISTS.map(({ list, label, hint, placeholder }) => {
          const id = `provider-protocol-${list}`;
          const error = errors[`protocol-${list}`];
          return (
            <CapabilityField
              key={list}
              id={id}
              label={t(`providers.editor.${label}`)}
              hint={t(`providers.editor.${hint}`)}
            >
              <ListField
                id={id}
                value={value[list]}
                placeholder={placeholder}
                className="font-mono"
                aria-describedby={`${id}-hint`}
                aria-invalid={Boolean(error) || undefined}
                onValueChange={(paths) => onChange({ ...value, [list]: paths })}
              />
              {error ? <FieldError>{error}</FieldError> : null}
            </CapabilityField>
          );
        })}
        <SwitchField
          id="provider-protocol-fallback"
          label={t("providers.editor.forwardFallback")}
          description={t("providers.editor.forwardFallbackHint")}
          checked={value.fallback}
          onCheckedChange={(fallback) => onChange({ ...value, fallback })}
        />
      </div>
    </div>
  );
}
