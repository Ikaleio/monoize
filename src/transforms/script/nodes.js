// The nodes that a script sees, for `api.js`.
(function (host) {
  "use strict";
  const { stringify } = JSON;
  const { freeze } = Object;

  // A node whose content can be read and changed. `id` names it for the host.
  class Node {
    #id;
    constructor(id, facts) {
      this.#id = id;
      const { role: _, ...rest } = facts;
      freeze(Object.assign(this, rest));
    }
    /** The role of the node. Assignable on text nodes in request(). */
    get role() {
      return host.role(this.#id);
    }
    set role(value) {
      host.setRole(this.#id, String(value));
    }
    /** The words of the node. `undefined` when it has none. */
    get text() {
      return host.text(this.#id);
    }
    set text(value) {
      host.setText(this.#id, String(value));
    }
    /** The arguments of a call, as text. */
    get arguments() {
      return host.arguments(this.#id);
    }
    set arguments(value) {
      host.setArguments(
        this.#id,
        typeof value === "string" ? value : stringify(value),
      );
    }
    /** The number of bytes in `text`, which cannot be read at once when the text is on disk. */
    get size() {
      return host.size(this.#id);
    }
    /** Some bytes of a text of any size. */
    read(offset, length) {
      return host.read(this.#id, offset, length);
    }
    remove() {
      host.removeNode(this.#id);
    }
  }

  // A node that just started. Its content would be there in a complete response, but not in a
  // stream, so a script that reads it here would only work half of the time.
  class Opening {
    constructor(facts) {
      freeze(Object.assign(this, facts));
    }
    get text() {
      throw new Error(
        "a node has no text yet when it starts, return HOLD and read it in whole()",
      );
    }
    get arguments() {
      throw new Error(
        "a call has no arguments yet when it starts, return HOLD and read them in whole()",
      );
    }
  }

  const node = ([id, facts]) => new Node(id, facts);
  return { Opening, node };
});
