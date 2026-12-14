#!/usr/bin/env node
import { readFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { convert } from "./convert.mjs";

try {
  const { values } = parseArgs({
    options: {
      source: { type: "string" },
      map: { type: "string" },
      "include-network": { type: "boolean" },
      tolerant: { type: "boolean" },
    },
  });
  if (!values.source?.trim()) throw new Error("missing-source");
  const pages = values.map ? JSON.parse(readFileSync(values.map, "utf8")) : {};
  const input = JSON.parse(readFileSync(0, "utf8"));
  const { output, report } = convert(input, values.source, pages, values["include-network"]);
  console.error(JSON.stringify(report));
  if (report.skipped && !values.tolerant) process.exitCode = 1;
  else console.log(JSON.stringify(output));
} catch (error) {
  // JSON parser errors can include fragments of the input, including credentials.
  console.error(
    JSON.stringify({
      error:
        error instanceof SyntaxError
          ? "invalid-json"
          : (error.code ??
            (["missing-source", "unsupported-export", "invalid-map"].includes(error.message)
              ? error.message
              : "conversion-failed")),
    }),
  );
  process.exitCode = 1;
}
