const statuses = new Map([
  ["approved", "published"],
  ["waiting", "pending"],
  ["spam", "spam"],
]);
const text = (value) => (typeof value === "string" && value.trim() ? value : null);
const identifier = (value) => (Number.isSafeInteger(value) ? String(value) : text(value));

function timestamp(value) {
  // Never infer the server's local time zone from an unqualified string.
  if (typeof value !== "string") return null;
  const date =
    /^(\d{4})-(\d{2})-(\d{2})T(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d+)?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/i.exec(
      value,
    );
  if (!date) return null;
  const [, year, month, day] = date.map(Number);
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const days = [0, 31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
  if (!year || !days[month] || day === 0 || day > days[month]) return null;
  const time = Date.parse(value);
  return Number.isFinite(time) ? new Date(time).toISOString() : null;
}

function markdown(row, parent) {
  const raw = text(row.orig) ?? text(row.comment);
  if (!raw) return null;
  if (!text(row.orig) && /^\s*<\/?[a-z][\w-]*(?:\s|\/?>)/i.test(raw)) return null;
  // Older Waline clients inserted a parent anchor. Preserve the mention, not the obsolete ID.
  return raw.replace(/^\[(@[^\]\n]*)\]\(#([^)]+)\):/, (all, name, id) =>
    parent === id ? `${name}:` : all,
  );
}

export function convert(input, instance, pages, includeNetwork = false) {
  if (input?.type !== "waline" || input.version !== 1 || !Array.isArray(input.data?.Comment))
    throw new Error("unsupported-export");
  if (
    !pages ||
    Array.isArray(pages) ||
    typeof pages !== "object" ||
    Object.values(pages).some((v) => !text(v))
  )
    throw new Error("invalid-map");

  const rows = input.data.Comment;
  // Waline joins these three fields while rendering, not while exporting.
  const authors = new Map();
  for (const user of input.data.Users ?? []) {
    const id = identifier(user?.objectId);
    if (!id) continue;
    authors.set(
      id,
      authors.has(id)
        ? null
        : {
            name: text(user.display_name) ?? "匿名",
            email: text(user.email),
            website: text(user.url),
          },
    );
  }
  const pageSources = new Map();
  const conflicts = new Set();
  for (const row of rows) {
    const page = text(row?.url);
    if (!page) continue;
    const target = Object.hasOwn(pages, page) ? pages[page] : page;
    if (pageSources.has(target) && pageSources.get(target) !== page) conflicts.add(target);
    pageSources.set(target, page);
  }
  const counts = new Map();
  const byId = new Map();
  const issues = [];
  for (const row of rows) {
    const id = identifier(row?.objectId);
    counts.set(id, (counts.get(id) ?? 0) + 1);
  }
  for (const [index, row] of rows.entries()) {
    const id = identifier(row?.objectId);
    const fail = (reason) => issues.push({ index, id, reason });
    if (!id) {
      fail("missing-id");
      continue;
    }
    if (counts.get(id) > 1) {
      fail("duplicate-id");
      continue;
    }
    const page = text(row.url);
    if (!page) {
      fail("missing-page");
      continue;
    }
    const pageId = Object.hasOwn(pages, page) ? pages[page] : page;
    if (conflicts.has(pageId)) {
      fail("page-mapping-conflict");
      continue;
    }
    const status = statuses.get(row.status);
    if (!status) {
      fail("unknown-status");
      continue;
    }
    const createdAt = timestamp(row.insertedAt ?? row.createdAt);
    if (!createdAt) {
      fail("invalid-time");
      continue;
    }
    const parent = identifier(row.pid);
    const content = markdown(row, parent);
    if (!content) {
      fail("missing-or-rendered-content");
      continue;
    }
    const url = URL.parse(page);
    const account = identifier(row.user_id);
    const author = account
      ? authors.get(account)
      : { name: text(row.nick) ?? "匿名", email: text(row.mail), website: text(row.link) };
    if (!author) {
      fail("unresolved-author");
      continue;
    }
    const comment = {
      id,
      pageId,
      url: url && ["https:", "http:"].includes(url.protocol) ? page : null,
      rootId: null,
      replyToId: parent,
      status,
      createdAt,
      editedAt: null,
      deletedAt: null,
      author,
      content,
      notifyOnReply: false,
      ...(includeNetwork ? { ip: text(row.ip), userAgent: text(row.ua) } : {}),
    };
    byId.set(id, { comment, page, rid: identifier(row.rid), fail });
  }

  // Resolve in parent-first order without recursion, including arbitrarily long legacy chains.
  for (const start of byId.values()) {
    const path = [];
    let item = start;
    while (item && !item.state) {
      item.state = "visiting";
      path.push(item);
      item = byId.get(item.comment.replyToId);
    }
    for (const entry of path.reverse()) {
      const { comment, rid } = entry;
      const parent = byId.get(comment.replyToId);
      let reason;
      if (comment.replyToId) {
        if (!parent) reason = "missing-parent";
        else if (parent.state === "visiting") reason = "cycle";
        else if (parent.state !== "valid") reason = "invalid-ancestor";
        else if (parent.page !== entry.page) reason = "cross-page";
        else comment.rootId = parent.comment.rootId ?? parent.comment.id;
      }
      if (!reason && rid && rid !== comment.rootId) reason = "root-mismatch";
      entry.state = reason ? "invalid" : "valid";
      if (reason) entry.fail(reason);
    }
  }
  const comments = Array.from(byId.values())
    .filter((x) => x.state === "valid")
    .map((x) => x.comment);
  return {
    output: {
      format: "recado",
      version: 1,
      exportedAt: new Date().toISOString(),
      source: { name: "waline", instance },
      site: { name: instance },
      comments,
      unsubscriptions: [],
    },
    report: { total: rows.length, converted: comments.length, skipped: issues.length, issues },
  };
}
