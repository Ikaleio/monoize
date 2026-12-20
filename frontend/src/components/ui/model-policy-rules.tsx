import { useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { Switch } from "@/components/ui/switch";

function initialRows(items: readonly unknown[]) {
  return items.map((_, key) => ({ key, visited: false, added: false }));
}

interface ModelPolicyRuleProps<T> {
  value: T[];
  onChange: (rules: T[]) => void;
  create: () => T;
  children: (rule: T, update: (rule: T) => void, id: string) => ReactNode;
}

export function ModelPolicyRules<
  T extends { enabled: boolean; models?: string[] },
>({ value, onChange, create, children }: ModelPolicyRuleProps<T>) {
  const { t } = useTranslation();
  const prefix = useId();
  // Keep a rule's draft mounted after its first expansion, including any invalid text.
  const [rows, setRows] = useState(() => initialRows(value));
  if (rows.length !== value.length) {
    setRows(initialRows(value));
    return null;
  }
  const add = () => {
    setRows([
      ...rows,
      { key: (rows.at(-1)?.key ?? -1) + 1, visited: true, added: true },
    ]);
    onChange([...value, create()]);
  };
  const remove = (index: number) => {
    setRows(rows.filter((_, i) => i !== index));
    onChange(value.filter((_, i) => i !== index));
  };
  return (
    <div className="space-y-2">
      {value.map((rule, index) => {
        const row = rows[index];
        const id = prefix + "-" + row.key;
        const update = (next: T) =>
          onChange(value.map((item, i) => (i === index ? next : item)));
        const models = rule.models?.join(", ") ?? "*";
        const name = t("policies.rule", {
          index: index + 1,
          models: models || t("policies.noModels"),
        });
        return (
          <details
            key={id}
            open={row.added || undefined}
            onToggle={(event) => {
              if (event.currentTarget.open && !row.visited)
                setRows((prev) =>
                  prev.map((item) =>
                    item.key === row.key ? { ...item, visited: true } : item,
                  ),
                );
            }}
            className="group/rule rounded-lg border"
          >
            <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2 text-sm font-medium">
              <ChevronRight
                className="size-4 shrink-0 transition-transform group-open/rule:rotate-90"
                aria-hidden="true"
              />
              <span className="min-w-0 flex-1 truncate" title={name}>
                {name}
              </span>
              <span className="text-xs text-muted-foreground">
                {t(rule.enabled ? "common.enabled" : "common.disabled")}
              </span>
            </summary>
            {row.visited && (
              <div className="space-y-3 border-t p-3">
                <div className="flex flex-wrap items-center gap-3">
                  <Label htmlFor={id} className="flex items-center gap-2">
                    <Switch
                      id={id}
                      checked={rule.enabled}
                      onCheckedChange={(enabled) =>
                        update({ ...rule, enabled })
                      }
                    />
                    {t("common.enabled")}
                  </Label>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    className="ml-auto"
                    aria-label={t("common.deleteItem", { name })}
                    onClick={() => remove(index)}
                  >
                    <Trash2 data-icon />
                    {t("common.delete")}
                  </Button>
                </div>
                <div className="space-y-2">
                  <Label htmlFor={id + "-models"}>{t("policies.models")}</Label>
                  <ListField
                    id={id + "-models"}
                    value={rule.models ?? []}
                    placeholder={models ? "*" : t("policies.noModels")}
                    className="font-mono"
                    onValueChange={(models) =>
                      update({
                        ...rule,
                        models: models.length ? models : ["*"],
                      })
                    }
                  />
                </div>
                {children(rule, update, id)}
              </div>
            )}
          </details>
        );
      })}
      <Button type="button" variant="outline" size="sm" onClick={add}>
        <Plus data-icon />
        {t("policies.addRule")}
      </Button>
    </div>
  );
}
