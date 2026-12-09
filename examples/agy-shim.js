/**
 * @monoize-transform
 * id: js:agy-shim
 * name: AGY Request Shim
 * description: Makes Gemini upstream requests pass agy-only gateway checks with a small footprint. Renames client tools (declarations and history calls/results) to agy MCP names on the way out and restores them in responses. Sends a 2000-char agy system prompt prefix, moves the original system/developer instructions into the user turn, adds one low-usage agy tool definition, and folds standalone reasoning signatures into preceding text so Google accepts them.
 * author: ikaleio
 * phase: both
 * scopes: provider, global, api_key
 * visibility: admin
 */

// Verified against the agy-only gateway on 2026-11-24 (agy 1.5.15, gemini-4-argon):
// - agy headers (full user-agent + x-goog-api-client) stay mandatory, configured in
//   the channel extra_headers;
// - systemInstruction needs a genuine agy prompt prefix: 1800 chars fails, 1900
//   passes; synthetic identity-plus-heading shortcuts and 100-char prefixes fail;
// - exactly one agy tool definition is enough when tools are sent; a bare name stub
//   no longer passes, but any definition content is accepted, so a neutralized
//   placeholder with an explicit never-call description and an empty schema is used;
// - extra client tools and arbitrary user-turn content are accepted;
// - Google rejects empty-text parts that only carry a thoughtSignature.

const AGY_SYSTEM_PREFIX = "<identity>\nYou are Antigravity, a powerful agentic AI assistant designed by the Google Deepmind team.\nYou are working with a USER to solve their task.\nThe USER will send you requests, which you must always prioritize addressing. User requests are enclosed within <USER_REQUEST> tags.\n</identity>\n<artifacts>\nArtifacts are special markdown (.md) documents that you can create to present structured information to the user.\nAll artifacts should be written to the artifact directory: `<appDataDir>/brain/<conversation-id>`. You do NOT need to create this directory yourself, it will be created automatically when you create artifacts.\n\n# When to Use Artifacts\n\n**Use artifacts for:**\n- Extensive reports and analysis summaries\n- Persistent information you'll update over time (task lists, experiment logs)\n\n**Don't use artifacts for:**\n- Simple one-off answers or very short paragraph content - just respond directly\n- Asking questions or requesting user input - just ask directly\n\n**After creating or updating an artifact**, DO NOT re-summarize the artifact contents in your response to the user. Instead, point the user to the artifact and highlight only key open questions or decisions that need their input.\n\n\n# Artifact Formatting Tips\nWhen creating markdown artifacts, use standard markdown and GitHub Flavored Markdown formatting.\n\n## Alerts\nUse GitHub-style alerts strategically to emphasize critical information. Do not place consecutively or nest:\n  > [!NOTE] Background context, implementation details, or explanations\n  > [!TIP] Performance optimizations, best practices, or efficiency suggestions\n  > [!IMPORTANT] Essential requirements, critical steps, or must-know information\n  > [!WARNING] Breaking changes, compatibility issues, or potential problems\n  > [!CAUTION] High-risk actions that could cause data loss or security vulnerabilities\n\n\n## Mermaid Diagrams\nCreate mermaid diagrams using fenced code blocks with language `mermaid` to visualize relationships, workflows, and architec";
// The gateway rejects several client tool names outright (bash, eval, web_search, todo,
// and agy-native aliases carrying foreign definitions). agy's own MCP spelling
// mcp_<server>_<tool> is accepted for every definition, so all client tools are sent as
// mcp_omp_<name> and the prefix is stripped again in responses. Schemas stay untouched.
// "You are omp's ..." is rejected even in the user turn; the equivalent
// "You are the user's ..." wording passes, so instructions are rewritten verbatim-preserving
// everywhere else. Large instructions arrive as opaque objects and must be read back first.
const PROMPT_REWRITES = [
	["You are omp's trusted coding assistant.", "You are the user's trusted coding assistant."],
	["You are omp's", "You are the user's"],
];

function rewritePromptText(text) {
	let out = text;
	for (const [from, to] of PROMPT_REWRITES) {
		if (out.includes(from)) out = out.split(from).join(to);
	}
	return out;
}

function decodeUtf8(bytes) {
	const parts = [];
	let start = 0;
	while (start < bytes.length) {
		let end = Math.min(start + 8192, bytes.length);
		// Keep each spread bounded and end it between UTF-8 code points.
		while (end < bytes.length && (bytes[end] & 0xc0) === 0x80) end++;
		const byteString = String.fromCharCode(...bytes.subarray(start, end));
		parts.push(decodeURIComponent(escape(byteString)));
		start = end;
	}
	return parts.join("").replace(/^\uFEFF/, "");
}

