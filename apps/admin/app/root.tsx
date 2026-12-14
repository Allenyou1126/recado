import { Links, Meta, Outlet, Scripts, ScrollRestoration } from "react-router";
import "./tokens.css";
import "./style.css";

export function Layout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="zh-CN">
      <head>
        <meta charSet="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <title>Recado · 评论管理</title>
        <Meta />
        <Links />
      </head>
      <body>
        {children}
        <ScrollRestoration />
        <Scripts />
      </body>
    </html>
  );
}
export function HydrateFallback() {
  return (
    <div role="status" className="loading">
      正在读取站点…
    </div>
  );
}
export default function App() {
  return <Outlet />;
}
