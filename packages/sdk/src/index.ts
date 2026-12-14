import type { Literal, Root as MdastRoot } from "mdast";
import type { Root as HastRoot } from "hast";
import type { components, operations } from "./generated.js";

// Separate map keys allow these declarations to coexist with mdast-util-math.
export interface MathNode extends Literal {
  type: "math";
  meta?: string | null;
}
export interface InlineMathNode extends Literal {
  type: "inlineMath";
}
declare module "mdast" {
  interface BlockContentMap {
    recadoMath: MathNode;
  }
  interface PhrasingContentMap {
    recadoInlineMath: InlineMathNode;
  }
  interface RootContentMap {
    recadoMath: MathNode;
    recadoInlineMath: InlineMathNode;
  }
}

type Schema = components["schemas"];
type Query = operations["listComments"]["parameters"]["query"];
export type ContentFormat = NonNullable<Query["format"]>;
export interface ContentFormatMap {
  html: string;
  markdown: string;
  mdast: MdastRoot;
  hast: HastRoot;
}
export type Comment<F extends ContentFormat = "html"> = Omit<Schema["Comment"], "content"> & {
  content: ContentFormatMap[F];
};
export type Deleted = Schema["Deleted"];
export type Pending = operations["createComment"]["responses"][202]["content"]["application/json"];
export interface Page<T> {
  items: T[];
  nextCursor: string | null;
}
export type Thread<F extends ContentFormat = "html"> = (Comment<F> | Deleted) & {
  replies?: Page<Comment<F>>;
};
export type CreateComment = Schema["Create"];
export type CommentCount = Schema["Count"];
export type Problem = Schema["Problem"] & { detail?: string };

export class RecadoError extends Error {
  readonly code: string;
  constructor(
    public readonly status: number,
    public readonly problem: Problem,
  ) {
    super(problem.detail ?? problem.title);
    this.name = "RecadoError";
    this.code = problem.code;
  }
}

export interface ClientOptions<F extends ContentFormat = "html"> {
  endpoint: string;
  siteId: string;
  format?: F;
  /** Milliseconds. If omitted, no timeout is imposed by this client. */
  timeout?: number;
  fetch?: typeof globalThis.fetch;
}
export type RequestOptions = { signal?: AbortSignal };
type WithFormat<F extends ContentFormat> = RequestOptions & { format?: F };
type Paging = Pick<Query, "sort" | "limit" | "cursor">;
type List<F extends ContentFormat> = WithFormat<F> &
  Paging & { pageId: string; replies?: Pick<Paging, "limit" | "sort"> };
type Params = Record<string, string | number | boolean | undefined>;
function segment(id: string) {
  if (!id || id === "." || id === "..") throw new TypeError("An identifier is required");
  return encodeURIComponent(id);
}

export function createClient<Default extends ContentFormat = "html">(
  options: ClientOptions<Default>,
) {
  const endpoint = new URL(options.endpoint);
  if (
    !["https:", "http:"].includes(endpoint.protocol) ||
    endpoint.username ||
    endpoint.password ||
    endpoint.search ||
    endpoint.hash
  )
    throw new TypeError("Expected an HTTP(S) endpoint without credentials, query or fragment");
  const base = `${endpoint.href.replace(/\/+$/, "")}/api/v1/sites/${segment(options.siteId)}/comments`;
  const fetcher = options.fetch ?? globalThis.fetch.bind(globalThis);
  const fallback = options.format ?? "html";
  const timeout = options.timeout;
  async function request<T>(
    path: string,
    params: Params,
    signal?: AbortSignal,
    body?: unknown,
  ): Promise<T> {
    const url = new URL(base + path);
    for (const [k, v] of Object.entries(params))
      if (v !== undefined) url.searchParams.set(k, String(v));
    if (timeout !== undefined) {
      const deadline = AbortSignal.timeout(timeout);
      signal = signal ? AbortSignal.any([signal, deadline]) : deadline;
    }
    signal?.throwIfAborted();
    const response = await fetcher(url, {
      method: body === undefined ? "GET" : "POST",
      signal,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: "error",
      ...(body === undefined
        ? {}
        : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
    });
    if (!response.ok) {
      const problem = await response.json().catch(() => null);
      signal?.throwIfAborted();
      throw new RecadoError(response.status, {
        type: problem?.type ?? "about:blank",
        title: problem?.title ?? (response.statusText || "Request failed"),
        detail: problem?.detail,
        status: response.status,
        code: problem?.code ?? "HTTP_ERROR",
      });
    }
    return response.json();
  }
  return {
    comments: {
      list<F extends ContentFormat = Default>({
        pageId,
        format,
        signal,
        sort,
        limit,
        cursor,
        replies,
      }: List<F>) {
        return request<Page<Thread<F>>>(
          "",
          {
            pageId,
            format: format ?? fallback,
            sort,
            limit,
            cursor,
            replyLimit: replies?.limit,
            replySort: replies?.sort,
          },
          signal,
        );
      },
      get<F extends ContentFormat = Default>({
        id,
        format,
        signal,
      }: WithFormat<F> & { id: string }) {
        return request<Comment<F> | Deleted>(
          "/" + segment(id),
          { format: format ?? fallback },
          signal,
        );
      },
      create<F extends ContentFormat = Default>({
        format,
        signal,
        ...draft
      }: WithFormat<F> & CreateComment) {
        return request<Comment<F> | Pending>("", { format: format ?? fallback }, signal, draft);
      },
      replies<F extends ContentFormat = Default>({
        id,
        format,
        signal,
        sort,
        limit,
        cursor,
      }: WithFormat<F> & Paging & { id: string }) {
        return request<Page<Comment<F>>>(
          `/${segment(id)}/replies`,
          { format: format ?? fallback, sort, limit, cursor },
          signal,
        );
      },
      latest<F extends ContentFormat = Default>({
        format,
        signal,
        sort,
        limit,
        cursor,
        includeReplies,
      }: WithFormat<F> & Paging & { includeReplies?: boolean } = {}) {
        return request<Page<Comment<F>>>(
          "/latest",
          { format: format ?? fallback, sort, limit, cursor, includeReplies },
          signal,
        );
      },
      count({ pageIds, signal }: RequestOptions & Schema["Batch"]) {
        return request<{ items: CommentCount[] }>("/count", {}, signal, { pageIds });
      },
    },
  };
}
