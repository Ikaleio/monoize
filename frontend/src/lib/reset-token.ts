// Run before the router snapshots location, even when the page chunk is still loading.
let pending = "";
if (/^\/reset-password\/?$/.test(location.pathname) && location.hash) {
  pending = new URLSearchParams(location.hash.slice(1)).get("token") ?? "";
  history.replaceState(history.state, "", location.pathname + location.search);
}

export function initialResetToken() {
  return pending;
}

export function clearResetToken() {
  pending = "";
}
