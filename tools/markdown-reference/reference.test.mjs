import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { unified } from "unified";
import parse from "remark-parse";
import gfm from "remark-gfm";
import math from "remark-math";
import rehype from "remark-rehype";
import katex from "rehype-katex";
import shiki from "@shikijs/rehype";
import { removePosition } from "unist-util-remove-position";

const reference = unified().use(parse).use(gfm).use(math).use(rehype);
function render(input) {
  return JSON.parse(
    execFileSync("cargo", ["run", "-q", "-p", "recado-markdown", "--example", "render"], {
      input,
      encoding: "utf8",
    }),
  );
}
for (const input of [
  "# 你好 🌱\n\n> *a* and **b**\n\n~~old~~ `x`\n\n---",
  "- [x] 已完成\n- 普通\n\n3. third\n4. fourth",
  "| A | B |\n| :-- | ---: |\n| 1 | 2 |",
  'Inline $x$\n\n$$ info\nx^2\n$$\n\n```rust title="run.rs"\nfn main() {}\n```',
]) {
  test(`Unified reference: ${input.slice(0, 12)}`, () => {
    const md = reference.parse(input);
    removePosition(md, { force: true });
    const actual = render(input);
    assert.deepEqual(actual.mdast, md);
    assert.deepEqual(actual.hast, reference.runSync(md));
  });
}
test("HAST runs directly through client math and code plugins", async () => {
  const { hast } = render("公式：$x$\n\n```rust\nfn main() {}\n```");
  const result = await unified()
    .use(katex)
    .use(shiki, { theme: "github-light", langs: ["rust"] })
    .run(hast);
  assert.match(JSON.stringify(result), /katex-mathml/);
  assert.match(JSON.stringify(result), /shiki/);
});
