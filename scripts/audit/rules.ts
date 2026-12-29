type Point = {
  byteOffset: { start: number; end: number };
  start: { line: number };
  end: { line: number };
};
type Match = { ruleId: string; range: Point; text: string };
type Finding = { id: string; line: number; value: number; limit: number };

function rules(language: string) {
  const rust = language === "Rust";
  const any = (...names: string[]) => ({
    any: names.map((kind) => ({ kind })),
  });
  const functions = rust
    ? any("function_item", "closure_expression")
    : any(
        "function_declaration",
        "function_expression",
        "method_definition",
        "arrow_function",
        "generator_function",
        "generator_function_declaration",
      );
  const params = rust
    ? any("parameters", "closure_parameters")
    : any("formal_parameters");
  const checks = {
    fn: functions,
    block: { kind: rust ? "block" : "statement_block" },
    param: {
      ...(rust
        ? any(
            "parameter",
            "self_parameter",
            "variadic_parameter",
            "identifier",
            "tuple_pattern",
            "struct_pattern",
            "reference_pattern",
            "mut_pattern",
          )
        : any(
            ...(language === "JavaScript"
              ? []
              : ["required_parameter", "optional_parameter"]),
            "identifier",
            "assignment_pattern",
            "rest_pattern",
            "object_pattern",
            "array_pattern",
          )),
      inside: { ...params, inside: functions },
      nthChild: {
        position: "n+8",
        ofRule: {
          not: rust
            ? any("line_comment", "block_comment", "attribute_item")
            : any("comment"),
        },
      },
    },
    ...(rust
      ? {
          unsafe: any("unsafe_block", "foreign_mod_item"),
          lint: any("attribute_item", "inner_attribute_item"),
          blocking: {
            kind: "call_expression",
            has: {
              field: "function",
              regex:
                "^(::)?(std::(fs::(read|read_to_string|write|copy|remove_file|create_dir_all)|thread::sleep)|reqwest::blocking::.*)$",
            },
            inside: {
              kind: "function_item",
              regex: "^[^{]*\\basync\\s+fn\\b",
              stopBy: { kind: "closure_expression" },
            },
          },
          replay: {
            kind: "field_declaration",
            has: {
              field: "name",
              regex: "^(raw_request_snapshot|native_replay|raw_request_copy)$",
            },
          },
          clone: {
            any: ["request.clone()", "urp_request.clone()", "req.clone()"].map(
              (pattern) => ({ pattern }),
            ),
          },
        }
      : { lint: { kind: "comment" } }),
  };
  return Object.entries(checks)
    .map(([id, rule]) =>
      JSON.stringify({ id, language, rule, severity: "hint", message: id }),
    )
    .join("\n---\n");
}

function scan(language: string, source: string): Match[] {
  const result = Bun.spawnSync(
    [
      "ast-grep",
      "scan",
      "--stdin",
      "--inline-rules",
      rules(language),
      "--json=compact",
    ],
    {
      stdin: Buffer.from(source),
      stderr: "inherit",
      maxBuffer: 64 * 1024 * 1024,
    },
  );
  if (!result.success) throw new Error(`ast-grep failed for ${language}`);
  return JSON.parse(result.stdout.toString()).sort(
    (a: Match, b: Match) => a.range.byteOffset.start - b.range.byteOffset.start,
  );
}

function needsReason(text: string) {
  if (text.startsWith("#")) {
    return (
      /\b(?:allow|expect)\s*\(/.test(text) &&
      !/\breason\s*=\s*"\s*[^"\s]/.test(text)
    );
  }
  return (
    /\b(?:(?:eslint|oxlint)-disable(?:-next-line|-line)?|@ts-(?:ignore|expect-error|nocheck))\b/.test(
      text,
    ) && !/\s--\s+\S/.test(text)
  );
}

function findings(path: string, source: string) {
  const language = path.endsWith(".rs")
    ? "Rust"
    : path.endsWith(".tsx")
      ? "Tsx"
      : /\.([cm]?)ts$/.test(path)
        ? "TypeScript"
        : "JavaScript";
  const nodes = scan(language, source);
  const out: Finding[] = [];
  const stack: {
    end: number;
    block: boolean;
    scope: string;
    depth: number;
    args: number;
  }[] = [];
  // Nested callbacks start a new scope. Braces in strings, JSX and object literals are not blocks.
  for (const { ruleId, range, text } of nodes) {
    const { start, end } = range.byteOffset;
    while (stack.length && stack.at(-1)!.end <= start) stack.pop();
    const parent = stack.at(-1);
    const line = range.start.line + 1;
    const emit = (id: string, value = 1, limit = 0) => {
      if (value > limit) out.push({ id, line, value, limit });
    };
    if (ruleId === "fn") {
      const scope = text.split(/[({|\n]/, 1)[0].trim() || "callback";
      stack.push({ end, block: false, scope, depth: 0, args: 7 });
      emit(
        `${scope}: function lines`,
        range.end.line - range.start.line + 1,
        120,
      );
    } else if (ruleId === "block") {
      const depth = parent?.block ? parent.depth + 1 : 0;
      const scope = parent?.scope ?? "module";
      stack.push({ end, block: true, depth, scope, args: 0 });
      emit(`${scope}: nesting`, depth, 5);
    } else if (ruleId === "param" && parent) {
      emit(`${parent.scope}: parameters`, ++parent.args, 7);
    } else if (ruleId === "lint") {
      if (needsReason(text)) emit(`missing suppression reason: ${text.trim()}`);
    } else if (ruleId === "replay") {
      if (path.startsWith("crates/core/src/urp/")) emit("URP raw replay field");
    } else if (ruleId === "clone") {
      if (
        /^crates\/core\/src\/handlers\/(?:nonstream|streaming|routing)(?:\/|\.rs)/.test(
          path,
        )
      )
        emit(`${parent?.scope}: full request clone (${text})`);
    } else if (ruleId === "blocking") {
      emit(`${parent?.scope}: blocking I/O inside async fn`);
    } else if (ruleId === "unsafe") emit("unsafe block or FFI");
  }
  return out;
}

export function inspectSource(path: string, source: string, old: string) {
  const current = findings(path, source);
  if (!current.length) return true;
  const existing = old ? findings(path, old) : [];
  let ok = true;
  for (const { id, line, value, limit } of current) {
    const i = existing.findIndex((f) => f.id === id && f.value >= value);
    if (i >= 0) {
      existing.splice(i, 1);
      continue;
    }
    console.error(
      `${path}:${line}: ${id}${limit ? ` (${value} > ${limit})` : ""}`,
    );
    ok = false;
  }
  return ok;
}
