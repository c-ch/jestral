use laravel::config::Section;
use laravel::http::File;

use crate::audio::Format;
use crate::config::music::Music;
use crate::models::Recording;

pub async fn show(recording: Recording, music: Section<Music>) -> laravel::Result<File> {
    laravel::abort_if(recording.missing_since.is_some(), 404)?;
    let path = music.dir.0.join(&recording.path);
    let format = Format::from_path(&path).ok_or_else(|| laravel::abort(404))?;
    Ok(File::new(path).content_type(format.content_type()))
}
