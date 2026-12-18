import {
  both,
  googleModes,
  responseModes,
  type Mode,
  type Obj,
  type Target,
} from "../contract";
import {
  generationRequest,
  type Interface,
  providerRequest,
  responsesTarget,
  route,
  same,
  variants,
} from "../examples";
import { claudeError, googleError, openaiError } from "./errors";
import { chatAPI } from "./chat";
import { geminiAPI } from "./gemini";
import { messagesAPI } from "./messages";
import { responsesAPI } from "./responses";

export interface Rejection {
  message: string;
  param?: string | null;
  code?: string | null;
  status?: number;
  type?: string;
  headers?: Record<string, string>;
  extra?: Obj;
}

export function rejected(
  id: string,
  covers: string,
  api: Interface,
  body: Obj,
  error: Rejection,
  options: {
    modes?: readonly Mode[];
    target?: Partial<Target>;
    note?: string;
  } = {},
) {
  const family = api.family;
  const model = String(body.model);
  const modes =
    options.modes ??
    (family === "gemini"
      ? googleModes
      : family === "responses"
        ? responseModes
        : both);
  const target = (mode: Mode) => {
    const base =
      family === "responses"
        ? responsesTarget(model, mode)
        : family === "chat"
          ? route("chat_completion", model, { dialect: "openai" })
          : route(family, model);
    return { ...base, ...options.target };
  };
  return variants(
    id,
    covers,
    modes,
    target,
    (mode) => {
      const { message, headers, status, type, code, param, extra } = error;
      const reply =
        family === "messages"
          ? claudeError(message, type, status, headers, extra)
          : family === "gemini"
            ? googleError(
                message,
                type,
                status,
                extra ? [extra] : undefined,
                headers,
              )
            : openaiError(
                mode,
                message,
                param,
                code,
                status,
                type,
                headers,
                extra,
              );
      const client = generationRequest(mode, api, { body });
      const upstream = providerRequest(client, api);
      return same(
        client,
        reply,
        mode === "json" ? undefined : { control: "rejected" },
        upstream,
      );
    },
    options.note,
  );
}

export function badChat(
  id: string,
  covers: string,
  body: Obj,
  param: string,
  message: string,
) {
  return rejected(id, covers, chatAPI, body, {
    param,
    message,
    code: "unsupported_value",
  });
}

export function badResponse(
  id: string,
  covers: string,
  body: Obj,
  param: string,
  message: string,
) {
  return rejected(id, covers, responsesAPI, body, { param, message });
}

export function badMessage(
  id: string,
  covers: string,
  body: Obj,
  message: string,
  api = messagesAPI(),
  code?: string,
) {
  return rejected(id, covers, api, body, {
    message,
    extra: code ? { details: { error_code: code } } : undefined,
  });
}

export function badGoogle(
  id: string,
  covers: string,
  body: Obj,
  message: string,
  api = geminiAPI,
) {
  return rejected(id, covers, api, body, { message });
}
