import { api, DashboardApiError } from "@/lib/api";

export function supportsPasskeys() {
  const { hostname } = window.location;
  return (
    window.isSecureContext &&
    !hostname.includes(":") &&
    !/^\d+(\.\d+){3}$/.test(hostname) &&
    (window.location.protocol === "https:" || hostname === "localhost") &&
    typeof window.PublicKeyCredential?.parseCreationOptionsFromJSON === "function" &&
    typeof PublicKeyCredential.parseRequestOptionsFromJSON === "function" &&
    typeof PublicKeyCredential.prototype.toJSON === "function"
  );
}

async function promptForCredential(request: Promise<Credential | null>) {
  try {
    const credential = await request;
    if (credential instanceof PublicKeyCredential) return credential;
  } catch (error) {
    if (error instanceof DOMException) {
      if (error.name === "InvalidStateError") throw new DashboardApiError("passkey_exists", error.name);
      if (error.name === "SecurityError") throw new DashboardApiError("passkey_origin", error.name);
      if (error.name === "NotAllowedError" || error.name === "AbortError") {
        throw new DashboardApiError("passkey_cancelled", error.name);
      }
    }
  }
  throw new DashboardApiError("passkey_invalid", "Passkey verification failed");
}

export async function registerPasskey(name: string, password: string) {
  const { ticket, options } = await api.startPasskeyRegistration(name, password);
  const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(options);
  const credential = await promptForCredential(navigator.credentials.create({ publicKey }));
  return api.finishPasskeyRegistration(ticket, credential);
}

export async function signInWithPasskey(captchaToken: string) {
  const { ticket, options } = await api.startPasskeyLogin(captchaToken);
  const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(options);
  const credential = await promptForCredential(navigator.credentials.get({ publicKey }));
  return api.finishPasskeyLogin(ticket, credential);
}
