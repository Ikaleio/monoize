# Skill: monoize-custom-transform-design

Display title: Monoize Custom Transform Design / Monoize 自定义变换设计

Use this skill when you write a custom JavaScript transform for Monoize.
A custom transform is one JavaScript file that changes requests before they go upstream, or responses before they reach the client. It runs in an embedded QuickJS sandbox.

The script works on a protocol-neutral form of the request and the response. It is the same for OpenAI Chat, OpenAI Responses, Anthropic Messages and Gemini, so you never write code for one wire format.

## 1. Script structure

Write one file with two parts, in this order:

1. One frontmatter block comment. It must be the first thing in the file.
2. One call of `transform({ ... })` with the hooks that you need.

```js
/**
 * @monoize-transform
 * id: js:calm-answers
 * name: Calm Answers
 * description: Caps the temperature and hides reasoning.
 * author: alice
 * scopes: provider, global
 * visibility: admin
 */
transform({
  configSchema: {
    type: "object",
    properties: {
      highest: { type: "number", title: "Highest temperature" }
    }
  },

  request(req, ctx) {
    const highest = ctx.config.highest ?? 1;
    if ((req.get("temperature") ?? 0) > highest) req.set("temperature", highest);
  },

  node(node) {
    if (node.type === "reasoning") return DROP;
  }
});
```

## 2. Frontmatter

Use one block comment (`/*` or `/**`). The first non-empty line must be exactly `@monoize-transform`. Then write one `key: value` pair per line.

| Key | Required | Rule |
| --- | --- | --- |
| `id` | yes | Must match `^js:[a-z0-9]+(-[a-z0-9]+)*$`. At most 64 characters. |
| `name` | yes | At most 100 characters. |
| `description` | yes | At most 500 characters. |
| `author` | yes | At most 100 characters. |
| `scopes` | no | Comma-separated list of `provider`, `global`, `api_key`. Default: all three. |
| `visibility` | no | `admin` or `user`. Default: `admin`. |

Do not repeat a key or add other keys. There is no `phase` key: Monoize sees from the hooks whether the script changes requests, responses or both.

## 3. The hooks

Call `transform()` once, at the top level. Every member is optional, and other names are an error.

| Member | Called | Returns |
| --- | --- | --- |
| `request(req, ctx)` | Before the request goes to an upstream, once per attempt | nothing |
| `node(node, ctx)` | When a part of the response starts | `DROP`, `HOLD` or nothing |
| `text(chunk, node, ctx)` | For each piece of text of the response | the new piece, or nothing to keep it |
| `whole(node, ctx)` | When a part of the response is complete | `DROP` or nothing |
| `replace` | Not a function: an object of `{ "find": "with" }`, see section 5 for keys | |
| `configSchema` | Not a function: a JSON Schema object | |

The response hooks work the same way for streams and for complete JSON responses. You never see which one the client asked for.

Choose the cheapest hook that does the job:

1. `replace` changes fixed words and hides API keys. It finds them even when a stream cuts them in two, and the stream keeps flowing.
2. `node` removes whole parts, such as reasoning.
3. `text` changes each piece as it arrives. A piece can end in the middle of a word.
4. `whole` sees the complete part, but the client has to wait for it. Return `HOLD` from `node` for the parts that need it, and nothing for the others. A script with `whole` and without `node` holds every part.

`ctx` has three members:

| Member | Meaning |
| --- | --- |
| `ctx.config` | The config of the rule in the transform chain. |
| `ctx.state` | An object for your own data. It starts as `{}`. |
| `ctx.upstream` | The provider type of the upstream, such as `responses` or `messages`. |

One response uses one sandbox, so `ctx.state` and top-level variables last from its first hook to its last one. The `request` hook has a sandbox of its own and shares nothing with the response hooks.

## 4. Requests

### Controls

`req.get(path)` returns a value or `undefined`. `req.set(path, value)` sets it. `req.remove(path)` removes it. A path has dots, such as `reasoning.effort`. A path that does not exist and a value of a wrong type throw an error.

