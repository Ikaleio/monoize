import { useId, useState } from "react";
import { ArrowDown, ArrowUp } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { RowAction } from "@/components/ui/row-action";
import { EditorDialog } from "@/components/service/editor-dialog";
import type { Provider } from "@/lib/api";
import type { Profile } from "@/lib/service";

function ProviderOrder({
  providers,
  order,
  onChange,
}: {
  providers: Provider[];
  order: string[];
  onChange: (order: string[]) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const chosen = order.flatMap(
    (key) => providers.find((item) => item.id === key) ?? [],
  );
  const rest = providers.filter((item) => !order.includes(item.id));
  const swap = (index: number, other: number) => {
    const next = [...order];
    [next[index], next[other]] = [next[other], next[index]];
    onChange(next);
  };
  return (
    <div className="divide-y overflow-hidden rounded-lg border bg-card">
      {[...chosen, ...rest].map((item, index) => {
        const selected = index < chosen.length;
        return (
          <div key={item.id} className="flex h-11 items-center gap-3 pl-3 pr-1">
            <Checkbox
              id={`${id}-${item.id}`}
              checked={selected}
              onCheckedChange={(checked) =>
                onChange(
                  checked
                    ? [...order, item.id]
                    : order.filter((key) => key !== item.id),
                )
              }
            />
            <span className="w-3 font-mono text-xs tabular-nums text-muted-foreground">
              {selected && index + 1}
            </span>
            <label
              htmlFor={`${id}-${item.id}`}
              className="min-w-0 flex-1 cursor-pointer truncate font-typed text-sm"
            >
              {item.name}
            </label>
            {selected && chosen.length > 1 && (
              <div className="flex gap-0.5">
                <RowAction
                  label={t("groups.moveUpItem", { name: item.name })}
                  disabled={index === 0}
                  onClick={() => swap(index, index - 1)}
                >
                  <ArrowUp />
                </RowAction>
                <RowAction
                  label={t("groups.moveDownItem", { name: item.name })}
                  disabled={index === chosen.length - 1}
                  onClick={() => swap(index, index + 1)}
                >
                  <ArrowDown />
                </RowAction>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** Adds a profile, or edits `profile`. */
export function ProfileDialog({
  open,
  profile,
  providers,
  onSave,
  onClose,
}: {
  open: boolean;
  profile: Profile | null;
  providers: Provider[];
  onSave: (name: string, providers: string[]) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [name, setName] = useState(profile?.name ?? "");
  const [order, setOrder] = useState(profile?.providers ?? []);
  const [checked, setChecked] = useState(false);
  const noName = name.trim() === "";
  const dirty =
    name !== (profile?.name ?? "") ||
    order.join("\n") !== (profile?.providers ?? []).join("\n");

  return (
    <EditorDialog
      open={open}
      title={t(profile ? "profiles.edit" : "profiles.add")}
      dirty={dirty}
      onSubmit={() => {
        setChecked(true);
        return noName || order.length === 0
          ? false
          : onSave(name.trim(), order);
      }}
      onClose={onClose}
    >
      <FieldGroup className="gap-4">
        <Field
          className="gap-2"
          data-invalid={(checked && noName) || undefined}
        >
          <FieldLabel htmlFor={id}>{t("common.name")}</FieldLabel>
          <Input
            id={id}
            data-autofocus=""
            autoComplete="off"
            aria-invalid={(checked && noName) || undefined}
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
          {checked && noName && (
            <FieldError>{t("profiles.needName")}</FieldError>
          )}
        </Field>
        <Field className="gap-2">
          <FieldLabel asChild>
            <span>{t("nav.providers")}</span>
          </FieldLabel>
          <FieldDescription>{t("profiles.pick")}</FieldDescription>
          <ProviderOrder
            providers={providers}
            order={order}
            onChange={setOrder}
          />
          {checked && order.length === 0 && (
            <FieldError>{t("profiles.needProvider")}</FieldError>
          )}
        </Field>
      </FieldGroup>
    </EditorDialog>
  );
}
