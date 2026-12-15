//! PostgreSQL repositories scoped to a single Recado site.
mod admin;
pub mod client_info;
pub mod comments;
pub mod exchange;
pub mod hooks;
pub mod jobs;
pub mod privacy;
pub use admin::{Account, Membership, SiteSummary};
pub mod schema;
pub use schema::{Role, Status};
use schema::{Site, User, UserEmail};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Clone)]
pub struct Database {
    pool: PgPool,
    lookups: std::sync::Arc<client_info::Databases>,
}

pub struct Scoped<'a> {
    db: &'a Database,
    id: Uuid,
}

impl Database {
    /// Operator tools (notably dry-run) must not apply pending migrations.
    pub fn existing(pool: PgPool) -> Self {
        Self {
            pool,
            lookups: Default::default(),
        }
    }
    pub fn with_lookups(mut self, lookups: client_info::Databases) -> Self {
        self.lookups = std::sync::Arc::new(lookups);
        self
    }

    pub async fn init(pool: PgPool) -> Result<Self, sqlx::migrate::MigrateError> {
        sqlx::migrate!("../../migrations").run(&pool).await?;
        Ok(Self::existing(pool))
    }
    pub async fn begin(&self) -> sqlx::Result<Transaction<'static, Postgres>> {
        self.pool.begin().await
    }
    pub fn site(&self, id: Uuid) -> Scoped<'_> {
        Scoped { db: self, id }
    }
    pub async fn identity(&self, issuer: &str, subject: &str, name: &str) -> sqlx::Result<User> {
        sqlx::query_as!(User, "INSERT INTO users(issuer,subject,name) VALUES($1,$2,$3) ON CONFLICT(issuer,subject) DO UPDATE SET name=EXCLUDED.name RETURNING *",issuer,subject,name)
         .fetch_one(&self.pool).await
    }
    pub async fn bind_email(&self, user: Uuid, email: &str) -> sqlx::Result<UserEmail> {
        sqlx::query_as!(
            UserEmail,
            "INSERT INTO user_emails(user_id,email,normalized) VALUES($1,$2,$3) RETURNING *",
            user,
            email.trim(),
            recado_core::normalized_email(email),
        )
        .fetch_one(&self.pool)
        .await
    }
    pub async fn create_site(&self, owner: Uuid, name: &str) -> sqlx::Result<Site> {
        let mut tx = self.begin().await?;
        let site: Site =
            sqlx::query_as("INSERT INTO sites(name,owner_id) VALUES($1,$2) RETURNING *")
                .bind(name.trim())
                .bind(owner)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query!(
            "INSERT INTO site_members(site_id,user_id,role,notify) VALUES($1,$2,'owner',true)",
            site.id,
            owner,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(site)
    }
}
impl Scoped<'_> {
    pub async fn role(&self, user: Uuid) -> sqlx::Result<Option<Role>> {
        sqlx::query_scalar!(
            r#"SELECT role AS "role: Role" FROM site_members WHERE site_id=$1 AND user_id=$2"#,
            self.id,
            user
        )
        .fetch_optional(&self.db.pool)
        .await
    }
    pub async fn delete(&self, actor: Uuid, confirmation: &str) -> sqlx::Result<bool> {
        let rows = sqlx::query!(
            "DELETE FROM sites WHERE id=$1 AND owner_id=$2 AND name=$3",
            self.id,
            actor,
            confirmation
        )
        .execute(&self.db.pool)
        .await?;
        Ok(rows.rows_affected() == 1)
    }
}
