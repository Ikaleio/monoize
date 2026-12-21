import { useCallback, useRef, useState } from "react";
import type { FileUIPart, UIMessage } from "ai";
import { normalizePlaygroundImageSize } from "./image-size";
import { normalizePlaygroundImageQuality } from "./image-quality";
import { loadPlaygroundImage } from "./image-source";
import {
  cleanErrorMessage,
  REQUEST_ID_HEADER,
  type PlaygroundRequestFailure,
} from "./request-failure";

export interface ComposerAttachment {
  id: string;
  file: File;
  /** Data URL used both for previews and for chat-mode file parts. */
  url: string;
}

export interface ImageRequestInput {
  prompt: string;
  model: string;
  size: string;
  quality: string;
  group: string;
  apiKey: string | null;
  attachments: (ComposerAttachment | FileUIPart)[];
}

export interface ImageJobState {
  id: string;
  status: "pending" | "error";
  failure?: PlaygroundRequestFailure;
  input: ImageRequestInput;
}

/** Restorable hook state for the new-chat undo (PG-CMP5a). */
export interface ImageStateSnapshot {
  failedJob: ImageJobState | null;
  completedInputs: Map<string, ImageRequestInput>;
}

class ImageRequestError extends Error {
  readonly status: number | null;
  readonly requestId: string | null;

  constructor(message: string, status: number | null, requestId: string | null) {
    super(message);
    this.status = status;
    this.requestId = requestId;
  }
}

function imageFailure(error: unknown): PlaygroundRequestFailure {
  if (error instanceof ImageRequestError) {
    return { message: error.message, status: error.status, requestId: error.requestId };
  }
  return {
    message: error instanceof Error ? cleanErrorMessage(error.message) : "",
    status: null,
    requestId: null,
  };
}

interface ImageApiDataItem {
  b64_json?: string;
  url?: string;
  revised_prompt?: string;
  mime_type?: string;
  output_format?: string;
}

let seq = 0;
export function playgroundMessageId(): string {
  return `pg-${Date.now()}-${++seq}`;
}

export function buildImageGenerationBody(input: ImageRequestInput): string {
  const size = normalizePlaygroundImageSize(input.size);
  const quality = normalizePlaygroundImageQuality(input.quality);
  return JSON.stringify({
    model: input.model,
    prompt: input.prompt,
    n: 1,
    stream: true,
    ...(size ? { size } : {}),
    ...(quality !== "default" ? { quality } : {}),
  });
}

export function buildImageEditForm(
  input: Omit<ImageRequestInput, "attachments"> & { attachments: ComposerAttachment[] },
): FormData {
  const form = new FormData();
  form.set("model", input.model);
  form.set("prompt", input.prompt);
  form.set("n", "1");
  form.set("stream", "true");
  for (const attachment of input.attachments) {
    form.append("image", attachment.file, attachment.file.name || "reference.png");
  }
  const size = normalizePlaygroundImageSize(input.size);
  if (size) form.set("size", size);
  const quality = normalizePlaygroundImageQuality(input.quality);
  if (quality !== "default") form.set("quality", quality);
  return form;
}

