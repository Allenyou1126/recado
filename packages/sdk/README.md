# @allenyou/recado-sdk

仅包含 Recado 公开评论接口。ESM、原生 Fetch、零运行时依赖。TypeScript 使用 `@types/mdast` 和 `@types/hast` 两项 peer 类型；无须引入渲染器。浏览器和服务端须支持 `AbortSignal.any` 与 `AbortSignal.timeout`（若设置超时）。

```sh
npm install @allenyou/recado-sdk
```

```ts
import { createClient, RecadoError } from '@allenyou/recado-sdk';

const { comments } = createClient({
  endpoint: 'https://comments.example.org',
  siteId: '019b2c3d-1234-7000-8000-123456789abc',
  format: 'hast', // 不指定时是 html
  timeout: 10000,
});

const pageId = 'articles/first-post';
const { items, nextCursor } = await comments.list({ pageId, replies: { limit: 5 } });
for (const thread of items) {
  if (!thread.deleted) console.log(thread.author.name, thread.content.children);
  // 已删除的根仍可能有回复。每个讨论串有自己的 nextCursor。
  if (thread.replies?.nextCursor) {
    await comments.replies({ id: thread.id, cursor: thread.replies.nextCursor });
  }
}
if (nextCursor) await comments.list({ pageId, cursor: nextCursor });
await comments.count({ pageIds: [pageId] });
await comments.latest({ includeReplies: false, limit: 5, format: 'markdown' });

try {
  const result = await comments.create({
    pageId,
    author: { name: '小明', email: 'reader@example.org' },
    content: '谢谢分享。',
    // 可选：url 显式提供原文地址；replyToId 指向实际回复对象。
  });
  if ('status' in result) console.log('等待审核');
  else await comments.get({ id: result.id });
} catch (error) {
  if (error instanceof RecadoError) console.log(error.status, error.code);
  else throw error;
}
```

`markdown` 与 `mdast` 是不可信输入，必须在渲染时自行执行安全过滤。`html` 与 `hast` 由服务端过滤；若再插入自定义插件，请重新评估输出安全性。服务端不执行高亮或公式排版。所有节点均省略位置。标签来自未经验证的邮箱，不能据此授权。

`fetch` 可在初始化时替换；所有调用接受 `signal`。客户端不获取页面 URL、不发送 Cookie、不自动重试、缓存或订阅 UI。使用邮件地址时，站点可能发送回复通知，邮件提供退订入口。
