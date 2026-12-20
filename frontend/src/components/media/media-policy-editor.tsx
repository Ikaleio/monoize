import { useId } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import {
  CapabilityField,
  OptionalNumberField,
  OptionalSelectField,
  type ValidityTracker,
} from "@/components/capabilities/capability-controls";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { ModelPolicyRules } from "@/components/ui/model-policy-rules";
import { Switch } from "@/components/ui/switch";
import type {
  ImageCompressConfig,
  MediaPolicy,
  ScopedMediaOverride,
  UrlResolveConfig,
} from "@/lib/api";
import { setOption } from "@/lib/request-policies";

const FORMATS = [
  "webp",
  "webp_lossless",
  "png",
  "jpegxl",
  "jpegxl_lossless",
  "original",
] as const;
const ENCODER_FIELDS = [
  ["max_edge_px", 4294967295, ""],
  ["jpeg_quality", 100, "80"],
  ["webp_quality", 100, "80"],
  ["jpegxl_quality", 99, "90"],
  ["jpegxl_effort", 10, "3"],
] as const;
const MEDIA_RULES = {
  both: [
    "compress_input",
    "compress_output",
    "resolve_input_urls",
    "resolve_output_urls",
  ],
  input: ["compress_input", "resolve_input_urls"],
  output: ["compress_output", "resolve_output_urls"],
} as const;

interface ConfigProps<T> {
  id: string;
  value: T;
  onChange: (next: T) => void;
  validity?: ValidityTracker;
}

function CompressionFields({
  id,
  value,
  onChange,
  validity,
}: ConfigProps<ImageCompressConfig>) {
  const { t } = useTranslation();
  const label = (field: string) => t(`policies.media.${field}`);
  const formatLabel = (option: string) => t(`policies.media.formats.${option}`);
  return (
    <>
      <OptionalSelectField
        id={id + "-format"}
        label={label("default_format")}
        options={["jpg", ...FORMATS]}
        value={value.default_format}
        unsetLabel={t("policies.default", { value: "JPEG" })}
        optionLabel={formatLabel}
        onChange={(format) =>
          onChange(setOption(value, "default_format", format))
        }
      />
      <OptionalSelectField
        id={id + "-alpha"}
        label={label("alpha_format")}
        options={["auto", ...FORMATS, "skip"]}
        value={value.alpha_format}
        unsetLabel={t("policies.default", { value: formatLabel("auto") })}
        optionLabel={formatLabel}
        onChange={(format) =>
          onChange(setOption(value, "alpha_format", format))
        }
      />
      {ENCODER_FIELDS.map(([key, max, placeholder]) => (
        <OptionalNumberField
          key={key}
          id={id + "-" + key}
          label={label(key)}
          min={1}
          max={max}
          placeholder={placeholder || label("originalSize")}
          value={value[key] ?? undefined}
          validity={validity}
          onChange={(next) => onChange(setOption(value, key, next))}
        />
      ))}
      <SwitchField
        id={id + "-skip"}
        label={label("skip_if_smaller")}
        checked={value.skip_if_smaller ?? true}
        className="border-0 p-0"
        onCheckedChange={(skip) =>
          onChange({ ...value, skip_if_smaller: skip })
        }
      />
    </>
  );
}

function ResolveFields({
  id,
  value,
  onChange,
  validity,
}: ConfigProps<UrlResolveConfig>) {
  const { t } = useTranslation();
  return (
    <>
      {(["timeout_seconds", "max_bytes"] as const).map((key) => (
        <OptionalNumberField
          key={key}
          id={id + "-" + key}
          label={t(`policies.media.${key}`)}
          min={1}
          placeholder={key === "timeout_seconds" ? "30" : "20971520"}
          value={value[key]}
          onChange={(next) => onChange(setOption(value, key, next))}
          validity={validity}
        />
      ))}
      <CapabilityField
        id={id + "-roles"}
        label={t("policies.media.roles")}
        className="sm:col-span-2"
      >
        <ListField
          id={id + "-roles"}
          placeholder={
            value.roles?.length === 0
              ? t("policies.media.noRoles")
              : "user, assistant, system, developer"
          }
          value={value.roles ?? []}
          onValueChange={(roles) =>
            onChange(
              setOption(value, "roles", roles.length ? roles : undefined),
            )
          }
        />
      </CapabilityField>
    </>
  );
}

