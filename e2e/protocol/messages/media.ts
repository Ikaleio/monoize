import { live, type Obj } from "../contract";
import type { Plan } from "../examples";
import { jpeg, pdf, png, smallPNG, still, webp } from "../fixtures/media";
import { textBlock } from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  cases,
  content,
  current,
  failure,
  lastOpus,
  legacy,
  next,
  plain,
  sonnet,
  user,
} from "./common";

export const files = beta("files-api-2025-04-14");
export const image = {
  type: "image",
  source: { type: "base64", media_type: "image/png", data: smallPNG },
};
export const file = {
  type: "document",
  source: { type: "file", file_id: "file_01timetable" },
};
export const document = {
  type: "document",
  title: "Ferry times",
  context: "Local time, Friday.",
  source: { type: "base64", media_type: "application/pdf", data: pdf },
};
const enabled = { enabled: true };
const url = "https://example.invalid/sailings";
const textSource = {
  type: "text",
  media_type: "text/plain",
  data: "North pier 09:35",
};
const simple = {
  type: "document",
  title: "Table",
  source: textSource,
  citations: enabled,
};
const source = {
  type: "search_result",
  source: url,
  title: "Port",
  citations: enabled,
  content: [{ type: "text", text: "North pier 09:35" }],
};
const cite = {
  type: "char_location",
  document_index: 0,
  document_title: "Table",
  start_char_index: 0,
  end_char_index: 10,
  cited_text: "North pier",
};
const prompt = { type: "text", text: "When? Cite the port." };
function input(items: Obj[], model = sonnet, extra: Obj = {}) {
  return body(
    { messages: [{ role: "user", content: [...items, prompt] }], ...extra },
    model,
  );
}

function* pictures(): Plan {
  for (const [kind, data] of Object.entries({
    png: smallPNG,
    webp,
    gif: still,
    jpeg,
  })) {
    // Sources checked 2026-12-18 · msg.media
    // https://platform.claude.com/docs/en/api/messages/create
    yield* cases(
      "media/" + kind,
      "msg.media",
      plain(
        input([
          {
            type: "image",
            source: { type: "base64", media_type: "image/" + kind, data },
          },
          { type: "text", text: "Compare this." },
          { type: "image", source: { type: "url", url: url + ".jpg" } },
        ]),
      ),
    );
  }
  // Sources checked 2026-12-18 · msg.media
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "media/upload",
    "msg.media",
    plain(
      input([
        { type: "image", source: { type: "file", file_id: "file_01imageA" } },
        file,
      ]),
    ),
    files,
  );
  // Sources checked 2026-12-18 · msg.media
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases("media/files-ga", "msg.media", plain(input([file])));
  // Sources checked 2026-12-18 · msg.media
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "media/documents",
    "msg.media",
    plain(
      input([
        { ...simple, citations: { enabled: false } },
        document,
        { type: "document", source: { type: "url", url: url + ".pdf" } },
        {
          type: "document",
          source: { type: "content", content: "Repeated text." },
        },
        {
          type: "document",
          source: {
            type: "content",
            content: [image, { type: "text", text: "North." }],
          },
        },
      ]),
    ),
  );
  yield* picturesMediaDefault();
}

function* picturesMediaDefault(): Plan {
  const large = {
    type: "image",
    source: {
      type: "base64",
      media_type: "image/png",
      data: png(2, 1920, 1080),
    },
  };
  const strict = { ...large, transformations: { oversized_image: "error" } };
  const reason =
    "messages.0.content.0: 1920x1080 exceeds the target size of 1456x819.";
  const cap = "msg.media.oversize";
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* cases("media/default", cap, plain(input([large])));
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* cases(
    "media/downsize",
    cap,
    plain(
      input([{ ...large, transformations: { oversized_image: "downsize" } }]),
    ),
  );
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* cases("media/native-geometry", cap, plain(input([strict], lastOpus)));
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* failure(
    "media/resize-forbidden",
    cap,
    input([strict]),
    reason,
    current,
  );
  const fallback = beta("server-side-fallback-2026-07-01");
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* cases(
    "media/default-fallback",
    cap,
    plain(input([strict], lastOpus, { fallbacks: "default" })),
    fallback,
  );
  // Sources checked 2026-12-18 · msg.media.oversize
  // https://platform.claude.com/docs/en/build-with-claude/vision-coordinates
  yield* failure(
    "media/fallback-geometry",
    cap,
    input([strict], lastOpus, { fallbacks: [{ model: sonnet }] }),
    reason,
    fallback,
  );
  const tooWide = {
    type: "image",
    source: {
      type: "base64",
      media_type: "image/png",
      data: png(2, 8001, 128),
    },
  };
  // Sources checked 2026-12-18 · msg.media.errors
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  // https://platform.claude.com/docs/en/api/messages/create
  yield* failure(
    "media/hard-limit",
    "msg.media.errors",
    input([tooWide]),
    "Image exceeds maximum dimensions.",
    current,
    "image_dimensions_too_large",
  );
  // Sources checked 2026-12-18 · msg.media.errors
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  // https://platform.claude.com/docs/en/api/messages/create
  yield* failure(
    "media/invalid",
    "msg.media.errors",
    input([
      {
        ...strict,
        source: { ...strict.source, data: "bm90LXBuZw==" },
      },
    ]),
    "Image dimensions cannot be determined.",
    current,
    "media_processing_failed",
  );
  // Sources checked 2026-12-18 · msg.media.errors
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  // https://platform.claude.com/docs/en/api/messages/create
  yield* failure(
    "media/download-failed",
    "msg.media.errors",
    input([
      {
        type: "image",
        source: { type: "url", url: url + ".gif" },
      },
    ]),
    "Image download failed.",
    current,
    "media_download_failed",
  );
}

