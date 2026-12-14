-- Deleted roots may provide structure, never a visible item for counts.
CREATE VIEW visible_comments AS
SELECT c.* FROM comments c
WHERE c.status = 'published' AND c.deleted_at IS NULL
  AND (c.root_id IS NULL OR EXISTS (
    SELECT FROM comments root WHERE root.site_id=c.site_id AND root.id=c.root_id
      AND root.status='published'));

CREATE VIEW discussion_rows AS
SELECT c.*, m.role AS member_role, m.label AS member_label,
  (c.reply_to_id IS NOT NULL AND NOT EXISTS (
    SELECT FROM visible_comments target WHERE target.id=c.reply_to_id AND target.site_id=c.site_id
  )) AS target_unavailable
FROM comments c
LEFT JOIN user_emails e ON e.normalized=c.normalized_email
LEFT JOIN site_members m ON m.site_id=c.site_id AND m.user_id=e.user_id
WHERE EXISTS (SELECT FROM visible_comments v WHERE v.site_id=c.site_id AND v.id=c.id)
  OR (c.status='published' AND c.root_id IS NULL AND c.deleted_at IS NOT NULL
      AND EXISTS (SELECT FROM visible_comments r WHERE r.site_id=c.site_id AND r.root_id=c.id));
CREATE INDEX recent_page_comments ON comments(site_id,page_id,created_at);
CREATE INDEX direct_replies ON comments(site_id,reply_to_id) WHERE reply_to_id IS NOT NULL;
