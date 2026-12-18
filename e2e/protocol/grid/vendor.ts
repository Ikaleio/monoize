import { type Gate, type Obj, live, signal } from "../contract";
import { type Generation, type Plan, route } from "../examples";
import { chat } from "../fixtures/chat";
import { gemini } from "../fixtures/gemini";
import { messages, textBlock, thoughtBlock } from "../fixtures/messages";
import {
  item,
  outputMessage,
  reasoningItem,
  responses,
} from "../fixtures/responses";
import { routerWire } from "../chat/gateways";
import type { Axis } from "../matrix";
import {
  type Inputs,
  channel,
  envelope,
  grid,
  perFamily,
  prompt,
} from "./profiles";

const visible = ["Compare", " both times."];
const final = ["The north", " departure."];
const query = "Which departure arrives first?";
const claudeSeal = "c2lnbmVkLWNsYXVkZS1ibG9jaw==";
const googleSeal = "c2lnbmVkLWdlbWluaS1wYXJ0";
const encrypted = "ZW5jcnlwdGVkLXByb3ZpZGVyLW9ubHk=";
const routerId = "gen-1798000120-h27wire";
const usage = {
  prompt_tokens: 54,
  completion_tokens: 30,
  total_tokens: 84,
  completion_tokens_details: { reasoning_tokens: 21 },
};
const gate = live(signal("Compare", "reasoning"), "north");
const asText = live("north", "departure");
type Dialect = "openrouter" | "vercel" | "deepseek";

/** The DeepSeek Responses API exposes reasoning_text separately from reasoning summaries. */
function reasoningText(id: unknown) {
  const part = { type: "reasoning_text", text: visible.join("") };
  const head = { type: "reasoning", id, summary: [] };
  const keys = { item_id: id, content_index: 0 };
  return item({ ...head, content: [part] }, { ...head, content: [] }, [
    {
      type: "response.content_part.added",
      ...keys,
      part: { type: "reasoning_text", text: "" },
    },
    ...visible.map((delta) => ({
      type: "response.reasoning_text.delta",
      ...keys,
      delta,
    })),
    { type: "response.reasoning_text.done", ...keys, text: part.text },
    { type: "response.content_part.done", ...keys, part },
  ]);
}

function vendorSetup(a: Axis, dialect: Dialect, hidden: boolean) {
  const incoming = a.up === "chat";
  const peer = incoming ? a.down : a.up;
  const router = dialect === "openrouter";
  const deep = dialect === "deepseek";
  const anthropic = peer === "messages";
  const openai = peer === "responses";
  const clientModel = deep
    ? "deepseek-flash"
    : anthropic
      ? "claude-opus-4-7"
      : openai
        ? "gpt-5.4"
        : "gemini-4-hydrogen";
  const providerModel = deep
    ? clientModel
    : anthropic
      ? "anthropic/claude-opus-4.7"
      : openai
        ? "openai/gpt-5.4"
        : "google/gemini-4-hydrogen";
  const model = incoming ? providerModel : clientModel;
  const api = {
    ...perFamily,
    ...(deep && !incoming
      ? { responses: { ...perFamily.responses, path: "/responses" } }
      : {}),
    chat: {
      ...perFamily.chat,
      ...(router ? { path: "/api/v1/chat/completions" } : {}),
    },
  };
  const upstream = incoming
    ? route("chat_completion", model, {
        dialect,
        models: { [clientModel]: model },
        ...(router ? { base: "/api" } : {}),
      })
    : {
        ...channel(a, model),
        models: { [providerModel]: clientModel },
        ...(deep ? { dialect: "deepseek" as const } : {}),
      };
  const input = prompt(clientModel, query, 4096);
  const config = deep
    ? { thinking: { type: "enabled" }, reasoning_effort: "high" }
    : {
        reasoning: {
          effort: "high",
          ...(hidden
            ? { exclude: true }
            : router && openai
              ? { summary: "auto" }
              : {}),
        },
      };
  input.chat = {
    model: providerModel,
    messages: [{ role: "user", content: query }],
    max_tokens: 4096,
    ...config,
    ...(anthropic && dialect === "vercel"
      ? {
          providerOptions: {
            anthropic: {
              thinking: {
                type: "adaptive",
                display: hidden ? "omitted" : "summarized",
              },
              effort: "high",
            },
          },
        }
      : {}),
  };
  if (a.up === "responses") input.responses.store = false;
  input.responses.reasoning = {
    effort: "high",
    ...(!hidden && !deep ? { summary: "auto" } : {}),
  };
  input.messages.thinking = {
    type: "adaptive",
    display: hidden ? "omitted" : "summarized",
  };
  input.messages.output_config = { effort: "high" };
  input.gemini.generationConfig = {
    maxOutputTokens: 4096,
    thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: !hidden },
  };
  return {
    hidden,
    incoming,
    router,
    deep,
    anthropic,
    openai,
    api,
    upstream,
    input,
  };
}

