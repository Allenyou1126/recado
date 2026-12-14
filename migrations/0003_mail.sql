-- Resolve recipients from current state, both when creating an event and just
-- before delivery. The queue contains references, never bodies or addresses.
CREATE VIEW mail_candidates AS
SELECT c.site_id, c.id AS comment_id, c.status::text AS event, e.email AS recipient,
       e.normalized AS address, NULL::uuid AS parent_id, NULL::text AS original,
       m.user_id AS member_id
FROM comments c
JOIN site_members m ON m.site_id=c.site_id AND m.notify
JOIN user_emails e ON e.user_id=m.user_id AND e.id=m.email_id
WHERE c.deleted_at IS NULL AND (c.status='pending' OR EXISTS (
    SELECT FROM visible_comments v WHERE v.site_id=c.site_id AND v.id=c.id))
UNION ALL
SELECT c.site_id, c.id, 'published', p.email, p.normalized_email,
       p.id, p.content, NULL::uuid
FROM visible_comments c
JOIN visible_comments p ON p.site_id=c.site_id AND p.id=c.reply_to_id
WHERE p.notify_on_reply AND p.email IS NOT NULL
  AND p.normalized_email IS DISTINCT FROM c.normalized_email
  AND NOT EXISTS (SELECT FROM unsubscriptions u WHERE u.site_id=c.site_id
    AND u.normalized_email=p.normalized_email AND (u.comment_id IS NULL OR u.comment_id=p.id));

CREATE INDEX jobs_comment ON jobs(site_id,(payload->>'commentId'));
CREATE INDEX jobs_recipient ON jobs(site_id,target,finished_at) WHERE channel='email';
CREATE INDEX jobs_cleanup ON jobs(finished_at) WHERE finished_at IS NOT NULL;
CREATE INDEX invites_expiry ON invites(expires_at);
