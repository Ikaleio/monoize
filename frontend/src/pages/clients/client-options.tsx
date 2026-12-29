import { useTranslation } from "react-i18next";
import { Field, FieldError, FieldLabel } from "@/components/ui/field";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { Client, ClientOption } from "@/lib/clients";
import { OPTIONS, optionFieldId } from "./clients";
import { ModelSelect } from "./model-select";

/** Stands for no value, which a select cannot hold. */
const UNSET = "-";

function OptionField({
  option,
  id,
  unset,
  disabled,
  missing,
  onChange,
}: {
  option: ClientOption;
  id: string;
  /** Says who decides while the option has no value. */
  unset: string;
  disabled: boolean;
  missing: boolean;
  onChange: (value: string | null) => void;
}) {
  const { t } = useTranslation();
  const { labelKey, choices: named } = OPTIONS[option.id];
  const choiceLabel = (choice: string) => {
    const known = named?.find(({ value }) => value === choice);
    return known ? t(known.labelKey) : choice;
  };
  const { required, choices } = option;
  return (
    <Field className="gap-2" data-invalid={missing || undefined}>
      <FieldLabel htmlFor={id}>{t(labelKey)}</FieldLabel>
      {option.kind === "model" ? (
        <ModelSelect
          id={id}
          value={option.value ?? ""}
          models={choices}
          placeholder={required ? t("clients.chooseModel") : unset}
          clearLabel={required ? undefined : unset}
          disabled={disabled}
          invalid={missing}
          onChange={(value) => onChange(value || null)}
        />
      ) : (
        <Select
          value={option.value ?? UNSET}
          disabled={disabled}
          onValueChange={(value) => onChange(value === UNSET ? null : value)}
        >
          <SelectTrigger id={id}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {!required && <SelectItem value={UNSET}>{unset}</SelectItem>}
            {choices.map((choice) => (
              <SelectItem key={choice} value={choice}>
                {choiceLabel(choice)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      {missing && <FieldError>{t("clients.modelFirst")}</FieldError>}
    </Field>
  );
}

export function ClientOptionFields({
  client,
  disabled,
  checked,
  onChange,
}: {
  client: Client;
  disabled: boolean;
  /** The user tried to go on, so an option without a value is marked. */
  checked: boolean;
  onChange: (option: ClientOption, value: string | null) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="grid gap-x-4 gap-y-3 sm:grid-cols-2 lg:grid-cols-3">
      {client.options.map((option) => (
        <OptionField
          key={option.id}
          id={optionFieldId(client, option)}
          option={option}
          unset={t("clients.ownChoice", { name: client.name })}
          disabled={disabled}
          missing={checked && option.required && option.value === null}
          onChange={(value) => onChange(option, value)}
        />
      ))}
    </div>
  );
}
