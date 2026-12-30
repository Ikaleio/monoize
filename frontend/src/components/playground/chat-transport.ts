import type { ChatTransport, FileUIPart, UIMessage, UIMessageChunk } from "ai";
import type { PlaygroundAuth } from "./auth";
import type { PlaygroundPrefs } from "./prefs";
import { normalizePlaygroundImageSize } from "./image-size";
import { normalizePlaygroundImageQuality } from "./image-quality";
import {
  isPicture,
  pictureId,
  imagePrompt,
  selectedPictures,
  type ImageSelection,
} from "./message-operations";
import { responseStream } from "./responses-sse";
import {
  REQUEST_ID_HEADER,
  type PlaygroundRequestFailure,
} from "./request-failure";

interface ChatRequestConfig {
  blocked: string;
  prefs: PlaygroundPrefs;
  auth: PlaygroundAuth | null;
}

function fileInput(part: FileUIPart) {
  if (part.mediaType.startsWith("image/"))
    return { type: "input_image", image_url: part.url };
  return { type: "input_file", filename: part.filename, file_data: part.url };
}

function responsesInput(messages: UIMessage[], acceptsImages: boolean) {
  const current = messages.at(-1);
  const base = current?.metadata as ImageSelection | undefined;
  const ids = acceptsImages && base ? base.ids : [];
  const input: Record<string, unknown>[] = [];
  for (const message of messages) {
    if (message.role === "user") {
      const content: Record<string, unknown>[] = [];
      if (message === current && base?.asInput) {
        for (const picture of selectedPictures(messages, ids))
          content.push(fileInput(picture));
      }
      for (const part of message.parts) {
        if (part.type === "text" && part.text)
          content.push({ type: "input_text", text: part.text });
        if (
          part.type === "file" &&
          (message === current || !isPicture(part) || acceptsImages)
        )
          content.push(fileInput(part));
      }
      if (content.length) input.push({ role: "user", content });
      continue;
    }
    if (message.role !== "assistant") continue;
    for (const part of message.parts) {
      if (isPicture(part) && !base?.asInput && ids.includes(pictureId(part))) {
        input.push({
          type: "image_generation_call",
          id: pictureId(part),
          status: "completed",
          result: part.url.slice(part.url.indexOf(",") + 1),
        });
      } else if (isPicture(part) || (part.type === "text" && part.text)) {
        const text = part.type === "text" ? part.text : "[image]";
        input.push({
          role: "assistant",
          content: [{ type: "output_text", text }],
        });
      }
    }
  }
  return input;
}

function imageInput(messages: UIMessage[], prefs: PlaygroundPrefs) {
  const user = messages[messages.length - 1];
  const selected = user.metadata as ImageSelection | undefined;
  const base = selectedPictures(
    messages,
    prefs.model.image_input === false ? [] : (selected?.ids ?? []),
  );
  const ids = prefs.imageHistory === "off" ? [] : base.map(pictureId);
  const content = [
    ...base.map(fileInput),
    ...user.parts.filter(isPicture).map(fileInput),
    { type: "input_text", text: imagePrompt(messages, ids) },
  ];
  return [{ role: "user", content }];
}

function requestBody(messages: UIMessage[], prefs: PlaygroundPrefs) {
  const { model, temperature, maxTokens, systemPrompt } = prefs;
  const common = {
    model: model.id,
    stream: true,
    store: false,
  };
  if (model.kind === "image") {
    const quality = normalizePlaygroundImageQuality(prefs.imageQuality);
    return {
      ...common,
      input: imageInput(messages, prefs),
      tools: [
        {
          type: "image_generation",
          size: normalizePlaygroundImageSize(prefs.imageSize) || undefined,
          quality: quality === "default" ? undefined : quality,
        },
      ],
    };
  }
  const limit = Number.parseInt(maxTokens, 10);
  return {
    ...common,
    input: responsesInput(messages, model.image_input !== false),
    instructions: systemPrompt.trim() || undefined,
    temperature:
      temperature.trim() && Number.isFinite(Number(temperature))
        ? Number(temperature)
        : undefined,
    max_output_tokens: limit > 0 ? limit : undefined,
    reasoning: { summary: "auto" },
  };
}

/** Send once. Failover belongs to the gateway, including native image stream negotiation. */
export class MonoizeChatTransport implements ChatTransport<UIMessage> {
  private config?: ChatRequestConfig;
  lastFailure: PlaygroundRequestFailure | null = null;

  updateConfig(config?: ChatRequestConfig) {
    this.config = config;
  }

  async sendMessages(
    options: Parameters<ChatTransport<UIMessage>["sendMessages"]>[0],
  ): Promise<ReadableStream<UIMessageChunk>> {
    this.lastFailure = null;
    const config = this.config;
    if (!config?.prefs.model.id || !config.auth)
      throw new Error(config?.blocked);
    const { prefs, auth } = config;
    const response = await fetch("/api/v1/responses", {
      method: "POST",
      credentials: auth.credentials,
      headers: {
        ...auth.headers,
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify(requestBody(options.messages, prefs)),
      signal: options.abortSignal,
    });
    const requestId = response.headers.get(REQUEST_ID_HEADER);
    if (!response.ok || !response.body) {
      const text = await response.text();
      let message = text;
      if (response.headers.get("content-type")?.includes("json")) {
        try {
          const data = JSON.parse(text);
          message =
            data?.error?.message ||
            data?.error?.code ||
            (typeof data?.error === "string" ? data.error : "");
        } catch (error) {
          if (!(error instanceof SyntaxError)) throw error;
        }
      }
      this.lastFailure = {
        message,
        status: response.ok ? null : response.status,
        requestId,
      };
      throw new Error(message);
    }
    return responseStream(
      response.body,
      {
        requestId,
        replyTo: options.messages.at(-1)?.id,
        previous:
          prefs.model.image_input === false
            ? []
            : (options.messages.at(-1)?.metadata as ImageSelection | undefined)
                ?.ids,
        image: prefs.model.kind === "image",
      },
      options.abortSignal,
      (message) => {
        this.lastFailure = { message, requestId, status: null };
      },
    );
  }

  async reconnectToStream(): Promise<ReadableStream<UIMessageChunk> | null> {
    return null;
  }
}
