import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { FieldError } from "@/components/ui/field";
import { ListField } from "@/components/ui/list-field";
import type { SamplingConstraints } from "@/lib/api";
import {
  BUDGET_TIERS,
  CHAT_PATH_FIELDS,
  CHAT_PATH_PATTERN,
  DISABLED_THINKING_WIRES,
  IMAGE_FLAGS,
  MAX_TOKENS_FIELDS,
  OUTPUT_FLAGS,
  REASONING_FLAGS,
  REASONING_STYLES,
  SUMMARY_REQUEST_MAX_BYTES,
  TOOL_FLAGS,
  parseSummaryRequest,
  patchSectionCount,
  type CapabilityFlag,
  type CapabilityPatchDraft,
  type PatchSection,
} from "@/lib/capabilities";
import {
  CapabilityField,
  CommittedTextField,
  OptionalNumberField,
  OptionalSelectField,
  TriStateField,
  type ValidityTracker,
} from "./capability-controls";
import { CapabilityWireQuirks } from "./capability-wire-quirks";

const SAMPLING_SWITCHES = [
  "allow_temperature",
  "allow_top_p",
  "allow_top_k",
  "thinking_allow_top_k",
] as const;
const SAMPLING_THINKING_BOUNDS = [
  ["thinking_temperature", undefined],
  ["thinking_top_p_min", 1],
  ["thinking_top_p_max", 1],
] as const;

/**
 * The sampling constraints as fields of a two-column grid. `unsetLabel` names what an
 * unset constraint means at the call site (inherit an earlier rule, or the model default).
 */
export function SamplingFields({
  idPrefix,
  value,
  unsetLabel,
  onChange,
  validity,
}: {
  idPrefix: string;
  value: SamplingConstraints;
  unsetLabel: string;
  onChange: (value: SamplingConstraints) => void;
  validity?: ValidityTracker;
}) {
  const { t } = useTranslation();
  return (
    <>
      {SAMPLING_SWITCHES.map((key) => (
        <TriStateField
          key={key}
          id={`${idPrefix}-${key}`}
          label={t(`capabilities.fields.${key}`)}
          value={value[key]}
          unsetLabel={unsetLabel}
          onChange={(next) => onChange({ ...value, [key]: next })}
        />
      ))}
      {SAMPLING_THINKING_BOUNDS.map(([key, max]) => (
        <OptionalNumberField
          key={key}
          id={`${idPrefix}-${key}`}
          label={t(`capabilities.fields.${key}`)}
          integer={false}
          min={0}
          max={max}
          value={value[key]}
          onChange={(next) => onChange({ ...value, [key]: next })}
          validity={validity}
        />
      ))}
    </>
  );
}

const HINTED_FIELDS: Record<string, true> = {
  stream_options_include_usage: true,

  chat_reasoning_details: true,
  supports_explicit_cache_breakpoints: true,
  supports_tool_search: true,
  supports_priority: true,
};

const CHAT_PATH_PLACEHOLDERS: Record<
  (typeof CHAT_PATH_FIELDS)[number],
  string
> = {
  chat_reasoning_path: "reasoning_content",
  chat_reasoning_summary_path: "reasoning_summary",
  chat_encrypted_reasoning_path: "encrypted_reasoning",
  chat_tool_call_signature_path: "extra_content.google.thought_signature",
};
const SUMMARY_REQUEST_PLACEHOLDER =
  '{"extra_body":{"google":{"thinking_config":{"include_thoughts":true}}}}';
const formatChatPath = (path: string) => path;

