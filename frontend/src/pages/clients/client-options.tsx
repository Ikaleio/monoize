import { useState } from "react";
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldLabel,
} from "@/components/ui/field";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { Client, ClientOption } from "@/lib/clients";
import {
  choiceOf,
  CLIENTS,
  isRole,
  OPTIONS,
  optionFieldId,
  optionLabel,
} from "./clients";
import type { ClientWork } from "./launch-button";
import { ModelSelect } from "./model-select";

/** Stands for no value, which a select cannot hold. */
const UNSET = "-";

function OptionField({
  option,
  id,
  label,
  unset,
  busy,
  missing,
  onChange,
}: {
  option: ClientOption;
  id: string;
  label: string;
  /** Says who decides while the option has no value. */
  unset: string;
  busy: ClientWork | null;
  missing: boolean;
  onChange: (value: string | null) => void;
}) {
  const { t } = useTranslation();
  const {
    choices: named,
    offeredOnly,
    implicit,
    unsetHintKey,
  } = OPTIONS[option.id];
  const hintKey =
    option.value === null ? unsetHintKey : choiceOf(option)?.hintKey;
  const choiceLabel = (choice: string) => {
    const known = named?.find(({ value }) => value === choice);
    return known ? t(known.labelKey) : choice;
  };
  const { required, choices } = option;
  const disabled = busy !== null;
  return (
    <Field className="gap-2" data-invalid={missing || undefined}>
      <FieldLabel htmlFor={id}>
        {label}
        {busy === option.id && (
          <Loader2
            className="size-3.5 animate-spin text-muted-foreground"
            aria-hidden="true"
          />
        )}
      </FieldLabel>
      {option.kind === "model" ? (
        <ModelSelect
          id={id}
          value={option.value ?? ""}
          models={choices}
          offeredOnly={offeredOnly}
          placeholder={required ? t("clients.chooseModel") : unset}
          clearLabel={required ? undefined : unset}
          disabled={disabled}
          invalid={missing}
          onChange={(value) => onChange(value || null)}
        />
      ) : (
        <Select
          value={option.value ?? implicit ?? UNSET}
          disabled={disabled}
          onValueChange={(value) => onChange(value === UNSET ? null : value)}
        >
          <SelectTrigger id={id}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {!required && !implicit && (
              <SelectItem value={UNSET}>{unset}</SelectItem>
            )}
            {choices.map((choice) => (
              <SelectItem key={choice} value={choice}>
                {choiceLabel(choice)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      {hintKey && <FieldDescription>{t(hintKey)}</FieldDescription>}
      {missing && <FieldError>{t("clients.modelFirst")}</FieldError>}
    </Field>
  );
}

type FieldsProps = {
  client: Client;
  /** What is on its way. Nothing can be changed meanwhile. */
  busy: ClientWork | null;
  /** The user tried to go on, so an option without a value is marked. */
  checked: boolean;
  onChange: (option: ClientOption, value: string | null) => void;
};

function OptionGrid({
  client,
  options,
  busy,
  checked,
  onChange,
}: FieldsProps & { options: ClientOption[] }) {
  const { t } = useTranslation();
  return (
    <div className="grid gap-x-4 gap-y-3 sm:grid-cols-2 lg:grid-cols-3">
      {options.map((option) => (
        <OptionField
          key={option.id}
          id={optionFieldId(client, option)}
          label={optionLabel(client, option.id, t)}
          option={option}
          unset={
            option.changed_by_user
              ? t("clients.changedOnKeys")
              : t("clients.ownChoice", { name: client.name })
          }
          busy={busy}
          missing={checked && option.required && option.value === null}
          onChange={(value) => onChange(option, value)}
        />
      ))}
    </div>
  );
}

/** Which model answers for each class or kind of work. */
function RoleFields({
  options,
  ...props
}: FieldsProps & { options: ClientOption[] }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  const [touched, setTouched] = useState(false);
  // A role that was given a model stays in view, so that nothing works out of sight.
  const shown = options.filter(
    ({ id, value, changed_by_user }) =>
      all || OPTIONS[id].common || value !== null || changed_by_user,
  );
  const { foreignModelKey } = CLIENTS[props.client.client];
  // All models of Claude Code, the only client with such a note, have this name.
  const foreign = props.client.options.some(
    ({ kind, value }) => kind === "model" && value && !/^claude/i.test(value),
  );
  return (
    <section className="space-y-3">
      <h3 className="text-sm font-medium">{t("clients.roles")}</h3>
      <OptionGrid
        {...props}
        options={shown}
        onChange={(option, value) => {
          setTouched(true);
          props.onChange(option, value);
        }}
      />
      <div
        role="status"
        className="max-w-3xl space-y-1 text-sm text-muted-foreground empty:hidden"
      >
        {touched && <p>{t("clients.rolesNote")}</p>}
        {foreignModelKey && foreign && <p>{t(foreignModelKey)}</p>}
      </div>
      {(all || shown.length < options.length) && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="-ml-3"
          aria-expanded={all}
          onClick={() => setAll(!all)}
        >
          {all
            ? t("clients.fewerRoles")
            : t("clients.moreRoles", { count: options.length - shown.length })}
        </Button>
      )}
    </section>
  );
}

export function ClientOptionFields(props: FieldsProps) {
  const { options } = props.client;
  const roles = options.filter(isRole);
  return (
    <>
      <OptionGrid {...props} options={options.filter((o) => !isRole(o))} />
      {roles.length > 0 && <RoleFields {...props} options={roles} />}
    </>
  );
}