interface EditorProps {
  direction?: keyof typeof MEDIA_RULES;
  value: MediaPolicy;
  onChange: (policy: MediaPolicy) => void;
  validity?: ValidityTracker;
}

type MediaFieldsProps =
  | (EditorProps & { scoped?: false })
  | (Omit<ConfigProps<ScopedMediaOverride>, "id"> & {
      scoped: true;
      direction: keyof typeof MEDIA_RULES;
    });

function MediaFields({
  value,
  onChange,
  validity,
  scoped,
  direction = "both",
}: MediaFieldsProps) {
  const { t } = useTranslation();
  const prefix = useId();
  return (
    <div className="divide-y">
      {MEDIA_RULES[direction].map((key) => {
        const id = prefix + "-" + key;
        const rule = scoped ? undefined : value[key];
        const enabled = scoped ? !!value[key] : !!rule?.enabled;
        const label = t(`policies.media.${key}`);
        const toggle = (checked: boolean) => {
          if (scoped) {
            onChange(setOption(value, key, checked ? {} : undefined));
            return;
          }
          onChange({ ...value, [key]: { ...rule, enabled: checked } });
        };
        const update = (config: ImageCompressConfig | UrlResolveConfig) => {
          if (scoped) onChange(setOption(value, key, config));
          else onChange({ ...value, [key]: { ...config, enabled: true } });
        };
        const props = { id, onChange: update, validity };
        return (
          <div className="relative" key={key}>
            {enabled ? (
              <details className="group/media" open>
                <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 py-2 pr-14 text-sm font-medium">
                  <ChevronRight
                    aria-hidden="true"
                    className="size-4 shrink-0 transition-transform group-open/media:rotate-90"
                  />
                  {label}
                </summary>
                <div className="grid gap-4 pb-4 sm:grid-cols-2">
                  {key === "compress_input" || key === "compress_output" ? (
                    <CompressionFields {...props} value={value[key] ?? {}} />
                  ) : (
                    <ResolveFields {...props} value={value[key] ?? {}} />
                  )}
                  {!scoped && (
                    <CapabilityField
                      id={id + "-models"}
                      label={t("policies.models")}
                      className="sm:col-span-2"
                    >
                      <ListField
                        id={id + "-models"}
                        placeholder={
                          rule?.models?.length === 0
                            ? t("policies.noModels")
                            : "*"
                        }
                        value={rule?.models ?? []}
                        onValueChange={(models) =>
                          onChange({
                            ...value,
                            [key]: setOption(
                              { ...rule, enabled, models: rule?.models },
                              "models",
                              models.length ? models : undefined,
                            ),
                          })
                        }
                      />
                    </CapabilityField>
                  )}
                </div>
              </details>
            ) : (
              <Label
                htmlFor={id}
                className="flex min-h-11 cursor-pointer items-center py-2 pr-14 pl-6"
              >
                {label}
              </Label>
            )}
            <Switch
              id={id}
              className="absolute right-0 top-3"
              aria-label={label}
              checked={enabled}
              onCheckedChange={toggle}
            />
          </div>
        );
      })}
    </div>
  );
}

export function MediaPolicyEditor(props: EditorProps) {
  const { value, onChange, validity, direction = "both" } = props;
  const { t } = useTranslation();
  return (
    <SectionCard
      title={t("policies.media.title")}
      description={t(
        direction === "both"
          ? "policies.media.description"
          : `policies.media.${direction}Description`,
      )}
    >
      <MediaFields {...props} />
      <ModelPolicyRules
        value={value.model_overrides ?? []}
        create={(): ScopedMediaOverride => ({ enabled: true, models: ["*"] })}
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
          <MediaFields
            scoped
            direction={direction}
            validity={validity}
            value={rule}
            onChange={update}
          />
        )}
      </ModelPolicyRules>
    </SectionCard>
  );
}
