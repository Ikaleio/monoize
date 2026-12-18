import { both, json, live, type Obj } from "../contract";
import {
  generationRequest,
  nativeGeneration,
  providerRequest,
  responsesTarget,
  route,
  same,
  variants,
  type Interface,
  type Plan,
} from "../examples";
import { chat, chatUsage } from "../fixtures/chat";
import { jpeg, png, pngURI, uri } from "../fixtures/media";
import {
  answer,
  messageInput,
  messagesAPI,
  msgUsage,
} from "../fixtures/messages";
import {
  item,
  outputMessage,
  responseInput,
  responses,
  responseUsage,
} from "../fixtures/responses";
import { routerProfile, routerWire } from "../chat/gateways";
import { vendor } from "../chat/vendors";
import { flare, hosted, prompt, square, sun } from "./common";

const tag = "img.router.tool";
const type = "openrouter:image_generation";
const openai = "openai/gpt-5.2";
const claude = "anthropic/claude-sonnet-4.6";
const api = { family: "responses" as const, base: "/api" };
const msg = messagesAPI("2023-06-01", undefined, {
  base: "/api",
  auth: "bearer",
});
const controls = {
  implicit: undefined,
  resolution: {
    model: "openai/" + flare,
    size: square,
    quality: "high",
    background: "opaque",
    output_format: "png",
  },
  aspect: {
    model: "openai/" + sun,
    aspect_ratio: "1:1",
    quality: "medium",
    output_format: "jpeg",
    output_compression: 81,
    moderation: "auto",
  },
  custom: { model: "black-forest-labs/flux.2-pro", aspect_ratio: "1:1" },
};
const target = { ...responsesTarget(openai, "json"), base: "/api" };
const intro = ["One blue", " flag."];
const calls = (requested: number, executed: number) => ({
  tool_calls_requested: requested,
  tool_calls_executed: executed,
  web_search_requests: 0,
});
const attachment = png(175);
const href = pngURI(attachment);

function* surfaces(): Plan {
  for (const [label, options] of Object.entries(controls)) {
    const tools = [{ type, ...(options ? { parameters: options } : {}) }];
    const imageUrl = label === "aspect" ? uri("image/jpeg", jpeg) : href;
    const image = {
      type,
      id: "ig_port42",
      result: imageUrl,
      imageUrl,
      prompt,
      status: "completed",
    };
    const key = "image/router-tool/" + label;
    // Sources checked 2026-12-18 · img.router.tool
    // https://openrouter.ai/tool/image-generation/
    // https://openrouter.ai/docs/guides/features/server-tools/image-generation
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants(key + "-response", tag, both, target, (mode) =>
      nativeGeneration(
        mode,
        api,
        responses(
          responseInput(prompt, { tools }, openai),
          [
            item(image, {
              type,
              id: image.id,
              status: "in_progress",
              result: null,
            }),
            outputMessage(intro),
          ],
          live("One", "flag"),
          { usage: { ...responseUsage, server_tool_use_details: calls(1, 1) } },
        ),
      ),
    );
    const detail = {
      type: "reasoning.server_tool_call",
      index: 0,
      id: "reasoning_tool42",
      tool_call_id: "image42",
      tool_name: type,
      arguments: JSON.stringify({ prompt }),
      result: JSON.stringify({ status: "ok", imageUrl }),
    };
    const request = {
      model: openai,
      tools,
      messages: [{ role: "user", content: prompt }],
    };
    // Sources checked 2026-12-18 · img.router.tool
    // https://openrouter.ai/tool/image-generation/
    // https://openrouter.ai/docs/guides/features/server-tools/image-generation
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* vendor(
      "router/image-tool-" + label,
      tag,
      routerWire(
        chat(request, intro, {
          usage: { ...chatUsage, server_tool_use_details: calls(1, 1) },
          message: {
            role: "assistant",
            content: intro.join(""),
            reasoning_details: [detail],
          },
          deltas: [
            { reasoning_details: [detail] },
            { content: intro[0] },
            { content: intro[1] },
          ],
        }),
      ),
      {
        ...routerProfile,
        note: "The synthetic Chat origin includes a server-tool reasoning detail. Its image payload stays inside that record.",
      },
    );
    const noCall = messageInput(
      "Explain the palette without generating an image.",
      { tools },
      claude,
    );
    // Sources checked 2026-12-18 · img.router.tool
    // https://openrouter.ai/tool/image-generation/
    // https://openrouter.ai/docs/guides/features/server-tools/image-generation
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants(
      key + "-messages",
      tag,
      both,
      route("messages", claude, { base: "/api" }),
      (mode) =>
        nativeGeneration(
          mode,
          msg,
          answer(noCall, ["Blue", " and green."], {
            usage: { ...msgUsage, server_tool_use: null },
            deltaUsage: { output_tokens: 9, server_tool_use: null },
          }),
        ),
    );
  }
  yield* surfacesMessagesUsage();
}