function PatchSectionDetails({
  title,
  count,
  defaultOpen,
  children,
}: {
  title: string;
  count: number;
  defaultOpen: boolean;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <details
      className="group/section rounded-lg border"
      open={defaultOpen || undefined}
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-3 p-3">
        <span className="min-w-0 text-sm font-medium">{title}</span>
        <span className="flex shrink-0 items-center gap-2 whitespace-nowrap text-sm text-muted-foreground">
          {count > 0
            ? t("capabilities.editor.setCount", { count })
            : t("capabilities.editor.noneSet")}
          <ChevronRight
            className="size-4 transition-transform group-open/section:rotate-90"
            aria-hidden="true"
          />
        </span>
      </summary>
      <div className="grid grid-cols-1 gap-4 border-t p-3 [overflow-wrap:anywhere] sm:grid-cols-2 sm:[&>[data-capability-field]]:row-span-2 sm:[&>[data-capability-field]]:grid sm:[&>[data-capability-field]]:grid-rows-subgrid sm:[&>[data-capability-field]]:gap-y-2 sm:[&>[data-capability-field]>label]:self-end">
        {children}
      </div>
    </details>
  );
}

interface PatchFieldsProps {
  idPrefix: string;
  value: CapabilityPatchDraft;
  onChange: (value: CapabilityPatchDraft) => void;
  validity?: ValidityTracker;
  effortBudgetsError?: string;
}

type PatchControls = Pick<
  PatchFieldsProps,
  "value" | "validity" | "effortBudgetsError"
> & {
  id: (suffix: string) => string;
  set: <K extends keyof CapabilityPatchDraft>(
    key: K,
    next: CapabilityPatchDraft[K],
  ) => void;
};

function ReasoningFields({
  id,
  value,
  set,
  validity,
  effortBudgetsError,
}: PatchControls) {
  const { t } = useTranslation();
  const unsetLabel = t("capabilities.editor.inherit");

  return (
    <>
      <OptionalSelectField
        id={id("reasoning_style")}
        label={t("capabilities.fields.reasoning_style")}
        value={value.reasoning_style}
        options={REASONING_STYLES}
        optionLabel={(style) => t(`capabilities.reasoningStyles.${style}`)}
        unsetLabel={unsetLabel}
        onChange={(next) => set("reasoning_style", next)}
      />
      <OptionalSelectField
        id={id("disabled_thinking_wire")}
        label={t("capabilities.fields.disabled_thinking_wire")}
        value={value.disabled_thinking_wire}
        options={DISABLED_THINKING_WIRES}
        unsetLabel={unsetLabel}
        onChange={(next) => set("disabled_thinking_wire", next)}
      />
      <CapabilityField
        id={id("supported_efforts")}
        label={t("capabilities.fields.supported_efforts")}
        hint={t("capabilities.editor.supportedEffortsHint")}
        className="sm:col-span-2"
      >
        <ListField
          id={id("supported_efforts")}
          value={value.supported_efforts ?? []}
          placeholder="low, medium, high"
          className="font-mono"
          onValueChange={(efforts) =>
            set("supported_efforts", efforts.length > 0 ? efforts : undefined)
          }
        />
      </CapabilityField>
      <OptionalNumberField
        id={id("budget_min")}
        label={t("capabilities.fields.budget_min")}
        min={0}
        value={value.budget_min}
        onChange={(next) => set("budget_min", next)}
        validity={validity}
      />
      <OptionalNumberField
        id={id("budget_max")}
        label={t("capabilities.fields.budget_max")}
        min={0}
        value={value.budget_max}
        onChange={(next) => set("budget_max", next)}
        validity={validity}
      />
      <FlagFields keys={REASONING_FLAGS} id={id} set={set} value={value} />
      <div className="flex flex-col gap-3 sm:col-span-2">
        <div>
          <p className="text-sm font-medium">
            {t("capabilities.fields.effort_budgets")}
          </p>
          <p className="mt-1 text-xs text-muted-foreground">
            {t("capabilities.editor.effortBudgetsHint")}
          </p>
        </div>
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
          {BUDGET_TIERS.map((tier) => (
            <OptionalNumberField
              key={tier}
              id={id(`effort-${tier}`)}
              label={tier}
              min={0}
              value={value.effort_budgets?.[tier]}
              onChange={(next) => {
                const tiers = { ...value.effort_budgets };
                if (next === undefined) delete tiers[tier];
                else tiers[tier] = next;
                set(
                  "effort_budgets",
                  Object.keys(tiers).length > 0 ? tiers : undefined,
                );
              }}
              validity={validity}
            />
          ))}
        </div>
        {effortBudgetsError ? (
          <FieldError>{effortBudgetsError}</FieldError>
        ) : null}
      </div>
    </>
  );
}

