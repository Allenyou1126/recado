import { Form, Link, useSearchParams, useRevalidator } from "react-router";
import { useState } from "react";
import { Check, ChevronDown, RefreshCw, Search, Reply, Trash2 } from "lucide-react";
import type { Comment, Workspace } from "./api";
import { Change, Confirm, Dialog, Empty, Key, Save, Stamp } from "./shared";

const statuses = { pending: "待审核", published: "已发布", hidden: "已隐藏", spam: "垃圾评论" };
const filters = { "": "全部", ...statuses, trash: "回收站" };
export default function Comments({ data }: { data: Workspace }) {
  const [params] = useSearchParams();
  const refresh = useRevalidator();
  const active = params.get("deleted") === "true" ? "trash" : (params.get("status") ?? "");
  const { items, nextCursor, pageCounts } = data.comments!;
  const url = (props: Record<string, string>) => {
    const q = new URLSearchParams(params);
    q.delete("cursor");
    for (const [k, v] of Object.entries(props))
      if (v) q.set(k, v);
      else q.delete(k);
    return "?" + q.toString();
  };
  return (
    <>
      <header>
        <h1>评论管理</h1>
        <button
          className="secondary"
          onClick={() => refresh.revalidate()}
          disabled={refresh.state !== "idle"}
        >
          <RefreshCw />
          刷新
        </button>
      </header>
      <div className="tabs" aria-label="审核状态">
        {Object.entries(filters).map(([key, label]) => (
          <Link
            key={key}
            aria-current={active === key ? "page" : undefined}
            to={url({ status: key === "trash" ? "" : key, deleted: key === "trash" ? "true" : "" })}
          >
            {label}
          </Link>
        ))}
      </div>
      <Form method="get" className="filters" key={params.toString()}>
        {active && (
          <input
            type="hidden"
            name={active === "trash" ? "deleted" : "status"}
            value={active === "trash" ? "true" : active}
          />
        )}
        <div className="search">
          <Search />
          <input
            type="search"
            placeholder="搜索正文、昵称或邮箱"
            aria-label="搜索评论"
            name="q"
            defaultValue={params.get("q") ?? ""}
          />
        </div>
        <input
          name="pageId"
          aria-label="页面标识"
          placeholder="页面标识"
          defaultValue={params.get("pageId") ?? ""}
        />
        <button className="primary">搜索</button>
        {(params.get("q") || params.get("pageId")) && (
          <Link to={url({ pageId: "", q: "" })}>清除</Link>
        )}
      </Form>
      {pageCounts && (
        <p role="status">
          本站此页公开主评论 {pageCounts.rootCount} 条，共 {pageCounts.totalCount} 条
        </p>
      )}
      {!items.length ? (
        <Empty>
          {params.get("q") || params.get("pageId")
            ? "没有匹配的评论"
            : active
              ? "此分类暂无评论"
              : "还没有评论，接入站点后将在此显示"}
        </Empty>
      ) : (
        <div className="queue">
          {items.map((c) => (
            <Row
              key={c.id}
              comment={c}
              owner={data.site?.role === "owner"}
              pageUrl={url({ pageId: c.pageId })}
            />
          ))}
        </div>
      )}
      <div className="actions end">
        {params.has("cursor") && <Link to={url({})}>回到首页</Link>}
        {nextCursor && (
          <Link className="button secondary" to={url({ cursor: nextCursor })}>
            下一页 <span aria-hidden="true">→</span>
          </Link>
        )}
      </div>
    </>
  );
}

function Row({
  comment: c,
  owner,
  pageUrl,
}: {
  comment: Comment;
  owner: boolean;
  pageUrl: string;
}) {
  const [editing, setEditing] = useState(false);
  return (
    <article className="comment">
      <div className="initial" aria-hidden="true">
        {Array.from(c.author.name)[0]}
      </div>
      <div className="message">
        <div className="byline">
          <details>
            <summary
              className="author-info"
              aria-label={`查看 ${c.author.name} 的访客资料`}
              title="访客资料"
            >
              <b>{c.author.name}</b>
              <ChevronDown />
            </summary>
            <dl>
              {[
                ["邮箱", c.author.email],
                ["个人网站", c.author.website],
                ["IP", c.ip],
                ["归属地", [...new Set([c.location?.country, c.location?.region, c.location?.city].filter(Boolean))].join(" · ")],
                ["运营商", c.location?.isp],
                ["操作系统", [c.device?.os?.name, c.device?.os?.version].filter(Boolean).join(" ")],
                ["浏览器", [c.device?.browser?.name, c.device?.browser?.version].filter(Boolean).join(" ")],
                ["原始 UA", c.userAgent],
                ["来源", c.url],
                ["评论 ID", c.id],
                ["回复对象", c.replyToId],
              ].map(([k, v]) =>
                v ? (
                  <div key={k}>
                    <dt>{k}</dt>
                    <dd>{v}</dd>
                  </div>
                ) : null,
              )}
            </dl>
          </details>
          <span className={"status " + c.status}>
            {c.deletedAt ? "已删除" : statuses[c.status]}
          </span>
          <Stamp iso={c.createdAt} />
        </div>
        <div className="page-ref">
          {c.replyToId && <Reply aria-label="回复" role="img" />}
          <Link to={pageUrl}>{c.pageId}</Link>
          {c.editedAt && <span>已编辑</span>}
        </div>
        <div className="body">{c.content}</div>
      </div>
      <div className="moderate">
        <Change>
          <Key id={c.id} />
          <div className="actions">
            {c.deletedAt ? (
              <Save intent="restore" kind="secondary">
                恢复
              </Save>
            ) : (
              <>
                {c.status !== "published" && (
                  <Save intent="published" kind="accept">
                    <Check />
                    {c.status === "pending" ? "通过" : "发布"}
                  </Save>
                )}
                {c.status !== "hidden" && (
                  <Save intent="hidden" kind="">
                    隐藏
                  </Save>
                )}
                {c.status !== "spam" && (
                  <Save intent="spam" kind="">
                    标为垃圾
                  </Save>
                )}
                <button type="button" onClick={() => setEditing(true)}>
                  编辑
                </button>
                <button
                  className="danger icon"
                  name="intent"
                  value="trash"
                  aria-label="移入回收站"
                  title="移入回收站"
                >
                  <Trash2 />
                </button>
              </>
            )}
          </div>
        </Change>
        {c.deletedAt && owner && (
          <Confirm title="彻底删除" submit="永久删除评论" intent="purge" id={c.id}>
            <p>将清除 {c.author.name} 的这条评论和访客资料，无法恢复。</p>
          </Confirm>
        )}
      </div>
      {editing && (
        <Dialog title="编辑评论" close={() => setEditing(false)}>
          <Change onSuccess={() => setEditing(false)}>
            <Key id={c.id} />
            <label>
              昵称
              <input required name="name" defaultValue={c.author.name} />
            </label>
            <label>
              邮箱
              <input type="email" name="email" defaultValue={c.author.email ?? ""} />
              <small>修改邮箱将停止此条回复通知。</small>
            </label>
            <label>
              个人网站
              <input type="url" name="website" defaultValue={c.author.website ?? ""} />
            </label>
            <label>
              评论正文
              <textarea rows={6} name="content" required defaultValue={c.content} />
            </label>
            <div className="actions end">
              <button type="button" onClick={() => setEditing(false)}>
                取消
              </button>
              <Save intent="edit">保存修改</Save>
            </div>
          </Change>
        </Dialog>
      )}
    </article>
  );
}
