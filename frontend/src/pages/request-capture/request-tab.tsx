import { useTranslation } from "react-i18next";
import type {
  CaptureAttempt,
  CaptureCall,
  CaptureDetail,
  CaptureTransform,
  Json,
} from "@/lib/request-capture-types";
import { DiffView } from "./diff-view";
import type { History } from "./json-diff";
import { JsonPane } from "./json-tree";
import {
  EmptyNote,
  GapNotes,
  HeadersSection,
  SidePanel,
  type HeaderSide,
} from "./notices";
import { gapsOf } from "./timeline";

function Transforms({ transforms }: { transforms: CaptureTransform[] }) {
  const { t } = useTranslation();
  return (
    <div className="text-sm">
      <h3 className="font-medium">{t("capture.transforms.title")}</h3>
      {transforms.length === 0 ? (
        <p className="text-muted-foreground">{t("capture.transforms.none")}</p>
      ) : (
        <ol className="mt-1 flex flex-wrap gap-x-5 gap-y-1">
          {transforms.map(({ scope, transform, phase }, index) => (
            <li key={index} className="[overflow-wrap:anywhere]">
              <span className="font-mono text-xs">{transform}</span>{" "}
              <span className="text-xs text-muted-foreground">
                {t(`capture.transforms.scope.${scope}`, {
                  defaultValue: scope,
                })}{" "}
                · {t(`capture.transforms.phase.${phase}`)}
              </span>
            </li>
          ))}
        </ol>
      )}
    </div>
  );
}

function continuesResponse(body: Json): boolean {
  return (
    body !== null &&
    typeof body === "object" &&
    !Array.isArray(body) &&
    typeof body.previous_response_id === "string"
  );
}

/** Takes the bodies as they were sent, because the common form has another name for the field. */
function historyOf(client: Json, upstream: Json): History | null {
  const isContinued = continuesResponse(client);
  if (isContinued === continuesResponse(upstream)) return null;
  return isContinued ? "restored" : "held";
}

interface RequestTabProps {
  detail: CaptureDetail;
  attempt: CaptureAttempt | null;
  call: CaptureCall | null;
}

export function RequestTab({ detail, attempt, call }: RequestTabProps) {
  const { t } = useTranslation();
  const sent = detail.client_request;
  const clientGaps = gapsOf(detail, "client_request", null);
  const upstreamGaps = attempt ? gapsOf(detail, "upstream_request", call) : [];
  const client = sent ? (
    <JsonPane value={sent.body} />
  ) : (
    <EmptyNote>{t("capture.request.notRecorded")}</EmptyNote>
  );
  const headers: HeaderSide[] = [];
  if (sent)
    headers.push({ title: t("capture.side.client"), headers: sent.headers });
  if (call)
    headers.push({ title: t("capture.side.upstream"), headers: call.headers });

  return (
    <div className="space-y-4">
      {attempt ? <Transforms transforms={attempt.transforms} /> : null}
      <GapNotes gaps={[...clientGaps, ...upstreamGaps]} />
      {call?.compare?.form === "urp" ? (
        <p className="text-sm text-muted-foreground">
          {t("capture.request.commonForm")}
        </p>
      ) : null}
      {sent && call?.compare ? (
        <div className="overflow-clip rounded-lg border bg-card">
          <div className="hidden grid-cols-2 border-b bg-muted/30 text-sm font-medium md:grid">
            <h3 className="px-3 py-2">{t("capture.request.client")}</h3>
            <h3 className="border-l px-3 py-2">
              {t("capture.request.upstream")}
            </h3>
          </div>
          <DiffView
            client={call.compare.client}
            upstream={call.compare.upstream}
            history={historyOf(sent.body, call.body)}
          />
        </div>
      ) : attempt ? (
        <div className="grid items-start gap-4 md:grid-cols-2">
          <SidePanel title={t("capture.request.client")}>{client}</SidePanel>
          <SidePanel title={t("capture.request.upstream")}>
            {call ? (
              <JsonPane value={call.body} />
            ) : (
              <EmptyNote>
                {t(
                  upstreamGaps.length > 0
                    ? "capture.request.notRecorded"
                    : "capture.request.notSent",
                )}
              </EmptyNote>
            )}
          </SidePanel>
        </div>
      ) : (
        <>
          {detail.has_upstream && detail.is_complete ? (
            <p className="text-sm text-muted-foreground">
              {t("capture.request.noAttempt")}
            </p>
          ) : null}
          <SidePanel title={t("capture.request.client")}>{client}</SidePanel>
        </>
      )}
      {headers.length > 0 ? (
        <HeadersSection of="request" sides={headers} />
      ) : null}
    </div>
  );
}
