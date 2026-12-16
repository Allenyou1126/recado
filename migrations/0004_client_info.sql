ALTER TABLE comments ADD COLUMN device jsonb, ADD COLUMN location jsonb,
    ADD CONSTRAINT metadata_needs_source CHECK (
        (device IS NULL OR user_agent IS NOT NULL) AND (location IS NULL OR ip IS NOT NULL)
    );
-- Refresh the c.* projection. visible_comments is only used for filtering here.
DROP VIEW discussion_rows;
CREATE VIEW discussion_rows AS
SELECT c.*, m.role AS member_role, m.label AS member_label,
  (c.reply_to_id IS NOT NULL AND NOT EXISTS (
    SELECT FROM visible_comments target WHERE target.id=c.reply_to_id AND target.site_id=c.site_id
  )) AS target_unavailable,
  -- Read disclosure flags in the same snapshot as the comment, not just
  -- from the middleware state obtained before moderation or import.
  coalesce((s.settings->>'publicDevice')::boolean, false) AS public_device,
  coalesce((s.settings->>'publicLocation')::boolean, false) AS public_location
FROM comments c
JOIN sites s ON s.id=c.site_id
LEFT JOIN user_emails e ON e.normalized=c.normalized_email
LEFT JOIN site_members m ON m.site_id=c.site_id AND m.user_id=e.user_id
WHERE EXISTS (SELECT FROM visible_comments v WHERE v.site_id=c.site_id AND v.id=c.id)
  OR (c.status='published' AND c.root_id IS NULL AND c.deleted_at IS NOT NULL
      AND EXISTS (SELECT FROM visible_comments r WHERE r.site_id=c.site_id AND r.root_id=c.id));
