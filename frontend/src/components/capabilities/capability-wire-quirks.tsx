import { useTranslation } from "react-i18next";
import { SwitchField } from "@/components/ui/form-cards";
import { ListField } from "@/components/ui/list-field";
import { Textarea } from "@/components/ui/textarea";
import type { EffortModelSuffixRule } from "@/lib/api";
import {
  WIRE_QUIRK_FLAGS,
  type CapabilityPatchDraft,
} from "@/lib/capabilities";
import {
  CapabilityField,
  CommittedTextField,
  OptionalSelectField,
  TriStateField,
  type ValidityTracker,
} from "./capability-controls";

interface QuirkProps {
  idPrefix: string;
  value: CapabilityPatchDraft;
  onChange: (value: CapabilityPatchDraft) => void;
  validity?: ValidityTracker;
  restricted?: boolean;
}

function parseJson<T>(
  text: string,
  valid: (data: unknown) => data is T,
  error: string,
) {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    return { error };
  }
  return valid(data) ? { value: data } : { error };
}

function isAliases(data: unknown): data is Record<string, string> {
  if (!data || typeof data !== "object" || Array.isArray(data)) return false;
  const aliases = new Set<string>();
  for (const [name, alias] of Object.entries(data)) {
    if (
      !name ||
      typeof alias !== "string" ||
      !alias ||
      Object.hasOwn(data, alias) ||
      aliases.has(alias)
    )
      return false;
    aliases.add(alias);
  }
  return true;
}

function isSuffixes(data: unknown): data is EffortModelSuffixRule[] {
  return (
    Array.isArray(data) &&
    data.length > 0 &&
    data.every(
      (rule) =>
        typeof rule?.pattern === "string" &&
        rule.pattern &&
        typeof rule.suffix === "string" &&
        rule.suffix,
    )
  );
}

function ToolAndModelFields({
  idPrefix,
  value,
  onChange,
  validity,
  restricted,
}: QuirkProps) {
  const { t } = useTranslation();
  const tools = value.custom_tools_lowering;
  const namesId = idPrefix + "-custom_tools_lowering-names";
  return (
    <>
      <SwitchField
        id={idPrefix + "-custom_tools_lowering"}
        className="sm:col-span-2"
        label={t("capabilities.fields.custom_tools_lowering")}
        checked={tools !== undefined}
        onCheckedChange={(enabled) =>
          onChange({
            ...value,
            custom_tools_lowering: enabled ? {} : undefined,
          })
        }
      />
      {tools && (
        <CapabilityField
          id={namesId}
          label={t("capabilities.fields.customToolsNames")}
          hint={t("capabilities.fields.customToolsHint")}
          className="sm:col-span-2"
        >
          <ListField
            id={namesId}
            value={tools.names ?? []}
            placeholder="apply_patch"
            className="font-mono"
            onValueChange={(names) =>
              onChange({
                ...value,
                custom_tools_lowering: names.length ? { names } : {},
              })
            }
          />
        </CapabilityField>
      )}
      <CommittedTextField
        id={idPrefix + "-tool_name_aliases"}
        label={t("capabilities.fields.tool_name_aliases")}
        hint={t("capabilities.fields.toolAliasesHint")}
        multiline
        className="sm:col-span-2"
        value={value.tool_name_aliases}
        format={JSON.stringify}
        validity={validity}
        parse={(text) =>
          parseJson(text, isAliases, t("capabilities.fields.errorAliases"))
        }
        placeholder={'{"search":"local_search"}'}
        onChange={(tool_name_aliases) =>
          onChange({ ...value, tool_name_aliases })
        }
      />
      {!restricted && (
        <CommittedTextField
          id={idPrefix + "-effort_model_suffixes"}
          label={t("capabilities.fields.effort_model_suffixes")}
          hint={t("capabilities.fields.effortSuffixHint")}
          multiline
          className="sm:col-span-2"
          value={value.effort_model_suffixes}
          format={JSON.stringify}
          validity={validity}
          parse={(text) =>
            parseJson(text, isSuffixes, t("capabilities.fields.errorSuffixes"))
          }
          placeholder={'[{"pattern":"model-*","suffix":"-{effort}"}]'}
          onChange={(effort_model_suffixes) =>
            onChange({ ...value, effort_model_suffixes })
          }
        />
      )}
    </>
  );
}

export function CapabilityWireQuirks(props: QuirkProps) {
  const { idPrefix, value, onChange, validity, restricted } = props;
  const { t } = useTranslation();
  const inherit = t("capabilities.editor.inherit");
  const id = (name: string) => idPrefix + "-" + name;
  const padding = value.append_empty_user;
  return (
    <>
      <OptionalSelectField
        id={id("system_role_wire")}
        label={t("capabilities.fields.system_role_wire")}
        value={value.system_role_wire}
        options={restricted ? ["developer"] : ["system", "developer"]}
        unsetLabel={inherit}
        onChange={(system_role_wire) =>
          onChange({ ...value, system_role_wire })
        }
      />
      <CommittedTextField
        id={id("chat_think_xml_tag")}
        label={t("capabilities.fields.chat_think_xml_tag")}
        placeholder="think"
        value={value.chat_think_xml_tag}
        format={String}
        parse={(text) => ({ value: text })}
        validity={validity}
        onChange={(chat_think_xml_tag) =>
          onChange({ ...value, chat_think_xml_tag })
        }
      />
      {WIRE_QUIRK_FLAGS.map((key) => {
        if (
          restricted &&
          (key === "force_upstream_stream" ||
            key === "strip_orphaned_tool_calls")
        )
          return null;
        return (
          <TriStateField
            key={key}
            id={id(key)}
            label={t(`capabilities.fields.${key}`)}
            value={value[key]}
            unsetLabel={inherit}
            onChange={(next) => onChange({ ...value, [key]: next })}
          />
        );
      })}
      <SwitchField
        id={id("append_empty_user")}
        label={t("capabilities.fields.append_empty_user")}
        className="sm:col-span-2"
        checked={padding !== undefined}
        onCheckedChange={(enabled) =>
          onChange({ ...value, append_empty_user: enabled ? " " : undefined })
        }
      />
      {padding !== undefined && (
        <CapabilityField
          id={id("padding")}
          label={t("capabilities.fields.padding")}
          hint={t("capabilities.fields.paddingHint")}
          className="sm:col-span-2"
        >
          <Textarea
            id={id("padding")}
            rows={2}
            value={padding}
            onChange={(e) =>
              onChange({ ...value, append_empty_user: e.target.value })
            }
          />
        </CapabilityField>
      )}
      <ToolAndModelFields {...props} />
    </>
  );
}
