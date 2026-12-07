use laravel::auth::{Authenticatable, RememberToken, policy};
use laravel::db;
use laravel::hash::{Password, PasswordHash};
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;

#[model(route_key = "uuid")]
#[derive(Authenticatable)]
pub struct User {
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub uuid: Uuid,
    #[auth(username)]
    pub username: String,
    #[default]
    pub is_admin: bool,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, PartialEq, Eq)]
pub struct UsernameTaken;

#[derive(Debug, PartialEq, Eq)]
pub struct LastAdmin;

#[derive(Default)]
pub struct UserChanges<'a> {
    pub username: Option<&'a str>,
    pub password: Option<&'a Password>,
    pub is_admin: Option<bool>,
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            uuid: str::uuid7(),
            username: fake.unique().user_name(),
            password: "password",
        })
    }

    pub fn admin(self) -> Self {
        self.state(|user, _| user.is_admin(true))
    }
}

pub struct AdminPolicy;

#[policy]
impl AdminPolicy {
    pub fn manage(user: &User) -> bool {
        user.is_admin
    }
}

pub struct UserPolicy;

#[policy]
impl UserPolicy {
    pub fn create(user: &User) -> bool {
        user.is_admin
    }

    pub fn update(user: &User, _target: &User) -> bool {
        user.is_admin
    }

    pub fn delete(user: &User, _target: &User) -> bool {
        user.is_admin
    }
}

impl User {
    pub async fn register(
        username: &str,
        password: &Password,
        is_admin: bool,
    ) -> laravel::Result<Result<Self, UsernameTaken>> {
        let username = username.trim();
        match create!(User { uuid: str::uuid7(), username, password, is_admin }).await {
            Ok(user) => Ok(Ok(user)),
            Err(error) if db::is_unique_violation(&error) => Ok(Err(UsernameTaken)),
            Err(error) => Err(error),
        }
    }

    pub async fn apply_changes(
        &mut self,
        changes: UserChanges<'_>,
    ) -> laravel::Result<Result<(), LastAdmin>> {
        if changes.username.is_none() && changes.password.is_none() && changes.is_admin.is_none() {
            return Ok(Ok(()));
        }
        db::transaction(async |_| {
            if changes.is_admin == Some(false) && self.is_admin && is_last_admin().await? {
                return Ok(Err(LastAdmin));
            }
            let mut update = self.update();
            if let Some(username) = changes.username {
                update = update.username(username.trim());
            }
            if let Some(password) = changes.password {
                update = update.password(password);
            }
            if let Some(is_admin) = changes.is_admin {
                update = update.is_admin(is_admin);
            }
            update.await?;
            Ok(Ok(()))
        })
        .await
    }

    pub async fn remove(self) -> laravel::Result<Result<(), LastAdmin>> {
        db::transaction(async |_| {
            if self.is_admin && is_last_admin().await? {
                return Ok(Err(LastAdmin));
            }
            self.delete().await?;
            Ok(Ok(()))
        })
        .await
    }
}

async fn is_last_admin() -> laravel::Result<bool> {
    Ok(User::query().filter(User::is_admin.eq(true)).count().await? <= 1)
}

#[cfg(test)]
mod tests {
    use laravel::Application;

    use super::*;

    #[laravel::test(app = crate::testing::create)]
    async fn register_trims_username_and_rejects_case_insensitive_duplicates(
        _app: Application,
    ) -> laravel::Result<()> {
        let password = Password::from("correct horse");

        let user = User::register("  ada  ", &password, false).await?.expect("registered");
        assert_eq!(user.username, "ada");
        assert!(!user.is_admin);

        let duplicate = User::register("ADA", &password, false).await?;
        assert!(matches!(duplicate, Err(UsernameTaken)));

        Ok(())
    }

    #[laravel::test(app = crate::testing::create)]
    async fn last_admin_cannot_be_demoted_or_removed_until_another_exists(
        _app: Application,
    ) -> laravel::Result<()> {
        let mut first = User::factory().admin().create().await?;

        assert_eq!(
            first
                .apply_changes(UserChanges { is_admin: Some(false), ..UserChanges::default() })
                .await?,
            Err(LastAdmin)
        );
        assert_eq!(User::find_or_fail(first.id).await?.remove().await?, Err(LastAdmin));

        let second = User::factory().admin().create().await?;
        assert_eq!(
            first
                .apply_changes(UserChanges {
                    username: Some("  grace  "),
                    is_admin: Some(false),
                    ..UserChanges::default()
                })
                .await?,
            Ok(())
        );
        assert_eq!(first.username, "grace");
        assert!(!first.is_admin);

        assert_eq!(second.remove().await?, Err(LastAdmin));
        assert_eq!(first.remove().await?, Ok(()));

        Ok(())
    }
}
