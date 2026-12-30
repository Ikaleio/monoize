import type { UIMessageChunk } from "ai";
import { readEventBlocks, type EventBlock } from "@/lib/event-stream";
import { playgroundMessageId, type AnswerMetadata } from "./message-operations";

export type ReasoningPartKind = "content" | "summary";
export function reasoningPartKind(id?: string): ReasoningPartKind {
  return id?.startsWith("content:") ? "content" : "summary";
}

interface ResponseEvent {
  type: string;
  delta?: string;
  item_id?: string;
  output_index?: number;
  partial_image_b64?: string;
  output_format?: string;
  item?: { type: string; id?: string; result?: string; output_format?: string };
  response?: {
    error?: { message?: string; code?: string } | string;
    incomplete_details?: { reason?: string };
  };
  error?: { message?: string; code?: string } | string;
  message?: string;
  code?: string;
}

function imagePart(result: string, id: string, format?: string) {
  const mediaType = result.startsWith("data:image/")
    ? result.slice(5).split(";", 1)[0]
    : result.startsWith("/9j/")
      ? "image/jpeg"
      : result.startsWith("UklGR")
        ? "image/webp"
        : `image/${format || "png"}`;
  return {
    type: "file" as const,
    mediaType,
    url: result.startsWith("data:")
      ? result
      : `data:${mediaType};base64,${result}`,
    providerMetadata: { openai: { itemId: id } },
  };
}

class ResponseParts {
  private current?: { type: "text" | "reasoning"; id: string; kind: string };
  private readonly drawings = new Map<number, string>();
  private sequence = 0;
  private readonly emit: (chunk: UIMessageChunk) => void;
  finished = false;

  constructor(emit: (chunk: UIMessageChunk) => void) {
    this.emit = emit;
  }

  endPart() {
    if (!this.current) return;
    const { type, id } = this.current;
    this.emit({ type: `${type}-end`, id });
    this.current = undefined;
  }

  clearDrawings() {
    for (const id of this.drawings.values()) {
      this.emit({ type: "data-drawing", id, data: null });
    }
    this.drawings.clear();
  }

  private delta(kind: "text" | ReasoningPartKind, delta?: string) {
    if (!delta) return;
    const type = kind === "text" ? "text" : "reasoning";
    // Some upstreams continue the very same text item after a generated picture.
    if (this.current?.kind !== kind) {
      this.endPart();
      const id = `${kind}:${this.sequence++}`;
      this.current = { type, id, kind };
      this.emit({ type: `${type}-start`, id });
    }
    this.emit({ type: `${type}-delta`, id: this.current.id, delta });
  }

  private draw(event: ResponseEvent) {
    this.endPart();
    const index = event.output_index ?? 0;
    const id =
      this.drawings.get(index) ??
      event.item?.id ??
      event.item_id ??
      `ig_${playgroundMessageId()}`;
    this.drawings.set(index, id);
    if (event.type === "response.output_item.done") {
      const result = event.item?.result;
      if (!result) throw new Error();
      this.emit({ type: "data-drawing", id, data: null });
      this.drawings.delete(index);
      this.emit(imagePart(result, id, event.item?.output_format));
    } else {
      const data = event.partial_image_b64
        ? imagePart(event.partial_image_b64, id, event.output_format).url
        : "";
      this.emit({ type: "data-drawing", id, data });
    }
  }

  read = ({ data }: EventBlock): void | false => {
    if (!data || data === "[DONE]") return;
    const event: ResponseEvent = JSON.parse(data);
    switch (event.type) {
      case "response.output_text.delta":
      case "response.refusal.delta":
        return this.delta("text", event.delta);
      case "response.reasoning_summary_text.delta":
        return this.delta("summary", event.delta);
      case "response.reasoning_text.delta":
        return this.delta("content", event.delta);
      case "response.output_item.added":
      case "response.output_item.done":
        if (event.item?.type === "image_generation_call") this.draw(event);
        return;
      case "response.image_generation_call.partial_image":
        return this.draw(event);
      case "response.failed":
      case "error": {
        const failure = event.response?.error ?? event.error ?? event;
        const message =
          typeof failure === "string"
            ? failure
            : failure.message || failure.code;
        throw new Error(message);
      }
      case "response.incomplete":
        throw new Error(event.response?.incomplete_details?.reason);
      case "response.completed":
        this.endPart();
        this.clearDrawings();
        this.finished = true;
        return false;
    }
  };
}

export function responseStream(
  body: ReadableStream<Uint8Array>,
  metadata: AnswerMetadata,
  signal: AbortSignal | undefined,
  failure: (message: string) => void,
) {
  const reader = body.getReader();
  let closed = false;
  return new ReadableStream<UIMessageChunk>({
    async start(controller) {
      const emit = (chunk: UIMessageChunk) => {
        if (!closed) controller.enqueue(chunk);
      };
      const onAbort = () => {
        void reader.cancel().catch(() => {});
      };
      if (signal?.aborted) onAbort();
      else signal?.addEventListener("abort", onAbort, { once: true });
      const parts = new ResponseParts(emit);
      emit({ type: "start" });
      try {
        await readEventBlocks(reader, parts.read);
        if (!parts.finished) throw new Error();
        emit({ type: "finish", messageMetadata: metadata });
      } catch (error) {
        parts.endPart();
        parts.clearDrawings();
        if (signal?.aborted || closed) {
          emit({ type: "abort" });
        } else {
          const message =
            error instanceof Error && !(error instanceof SyntaxError)
              ? error.message
              : "";
          failure(message);
          emit({ type: "error", errorText: message });
        }
      } finally {
        signal?.removeEventListener("abort", onAbort);
        if (!closed) {
          closed = true;
          controller.close();
        }
      }
    },
    cancel() {
      closed = true;
      return reader.cancel().catch(() => {});
    },
  });
}
