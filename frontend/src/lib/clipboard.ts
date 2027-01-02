function saveSelection(active: Element | null) {
  const selection = document.getSelection();
  const ranges = Array.from({ length: selection?.rangeCount ?? 0 }, (_, i) =>
    selection!.getRangeAt(i).cloneRange(),
  );
  const control =
    active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement
      ? active
      : null;
  const start = control?.selectionStart;
  const end = control?.selectionEnd;
  const direction = control?.selectionDirection;

  return () => {
    if (active instanceof HTMLElement && active.isConnected) {
      active.focus({ preventScroll: true });
    }
    if (control && start != null && end != null) {
      control.setSelectionRange(start, end, direction ?? undefined);
    } else if (selection) {
      selection.removeAllRanges();
      for (const range of ranges) selection.addRange(range);
    }
  };
}

function copySelection(text: string) {
  if (typeof document.execCommand !== "function") return false;
  const active = document.activeElement;
  const restore = saveSelection(active);
  // Radix traps focus inside the current dialog or menu.
  const scope = active?.closest(
    '[role="dialog"], [role="alertdialog"], [role="menu"], dialog[open]',
  );
  const field = document.createElement("textarea");
  field.className = "sr-only";
  field.tabIndex = -1;
  field.readOnly = true;
  field.value = text;
  (scope ?? document.body).append(field);
  try {
    field.focus({ preventScroll: true });
    if (document.activeElement !== field) return false;
    field.select();
    return document.execCommand("copy");
  } finally {
    field.remove();
    restore();
  }
}

/** Keep the LAN fallback synchronous with the click. Respect explicit permission denials. */
export async function writeClipboard(text: string): Promise<boolean> {
  try {
    if (!navigator.clipboard?.writeText) return copySelection(text);
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
