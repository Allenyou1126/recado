import type { Root as Mdast } from "mdast";
import type { Root as Hast } from "hast";
import type {} from "mdast-util-math";
import { createClient, type Comment, type ContentFormat } from "@allenyou/recado-sdk";
const config = { endpoint: "https://example.org", siteId: "example" };
const normal = createClient(config);
const html: string = (await normal.comments.latest()).items[0]!.content;
const md = createClient({ ...config, format: "mdast" });
const root = await md.comments.list({ pageId: "blog", replies: { limit: 1 } });
const first = root.items[0]!;
if (!first.deleted) {
  const value: Mdast = first.content;
  const next: Mdast | undefined = first.replies?.items[0]?.content;
  for (const node of value.children) if (node.type === "math") node.value.toUpperCase();
  // @ts-expect-error A tree is not a string.
  first.content.trim();
  // @ts-expect-error No private visitor fields in public payloads.
  void first.author.email;
  void next;
} else {
  // @ts-expect-error Deleted roots do not contain a body.
  void first.content;
}
const created = await md.comments.create({
  pageId: "p",
  author: { name: "hello" },
  content: "a",
  turnstileToken: "fixture",
  format: "hast",
});
if (!("status" in created)) {
  const value: Hast = created.content;
  void value;
}
// @ts-expect-error Unsupported format.
normal.comments.get({ id: "a", format: "xml" });
// @ts-expect-error Page identifier is required.
md.comments.list({});
const s: Comment<ContentFormat>["content"] = html;
void s;
