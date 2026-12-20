import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import useSWR from "swr";
import { ArrowLeft, Check, RotateCcw, Search } from "lucide-react";
import { toast } from "sonner";
import { api, type RuntimeSettings, type RuntimeValue } from "@/lib/api";
import { cn } from "@/lib/utils";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { SettingsBody } from "@/components/settings/settings-layout";
import { SettingsPageSkeleton } from "@/components/settings/settings-skeleton";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { QueryError } from "@/components/ui/query-error";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Input } from "@/components/ui/input";
import { Card } from "@/components/ui/card";

const groups = {
  resources: [
    "memory_",
    "worker_threads",
    "max_blocking_threads",
    "storage",
    "payload_memory_",
  ],
  websocket: ["responses_ws_"],
  pool: ["responses_pool_", "response_history_"],
  network: [
    "http_",
    "payload_spool_",
    "upstream_",
    "metrics_path",
    "trusted_proxy_",
    "log_filter",
  ],
  image: ["image_transform_"],
  scripts: ["custom_js_"],
  logs: ["request_log_", "request_capture_", "last_used_"],
  routing: ["channel_", "provider_", "api_key_", "balance_", "session_"],
  access: ["cap_", "recharge_"],
  nodes: ["node_", "primary_", "replica_", "metering_", "config_poll_"],
};
type Group = keyof typeof groups;
const categories = Object.keys(groups) as Group[];
const units = ["B", "KiB", "MiB", "GiB", "TiB"];
const scale = (unit: number) => 1024 ** unit;
function byteUnit(value: number) {
  return value === 0
    ? 2
    : units.reduce((best, _, i) => (value % scale(i) === 0 ? i : best), 0);
}
function suffix(key: string) {
  if (/_sec(ond)?s$/.test(key)) return "s";
  return key.endsWith("_ms") ? "ms" : "";
}
function display(key: string, value: RuntimeValue) {
  if (typeof value === "number" && key.endsWith("_bytes")) {
    const unit = byteUnit(value);
    return String(value / scale(unit)) + " " + units[unit];
  }
  return String(value ?? "") + " " + suffix(key);
}

type Changes = Record<string, RuntimeValue>;

type SettingProps = {
  data: RuntimeSettings;
  name: string;
  value: RuntimeValue;
  changed: boolean;
  onChange: (v: RuntimeValue) => void;
};