| Path | Value |
| --- | --- |
| `model` | string |
| `stream`, `parallel_tool_calls`, `background` | boolean |
| `max_output_tokens`, `candidates`, `seed` | integer |
| `temperature`, `top_p`, `top_k`, `presence_penalty`, `frequency_penalty` | number |
| `stop` | array of strings |
| `verbosity` | string |
| `reasoning.effort` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |
| `reasoning.mode` | `enabled`, `disabled`, `adaptive` and others |
| `reasoning.budget_tokens` | integer |
| `reasoning.summary` | string |
| `service.tier` | string |
| `session`, `user`, `safety_identifier` | string |
| `metadata` | object |

Monoize writes each control under the name that the upstream protocol uses. A control that the protocol does not have is left out.

Two prefixes lead out of the common controls:

- `extra.` adds a member to the body that goes upstream, for example `req.set("extra.provider.order", ["a", "b"])`. Use it for features of one provider.
- `native.` names a member of the client's body that Monoize does not know, for example `req.remove("native.vendor_flag")`. You can read and remove it, but not set it.

### Conversation

`req.nodes` returns the parts of the conversation in order. Instructions, messages, reasoning, tool calls and tool results are all nodes of one flat list.

| Member of a node | Meaning |
| --- | --- |
| `type` | `text`, `image`, `audio`, `video`, `document`, `refusal`, `reasoning`, `tool_call`, `tool_result`, `builtin_call`, `builtin_result`, `config_update`, `compaction`, `empty` or `opaque` |
| `role` | `system`, `developer`, `user`, `assistant` or `tool`. You can assign it on a text node in `request()`. |
| `name` | The tool of a call or tool result |
| `agent` | The hosted agent that wrote the node |
| `text` | The words of a text, refusal, reasoning or tool result. You can assign it. |
| `arguments` | The arguments of a call, as a JSON string. You can assign a string or an object. |
| `size` | The number of bytes in `text` |
| `read(offset, length)` | Up to 65,536 bytes of the text, as a `Uint8Array` |
| `remove()` | Removes the node |

A text of more than 4 MiB is too large for `text`, which then throws an error and fails the request. Check `size` first when a client can send such files, and use `read()` for those. The same limit holds for `arguments`. Images and other files never enter the sandbox.

`req.insert(index, { role, text })` adds a text node and returns it. Use index 0 for an instruction in front of everything:

```js
/**
 * @monoize-transform
 * id: js:house-rules
 * name: House Rules
 * description: Adds an instruction and masks a word in user messages.
 * author: alice
 */
transform({
  request(req) {
    req.insert(0, { role: "system", text: "Answer in plain words." });
    for (const node of req.nodes) {
      if (node.type !== "text" || node.role !== "user" || node.size > 100000) continue;
      if (node.text.includes("Project X")) {
        node.text = node.text.replaceAll("Project X", "the project");
      }
    }
  }
});
```

### Tools

- `req.tools` returns `{ type, name, description }` for each tool. `type` is `function`, `custom`, `namespace`, or the type of a provider tool such as `web_search`.
- `req.addTool({ name, description, parameters, strict })` adds a function tool. `parameters` is a JSON Schema. Only `name` is required.
- `req.removeTool(name)` removes a tool by its name, or a provider tool by its type.
- `req.renameTool(from, to)` renames a top-level client tool across declarations, `tool_choice`, and history tool calls and results, and restores `to` back to `from` automatically on responses (both streaming and non-streaming). Throws if `to` already exists.

## 5. Responses

A response is a list of nodes, too. `node()` gets `type`, `role`, `name` and `agent` when a node starts. Reading `text` or `arguments` there throws an error, because a stream does not have them yet.

`text()` gets the words of texts, refusals and reasoning. It does not get the arguments of calls. Check `node.type` when you want only the answer.

`whole()` gets a node with the same members as in a request, and you can assign `text` and `arguments` there.

`replace` with a text changes only the words of the answer, not reasoning or arguments. It runs before `text()` and `whole()`, so these see the new words.

