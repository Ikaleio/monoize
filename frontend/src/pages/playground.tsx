import { useContext, useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCcw, SquarePen, X } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { PageHeader } from "@/components/ui/page-header";
import { MobileHeaderContext } from "@/lib/dashboard-scroll";
import { Composer } from "@/components/playground/composer";
import { MessageList } from "@/components/playground/message-list";
import { RequestFailureMessage } from "@/components/playground/request-failure-message";
import { InlineTargets } from "@/components/playground/target-picker";
import { useTargetPanel } from "@/components/playground/use-target-panel";
import { useComposerInput } from "@/components/playground/use-composer-input";
import { usePlaygroundChat } from "@/components/playground/use-playground-chat";
import { usePlaygroundRouting } from "@/components/playground/use-playground-routing";
import { usePlaygroundSession } from "@/components/playground/session";

function PlaygroundHeader({ onNew }: { onNew?: () => void }) {
  const { t } = useTranslation();
  const mobile = useContext(MobileHeaderContext);
  const action = onNew && (
    <Button
      variant={mobile ? "ghost" : "outline"}
      size="sm"
      onClick={onNew}
      className="gap-1.5 text-muted-foreground hover:text-foreground"
    >
      <SquarePen aria-hidden />
      {t("playground.newChat")}
    </Button>
  );
  if (mobile)
    return <PageHeader title={t("nav.playground")} actions={action} />;
  return (
    <>
      <h1 className="sr-only">{t("nav.playground")}</h1>
      {action && (
        <div className="absolute right-0 top-0 z-10 rounded-md bg-background">
          {action}
        </div>
      )}
    </>
  );
}

// Mobile browsers can shrink only the visual viewport while the keyboard is open.
function useVisibleHeight() {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const viewport = window.visualViewport;
    const page = ref.current;
    if (!viewport || !page) return;
    const resize = () => {
      if (viewport.scale === 1)
        page.style.setProperty("--playground-height", `${viewport.height}px`);
    };
    resize();
    viewport.addEventListener("resize", resize);
    return () => viewport.removeEventListener("resize", resize);
  }, []);
  return ref;
}

export function PlaygroundPage() {
  const { t } = useTranslation();
  const { session } = usePlaygroundSession();
  const input = useComposerInput(session);
  const routing = usePlaygroundRouting(session);
  const panel = useTargetPanel();
  const messageField = useRef<HTMLTextAreaElement>(null);
  const chat = usePlaygroundChat(session, routing, panel, messageField);
  const target = { session, routing, panel, messageField };
  const undo = useRef<string | number | null>(null);
  const page = useVisibleHeight();

  function newChat() {
    const restore = chat.reset();
    undo.current = toast(t("playground.newChatStarted"), {
      position: "top-center",
      duration: 5000,
      action: {
        label: t("playground.undo"),
        onClick: () => {
          undo.current = null;
          restore();
        },
      },
    });
  }

  useEffect(() => {
    if (!chat.empty) return;
    return () => {
      if (undo.current !== null) toast.dismiss(undo.current);
      undo.current = null;
    };
  }, [chat.empty]);

  return (
    <div
      ref={page}
      className="relative flex h-[calc(var(--playground-height,100dvh)-5.75rem)] min-w-0 flex-col md:h-[calc(var(--playground-height,100dvh)-5.5rem)] lg:h-[calc(var(--playground-height,100dvh)-3rem)]"
      {...input.dropTarget}
    >
      <PlaygroundHeader onNew={chat.empty ? undefined : newChat} />
      {chat.empty ? (
        <div className="mx-auto flex min-h-0 w-full max-w-4xl flex-1 flex-col justify-center pb-3">
          <InlineTargets {...target} />
          <p className="text-center text-sm text-muted-foreground md:hidden">
            {t("playground.greetingHint")}
          </p>
        </div>
      ) : (
        <MessageList {...chat.list} />
      )}
      {chat.failure && (
        <div className="mx-auto mb-2 flex w-full max-w-4xl shrink-0 items-center gap-2 rounded-xl border border-error-border bg-error-soft px-3 py-2">
          <RequestFailureMessage
            failure={chat.failure}
            className="max-h-28 min-w-0 flex-1 overflow-y-auto break-words scrollbar-gutter-stable"
          />
          <Button
            variant="outline"
            size="sm"
            onClick={() => chat.regenerate()}
            disabled={!chat.canDispatch}
          >
            <RefreshCcw aria-hidden />
            {t("playground.retry")}
          </Button>
          <Button
            variant="ghost"
            size="icon"
            onClick={chat.clearError}
            aria-label={t("playground.dismiss")}
          >
            <X aria-hidden />
          </Button>
        </div>
      )}
      <div className="mx-auto w-full max-w-4xl shrink-0">
        <Composer
          {...target}
          input={input.composer}
          onSend={chat.send}
          onStop={chat.stop}
          canDispatch={chat.canDispatch}
          busy={chat.busy}
          pictures={chat.pictures}
          removePicture={chat.removePicture}
        />
      </div>
    </div>
  );
}
