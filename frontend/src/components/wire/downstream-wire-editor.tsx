import { useId } from "react";
import { useTranslation } from "react-i18next";
import {
  CapabilityField,
  OptionalNumberField,
  OptionalSelectField,
  type ValidityTracker,
} from "@/components/capabilities/capability-controls";
import { Button } from "@/components/ui/button";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { ModelPolicyRules } from "@/components/ui/model-policy-rules";
import { Textarea } from "@/components/ui/textarea";
import type {
  DownstreamChatReasoningWire,
  DownstreamWireOptions,
  ScopedDownstreamWireOverride,
} from "@/lib/api";
import { setOption } from "@/lib/request-policies";

const MODES: readonly DownstreamChatReasoningWire[] = [
  "standard",
  "reasoning_content",
  "summary_only",
  "think_xml",
];
const FLAGS = [
  "extract_markdown_images",
  "responses_content_to_summary",
  "responses_search_links",
  "strip_encrypted_reasoning",
  "assistant_images_to_markdown",
] as const;

interface EditorProps {
  value: DownstreamWireOptions;
  onChange: (next: DownstreamWireOptions) => void;
  validity?: ValidityTracker;
}

function WireSwitches({ value, onChange }: EditorProps) {
  const { t } = useTranslation();
  const prefix = useId();
  return (
    <div className="divide-y sm:col-span-2">
      {FLAGS.map((key) => {
        const label = t(`policies.wire.${key}`);
        const inherited = value[key] === undefined;
        return (
          <div key={key} className="flex items-center gap-2 py-2">
            <SwitchField
              id={prefix + key}
              label={label}
              className="min-w-0 flex-1 border-0 p-0"
              checked={value[key] ?? false}
              onCheckedChange={(checked) =>
                onChange({ ...value, [key]: checked })
              }
            />
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="text-xs text-muted-foreground"
              disabled={inherited}
              aria-label={t("policies.resetOption", { name: label })}
              onClick={() => onChange(setOption(value, key, undefined))}
            >
              {t(
                inherited
                  ? "capabilities.editor.noneSet"
                  : "capabilities.editor.inherit",
              )}
            </Button>
          </div>
        );
      })}
    </div>
  );
}

function WireFields({ value, onChange, validity }: EditorProps) {
  const { t } = useTranslation();
  const prefix = useId();
  const inherit = t("capabilities.editor.inherit");
  const tagId = prefix + "-tag";
  const templateId = prefix + "-template";
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <OptionalSelectField
        id={prefix + "-mode"}
        label={t("policies.wire.chat_reasoning_wire")}
        value={value.chat_reasoning_wire}
        options={MODES}
        unsetLabel={inherit}
        optionLabel={(option) => t(`policies.wire.modes.${option}`)}
        onChange={(next) =>
          onChange(setOption(value, "chat_reasoning_wire", next))
        }
      />
      <OptionalNumberField
        id={prefix + "-sse"}
        label={t("policies.wire.sse_max_frame_length")}
        min={1}
        placeholder={inherit}
        value={value.sse_max_frame_length}
        validity={validity}
        onChange={(next) =>
          onChange(setOption(value, "sse_max_frame_length", next))
        }
      />
      {(value.chat_reasoning_wire === "think_xml" ||
        (!value.chat_reasoning_wire &&
          value.chat_think_xml_tag !== undefined)) && (
        <CapabilityField
          id={tagId}
          label={t("policies.wire.chat_think_xml_tag")}
          className="sm:col-span-2"
        >
          <Input
            id={tagId}
            placeholder="think"
            className="font-mono"
            value={value.chat_think_xml_tag ?? ""}
            onChange={(event) =>
              onChange(
                setOption(
                  value,
                  "chat_think_xml_tag",
                  event.target.value || undefined,
                ),
              )
            }
          />
        </CapabilityField>
      )}
      <WireSwitches value={value} onChange={onChange} />
      {(value.assistant_images_to_markdown ||
        (value.assistant_images_to_markdown === undefined &&
          value.assistant_image_markdown_template !== undefined)) && (
        <CapabilityField
          id={templateId}
          label={t("policies.wire.assistant_image_markdown_template")}
          hint={t("policies.wire.templateHint")}
          className="sm:col-span-2"
        >
          <Textarea
            id={templateId}
            rows={2}
            placeholder="![image]({{src}})"
            className="font-mono"
            value={value.assistant_image_markdown_template ?? ""}
            onChange={(event) =>
              onChange(
                setOption(
                  value,
                  "assistant_image_markdown_template",
                  event.target.value || undefined,
                ),
              )
            }
          />
        </CapabilityField>
      )}
    </div>
  );
}

export function DownstreamWireEditor(props: EditorProps) {
  const { t } = useTranslation();
  const { value, onChange, validity } = props;
  return (
    <SectionCard
      title={t("policies.wire.title")}
      description={t("policies.wire.description")}
    >
      <WireFields {...props} />
      <ModelPolicyRules
        value={value.model_overrides ?? []}
        create={(): ScopedDownstreamWireOverride => ({
          enabled: true,
          models: ["*"],
        })}
        onChange={(rules) =>
          onChange(
            setOption(
              value,
              "model_overrides",
              rules.length ? rules : undefined,
            ),
          )
        }
      >
        {(rule, update) => (
          <WireFields
            value={rule}
            onChange={(next) =>
              update({ ...next, enabled: rule.enabled, models: rule.models })
            }
            validity={validity}
          />
        )}
      </ModelPolicyRules>
    </SectionCard>
  );
}
