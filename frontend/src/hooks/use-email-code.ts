import { useEffect, useRef, useState } from "react";
import { DashboardApiError } from "@/lib/api";

const CODE_TTL_MS = 10 * 60 * 1000;

interface StoredCodeState {
  sentTo: string;
  retryUntil: number;
  sentAt: number;
}

function readStored(key?: string): StoredCodeState | null {
  if (!key) return null;
  try {
    const raw = window.sessionStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<StoredCodeState>;
    if (
      typeof parsed.sentTo !== "string" ||
      typeof parsed.sentAt !== "number" ||
      Date.now() - parsed.sentAt > CODE_TTL_MS
    ) {
      window.sessionStorage.removeItem(key);
      return null;
    }
    return {
      sentTo: parsed.sentTo,
      retryUntil: typeof parsed.retryUntil === "number" ? parsed.retryUntil : 0,
      sentAt: parsed.sentAt,
    };
  } catch {
    return null;
  }
}

function writeStored(key: string | undefined, value: StoredCodeState | null) {
  if (!key) return;
  try {
    if (value) window.sessionStorage.setItem(key, JSON.stringify(value));
    else window.sessionStorage.removeItem(key);
  } catch {
    // Private browsing or quota errors must not block verification.
  }
}

function remainingSeconds(until: number): number {
  return until > Date.now() ? Math.ceil((until - Date.now()) / 1000) : 0;
}

export function useRetryAfter(initialUntil = 0) {
  const [until, setUntil] = useState(() =>
    initialUntil > Date.now() ? initialUntil : 0,
  );
  const [seconds, setSeconds] = useState(() => remainingSeconds(initialUntil));

  function start(delay: number): number {
    if (delay <= 0) return until;
    const next = Date.now() + delay * 1000;
    setSeconds(delay);
    setUntil(next);
    return next;
  }

  useEffect(() => {
    if (!until) return;
    function sync() {
      // Background tabs throttle timers. The deadline is absolute.
      const left = remainingSeconds(until);
      setSeconds(left);
      if (left <= 0) setUntil(0);
    }
    sync();
    const timer = window.setInterval(sync, 1000);
    document.addEventListener("visibilitychange", sync);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", sync);
    };
  }, [until]);

  return { seconds, until, start };
}

export function useEmailCode(email: string, storageKey?: string) {
  const address = email.trim().toLowerCase();
  const [initial] = useState(() => readStored(storageKey));
  const [sentTo, setSentTo] = useState(() => initial?.sentTo ?? "");
  const [code, setCode] = useState("");
  const [error, setError] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const retry = useRetryAfter(initial?.retryUntil ?? 0);
  const sent = !!address && sentTo === address;

  function fail(key: string) {
    setError(key);
    input.current?.focus();
    input.current?.select();
  }

  function validate() {
    const valid = /^\d{6}$/.test(code.trim());
    if (!valid) fail("apiErrors.email_code_required");
    return valid;
  }

  function sentCode(seconds: number) {
    const retryUntil = retry.start(seconds);
    setSentTo(address);
    setCode("");
    setError("");
    writeStored(storageKey, {
      sentTo: address,
      retryUntil,
      sentAt: Date.now(),
    });
    input.current?.focus();
  }

  function useExisting() {
    if (!address) return;
    setSentTo(address);
    setError("");
    writeStored(storageKey, {
      sentTo: address,
      retryUntil: retry.until,
      sentAt: Date.now(),
    });
  }

  function clearStored() {
    setSentTo("");
    setCode("");
    setError("");
    writeStored(storageKey, null);
  }

  function handleError(err: unknown) {
    if (!(err instanceof DashboardApiError)) return false;
    if (err.code === "email_rate_limited") {
      // A code from an earlier visit can still be used.
      const retryUntil = retry.start(err.retryAfterSeconds);
      setSentTo(address);
      writeStored(storageKey, {
        sentTo: address,
        retryUntil,
        sentAt: Date.now(),
      });
    } else if (!err.code.startsWith("email_code_")) return false;
    fail(`apiErrors.${err.code}`);
    return true;
  }

  return {
    sent,
    sentCode,
    useExisting,
    clearStored,
    code,
    setCode,
    error,
    setError,
    input,
    handleError,
    validate,
    seconds: sent ? retry.seconds : 0,
  };
}
