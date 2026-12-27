/**
 * Keeps a dialog open unless its own overlay was pressed. Radix reports a tap only after its
 * click, and by then a layer above can be gone. Its button would count as outside of this dialog.
 */
export function keepUnlessOwnOverlay(event: Event, overlay: Element | null) {
  if (event.target !== overlay) event.preventDefault();
}
