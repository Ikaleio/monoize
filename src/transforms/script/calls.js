// Runs the hooks of a script for the host, with the API from `api.js`.
(function (api) {
  "use strict";
  const { parse, stringify } = JSON;
  const { keys } = Object;
  const { DROP, HOLD, Opening, node, request } = api;
  const context = { state: {} };
  const openings = new Map();
  const actions = {
    describe() {
      const hooks = api.hooks();
      const { replace = {}, configSchema } = hooks;
      const pairs = keys(replace).map((find) => [find, String(replace[find])]);
      return stringify({
        hooks: keys(hooks),
        replace: pairs,
        configSchema,
      });
    },
    begin(facts) {
      Object.assign(context, parse(facts));
    },
    request() {
      api.hooks().request(request, context);
    },
    // Returns "drop", "hold", or nothing.
    node(index, facts) {
      const hooks = api.hooks();
      const opening = new Opening(parse(facts));
      openings.set(index, opening);
      if (hooks.node === undefined)
        return hooks.whole === undefined ? undefined : "hold";
      const verdict = hooks.node(opening, context);
      if (verdict === undefined) return undefined;
      if (verdict === DROP) return "drop";
      if (verdict === HOLD && hooks.whole !== undefined) return "hold";
      if (verdict === HOLD)
        throw new Error("node() returned HOLD, but there is no whole()");
      throw new TypeError("node() has to return DROP, HOLD or nothing");
    },
    text(index, chunk) {
      const words = api.hooks().text(chunk, openings.get(index), context);
      if (words === undefined || typeof words === "string") return words;
      throw new TypeError("text() has to return a string or nothing");
    },
    // Returns whether to keep the node.
    whole(facts) {
      const verdict = api.hooks().whole(node(parse(facts)), context);
      if (verdict === undefined) return true;
      if (verdict === DROP) return false;
      throw new TypeError("whole() has to return DROP or nothing");
    },
  };
  // The host finds this between two calls. A script can neither replace nor list it.
  Object.defineProperty(globalThis, "__monoize_call", {
    value: (action, first, second) => actions[action](first, second),
  });
});