function ChatPathFields({ id, value, set, validity }: PatchControls) {
  const { t } = useTranslation();

  return (
    <>
      <p className="text-xs text-muted-foreground sm:col-span-2">
        {t("capabilities.editor.chatPathsHint")}
      </p>
      {CHAT_PATH_FIELDS.map((key) => (
        <CommittedTextField
          key={key}
          id={id(key)}
          label={t(`capabilities.fields.${key}`)}
          value={value[key]}
          format={formatChatPath}
          parse={(text) =>
            CHAT_PATH_PATTERN.test(text)
              ? { value: text }
              : { error: t("capabilities.editor.errorChatPath") }
          }
          placeholder={CHAT_PATH_PLACEHOLDERS[key]}
          onChange={(next) => set(key, next)}
          validity={validity}
        />
      ))}
      <CommittedTextField
        id={id("chat_reasoning_summary_request")}
        label={t("capabilities.fields.chat_reasoning_summary_request")}
        hint={t("capabilities.fields.chat_reasoning_summary_requestHint")}
        className="sm:col-span-2"
        multiline
        value={value.chat_reasoning_summary_request}
        format={JSON.stringify}
        parse={(text) => {
          const result = parseSummaryRequest(text);
          if ("value" in result) return result;
          if (result.error === "reserved") {
            return {
              error: t("capabilities.editor.errorRequestReservedKey", {
                key: result.key,
              }),
            };
          }
          if (result.error === "size") {
            return {
              error: t("capabilities.editor.errorRequestSize", {
                max: SUMMARY_REQUEST_MAX_BYTES,
              }),
            };
          }
          return {
            error: t(
              result.error === "json"
                ? "capabilities.editor.errorJson"
                : "capabilities.editor.errorJsonObject",
            ),
          };
        }}
        placeholder={SUMMARY_REQUEST_PLACEHOLDER}
        onChange={(next) => set("chat_reasoning_summary_request", next)}
        validity={validity}
      />
    </>
  );
}

function FlagFields({
  keys,
  id,
  value,
  set,
}: PatchControls & { keys: readonly CapabilityFlag[] }) {
  const { t } = useTranslation();
  const unsetLabel = t("capabilities.editor.inherit");

  return keys.map((key) => (
    <TriStateField
      key={key}
      id={id(key)}
      label={t(`capabilities.fields.${key}`)}
      hint={
        HINTED_FIELDS[key] ? t(`capabilities.fields.${key}Hint`) : undefined
      }
      value={value[key]}
      unsetLabel={unsetLabel}
      onChange={(next) => set(key, next)}
    />
  ));
}

function ImageFields({ id, value, set, ...rest }: PatchControls) {
  const { t } = useTranslation();
  return (
    <>
      <FlagFields
        keys={IMAGE_FLAGS}
        id={id}
        value={value}
        set={set}
        {...rest}
      />
      <CommittedTextField
        id={id("responses_default_image_tool_model")}
        label={t("capabilities.fields.responses_default_image_tool_model")}
        hint={t("capabilities.fields.responses_default_image_tool_modelHint")}
        placeholder="gpt-image-2.6-sunburst"
        className="sm:col-span-2"
        value={value.responses_default_image_tool_model}
        format={String}
        parse={(text) => ({ value: text })}
        validity={rest.validity}
        onChange={(next) => set("responses_default_image_tool_model", next)}
      />
      <CapabilityField
        id={id("image_sizes")}
        label={t("capabilities.fields.image_sizes")}
        hint={t("capabilities.editor.imageSizesHint")}
        className="sm:col-span-2"
      >
        <ListField
          id={id("image_sizes")}
          value={value.image_sizes ?? []}
          placeholder="1K, 2K, 4K"
          className="font-mono"
          onValueChange={(sizes) =>
            set("image_sizes", sizes.length > 0 ? sizes : undefined)
          }
        />
      </CapabilityField>
    </>
  );
}

