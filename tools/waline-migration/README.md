# Waline → Recado

在 Node 22.18+ 运行，不需要连接数据库或安装依赖。输入是 Waline 的 `type: "waline"`、`version: 1` 导出（`data.Comment`），不是公开 API 的已渲染评论列表。参考 `@waline/vercel` 1.43.9 内含的 `@waline/core` 0.1.0 导出与写入逻辑。先用脱敏样本核对自己的版本。

```sh
umask 077
node tools/waline-migration/cli.mjs --source blog < waline.json > recado.json 2> report.json
```

使用新的输出文件名并核对退出码，避免 shell 重定向覆盖原件。固定 `--source` 为同一旧站的稳定名称。`--map pages.json` 接受旧页面标识到新标识的 JSON 对象。默认不导出 IP/UA；只有使用 `--include-network` 时保留。文件仍含邮箱，不要提交或公开。忽略账号、密码和计数器。

登录作者通过 `user_id` 关联 `data.Users`，只取显示名、邮箱和网站，不迁移账户或权限。关联缺失或存在重复 ID 将报告 `unresolved-author`，须核对原始数据。

默认遇到问题整批失败，标准输出为空。`--tolerant` 会跳过无法转换的记录以及依赖它们的评论。逐条核对标准错误中的零起始行索引、旧 ID 和异常原因。只自动转换能识别的历史回复链接，保留原始 Markdown；疑似仅有 HTML、时间没有时区或引用不明时先人工核对，勿盲目重试。所有导入评论关闭回复通知。
