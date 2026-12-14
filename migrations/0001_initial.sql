CREATE TYPE site_role AS ENUM ('owner', 'moderator');
CREATE TYPE comment_status AS ENUM ('pending','published','hidden','spam');
CREATE TYPE job_state AS ENUM ('pending','running','succeeded','failed');

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    issuer text NOT NULL,
    subject text NOT NULL,
    name text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(issuer, subject)
);
CREATE TABLE user_emails (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    email text NOT NULL CHECK (octet_length(email) BETWEEN 3 AND 254),
    normalized text NOT NULL UNIQUE,
    UNIQUE(user_id, id)
);
CREATE TABLE sessions (
    token_hash bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    can_create boolean NOT NULL,
    csrf text NOT NULL,
    expires_at timestamptz NOT NULL
);
CREATE INDEX sessions_expiry ON sessions(expires_at);

CREATE TABLE sites (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    name text NOT NULL CHECK (char_length(btrim(name)) BETWEEN 1 AND 100),
    owner_id uuid NOT NULL REFERENCES users,
    owner_role site_role GENERATED ALWAYS AS ('owner'::site_role) STORED,
    settings jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE site_members (
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    role site_role NOT NULL DEFAULT 'moderator',
    label text CHECK (char_length(label) <= 32),
    notify boolean NOT NULL DEFAULT false,
    email_id uuid,
    PRIMARY KEY(site_id, user_id),
    UNIQUE(site_id, user_id, role),
    FOREIGN KEY(user_id, email_id) REFERENCES user_emails(user_id, id) ON DELETE SET NULL (email_id)
);
-- The partial index gives at most one owner; the deferred edge requires at least one.
CREATE UNIQUE INDEX one_owner ON site_members(site_id) WHERE role='owner';
ALTER TABLE sites ADD CONSTRAINT owner_is_member FOREIGN KEY(id,owner_id,owner_role)
    REFERENCES site_members(site_id,user_id,role) DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX members_by_user ON site_members(user_id);
CREATE TABLE invites (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    token_hash bytea NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL
);

CREATE TABLE comments (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    page_id text NOT NULL CHECK (octet_length(page_id) BETWEEN 1 AND 512),
    url text,
    root_id uuid,
    reply_to_id uuid,
    thread_id uuid GENERATED ALWAYS AS (coalesce(root_id,id)) STORED,
    author_name text,
    email text,
    normalized_email text,
    website text,
    ip inet,
    user_agent text,
    content text,
    status comment_status NOT NULL DEFAULT 'pending',
    notify_on_reply boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz,
    edited_at timestamptz,
    deleted_at timestamptz,
    purged boolean NOT NULL DEFAULT false,
    CHECK ((root_id IS NULL) = (reply_to_id IS NULL)),
    CHECK (id <> root_id AND id <> reply_to_id),
    CHECK ((email IS NULL) = (normalized_email IS NULL)),
    CHECK (CASE WHEN purged THEN deleted_at IS NOT NULL AND
        num_nonnulls(author_name, email, website, url, ip, user_agent, content) = 0
        ELSE author_name IS NOT NULL AND content IS NOT NULL END),
    UNIQUE(site_id,id),
    UNIQUE(site_id,page_id,id,thread_id),
    -- Both the root and the immediate target must belong to this page and thread.
    FOREIGN KEY(site_id,page_id,root_id,thread_id) REFERENCES comments(site_id,page_id,id,thread_id),
    FOREIGN KEY(site_id,page_id,reply_to_id,thread_id) REFERENCES comments(site_id,page_id,id,thread_id)
);
CREATE INDEX comments_roots ON comments(site_id,page_id,created_at,id) WHERE root_id IS NULL;
CREATE INDEX comments_replies ON comments(site_id,root_id,created_at,id) WHERE root_id IS NOT NULL;
CREATE INDEX comments_moderation ON comments(site_id,status,created_at,id);
CREATE INDEX comments_email ON comments(site_id,normalized_email) WHERE normalized_email IS NOT NULL;
CREATE INDEX comments_cleanup ON comments(site_id,deleted_at) WHERE deleted_at IS NOT NULL AND NOT purged;

CREATE TABLE rules (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('ip','email','keyword','regex')),
    pattern text NOT NULL,
    action text NOT NULL CHECK (action IN ('reject','review')),
    UNIQUE(site_id,kind,pattern)
);
CREATE TABLE site_secrets (
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    kind text NOT NULL,
    ciphertext bytea NOT NULL,
    PRIMARY KEY(site_id,kind)
);
CREATE TABLE webhooks (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    url text NOT NULL,
    ciphertext bytea NOT NULL,
    events text[] NOT NULL,
    sensitive boolean NOT NULL DEFAULT false,
    enabled boolean NOT NULL DEFAULT true
);
CREATE TABLE unsubscriptions (
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    normalized_email text NOT NULL,
    comment_id uuid,
    FOREIGN KEY(site_id, comment_id) REFERENCES comments(site_id,id) ON DELETE CASCADE,
    UNIQUE NULLS NOT DISTINCT(site_id, normalized_email, comment_id)
);
CREATE TABLE jobs (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    event_id uuid NOT NULL,
    channel text NOT NULL CHECK(channel IN ('email','webhook')),
    target text NOT NULL,
    payload jsonb NOT NULL,
    state job_state NOT NULL DEFAULT 'pending',
    attempts integer NOT NULL DEFAULT 0,
    due_at timestamptz NOT NULL DEFAULT now(),
    lease_id uuid,
    finished_at timestamptz,
    last_error text,
    UNIQUE(site_id,event_id,channel,target)
);
CREATE INDEX jobs_due ON jobs(due_at,id) WHERE state IN ('pending','running');
CREATE TABLE import_ids (
    site_id uuid NOT NULL REFERENCES sites ON DELETE CASCADE,
    source text NOT NULL,
    instance text NOT NULL,
    original_id text NOT NULL,
    comment_id uuid,
    PRIMARY KEY(site_id,source,instance,original_id),
    FOREIGN KEY(site_id,comment_id) REFERENCES comments(site_id,id) ON DELETE SET NULL (comment_id)
);