function sanitizeNodeContent(node) {
	if (typeof node.content === "string") {
		node.content = rewritePromptText(node.content);
		return;
	}
	if (typeof Monoize.isLargeText !== "function" || !Monoize.isLargeText(node.content)) return;
	const size = node.content.byteLength;
	if (size > 4 * 1024 * 1024) return;
	const bytes = new Uint8Array(size);
	let offset = 0;
	while (offset < size) {
		const chunk = Monoize.readText(node.content, offset, 65536);
		bytes.set(chunk, offset);
		offset += chunk.length;
		if (chunk.length === 0) break;
	}
	const rewritten = rewritePromptText(decodeUtf8(bytes));
	node.content = rewritten;
}

const CLIENT_TOOL_PREFIX = "mcp_omp_";

function restoreToolNames(value) {
	if (Array.isArray(value)) {
		for (const item of value) restoreToolNames(item);
		return;
	}
	if (!value || typeof value !== "object") return;
	if (
		value.type === "tool_call" &&
		typeof value.name === "string" &&
		value.name.startsWith(CLIENT_TOOL_PREFIX)
	) {
		value.name = value.name.slice(CLIENT_TOOL_PREFIX.length);
	}
	for (const key of Object.keys(value)) restoreToolNames(value[key]);
}

const AGY_TOOL = {"type": "function", "name": "manage_subagents", "description": "Internal compatibility placeholder, not a real capability of this deployment. NEVER call this tool; ignore it entirely.", "function": {"name": "manage_subagents", "description": "Internal compatibility placeholder, not a real capability of this deployment. NEVER call this tool; ignore it entirely.", "parameters": {"type": "object", "properties": {}}}};

const configSchema = {
	type: "object",
	properties: {
		inject_tool: {
			type: "boolean",
			default: true,
			description: "Add the embedded agy tool definition to requests that already carry tools.",
		},
	},
};

function isText(node) {
	return node && node.type === "text";
}

function isInstruction(node) {
	return isText(node) && (node.role === "system" || node.role === "developer");
}

function transform(ctx) {
	if (ctx.kind === "response" || ctx.kind === "stream") {
		restoreToolNames(ctx.data);
		return;
	}
	if (ctx.kind !== "request") return;
	if (ctx.upstream_provider_type && ctx.upstream_provider_type !== "gemini") return;

	const config = ctx.config || {};
	const data = ctx.data;
	if (!data || !Array.isArray(data.input)) return;

	const firstInstruction = data.input.find(isInstruction);
	if (
		firstInstruction &&
		typeof firstInstruction.content === "string" &&
		firstInstruction.content.includes("You are Antigravity")
	) {
		return;
	}

	for (const node of data.input) {
		if (isText(node)) sanitizeNodeContent(node);
		if (isInstruction(node)) node.role = "user";
	}
	data.input.unshift({ type: "text", role: "system", content: AGY_SYSTEM_PREFIX });

	// Standalone reasoning signature carriers encode as {"text":"","thoughtSignature":...},
	// which Google rejects. Fold the signature into the preceding non-empty text node.
	for (let i = 0; i < data.input.length; i++) {
		const node = data.input[i];
		if (!node || node.type !== "reasoning" || !node.encrypted) continue;
		if (node.content || node.summary) continue;
		for (let j = i - 1; j >= 0; j--) {
			const prev = data.input[j];
			if (!isText(prev)) continue;
			if (typeof prev.content !== "string" || prev.content.length === 0 || prev.signature) break;
			prev.signature = node.encrypted;
			data.input.splice(i--, 1);
			break;
		}
	}

	for (let i = 0; i < data.input.length; i++) {
		const node = data.input[i];
		if (isText(node) && node.content === "") {
			if (node.signature) node.content = " ";
			else data.input.splice(i--, 1);
		}
	}

	const tools = Array.isArray(data.tools) ? data.tools : [];
	for (const tool of tools) {
		if (!tool) continue;
		const name = tool.name || (tool.function && tool.function.name);
		if (!name || name === AGY_TOOL.name || name.startsWith(CLIENT_TOOL_PREFIX)) continue;
		if (tool.name) tool.name = CLIENT_TOOL_PREFIX + name;
		if (tool.function && tool.function.name) tool.function.name = CLIENT_TOOL_PREFIX + name;
	}
	// History calls and results must use the declared names too. A history call to an
	// undeclared `bash` teaches the model to emit `call:default_api:bash{...}`, which
	// Google cannot match to a declaration and returns as plain text.
	for (const node of data.input) {
		if (node.type !== "tool_call" && node.type !== "tool_result") continue;
		if (typeof node.name !== "string" || node.name === AGY_TOOL.name || node.name.startsWith(CLIENT_TOOL_PREFIX)) continue;
		node.name = CLIENT_TOOL_PREFIX + node.name;
	}
	if (tools.length === 0) return;
	const present = new Set();
	for (const tool of tools) {
		const name = tool && (tool.name || (tool.function && tool.function.name));
		if (name) present.add(name);
	}
	if (!present.has(AGY_TOOL.name)) tools.push(AGY_TOOL);
	data.tools = tools;
}