interface VendorProfile {
  hidden: boolean;
  incoming: boolean;
  router: boolean;
  deep: boolean;
  anthropic: boolean;
  openai: boolean;
  input: Inputs;
}

function vendorChat(
  setup: VendorProfile,
  detailsOnly: boolean,
  id: string,
  created: unknown,
  proof: Gate,
) {
  const { hidden, incoming, router, deep, anthropic, openai, input } = setup;
  const field = deep ? "reasoning_content" : "reasoning";
  const detail = (piece: string) =>
    anthropic
      ? {
          type: "reasoning.text",
          format: "anthropic-claude-v1",
          index: 0,
          text: piece,
        }
      : {
          type: "reasoning.summary",
          format: "openai-responses-v1",
          index: 0,
          summary: piece,
        };
  const cipher = {
    type: "reasoning.encrypted",
    format: "openai-responses-v1",
    index: 1,
    data: encrypted,
  };
  const details = !hidden && !deep && (openai || anthropic);
  const emitPrivate = incoming && openai && !deep;
  const selected = {
    ...detail(visible.join("")),
    ...(anthropic ? { signature: claudeSeal } : {}),
  };
  const fullDetails = [selected, ...(emitPrivate ? [cipher] : [])];
  const deltas: Obj[] = hidden
    ? []
    : visible.map((piece) => ({
        ...(detailsOnly ? {} : { [field]: piece }),
        ...(details ? { reasoning_details: [detail(piece)] } : {}),
      }));
  if (details && anthropic)
    deltas.push({
      reasoning_details: [{ ...detail(""), signature: claudeSeal }],
    });
  if (details && emitPrivate) deltas.push({ reasoning_details: [cipher] });
  const full = {
    role: "assistant",
    content: final.join(""),
    ...(hidden || detailsOnly ? {} : { [field]: visible.join("") }),
    ...(details ? { reasoning_details: fullDetails } : {}),
  };
  let wire = chat(input.chat, [], {
    id,
    created,
    gate: proof,
    usage,
    message: full,
    deltas: [...deltas, ...final.map((content) => ({ content }))],
  });
  if (router)
    wire = routerWire(
      wire,
      anthropic ? "Anthropic" : openai ? "OpenAI" : "Google",
      {},
      "stop",
      id,
    );
  if (deep) wire = deepStream(wire, incoming);
  return wire;
}

function vendorWires(a: Axis, setup: VendorProfile, detailsOnly: boolean) {
  const { hidden, incoming, router, deep, input } = setup;
  const { id: base, created, completed, message, thought } = envelope(a);
  const id = incoming && router ? routerId : base;
  const proof = hidden ? asText : gate;
  const wire = vendorChat(setup, detailsOnly, id, created, proof);
  const blocks = hidden
    ? a.up === "messages"
      ? [thoughtBlock([""], claudeSeal)]
      : []
    : [thoughtBlock(visible, claudeSeal)];
  const displayed = hidden
    ? a.up === "responses"
      ? [reasoningItem(thought, [], { encrypted_content: encrypted })]
      : []
    : deep
      ? [reasoningText(thought)]
      : [
          reasoningItem(
            thought,
            [visible],
            a.up === "responses" ? { encrypted_content: encrypted } : {},
          ),
        ];
  const seal = a.up === "gemini" ? { thoughtSignature: googleSeal } : {};
  return {
    chat: wire,
    messages: messages(input.messages, [...blocks, textBlock(final)], proof, {
      id,
      usage: {
        input_tokens: 54,
        output_tokens: 30,
        output_tokens_details: { thinking_tokens: 21 },
      },
      startUsage: { input_tokens: 54, output_tokens: 1 },
      deltaUsage: {
        output_tokens: 30,
        output_tokens_details: { thinking_tokens: 21 },
      },
    }),
    responses: responses(
      input.responses,
      [...displayed, outputMessage(final, message)],
      proof,
      {
        id,
        created,
        completed,
        common: {
          reasoning: input.responses.reasoning,
          ...(deep && !incoming
            ? {
                store: false,
                previous_response_id: null,
                parallel_tool_calls: true,
              }
            : {}),
        },
        usage: {
          input_tokens: 54,
          input_tokens_details: {
            cached_tokens: deep ? 32 : 0,
            cache_write_tokens: 0,
          },
          output_tokens: 30,
          output_tokens_details: { reasoning_tokens: 21 },
          total_tokens: 84,
        },
      },
    ),
    gemini: gemini(
      input.gemini,
      [
        ...(hidden ? [] : [{ thought: true, text: visible.join("") }]),
        { text: final.join(""), ...seal },
      ],
      [
        ...(hidden ? [] : visible.map((text) => [{ thought: true, text }])),
        [{ text: final[0] }],
        [{ text: final[1], ...seal }],
      ],
      proof,
      {
        id,
        usage: {
          promptTokenCount: 54,
          candidatesTokenCount: 9,
          thoughtsTokenCount: 21,
          totalTokenCount: 84,
        },
      },
    ),
  };
}

