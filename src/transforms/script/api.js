// The API of a script. Runs before the script, and keeps the host functions to itself.
(function (host, nodes, readReplace) {
  "use strict";
  const { parse, stringify } = JSON;
  const { freeze, keys } = Object;
  const { Opening, node } = nodes;
  const HOOKS = ["request", "node", "text", "whole", "replace", "configSchema"];
  const DROP = Symbol("DROP");
  const HOLD = Symbol("HOLD");
  let hooks;
  let rules;

  function transform(definition) {
    if (hooks !== undefined) throw new Error("transform() was called twice");
    if (definition === null || typeof definition !== "object") {
      throw new TypeError(
        "transform() takes an object, such as { request(req) { ... } }",
      );
    }
    for (const name of keys(definition)) {
      if (!HOOKS.includes(name)) {
        throw new TypeError(
          `transform() has no \`${name}\`, use ${HOOKS.join(", ")}`,
        );
      }
      const isData = name === "replace" || name === "configSchema";
      if (typeof definition[name] !== (isData ? "object" : "function")) {
        throw new TypeError(
          `\`${name}\` has to be ${isData ? "an object" : "a function"}`,
        );
      }
    }
    rules = readReplace(definition.replace);
    hooks = definition;
  }

  function show(value) {
    if (typeof value === "string") return value;
    try {
      return stringify(value) ?? String(value);
    } catch {
      return String(value);
    }
  }
  const log =
    (level) =>
    (...values) =>
      host.log(level, values.map(show).join(" "));

  Object.assign(globalThis, {
    transform,
    DROP,
    HOLD,
    console: freeze({
      log: log("info"),
      info: log("info"),
      warn: log("warn"),
      error: log("error"),
    }),
    Monoize: freeze({
      fetch: (url, options = {}) =>
        parse(host.fetch(stringify({ url: String(url), options }))),
    }),
  });

  const request = freeze({
    get: (path) => parse(host.get(String(path)))[0],
    set: (path, value) => host.set(String(path), stringify(value) ?? "null"),
    remove: (path) => host.remove(String(path)),
    get nodes() {
      return parse(host.nodes()).map(node);
    },
    insert: (index, { role, text }) =>
      node(parse(host.insert(index, String(role), String(text)))),
    get tools() {
      return parse(host.tools());
    },
    addTool: (tool) => host.addTool(stringify(tool)),
    removeTool: (name) => host.removeTool(String(name)),
    renameTool: (from, to) => host.renameTool(String(from), String(to)),
  });

  return freeze({
    DROP,
    HOLD,
    Opening,
    node,
    request,
    /** What to replace, for `replace.rs`. */
    rules: () => rules,
    /** What the script passed to transform(). */
    hooks() {
      if (hooks !== undefined) return hooks;
      throw new Error(
        globalThis.transform === transform
          ? "the script never calls transform()"
          : "this is the old form `function transform(ctx)`, write transform({ request(req) { ... } })",
      );
    },
  });
});
