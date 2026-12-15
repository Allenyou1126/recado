use crate::{
    Database, Role, Scoped,
    schema::{Invite, Site, UserEmail},
};
use sqlx::{FromRow, Result, types::Json};
use uuid::Uuid;

#[derive(FromRow)]
pub struct Account {
    pub id: Uuid,
    pub name: String,
    pub can_create: bool,
    pub csrf: String,
}
#[derive(FromRow)]
pub struct SiteSummary {
    pub id: Uuid,
    pub name: String,
    pub role: Role,
}
#[derive(FromRow)]
pub struct Membership {
    pub user_id: Uuid,
    pub name: String,
    pub label: Option<String>,
    pub role: Role,
    pub notify: bool,
    pub email_id: Option<Uuid>,
}

impl Database {
    pub async fn new_session(
        &self,
        hash: &[u8],
        user: Uuid,
        can_create: bool,
        csrf: &str,
    ) -> Result<()> {
        sqlx::query!("INSERT INTO sessions(token_hash,user_id,can_create,csrf,expires_at) VALUES ($1,$2,$3,$4,now()+interval '12 hours')",hash,user,can_create,csrf)
            .execute(&self.pool).await?;
        Ok(())
    }
    pub async fn account(&self, hash: &[u8]) -> Result<Option<Account>> {
        sqlx::query_as!(Account,"SELECT u.id,u.name,s.can_create,s.csrf FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token_hash=$1 AND s.expires_at>now()",hash)
            .fetch_optional(&self.pool).await
    }
    pub async fn logout(&self, hash: &[u8]) -> Result<()> {
        sqlx::query!("DELETE FROM sessions WHERE token_hash=$1", hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
    pub async fn emails(&self, user: Uuid) -> Result<Vec<UserEmail>> {
        sqlx::query_as!(
            UserEmail,
            "SELECT * FROM user_emails WHERE user_id=$1 ORDER BY id",
            user
        )
        .fetch_all(&self.pool)
        .await
    }
    pub async fn unbind(&self, user: Uuid, id: Uuid) -> Result<bool> {
        Ok(
            sqlx::query("DELETE FROM user_emails WHERE user_id=$1 AND id=$2")
                .bind(user)
                .bind(id)
                .execute(&self.pool)
                .await?
                .rows_affected()
                == 1,
        )
    }
    pub async fn sites(&self, user: Uuid) -> Result<Vec<SiteSummary>> {
        sqlx::query_as("SELECT s.id,s.name,m.role FROM sites s JOIN site_members m ON s.id=m.site_id WHERE m.user_id=$1 ORDER BY s.id")
          .bind(user).fetch_all(&self.pool).await
    }
    pub async fn accept(&self, user: Uuid, hash: &[u8]) -> Result<Option<Uuid>> {
        let mut tx = self.begin().await?;
        let Some(id): Option<Uuid> = sqlx::query_scalar(
            "DELETE FROM invites WHERE token_hash=$1 AND expires_at>now() RETURNING site_id",
        )
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        sqlx::query("INSERT INTO site_members(site_id,user_id) VALUES($1,$2)")
            .bind(id)
            .bind(user)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(id))
    }
}
impl Scoped<'_> {
    pub async fn get(&self) -> Result<Site> {
        sqlx::query_as("SELECT * FROM sites WHERE id=$1")
            .bind(self.id)
            .fetch_one(&self.db.pool)
            .await
    }
    pub async fn configure(
        &self,
        actor: Uuid,
        name: &str,
        settings: &serde_json::Value,
    ) -> Result<Site> {
        sqlx::query_as(
            "UPDATE sites SET name=$3,settings=settings || $4::jsonb WHERE id=$1 AND owner_id=$2 RETURNING *",
        )
        .bind(self.id)
        .bind(actor)
        .bind(name)
        .bind(Json(settings))
        .fetch_one(&self.db.pool)
        .await
    }
    pub async fn members(&self) -> Result<Vec<Membership>> {
        sqlx::query_as("SELECT m.user_id,u.name,m.label,m.role,m.notify,m.email_id FROM site_members m JOIN users u ON u.id=m.user_id WHERE m.site_id=$1 ORDER BY m.role,m.user_id")
          .bind(self.id).fetch_all(&self.db.pool).await
    }
    pub async fn update_label(&self, actor: Uuid, user: Uuid, label: Option<&str>) -> Result<bool> {
        Ok(sqlx::query("UPDATE site_members SET label=$4 WHERE site_id=$1 AND user_id=$3 AND EXISTS (SELECT FROM sites WHERE id=$1 AND owner_id=$2)")
            .bind(self.id).bind(actor).bind(user).bind(label).execute(&self.db.pool).await?.rows_affected()==1)
    }
    pub async fn preferences(
        &self,
        user: Uuid,
        enabled: bool,
        email: Option<Uuid>,
    ) -> Result<bool> {
        Ok(sqlx::query(
            "UPDATE site_members SET notify=$3,email_id=$4 WHERE site_id=$1 AND user_id=$2",
        )
        .bind(self.id)
        .bind(user)
        .bind(enabled)
        .bind(email)
        .execute(&self.db.pool)
        .await?
        .rows_affected()
            == 1)
    }
    pub async fn remove_member(&self, actor: Uuid, user: Uuid) -> Result<bool> {
        Ok(sqlx::query("DELETE FROM site_members WHERE site_id=$1 AND user_id=$3 AND role='moderator' AND EXISTS (SELECT FROM sites WHERE id=$1 AND owner_id=$2)")
            .bind(self.id).bind(actor).bind(user).execute(&self.db.pool).await?.rows_affected()==1)
    }
    pub async fn transfer(&self, actor: Uuid, user: Uuid) -> Result<bool> {
        if user == actor {
            return Ok(false);
        }
        let mut tx = self.db.begin().await?;
        if sqlx::query("UPDATE sites SET owner_id=$3 WHERE id=$1 AND owner_id=$2")
            .bind(self.id)
            .bind(actor)
            .bind(user)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            != 1
        {
            return Ok(false);
        }
        sqlx::query("UPDATE site_members SET role='moderator' WHERE site_id=$1 AND user_id=$2")
            .bind(self.id)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        if sqlx::query("UPDATE site_members SET role='owner' WHERE site_id=$1 AND user_id=$2")
            .bind(self.id)
            .bind(user)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            != 1
        {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }
    pub async fn invite(&self, owner: Uuid, hash: &[u8]) -> Result<Invite> {
        sqlx::query_as("INSERT INTO invites(site_id,token_hash,expires_at) SELECT id,$3,now()+interval '24 hours' FROM sites WHERE id=$1 AND owner_id=$2 RETURNING *")
            .bind(self.id).bind(owner).bind(hash).fetch_one(&self.db.pool).await
    }
    pub async fn invites(&self) -> Result<Vec<Invite>> {
        sqlx::query_as(
            "SELECT * FROM invites WHERE site_id=$1 AND expires_at>now() ORDER BY expires_at",
        )
        .bind(self.id)
        .fetch_all(&self.db.pool)
        .await
    }
    pub async fn revoke(&self, owner: Uuid, id: Uuid) -> Result<bool> {
        Ok(sqlx::query("DELETE FROM invites WHERE site_id=$1 AND id=$3 AND EXISTS(SELECT FROM sites WHERE id=$1 AND owner_id=$2)")
          .bind(self.id).bind(owner).bind(id).execute(&self.db.pool).await?.rows_affected()==1)
    }
}
