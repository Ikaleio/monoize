import { useTranslation } from "react-i18next";
import { Braces, Plus, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { FieldError } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { MEDIA, modeOf, type Medium, type PriceMode } from "@/lib/price-sheet";
import { PriceEstimate } from "./PriceEstimate";
import { PriceRules } from "./PriceRules";
import { describePath } from "./price-conditions";
import { activePrices } from "./price-form";
import { PriceInput, RateFields } from "./RateFields";
import { MODE_LABELS } from "./shared";
import type { PriceEditor } from "./use-price-editor";

function MediaPrices({
  idPrefix,
  editor,
}: {
  idPrefix: string;
  editor: PriceEditor;
}) {
  const { t } = useTranslation();
  const { form, update, officialForm, errors } = editor;
  const shown = MEDIA.filter((medium) => form.media[medium]);
  const missing = MEDIA.filter((medium) => !form.media[medium]);
  const set = (medium: Medium, path: string, value: string) =>
    update({
      ...form,
      media: {
        ...form.media,
        [medium]: { ...form.media[medium], [path]: value },
      },
    });
  const remove = (medium: Medium) => {
    const { [medium]: _, ...media } = form.media;
    update({ ...form, media });
  };
  const officialSearch =
    officialForm?.mode === "per_token" &&
    officialForm.search !== form.search.trim();
  return (
    <section className="space-y-4">
      {shown.map((medium) => (
        <div key={medium} className="space-y-2">
          <div className="flex h-6 items-center justify-between">
            <h3 className="text-sm font-medium">{describePath(medium, t)}</h3>
            {medium !== "text" && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="size-7"
                aria-label={t("common.deleteItem", {
                  name: describePath(medium, t),
                })}
                onClick={() => remove(medium)}
              >
                <X />
              </Button>
            )}
          </div>
          <RateFields
            idPrefix={idPrefix}
            errorPrefix={`${medium}.`}
            medium={medium}
            amounts={form.media[medium] ?? {}}
            text={form.media.text ?? {}}
            official={
              officialForm?.mode === "per_token"
                ? (officialForm.media[medium] ?? {})
                : undefined
            }
            errors={errors}
            onChange={(path, value) => set(medium, path, value)}
          />
        </div>
      ))}
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div className="w-44">
          <PriceInput
            id={`${idPrefix}-search`}
            label={t("modelPricing.searchPrice")}
            value={form.search}
            placeholder={t("modelPricing.searchDefault")}
            error={errors.search}
            hint={
              officialSearch
                ? t("modelPricing.officialWas", {
                    price: `$${officialForm.search || "0"}`,
                  })
                : undefined
            }
            onChange={(search) => update({ ...form, search })}
          />
        </div>
        <div className="flex flex-wrap gap-2">
          {missing.map((medium) => (
            <Button
              key={medium}
              type="button"
              variant="outline"
              size="sm"
              onClick={() =>
                update({ ...form, media: { ...form.media, [medium]: {} } })
              }
            >
              <Plus aria-hidden="true" />
              {describePath(medium, t)}
            </Button>
          ))}
        </div>
      </div>
    </section>
  );
}

function PicturePrices({
  idPrefix,
  editor,
}: {
  idPrefix: string;
  editor: PriceEditor;
}) {
  const { form, update, officialForm, errors } = editor;
  return (
    <RateFields
      idPrefix={idPrefix}
      errorPrefix="image."
      medium="image"
      amounts={form.pictures}
      text={{}}
      official={
        officialForm?.mode === "per_image" ? officialForm.pictures : undefined
      }
      isPiece
      errors={errors}
      onChange={(path, value) =>
        update({ ...form, pictures: { ...form.pictures, [path]: value } })
      }
    />
  );
}

function JsonField({
  idPrefix,
  editor,
}: {
  idPrefix: string;
  editor: PriceEditor;
}) {
  const { t } = useTranslation();
  const id = `${idPrefix}-json`;
  const error = editor.errors.json;
  return (
    <div className="space-y-2">
      <Label htmlFor={id}>{t("modelPricing.json.title")}</Label>
      <Textarea
        id={id}
        className="min-h-72 font-mono text-xs"
        spellCheck={false}
        value={editor.json ?? ""}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? `${id}-error` : `${id}-hint`}
        onChange={(event) => editor.setJson(event.target.value)}
      />
      {error ? (
        <FieldError id={`${id}-error`}>{error}</FieldError>
      ) : (
        <p id={`${id}-hint`} className="text-xs text-muted-foreground">
          {t(
            editor.closeJson
              ? "modelPricing.json.hint"
              : "modelPricing.json.only",
          )}
        </p>
      )}
    </div>
  );
}

/** Everything that decides a charge. */
export function PriceFields({
  idPrefix,
  editor,
}: {
  idPrefix: string;
  editor: PriceEditor;
}) {
  const { t } = useTranslation();
  const { form, update, errors, json } = editor;
  const isPiece = form.mode === "per_image";
  const { media, rules } = activePrices(form);
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <Tabs
          className="min-w-fit flex-1"
          value={json === null ? form.mode : ""}
          onValueChange={(mode) => update({ ...form, mode: mode as PriceMode })}
        >
          <TabsList className="w-full max-md:h-11">
            {Object.entries(MODE_LABELS).map(([mode, label]) => (
              <TabsTrigger
                key={mode}
                value={mode}
                className="h-full flex-1"
                disabled={json !== null}
              >
                {t(label)}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <Button
          type="button"
          variant="outline"
          className="max-md:h-11"
          aria-pressed={json !== null}
          disabled={json !== null && !editor.closeJson}
          onClick={json === null ? editor.openJson : editor.closeJson}
        >
          <Braces aria-hidden="true" />
          {t(
            json === null
              ? "modelPricing.json.open"
              : "modelPricing.json.close",
          )}
        </Button>
      </div>
      {json !== null ? (
        <JsonField idPrefix={idPrefix} editor={editor} />
      ) : form.mode === "per_request" ? (
        <PriceInput
          id={`${idPrefix}-per-request`}
          label={t("modelPricing.fieldPerRequest")}
          value={form.perRequest}
          required
          placeholder="0.02"
          error={errors["per-request"]}
          onChange={(perRequest) => update({ ...form, perRequest })}
        />
      ) : (
        <>
          {isPiece ? (
            <PicturePrices idPrefix={idPrefix} editor={editor} />
          ) : (
            <MediaPrices idPrefix={idPrefix} editor={editor} />
          )}
          <PriceRules
            idPrefix={idPrefix}
            mode={isPiece ? "per_image" : "per_token"}
            rules={rules}
            base={media}
            errors={errors}
            onChange={(next) =>
              update({ ...form, [isPiece ? "pictureRules" : "rules"]: next })
            }
          />
        </>
      )}
      {(json !== null || form.mode !== "per_request") && (
        <PriceEstimate
          sheet={editor.validSheet}
          mode={json === null ? form.mode : modeOf(editor.validSheet)}
          media={MEDIA.filter((medium) =>
            json === null ? media[medium] : editor.validSheet?.[medium],
          )}
        />
      )}
    </>
  );
}
