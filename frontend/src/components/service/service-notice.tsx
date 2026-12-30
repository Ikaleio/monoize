import { useState } from "react";
import { Loader2 } from "lucide-react";
import { Link, useLocation } from "react-router-dom";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { StatusAlert } from "@/components/ui/status";
import {
  PROVIDERS,
  useServiceState,
  type ServiceAction,
  type ServiceState,
} from "./service-state";

function NoticeAction({ action }: { action: ServiceAction }) {
  const look = {
    variant: "outline",
    size: "sm",
    className: "text-foreground",
  } as const;
  if ("to" in action)
    return (
      <Button asChild {...look}>
        <Link to={action.to} state={action.state}>
          {action.label}
        </Link>
      </Button>
    );
  return (
    <Button type="button" disabled={action.busy} onClick={action.run} {...look}>
      {action.busy && <Loader2 className="animate-spin" aria-hidden />}
      {action.label}
    </Button>
  );
}

/** One problem and the one thing to do about it, in the form of `QueryError`. */
function Notice({ variant, reason, action }: ServiceState) {
  const body = (
    <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
      <span className="min-w-0 flex-1 basis-40 [overflow-wrap:anywhere]">
        {reason}
      </span>
      {action && <NoticeAction action={action} />}
    </AlertDescription>
  );
  return (
    // The page below keeps room for its scrollbar, and the edges have to line up.
    <div className="mb-4 shrink-0 overflow-hidden px-3 scrollbar-gutter-stable md:px-6 lg:px-8">
      <div className="mx-auto w-full max-w-6xl">
        {variant === "warning" ? (
          <StatusAlert variant="warning" className="py-3">
            {body}
          </StatusAlert>
        ) : (
          <Alert
            variant={variant === "destructive" ? "destructive" : "default"}
            className="py-3"
          >
            {body}
          </Alert>
        )}
      </div>
    </div>
  );
}

/** What is wrong with the service, above every page until it is fixed. */
export function ServiceNotice() {
  const { pathname } = useLocation();
  const state = useServiceState();
  const [shown, setShown] = useState(false);
  if (!state) return null;
  const { action } = state;
  // A restart that this notice asked for is followed here. Any other is over in a moment.
  const restarting = action?.kind === "restart" && action.busy;
  const wanted = restarting
    ? shown
    : state.variant !== "success" &&
      // The Providers page says this itself, with the button to add one.
      !(action?.kind === "add" && pathname === PROVIDERS);
  if (wanted !== shown) setShown(wanted);
  return wanted && <Notice {...state} />;
}