function* surfacesMessagesUsage(): Plan {
  for (const [name, requested, executed] of [
    ["idle", 0, 0],
    ["called", 1, 1],
    ["partial", 2, 1],
  ] as const) {
    const stats = calls(requested, executed);
    const result = requested === 0 ? null : stats;
    const tools = [{ type }];
    const body = messageInput(
      requested ? prompt : "Describe the colors.",
      { tools },
      claude,
    );
    // Sources checked 2026-12-18 · img.router.usage
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants(
      "image/router-tool/messages-usage-" + name,
      "img.router.usage",
      both,
      route("messages", claude, { base: "/api" }),
      (mode) =>
        nativeGeneration(
          mode,
          msg,
          answer(body, ["Blue", " and green."], {
            usage: { ...msgUsage, server_tool_use: result },
            startUsage: {
              ...msgUsage,
              output_tokens: 1,
              server_tool_use: null,
            },
            deltaUsage: { output_tokens: 9, server_tool_use: result },
          }),
        ),
      "This mock reports aggregate execution counters on the returned text. A tool declaration alone is not a call.",
    );
    const counters = requested ? { server_tool_use_details: stats } : {};
    const bodyChat = {
      model: openai,
      tools,
      messages: [{ role: "user", content: body.messages[0].content }],
    };
    // Sources checked 2026-12-18 · img.router.usage
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* vendor(
      "router/tool-accounting-" + name,
      "img.router.usage",
      routerWire(
        chat(bodyChat, intro, {
          usage: { ...chatUsage, ...counters },
        }),
      ),
      routerProfile,
    );
    const request = responseInput(
      requested ? prompt : "Describe the colors.",
      { tools },
      openai,
    );
    // Sources checked 2026-12-18 · img.router.usage
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants(
      "image/router-tool/responses-usage-" + name,
      "img.router.usage",
      both,
      target,
      (mode) =>
        nativeGeneration(
          mode,
          api,
          responses(request, [outputMessage(intro)], live("One", "flag"), {
            usage: { ...responseUsage, ...counters },
          }),
        ),
    );
  }
  yield* surfacesIgPrimary();
}

function* surfacesIgPrimary(): Plan {
  const q = responseInput(prompt, { tools: [{ type }] }, openai);
  for (const [name, fields] of Object.entries({
    b64: {
      status: "completed",
      imageB64: attachment,
      result: attachment,
      prompt,
      revisedPrompt: "Create a blue flag.",
    },
    URL: { status: "completed", result: hosted, imageUrl: hosted, prompt },
    failed: {
      status: "failed",
      result: null,
      error: "Provider rejected the prompt.",
    },
    incomplete: { status: "incomplete", result: null },
  })) {
    const words =
      name === "failed" || name === "incomplete"
        ? ["No image", " was produced."]
        : intro;
    const image = item(
      { type, id: "ig_primary", ...fields },
      { type, id: "ig_primary", status: "in_progress", result: null },
    );
    // Sources checked 2026-12-18 · img.router.tool
    // https://openrouter.ai/tool/image-generation/
    // https://openrouter.ai/docs/guides/features/server-tools/image-generation
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants("image/router-tool/" + name, tag, both, target, (mode) =>
      nativeGeneration(
        mode,
        api,
        responses(q, [image, outputMessage(words)], live(words[0], words[1]), {
          usage: {
            ...responseUsage,
            server_tool_use_details: calls(
              1,
              name === "failed" || name === "incomplete" ? 0 : 1,
            ),
          },
        }),
      ),
    );
  }
  const tools = [{ type }];
  for (const [surface, body, provider] of [
    [api, q, target],
    [
      msg,
      messageInput(prompt, { tools }, claude),
      route("messages", claude, { base: "/api" }),
    ],
    [
      routerProfile.api!,
      { model: openai, messages: [{ role: "user", content: prompt }], tools },
      route("chat_completion", openai, routerProfile.target),
    ],
  ] as [Interface, Obj, typeof target | ReturnType<typeof route>][]) {
    // Sources checked 2026-12-18 · img.router.tool
    // https://openrouter.ai/tool/image-generation/
    // https://openrouter.ai/docs/guides/features/server-tools/image-generation
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/features/server-tools/overview
    yield* variants(
      "image/router-tool/disabled-" + surface.family,
      tag,
      both,
      provider,
      (mode) => {
        const client = generationRequest(mode, surface, { body });
        return same(
          client,
          json(
            {
              error: {
                code: 403,
                message: "The workspace disabled this tool.",
                metadata: { tool: type },
              },
            },
            403,
          ),
          mode === "sse" ? { control: "rejected" } : undefined,
          providerRequest(client, surface),
        );
      },
    );
  }
}

export const routerTools = surfaces;
