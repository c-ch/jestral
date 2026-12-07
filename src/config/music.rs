use std::path::PathBuf;
use std::str::FromStr;

use laravel::config::Section;

#[derive(Clone, Debug, Section)]
pub struct Music {
    #[env("MUSIC_DIR", required)]
    pub dir: MusicDir,
}

#[derive(Clone, Debug, Default)]
pub struct MusicDir(pub PathBuf);

impl FromStr for MusicDir {
    type Err = String;

    fn from_str(path: &str) -> Result<Self, Self::Err> {
        let path = PathBuf::from(path);
        // Stored paths are relative to it, so it must not depend on where the server starts.
        if path.is_absolute() {
            Ok(Self(path))
        } else {
            Err(format!("{} isn't absolute", path.display()))
        }
    }
}