function vendor(
  a: Axis,
  dialect: Dialect,
  hidden: boolean,
  detailsOnly = false,
) {
  const setup = vendorSetup(a, dialect, hidden);
  const { api, upstream, deep, anthropic } = setup;
  const wires = vendorWires(a, setup, detailsOnly);
  return grid(
    a,
    dialect +
      "-" +
      (detailsOnly ? "detail-only" : hidden ? "omitted" : "public"),
    "grid.vendorReason",
    wires,
    {
      headers: api,
      target: upstream,
      note: deep
        ? "Use raw reasoning text only in a profile that can represent it. Do not claim a generated summary."
        : anthropic
          ? "The Anthropic reasoning detail carries the original Claude signature. Never synthesize a signature."
          : "Duplicate reasoning and detail refer to the same public text. Emit it once. Exclude private data at a foreign boundary.",
    },
  );
}

function deepStream(value: Generation, incoming: boolean): Generation {
  const events = value.events.filter(
    (event) => (event.choices as Obj[]).length > 0,
  );
  const counts = {
    ...usage,
    prompt_cache_hit_tokens: 32,
    prompt_cache_miss_tokens: 22,
    prompt_tokens_details: { cached_tokens: 32 },
  };
  const extra = incoming
    ? { system_fingerprint: "0b9334f78f313928f33c7a1398ca908d" }
    : {};
  return {
    ...value,
    result: { ...value.result, usage: counts, ...extra },
    events: events.map((event, i) => ({
      ...event,
      ...extra,
      ...(i === events.length - 1 ? { usage: counts } : {}),
    })),
  };
}
export function* vendorGrid(a: Axis): Plan {
  if ((a.up === "chat") === (a.down === "chat")) return;
  for (const dialect of ["openrouter", "vercel"] as const) {
    // Sources checked 2026-12-18 · grid.vendorReason
    // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://platform.claude.com/docs/en/build-with-claude/thinking
    // https://aistudio.google.com/docs/thinking?generate-content=true
    yield vendor(a, dialect, false);
    // Sources checked 2026-12-18 · grid.vendorReason
    // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://platform.claude.com/docs/en/build-with-claude/thinking
    // https://aistudio.google.com/docs/thinking?generate-content=true
    yield vendor(a, dialect, true);
    if (a.up === "chat" && (a.down === "messages" || a.down === "responses"))
      // Sources checked 2026-12-18 · grid.vendorReason
      // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
      // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://platform.claude.com/docs/en/build-with-claude/thinking
      // https://aistudio.google.com/docs/thinking?generate-content=true
      yield vendor(a, dialect, false, true);
  }
  if (
    (a.up === "chat" && a.down === "responses") ||
    (a.down === "chat" && a.up === "responses" && a.output !== "ws")
  )
    // Sources checked 2026-12-18 · grid.vendorReason
    // https://api-docs.deepseek.com/guides/responses_api/
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://api-docs.deepseek.com/api/create-chat-completion/
    yield vendor(a, "deepseek", false);
}
