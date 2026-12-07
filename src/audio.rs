use std::path::Path;

use strum::{EnumIter, EnumString, IntoStaticStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum Format {
    Aac,
    Aiff,
    Flac,
    M4a,
    Mp3,
    Ogg,
    Opus,
    Wav,
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()?.to_str()?.parse().ok()
    }

    pub fn extension(self) -> &'static str {
        self.into()
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Aac => "audio/aac",
            Self::Aiff => "audio/aiff",
            Self::Flac => "audio/flac",
            Self::M4a => "audio/mp4",
            Self::Mp3 => "audio/mpeg",
            Self::Ogg => "audio/ogg",
            Self::Opus => "audio/ogg; codecs=opus",
            Self::Wav => "audio/wav",
        }
    }
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;

    /// GIVEN: a file of each format, in lower and upper case, and one of
    /// another format.
    ///
    /// EXPECTED: each is told by its extension, and the other has no format.
    #[test]
    fn every_format_is_told_by_its_extension() {
        for format in Format::iter() {
            let extension = format.extension();
            let upper = extension.to_ascii_uppercase();
            assert_eq!(Format::from_path(Path::new(&format!("a.{extension}"))), Some(format));
            assert_eq!(Format::from_path(Path::new(&format!("a.{upper}"))), Some(format));
        }
        assert_eq!(Format::from_path(Path::new("cover.jpg")), None);
    }
}