function* citations(): Plan {
  const examples: [string, Obj, Obj][] = [
    ["span", simple, { ...cite, file_id: null }],
    [
      "page",
      { ...document, citations: enabled },
      {
        type: "page_location",
        cited_text: "North pier",
        document_index: 0,
        document_title: "Ferry times",
        start_page_number: 1,
        end_page_number: 2,
        file_id: null,
      },
    ],
    [
      "file",
      { ...file, citations: enabled },
      {
        type: "page_location",
        cited_text: "North pier",
        document_index: 0,
        document_title: null,
        start_page_number: 1,
        end_page_number: 2,
        file_id: file.source.file_id,
      },
    ],
    [
      "block",
      {
        type: "document",
        title: "Schedule",
        citations: enabled,
        source: {
          type: "content",
          content: [
            { type: "text", text: "North pier" },
            { type: "text", text: "09:35" },
          ],
        },
      },
      {
        type: "content_block_location",
        cited_text: "North pier",
        document_index: 0,
        document_title: "Schedule",
        start_block_index: 0,
        end_block_index: 1,
        file_id: null,
      },
    ],
    [
      "result",
      source,
      {
        type: "search_result_location",
        search_result_index: 0,
        title: "Port",
        source: url,
        cited_text: "North pier 09:35",
        start_block_index: 0,
        end_block_index: 1,
      },
    ],
  ];
  for (const [name, part, citation] of examples) {
    // Sources checked 2026-12-18 · msg.citations
    // https://platform.claude.com/docs/en/build-with-claude/citations
    yield* cases(
      "cite/" + name,
      "msg.citations",
      content(
        input([part]),
        [
          textBlock(["North", " pier."], [citation]),
          textBlock([" Next boat", " at 09:35."]),
        ],
        live("North", "09:35"),
        { usage: bill(126, 38) },
      ),
      name === "file" ? files : current,
    );
  }
  yield* citationsCiteHistory();
}

function* citationsCiteHistory(): Plan {
  const cited = { type: "text", text: "North pier", citations: [cite] };
  // Sources checked 2026-12-18 · msg.citations
  // https://platform.claude.com/docs/en/build-with-claude/citations
  yield* cases(
    "cite/history",
    "msg.citations",
    plain(
      body({
        messages: [
          { role: "user", content: [simple, prompt] },
          assistantTurn([cited]),
          next,
        ],
      }),
    ),
  );
  const nested = {
    type: "web_fetch_tool_result",
    tool_use_id: "srvtoolu_01fetch",
    content: {
      type: "web_fetch_result",
      url,
      retrieved_at: "2026-12-17T00:00:00Z",
      content: {
        type: "document",
        title: "Port",
        citations: null,
        source: textSource,
      },
    },
  };
  const fetch = {
    type: "server_tool_use",
    name: "web_fetch",
    id: nested.tool_use_id,
    input: { url },
    caller: { type: "direct" },
  };
  const successful = body({
    messages: [
      { role: "user", content: "Read " + url },
      assistantTurn([fetch, nested, { type: "text", text: "North." }]),
      next,
    ],
    tools: [{ type: "web_fetch_20250910", name: "web_fetch" }],
  });
  for (const [name, api] of Object.entries({ current, legacy })) {
    // Sources checked 2026-12-18 · msg.media.errors
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    // https://platform.claude.com/docs/en/api/messages/create
    yield* cases(
      "media/nested-" + name,
      "msg.media.errors",
      plain(successful),
      api,
    );
  }
  for (const [name, messages] of Object.entries({
    assistant: [
      user,
      assistantTurn([document, { type: "text", text: "Here." }]),
      next,
    ],
    user: [{ role: "user", content: [simple, cited] }],
    search: [{ role: "user", content: [{ ...source, content: [cited] }] }],
  })) {
    const input = body({ messages });
    // Sources checked 2026-12-18 · msg.media.errors
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    // https://platform.claude.com/docs/en/api/messages/create
    yield* cases(
      "media/legacy-" + name,
      "msg.media.errors",
      plain(input),
      legacy,
      "Legacy behavior before the 2026-10-21 breaking changes.",
    );
    // Sources checked 2026-12-18 · msg.media.errors
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    // https://platform.claude.com/docs/en/api/messages/create
    yield* failure(
      "media/current-" + name,
      "msg.media.errors",
      input,
      name === "assistant"
        ? "Documents must be in user messages."
        : "Remove citations from user text.",
    );
  }
}

export function* media(): Plan {
  yield* pictures();
  yield* citations();
}
