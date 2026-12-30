import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type {
  CaptureAnswer,
  CaptureAttempt,
  CaptureCall,
  CaptureDetail,
  CaptureFlow,
  CaptureGap,
} from "@/lib/request-capture-types";
import { EmptyNote, GapNote, HeadersSection, SidePanel } from "./notices";
import { TextValue } from "./text-value";
import { gapsOf, startsAsJson } from "./timeline";
import { TimelineView } from "./timeline-view";

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="space-y-1">
      <h4 className="text-xs font-medium text-muted-foreground">{title}</h4>
      {children}
    </div>
  );
}

function AnswerParts({
  answer,
  rendered,
}: {
  answer: CaptureAnswer;
  rendered: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="space-y-4 p-3 text-sm">
      {answer.reasoning ? (
        <Part title={t("capture.answer.reasoning")}>
          <div className="border-l-2 pl-3 text-muted-foreground">
            <TextValue value={answer.reasoning} whole rendered={rendered} />
          </div>
        </Part>
      ) : null}
      <Part title={t("capture.answer.text")}>
        {answer.text === "" ? (
          <p className="text-muted-foreground">{t("capture.answer.noText")}</p>
        ) : (
          <TextValue
            value={answer.text}
            whole
            json={startsAsJson(answer.text)}
            rendered={rendered}
          />
        )}
      </Part>
      {answer.tool_calls.length > 0 ? (
        <Part title={t("capture.answer.tools")}>
          <ul className="space-y-2">
            {answer.tool_calls.map((tool, index) => (
              <li
                key={index}
                className="rounded-md bg-muted/50 px-2.5 py-2 font-mono text-xs"
              >
                <span className="block font-medium [overflow-wrap:anywhere]">
                  {tool.name}
                </span>
                <TextValue value={tool.arguments} json />
              </li>
            ))}
          </ul>
        </Part>
      ) : null}
      <Part title={t("capture.answer.finish")}>
        <span className="font-mono text-xs">{answer.finish_reason ?? "—"}</span>
      </Part>
    </div>
  );
}

interface AnswerPanelProps {
  title: string;
  flow: CaptureFlow;
  gaps: CaptureGap[];
  complete: boolean;
  rendered: boolean;
}

function AnswerPanel({
  title,
  flow,
  gaps,
  complete,
  rendered,
}: AnswerPanelProps) {
  const { t } = useTranslation();
  const partial = gaps.length > 0 || !complete;
  const empty = flow.frames.length === 0;
  return (
    <SidePanel
      title={title}
      aside={
        flow.status === null ? null : (
          <span className="font-mono text-xs tabular-nums text-muted-foreground">
            HTTP {flow.status}
          </span>
        )
      }
    >
      {gaps.map((gap, index) => (
        <GapNote key={index} gap={gap} className="border-x-0 border-t-0" />
      ))}
      {flow.answer ? (
        <>
          {partial ? (
            <p className="px-3 pt-3 text-xs text-warning-foreground">
              {t("capture.answer.partial")}
            </p>
          ) : null}
          <AnswerParts answer={flow.answer} rendered={rendered} />
        </>
      ) : (
        <EmptyNote>
          {t(
            empty
              ? partial
                ? "capture.answer.notRecorded"
                : "capture.answer.nothing"
              : "capture.answer.undecodable",
          )}
        </EmptyNote>
      )}
    </SidePanel>
  );
}

interface ResponseTabProps {
  detail: CaptureDetail;
  attempt: CaptureAttempt | null;
  call: CaptureCall | null;
  /** Shows the answers as Markdown. */
  rendered: boolean;
}

export function ResponseTab({
  detail,
  attempt,
  call,
  rendered,
}: ResponseTabProps) {
  const { t } = useTranslation();
  const client = (
    <AnswerPanel
      title={t("capture.answer.toClient")}
      flow={detail.client_response}
      gaps={gapsOf(detail, "client_response", null)}
      complete={detail.is_complete}
      rendered={rendered}
    />
  );
  return (
    <div className="space-y-4">
      {attempt ? (
        <div className="grid items-start gap-4 md:grid-cols-2">
          {call ? (
            <AnswerPanel
              title={t("capture.answer.fromUpstream")}
              flow={call.response}
              gaps={gapsOf(detail, "upstream_response", call)}
              complete={detail.is_complete}
              rendered={rendered}
            />
          ) : (
            <SidePanel title={t("capture.answer.fromUpstream")}>
              <EmptyNote>
                {t(
                  gapsOf(detail, "upstream_request", null).length > 0
                    ? "capture.request.notRecorded"
                    : "capture.request.notSent",
                )}
              </EmptyNote>
            </SidePanel>
          )}
          {client}
        </div>
      ) : (
        client
      )}
      <HeadersSection
        of="response"
        sides={[
          ...(call
            ? [
                {
                  title: t("capture.side.upstream"),
                  headers: call.response.headers,
                },
              ]
            : []),
          {
            title: t("capture.side.client"),
            headers: detail.client_response.headers,
          },
        ]}
      />
      <TimelineView
        key={call?.number ?? 0}
        detail={detail}
        call={call}
        twoSides={attempt !== null}
      />
    </div>
  );
}