async function readImageStream(response: Response): Promise<ImageApiDataItem[]> {
  const requestId = response.headers.get(REQUEST_ID_HEADER);
  // Protocol violations carry no upstream text; PG-CHAT2b renders the empty message.
  const malformed = () => new ImageRequestError("", null, requestId);
  if (!response.body || !response.headers.get("content-type")?.includes("text/event-stream")) {
    throw malformed();
  }
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  const items: ImageApiDataItem[] = [];
  let buffer = "";
  let sawDone = false;

  const readFrame = (frame: string) => {
    const data = frame
      .split(/\r?\n/)
      .filter((line) => line.startsWith("data:"))
      .map((line) => line.slice(5).replace(/^ /, ""))
      .join("\n");
    if (!data) return;
    if (data === "[DONE]") {
      sawDone = true;
      return;
    }
    let event: ImageApiDataItem & {
      type?: string;
      error?: { message?: string; code?: string };
    };
    try {
      event = JSON.parse(data);
    } catch {
      throw malformed();
    }
    if (event.type === "error" || event.error) {
      throw new ImageRequestError(
        event.error?.message || event.error?.code || "",
        null,
        requestId,
      );
    }
    if (event.type === "image_generation.completed" || event.type === "image_edit.completed") {
      if (!event.b64_json && !event.url) {
        throw malformed();
      }
      items.push({
        b64_json: event.b64_json,
        url: event.url,
        revised_prompt: event.revised_prompt,
        mime_type: event.mime_type,
        output_format: event.output_format,
      });
    }
  };

  try {
    while (!sawDone) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += value;
      let boundary: RegExpExecArray | null;
      while (!sawDone && (boundary = /\r?\n\r?\n/.exec(buffer))) {
        const frame = buffer.slice(0, boundary.index);
        buffer = buffer.slice(boundary.index + boundary[0].length);
        readFrame(frame);
      }
    }
    // Images streams can end at EOF after the last completed image, without [DONE].
    if (items.length === 0) throw malformed();
    return items;
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export async function requestImages(
  input: ImageRequestInput,
  signal: AbortSignal,
): Promise<ImageApiDataItem[]> {
  const authHeaders: Record<string, string> = input.apiKey
    ? { Authorization: `Bearer ${input.apiKey}` }
    : { "x-monoize-internal-source": "playground" };
  if (!input.apiKey && input.group.trim()) {
    authHeaders["x-monoize-playground-group"] = input.group.trim();
  }
  const internalCredentials = input.apiKey
    ? {}
    : ({ credentials: "include" } as const);
  let response: Response;
  if (input.attachments.length > 0) {
    const attachments = await Promise.all(
      input.attachments.map(async (attachment): Promise<ComposerAttachment> => {
        if ("file" in attachment) return attachment;
        const source = await loadPlaygroundImage(attachment.url, signal);
        return {
          id: playgroundMessageId(),
          file: new File(
            [source],
            attachment.filename || "reference.png",
            { type: attachment.mediaType },
          ),
          url: attachment.url,
        };
      }),
    );
    const form = buildImageEditForm({ ...input, attachments });
    response = await fetch("/api/v1/images/edits", {
      method: "POST",
      headers: authHeaders,
      ...internalCredentials,
      body: form,
      signal,
    });
  } else {
    response = await fetch("/api/v1/images/generations", {
      method: "POST",
      headers: {
        ...authHeaders,
        "Content-Type": "application/json",
      },
      ...internalCredentials,
      body: buildImageGenerationBody(input),
      signal,
    });
  }

  if (!response.ok) {
    let message = "";
    try {
      const body = await response.json();
      message = body.error?.message || body.error?.code || "";
    } catch {
      /* non-JSON error body */
    }
    throw new ImageRequestError(
      message,
      response.status,
      response.headers.get(REQUEST_ID_HEADER),
    );
  }

  return readImageStream(response);
}

function imageDataMime(item: ImageApiDataItem): string {
  const declared = item.mime_type?.trim().toLowerCase();
  if (declared?.startsWith("image/")) return declared.split(";")[0];
  switch (item.output_format) {
    case "jpeg":
    case "jpg":
      return "image/jpeg";
    case "webp":
      return "image/webp";
    case "png":
      return "image/png";
    default:
      return "image/png";
  }
}

function buildAssistantImageMessage(items: ImageApiDataItem[]): UIMessage {
  const revised = items
    .map((item) => item.revised_prompt)
    .filter((text): text is string => Boolean(text && text.trim()));
  return {
    id: playgroundMessageId(),
    role: "assistant",
    metadata: { playgroundImage: true },
    parts: [
      ...(revised.length > 0
        ? [{ type: "text" as const, text: revised.join("\n\n") }]
        : []),
      ...items.map((item) => {
        const mediaType = imageDataMime(item);
        return {
          type: "file" as const,
          mediaType,
          url: item.url ?? `data:${mediaType};base64,${item.b64_json ?? ""}`,
        };
      }),
    ],
  };
}

/**
 * Image generation/edit flow (playground.spec.md §7). The user message is
 * appended synchronously; the assistant result replaces an animated pending
 * placeholder rendered from `job`.
 */
export function usePlaygroundImages(appendMessage: (message: UIMessage) => void) {
  const [job, setJobState] = useState<ImageJobState | null>(null);
  const jobRef = useRef<ImageJobState | null>(null);
  const controllerRef = useRef<AbortController | null>(null);
  const completedInputsRef = useRef(new Map<string, ImageRequestInput>());

  const setJob = useCallback((next: ImageJobState | null) => {
    jobRef.current = next;
    setJobState(next);
  }, []);

  const run = useCallback(
    async (jobState: ImageJobState) => {
      const controller = new AbortController();
      controllerRef.current = controller;
      setJob({ ...jobState, status: "pending", failure: undefined });
      try {
        const items = await requestImages(jobState.input, controller.signal);
        const message = buildAssistantImageMessage(items);
        completedInputsRef.current.set(message.id, jobState.input);
        appendMessage(message);
        setJob(null);
      } catch (error) {
        if ((error as Error).name === "AbortError") {
          // PG-IMG7: aborting removes the placeholder without an error state.
          setJob(null);
          return;
        }
        setJob({
          ...jobState,
          status: "error",
          failure: imageFailure(error),
        });
      } finally {
        controllerRef.current = null;
      }
    },
    [appendMessage, setJob],
  );

  const generate = useCallback(
    (input: ImageRequestInput) => {
      appendMessage({
        id: playgroundMessageId(),
        role: "user",
        parts: [
          ...input.attachments.map((attachment): FileUIPart =>
            "file" in attachment
              ? {
                  type: "file",
                  mediaType: attachment.file.type || "image/png",
                  filename: attachment.file.name,
                  url: attachment.url,
                }
              : attachment,
          ),
          { type: "text" as const, text: input.prompt },
        ],
      });
      void run({ id: playgroundMessageId(), status: "pending", input });
    },
    [appendMessage, run],
  );

  const retry = useCallback(() => {
    const current = jobRef.current;
    if (current && current.status === "error") {
      void run(current);
    }
  }, [run]);

  const rerun = useCallback(
    (input: ImageRequestInput) => {
      void run({ id: playgroundMessageId(), status: "pending", input });
    },
    [run],
  );

  const regenerate = useCallback(
    (messageId: string): boolean => {
      const input = completedInputsRef.current.get(messageId);
      if (!input) return false;
      completedInputsRef.current.delete(messageId);
      void run({ id: playgroundMessageId(), status: "pending", input });
      return true;
    },
    [run],
  );

  const abort = useCallback(() => {
    controllerRef.current?.abort();
  }, []);

  const clear = useCallback(() => {
    controllerRef.current?.abort();
    setJob(null);
  }, [setJob]);

  const reset = useCallback(() => {
    controllerRef.current?.abort();
    completedInputsRef.current.clear();
    setJob(null);
  }, [setJob]);

  const snapshot = useCallback(
    (): ImageStateSnapshot => ({
      failedJob: jobRef.current?.status === "error" ? jobRef.current : null,
      completedInputs: new Map(completedInputsRef.current),
    }),
    [],
  );

  const restore = useCallback(
    (state: ImageStateSnapshot) => {
      completedInputsRef.current = new Map(state.completedInputs);
      setJob(state.failedJob);
    },
    [setJob],
  );

  return { job, generate, retry, regenerate, rerun, abort, clear, reset, snapshot, restore };
}
