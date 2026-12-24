// Reads the member `replace` of a script into the rules for `replace.rs`.
(function readReplace(replace) {
  "use strict";
  const { keys } = Object;
  const MEMBERS = { with: "string", min: "number", arguments: "boolean" };

  // An object stands for a key, of which the script only knows the start.
  function readKey(find, rule) {
    const fail = (why) => {
      throw new TypeError(`replace[${JSON.stringify(find)}] ${why}`);
    };
    if (find === "") fail("needs the start of the key");
    if (rule.with === undefined) fail("needs `with`, the text to write");
    for (const name of keys(rule)) {
      if (!keys(MEMBERS).includes(name))
        fail(`has no \`${name}\`, use ${keys(MEMBERS).join(", ")}`);
      const type = MEMBERS[name];
      if (typeof rule[name] !== type) fail(`needs a ${type} in \`${name}\``);
    }
    const { min = 20, arguments: inArguments = false } = rule;
    if (!Number.isSafeInteger(min) || min < 1)
      fail("needs a positive integer in `min`");
    return { find, with: rule.with, key: { min, arguments: inArguments } };
  }

  return keys(replace ?? {}).map((find) => {
    const rule = replace[find];
    return rule !== null && typeof rule === "object"
      ? readKey(find, rule)
      : { find, with: String(rule) };
  });
});
