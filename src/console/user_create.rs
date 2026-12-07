use laravel::console::{Console, command};
use laravel::hash::Password;

use crate::models::User;

/// Create a user.
#[command("user:create")]
async fn user_create(
    username: String,
    /// Let the user manage users and the library.
    #[arg(long)]
    admin: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let password = Password::from(console.password("Password").required(true).await?);

    match User::register(&username, &password, admin).await? {
        Ok(user) => {
            console.success(format!("User `{}` created.", user.username));
            Ok(0)
        }
        Err(_) => {
            console.error(format!("The username `{}` is taken.", username.trim()));
            Ok(1)
        }
    }
}