function SettingInput({
  data,
  name,
  value,
  onChange,
  changed,
  invalid,
  unit,
  setUnit,
}: SettingProps & {
  invalid: boolean;
  unit: number;
  setUnit: (unit: number) => void;
}) {
  const { t } = useTranslation();
  const bounds = data.bounds[name];
  const bytes = name.endsWith("_bytes");
  const secret = data.secrets.includes(name);
  const configured = data.configured.includes(name);
  const label = t("runtime." + name);
  const def = data.defaults[name];
  const factor = scale(unit);
  if (name === "storage" || name === "node_role") {
    const storage = name === "storage";
    const modes = storage
      ? ["auto", "memory", "tempdir"]
      : ["primary", "replica"];
    return (
      <Select value={String(value)} onValueChange={onChange}>
        <SelectTrigger id={name} className="min-w-0 flex-1">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {modes.map((mode) => (
            <SelectItem
              key={mode}
              value={mode}
              disabled={data.sqlite && mode === "replica"}
            >
              {t("runtime." + (storage ? "storage_" : "") + mode)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    );
  }
  return bounds ? (
    <>
      <Input
        id={name}
        className="min-w-0 flex-1 text-right tabular-nums"
        type="number"
        step={bytes ? "any" : "1"}
        min={bounds[0] / factor}
        max={bounds[1] / factor}
        aria-invalid={invalid}
        value={value === "" ? "" : Number(value) / factor}
        onChange={(e) =>
          onChange(e.target.value === "" ? "" : e.target.valueAsNumber * factor)
        }
      />
      {bytes ? (
        <Select
          value={String(unit)}
          onValueChange={(value) => setUnit(Number(value))}
        >
          <SelectTrigger
            aria-label={label + " · " + t("runtime.unit")}
            className="w-[5.5rem] shrink-0 gap-2 px-3"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="min-w-[5.5rem]">
            {units.map((unit, i) => (
              <SelectItem key={unit} value={String(i)}>
                {unit}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        suffix(name) && (
          <span className="text-xs text-muted-foreground">{suffix(name)}</span>
        )
      )}
    </>
  ) : (
    <Input
      id={name}
      className="min-w-0 flex-1"
      type={secret ? "password" : "text"}
      autoComplete={secret ? "new-password" : "off"}
      value={value ?? ""}
      spellCheck={false}
      placeholder={
        secret && configured && !(changed && value === null)
          ? "••••••••"
          : String(def)
      }
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

function Setting(props: SettingProps) {
  const { data, name, value, changed, onChange } = props;
  const { t } = useTranslation();
  const secret = data.secrets.includes(name);
  const configured = data.configured.includes(name);
  const bytes = name.endsWith("_bytes");
  const def = data.defaults[name];
  const [unit, setUnit] = useState(() => (bytes ? byteUnit(Number(value)) : 0));
  const bounds = data.bounds[name];
  const numeric = Boolean(bounds);
  const label = t("runtime." + name);
  const invalid =
    numeric &&
    (typeof value !== "number" ||
      !Number.isSafeInteger(value) ||
      value < bounds[0] ||
      value > bounds[1]);
  const env =
    name === "log_filter" ? "RUST_LOG" : "MONOIZE_" + name.toUpperCase();
  const reset = secret ? null : def;
  const effective = data.effective?.[name];
  const automatic = numeric && def === 0 && name !== "http_body_max_bytes";
  const hint = secret
    ? t(
        changed && value === null
          ? "runtime.removing"
          : configured
            ? "runtime.kept"
            : "runtime.unset",
      )
    : automatic
      ? "runtime.autoDetect"
      : name === "http_body_max_bytes"
        ? "runtime.automatic"
        : def === ""
          ? "runtime.optional"
          : "";
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-5 gap-y-2 p-4 sm:px-5">
      <div className="min-w-0 flex-[1_1_16rem]">
        <label
          htmlFor={name}
          title={env}
          className="flex items-center gap-2 text-sm font-medium"
        >
          {label}
          {changed && (
            <span
              aria-label={t("runtime.modified")}
              className="size-1.5 rounded-full bg-primary"
            />
          )}
        </label>
        <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
          {secret
            ? hint
            : hint
              ? t(hint)
              : t("runtime.default", { value: display(name, def) })}
          {automatic && !changed && value === 0 && effective != null && (
            <span className="ml-1 tabular-nums">
              {t("runtime.resolved", { value: display(name, effective) })}
            </span>
          )}
          {invalid && (
            <span className="block text-destructive">
              {t("runtime.range", {
                min: display(name, bounds[0]),
                max: display(name, bounds[1]),
              })}
            </span>
          )}
        </p>
      </div>
      <div
        className={cn(
          "flex w-full min-w-0 items-center gap-2",
          numeric ? "sm:w-60" : "sm:w-80",
        )}
      >
        <SettingInput
          {...props}
          invalid={invalid}
          unit={unit}
          setUnit={setUnit}
        />
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="text-muted-foreground"
          title={t(secret ? "runtime.clear" : "runtime.reset")}
          aria-label={
            label + " · " + t(secret ? "runtime.clear" : "runtime.reset")
          }
          disabled={secret ? !configured && !value : value === def}
          onClick={() => {
            onChange(reset);
            if (bytes) setUnit(byteUnit(Number(def)));
          }}
        >
          <RotateCcw />
        </Button>
      </div>
    </div>
  );
}

function ResourceNavigation({
  group,
  visible,
  onSelect,
}: {
  group: Group | "";
  visible: (id: Group) => string[];
  onSelect: (id: Group) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <Select value={group} onValueChange={(value) => onSelect(value as Group)}>
        <SelectTrigger
          className="md:hidden"
          aria-label={t("settings.categoryRailLabel")}
        >
          <SelectValue placeholder={t("settings.categoryRailLabel")} />
        </SelectTrigger>
        <SelectContent>
          {categories.map((id) => (
            <SelectItem key={id} value={id}>
              {t("runtime." + id)} · {visible(id).length}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <nav className="hidden gap-1 overflow-x-auto md:flex [@container(min-width:56rem)]:flex-col">
        {categories.map((id) => (
          <button
            key={id}
            type="button"
            onClick={() => onSelect(id)}
            aria-current={id === group ? "page" : undefined}
            className="flex shrink-0 items-center justify-between gap-3 rounded-md px-3 py-2 text-left text-sm text-muted-foreground hover:bg-muted/60 aria-[current=page]:bg-muted aria-[current=page]:font-medium aria-[current=page]:text-foreground"
          >
            {t("runtime." + id)}
            <span className="text-xs tabular-nums">{visible(id).length}</span>
          </button>
        ))}
      </nav>
    </>
  );
}

export default function RuntimeSettingsPage() {
  const { t } = useTranslation();
  const [node, setNode] = useState("");
  const [target, setTarget] = useState("");
  const [group, setGroup] = useState<Group>("resources");
  const [search, setSearch] = useState("");
  const [draft, setDraft] = useState<Changes>({});
  const [base, setBase] = useState<RuntimeSettings | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState("");
  const {
    data: remote,
    error,
    mutate,
    isValidating,
  } = useSWR(["runtime-settings", node], () => api.getRuntimeSettings(node));
  const data = base ?? remote;
  const edited = Object.keys(draft);
  const dirty = edited.length > 0;
  const guard = useUnsavedChangesGuard(dirty);
  if (!data)
    return (
      <PageWrapper>
        {error ? (
          <QueryError onRetry={() => mutate()} retrying={isValidating} />
        ) : (
          <SettingsPageSkeleton />
        )}
      </PageWrapper>
    );
  const q = search.trim().toLowerCase();
  const names = Object.keys(data.values);
  const visible = (id: Group) =>
    names.filter(
      (key) =>
        groups[id].some((p) => key.startsWith(p)) &&
        (!q ||
          (
            "monoize_" +
            key +
            " " +
            t("runtime." + key) +
            " " +
            t("runtime." + id) +
            (key === "log_filter" ? " rust_log" : "")
          )
            .toLowerCase()
            .includes(q)),
    );
  const invalid = edited.find((key) => {
    const v = draft[key];
    const range = data.bounds[key];
    return (
      range &&
      (typeof v !== "number" ||
        !Number.isSafeInteger(v) ||
        v < range[0] ||
        v > range[1])
    );
  });
  const discard = () => {
    setDraft({});
    setBase(null);
    setMessage("");
  };
  const update = (key: string, value: RuntimeValue) => {
    const next = { ...draft, [key]: value };
    if (
      data.secrets.includes(key)
        ? value === "" || (!data.configured.includes(key) && value === null)
        : value === data.values[key]
    )
      delete next[key];
    setBase(Object.keys(next).length ? data : null);
    setDraft(next);
    setMessage("");
  };
  const save = async () => {
    if (!dirty || invalid || saving) return;
    setSaving(true);
    const publicChanges = Object.fromEntries(
      Object.entries(draft).filter(([k]) => !data.secrets.includes(k)),
    );
    try {
      await mutate(api.updateRuntimeSettings(data, draft), {
        optimisticData: {
          ...data,
          values: { ...data.values, ...publicChanges },
        },
        rollbackOnError: true,
        revalidate: false,
      });
      discard();
      toast.success(t("runtime.saved"));
    } catch (err) {
      setMessage(err instanceof Error ? err.message : t("runtime.failed"));
    } finally {
      setSaving(false);
    }
  };
  const changedElsewhere =
    base && remote && base.revision !== remote.revision && !saving;
  return (
    <PageWrapper className="flex min-w-0 flex-col gap-2 md:gap-5">
      {guard}
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("runtime.apply")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("runtime.confirm")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction onClick={save}>
              {t("runtime.apply")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <Link
        to="/dashboard/admin-settings"
        className="inline-flex w-fit items-center gap-2 text-sm text-muted-foreground hover:text-foreground"
      >
        <ArrowLeft size={15} />
        {t("settings.title")}
      </Link>
      <PageHeader
        title={t("runtime.title")}
        description={t("runtime.description")}
      />
      <SettingsBody
        aside={
          <>
            {!data.sqlite && (
              <>
                <Select
                  value={data.node}
                  disabled={dirty || saving}
                  onValueChange={setNode}
                >
                  <SelectTrigger
                    aria-label={t("runtime.nodes")}
                    className="min-w-0 gap-2 [&>svg]:shrink-0"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {[...new Set([data.local, ...data.nodes, data.node])].map(
                      (id) => (
                        <SelectItem key={id} value={id}>
                          {id}
                        </SelectItem>
                      ),
                    )}
                  </SelectContent>
                </Select>
                <details>
                  <summary className="cursor-pointer text-xs text-muted-foreground">
                    {t("runtime.addNode")}
                  </summary>
                  <form
                    className="mt-2 flex gap-1"
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (!dirty && target.trim()) {
                        setNode(target.trim());
                        setTarget("");
                        setGroup("nodes");
                        setSearch("");
                      }
                    }}
                  >
                    <Input
                      disabled={dirty}
                      aria-label={t("runtime.addNode")}
                      placeholder="host@0.0.0.0:8080"
                      value={target}
                      onChange={(e) => setTarget(e.target.value)}
                    />
                    <Button
                      disabled={dirty || !target.trim()}
                      variant="outline"
                      size="icon"
                      aria-label={t("common.create")}
                    >
                      <Check />
                    </Button>
                  </form>
                </details>
              </>
            )}
            <div className="relative">
              <Search className="absolute left-3 top-3 size-3.5 text-muted-foreground" />
              <Input
                type="search"
                placeholder={t("runtime.search")}
                aria-label={t("runtime.search")}
                className="pl-9"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
            <ResourceNavigation
              group={q ? "" : group}
              visible={visible}
              onSelect={(id) => {
                setGroup(id);
                setSearch("");
              }}
            />
          </>
        }
      >
        {categories
          .filter((id) => q || id === group)
          .map((id) => {
            const keys = visible(id);
            return keys.length ? (
              <section key={id} className="space-y-3">
                <h2 className="font-display text-lg font-semibold">
                  {t("runtime." + id)}
                </h2>
                <p className="text-sm text-muted-foreground">
                  {t("runtime." + id + "Hint")}
                </p>
                <Card className="gap-0 divide-y py-0">
                  <fieldset className="min-w-0 divide-y" disabled={saving}>
                    {keys.map((key) => (
                      <Setting
                        key={data.node + key}
                        data={data}
                        name={key}
                        changed={key in draft}
                        value={key in draft ? draft[key] : data.values[key]}
                        onChange={(value) => update(key, value)}
                      />
                    ))}
                  </fieldset>
                </Card>
              </section>
            ) : null;
          })}
        {q && categories.every((id) => !visible(id).length) && (
          <p className="py-12 text-center text-sm text-muted-foreground">
            {t("runtime.empty")}
          </p>
        )}
      </SettingsBody>
      {dirty && (
        <div className="sticky bottom-3 z-10 rounded-xl border bg-background p-3 shadow-md">
          {(message || changedElsewhere || invalid) && (
            <p
              className="mb-2 break-words text-sm text-destructive"
              role="alert"
            >
              {changedElsewhere
                ? t("runtime.stale")
                : invalid
                  ? t("runtime." + invalid) + " · " + t("runtime.failed")
                  : message}
            </p>
          )}
          <div className="flex flex-wrap items-center justify-end gap-2">
            <span className="mr-auto text-sm font-medium">
              {t("runtime.changes", { count: edited.length })}
            </span>
            <Button
              variant="outline"
              disabled={saving}
              onClick={() => {
                discard();
                void mutate();
              }}
            >
              {t("common.cancel")}
            </Button>
            <Button
              disabled={Boolean(invalid || changedElsewhere) || saving}
              onClick={() => {
                if (
                  draft.node_role ||
                  draft.request_log_spool_dir ||
                  draft.replica_metering_spool_dir
                )
                  setConfirming(true);
                else void save();
              }}
            >
              {saving ? t("common.loading") : t("runtime.apply")}
            </Button>
          </div>
        </div>
      )}
    </PageWrapper>
  );
}
