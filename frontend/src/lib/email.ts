/** Same rule as the backend `normalize_email` (dashboard-ui-layout.spec.md US6). */
export function isValidEmail(email: string): boolean {
  if (email.length > 254 || /\s/.test(email)) return false;
  const at = email.indexOf("@");
  if (at <= 0 || email.indexOf("@", at + 1) !== -1) return false;
  const domain = email.slice(at + 1);
  return domain.includes(".") && domain.split(".").every(Boolean);
}