### Hide keys

To hide an API key, give `replace` the start of the key and an object:

```js
/**
 * @monoize-transform
 * id: js:hide-keys
 * name: Hide Keys
 * description: Replaces API keys in responses.
 * author: alice
 */
transform({
  replace: {
    "sk-": { with: "sk-***" },
    "AKIA": { with: "AKIA***", min: 16 }
  }
});
```

| Member | Meaning |
| --- | --- |
| `with` | The text to write in place of the whole key. Required. |
| `min` | How many characters have to follow the start. Default: 20. |
| `arguments` | `true` also replaces keys in the arguments of tool calls. Default: `false`, because the call then runs without the key. |

A key goes on with letters, digits, `-` and `_`, and does not begin inside of a word. So `risk-averse` stays as it is. The rule covers answers, refusals and reasoning. A stream only waits while its last words could be a key, for at most the start and `min` characters.

Reasoning that a provider signed loses its signature when it changes. Keys that the model splits up or encodes are not found. Neither are keys in the results of tools that the provider runs.

```js
/**
 * @monoize-transform
 * id: js:safe-paths
 * name: Safe Paths
 * description: Rewrites a path in shell calls and a word in answers.
 * author: alice
 */
transform({
  replace: { "colour": "color" },

  node(node) {
    if (node.type === "tool_call" && node.name === "shell") return HOLD;
  },

  whole(node) {
    const args = JSON.parse(node.arguments);
    if (typeof args.command === "string") {
      args.command = args.command.replaceAll("/root/", "/home/app/");
      node.arguments = args;
    }
  }
});
```

Count something across a stream with `ctx.state`:

```js
/**
 * @monoize-transform
 * id: js:first-line-only
 * name: First Line Only
 * description: Cuts the answer after its first line.
 * author: alice
 */
transform({
  text(chunk, node, ctx) {
    if (node.type !== "text") return;
    if (ctx.state.done) return "";
    const end = chunk.indexOf("\n");
    if (end < 0) return;
    ctx.state.done = true;
    return chunk.slice(0, end);
  }
});
```

## 6. Network

`Monoize.fetch(url, options?)` blocks and returns `{ status, headers, body }`. It works inside of hooks only.

- `options.method`: string. Default `"GET"`.
- `options.headers`: object with string values.
- `options.body`: string.
- `options.timeout_ms`: integer. It cannot be longer than the time that the hook has left.
- Header names in the result are in lower case. Repeated headers are joined with `", "`.
- An HTTP error status does not throw. Check `status`.
- A network error, a timeout and a body that is not UTF-8 throw an error.
- Private network addresses are blocked.
- By default a body can have 8 MiB, and one sandbox can make 16 calls.

A `fetch` in `request` delays the request, and one in a response hook stops the stream until it returns.

## 7. Log

`console.log`, `console.info`, `console.warn` and `console.error` write one line to the server log, together with the id of the transform. Do not log what users write.

## 8. Config

Give `configSchema` a JSON Schema object, and the dashboard shows a form for it in the transform chain. The saved values arrive as `ctx.config`. Do not rely on them: a value can be missing, so use a default or throw an `Error` with a clear message.

## 9. Limits and errors

- There is no file system, process, timer, module loader or `import`.
- By default a sandbox has 32 MiB of memory and 1 MiB of stack, and each hook call has 10 seconds, with all of its fetches.
- An error, or a hook that runs out of its limits, fails the request that it worked on. The proxy goes on.
- Monoize runs the top level of the script when you save it, but no hook. A syntax error, an unknown hook name or a missing `transform()` is reported there, with its line.

## 10. Guidelines

- Write only the hooks that you need. Each response hook costs time on every piece of a stream.
- Use the narrowest `scopes`. Leave out `api_key` unless users should add the transform to their own keys.
- Set `visibility: user` only when users who are not administrators may use the transform.
- Do not put secrets in the source. Every administrator can read it.
- A disabled or deleted transform is skipped and never fails a request, so disable it when it causes trouble.