/**
 * Every CapabilityPatch field in collapsible sections; unset fields inherit. Sections that set a
 * field in `initialValue` start open. Control ids are `<idPrefix>-<field>`, and the effort tiers
 * are `<idPrefix>-effort-<tier>`. The Chat Completions field paths show only when
 * `showChatPaths` is set; while hidden, their values stay as they are.
 */
export function CapabilityPatchFields({
  initialValue,
  showChatPaths,
  ...props
}: PatchFieldsProps & {
  initialValue: CapabilityPatchDraft;
  showChatPaths: boolean;
}) {
  const { idPrefix, value, onChange, validity } = props;
  const { t } = useTranslation();
  const unsetLabel = t("capabilities.editor.inherit");
  const id = (suffix: string) => `${idPrefix}-${suffix}`;

  const set = <K extends keyof CapabilityPatchDraft>(
    key: K,
    next: CapabilityPatchDraft[K],
  ) => onChange({ ...value, [key]: next });
  const section = (name: PatchSection, title: string, children: ReactNode) => (
    <PatchSectionDetails
      title={title}
      count={patchSectionCount(value, name)}
      defaultOpen={patchSectionCount(initialValue, name) > 0}
    >
      {children}
    </PatchSectionDetails>
  );
  const controls = { ...props, id, set };

  return (
    <>
      {section(
        "wireQuirks",
        t("capabilities.editor.sectionWireQuirks"),
        <CapabilityWireQuirks {...props} />,
      )}
      {section(
        "reasoning",
        t("capabilities.editor.sectionReasoning"),
        <ReasoningFields {...controls} />,
      )}
      {section(
        "sampling",
        t("capabilities.fields.sampling"),
        <>
          <p className="text-xs text-muted-foreground sm:col-span-2">
            {t("capabilities.fields.samplingHint")}
          </p>
          <SamplingFields
            idPrefix={id("sampling")}
            value={value.sampling ?? {}}
            unsetLabel={unsetLabel}
            onChange={(sampling) => set("sampling", sampling)}
            validity={validity}
          />
        </>,
      )}
      {section(
        "output",
        t("capabilities.editor.sectionOutput"),
        <>
          <OptionalNumberField
            id={id("default_max_tokens")}
            label={t("capabilities.fields.default_max_tokens")}
            min={1}
            value={value.default_max_tokens}
            onChange={(next) => set("default_max_tokens", next)}
            validity={validity}
          />
          <OptionalSelectField
            id={id("max_tokens_field")}
            label={t("capabilities.fields.max_tokens_field")}
            hint={t("capabilities.fields.max_tokens_fieldHint")}
            value={value.max_tokens_field}
            options={MAX_TOKENS_FIELDS}
            unsetLabel={unsetLabel}
            onChange={(next) => set("max_tokens_field", next)}
          />
          {<FlagFields keys={OUTPUT_FLAGS} {...controls} />}
        </>,
      )}
      {showChatPaths &&
        section(
          "chatPaths",
          t("capabilities.editor.sectionChatPaths"),
          <ChatPathFields {...controls} />,
        )}
      {section(
        "tools",
        t("capabilities.editor.sectionTools"),
        <FlagFields keys={TOOL_FLAGS} {...controls} />,
      )}
      {section(
        "images",
        t("capabilities.editor.sectionImages"),
        <ImageFields {...controls} />,
      )}
    </>
  );
}
