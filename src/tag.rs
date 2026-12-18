use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::num::NonZero;
use std::path::Path;

use anyhow::Context;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{FileType, TaggedFileExt};
use lofty::picture::{Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag, TagType};
use serde::{Deserialize, Serialize};

pub struct Metadata {
    pub tags: Tags,
    pub duration_ms: Option<NonZero<u64>>,
}

/// A file's tag values, trimmed and in NFC, keyed by lofty's `ItemKey` names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tags(BTreeMap<String, Vec<String>>);

impl Tags {
    pub fn values(&self, key: ItemKey) -> &[String] {
        self.0.get(&name(key)).map_or(&[], Vec::as_slice)
    }

    pub fn text(&self, key: ItemKey) -> Option<&str> {
        self.values(key).first().map(String::as_str)
    }

    pub fn list(&self, key: ItemKey) -> Option<&[String]> {
        Some(self.values(key)).filter(|values| !values.is_empty())
    }

    pub fn number(&self, key: ItemKey) -> Option<i64> {
        self.text(key)?.parse().ok()
    }

    pub fn medium(&self) -> i64 {
        self.number(ItemKey::DiscNumber).unwrap_or(1)
    }

    #[cfg(test)]
    pub fn of(items: &[(ItemKey, &str)]) -> Self {
        use lofty::tag::{ItemValue, TagItem};

        let mut tag = Tag::new(TagType::VorbisComments);
        for &(key, value) in items {
            tag.push(TagItem::new(key, ItemValue::Text(value.to_owned())));
        }
        Self::from_tag(&tag)
    }

    fn from_tag(tag: &Tag) -> Self {
        let mut tags = Self::default();
        for item in tag.items() {
            let Some(value) = item.value().text().or_else(|| item.value().locator()) else {
                continue;
            };
            tags.push(stored_key(tag.tag_type(), item.key()), value);
        }
        tags.split_total(ItemKey::TrackNumber, ItemKey::TrackTotal);
        tags.split_total(ItemKey::DiscNumber, ItemKey::DiscTotal);
        tags
    }

    fn push(&mut self, key: ItemKey, value: &str) {
        let value = value.trim();
        if !value.is_empty() {
            self.0.entry(name(key)).or_default().push(nfc(value));
        }
    }

    /// Splits a "number/total" number, keeping a total tag of its own.
    fn split_total(&mut self, number: ItemKey, total: ItemKey) {
        // Lofty splits it in every tag type but RIFF INFO.
        let Some((n, t)) = self.text(number).and_then(|value| value.split_once('/')) else {
            return;
        };
        let (n, t) = (n.to_owned(), t.to_owned());
        self.0.remove(&name(number));
        self.push(number, &n);
        if self.values(total).is_empty() {
            self.push(total, &t);
        }
    }
}

fn name(key: ItemKey) -> String {
    format!("{key:?}")
}

fn stored_key(tag_type: TagType, key: ItemKey) -> ItemKey {
    // ID3v2 keeps the label in TPUB, which lofty writes from the label but
    // reads back as the publisher.
    match (tag_type, key) {
        (TagType::Id3v2, ItemKey::Publisher) => ItemKey::Label,
        _ => key,
    }
}

fn nfc(value: &str) -> String {
    use unicode_normalization::{IsNormalized, UnicodeNormalization};

    match unicode_normalization::is_nfc_quick(value.chars()) {
        IsNormalized::Yes => value.to_owned(),
        IsNormalized::No | IsNormalized::Maybe => value.nfc().collect(),
    }
}

pub fn read(file: &mut File, path: &Path) -> anyhow::Result<Metadata> {
    let (tag, duration_ms) = read_tag(file, path)?;
    Ok(Metadata { tags: Tags::from_tag(&tag), duration_ms })
}

fn read_tag(file: &mut File, path: &Path) -> anyhow::Result<(Tag, Option<NonZero<u64>>)> {
    use lofty::file::AudioFile;

    let options = ParseOptions::new().read_cover_art(false).parsing_mode(ParsingMode::Relaxed);
    let probe = Probe::new(BufReader::new(file)).options(options);
    let probe = match FileType::from_path(path) {
        Some(file_type) => probe.set_file_type(file_type),
        None => probe,
    };
    let mut file = probe.read().with_context(|| format!("failed to read {}", path.display()))?;
    let tag_type = file
        .primary_tag()
        .or_else(|| file.first_tag())
        .map_or(file.primary_tag_type(), Tag::tag_type);
    // Lofty reports zero for a length it can't tell.
    let duration_ms = u64::try_from(file.properties().duration().as_millis()).ok();
    let tag = file.remove(tag_type).unwrap_or_else(|| Tag::new(tag_type));
    Ok((tag, duration_ms.and_then(NonZero::new)))
}

pub fn cover(path: &Path) -> anyhow::Result<Option<Picture>> {
    let options = ParseOptions::new().read_properties(false).parsing_mode(ParsingMode::Relaxed);
    let file = Probe::open(path)
        .and_then(|probe| probe.options(options).read())
        .with_context(|| format!("failed to read {}", path.display()))?;
    let pictures = || file.tags().iter().flat_map(|tag| tag.pictures());

    Ok(pictures()
        .find(|picture| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())
        .cloned())
}

#[cfg(test)]
pub fn write(path: &Path, edit: impl FnOnce(&mut Tag)) -> anyhow::Result<()> {
    use lofty::config::WriteOptions;
    use lofty::file::AudioFile;

    let mut file = lofty::read_from_path(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let tag_type = file.primary_tag_type();
    let mut tag = file.remove(tag_type).unwrap_or_else(|| Tag::new(tag_type));

    edit(&mut tag);
    file.insert_tag(tag);

    file.save_to_path(path, WriteOptions::default())
        .with_context(|| format!("failed to write tags to {}", path.display()))
}

#[cfg(test)]
mod tests {
    use lofty::ogg::tag::VorbisComments;
    use lofty::tag::{ItemValue, TagItem};
    use tempfile::{Builder, NamedTempFile};

    use super::*;
    use crate::audio::Format;

    type Items<'a> = &'a [(ItemKey, &'a str)];

    fn mp3_with_frames(frames: &[(&[u8; 4], &[u8])]) -> NamedTempFile {
        fn syncsafe(len: usize) -> [u8; 4] {
            let len = u32::try_from(len).unwrap();
            [
                (len >> 21) as u8 & 0x7f,
                (len >> 14) as u8 & 0x7f,
                (len >> 7) as u8 & 0x7f,
                len as u8 & 0x7f,
            ]
        }

        let mut body = Vec::new();
        let title: (&[u8; 4], &[u8]) = (b"TIT2", b"\x03Come Together");
        for (id, content) in frames.iter().copied().chain([title]) {
            body.extend(id);
            body.extend(syncsafe(content.len()));
            body.extend([0, 0]);
            body.extend(content);
        }
        let mut bytes = b"ID3\x04\x00\x00".to_vec();
        bytes.extend(syncsafe(body.len()));
        bytes.extend(body);
        bytes.extend(
            std::fs::read(format!("{}/fixtures/audio/empty.mp3", env!("CARGO_MANIFEST_DIR")))
                .unwrap(),
        );

        let file = Builder::new().suffix(".mp3").tempfile().unwrap();
        std::fs::write(file.path(), bytes).unwrap();
        file
    }

    fn read_path(path: &Path) -> Tags {
        read(&mut File::open(path).unwrap(), path).unwrap().tags
    }

    /// GIVEN: an MP3 whose tag has a date with slashes, which isn't an ID3v2
    /// timestamp.
    ///
    /// EXPECTED: the rest of the tag is read.
    #[test]
    fn date_with_slashes_is_skipped() {
        let file = mp3_with_frames(&[(b"TDRC", b"\x032014/05/12")]);

        let tags = read_path(file.path());

        assert_eq!(tags.text(ItemKey::TrackTitle), Some("Come Together"));
    }

    /// GIVEN: an MP3 whose tag has a date with slashes alongside a cover picture.
    ///
    /// EXPECTED: the cover picture is still read.
    #[test]
    fn cover_reads_past_bad_frames() {
        let file = mp3_with_frames(&[
            (b"TDRC", b"\x032014/05/12"),
            (b"APIC", b"\x00image/jpeg\x00\x03\x00pic-bytes"),
        ]);

        let picture = cover(file.path()).unwrap().unwrap();

        assert_eq!(picture.data(), b"pic-bytes");
    }

    /// GIVEN: an MP3 whose tag has the totals in TRCK and TPOS as
    /// "number/total", which older files use and jestral never writes.
    ///
    /// EXPECTED: the numbers and totals are split.
    #[test]
    fn number_and_total_in_one_frame() {
        let file = mp3_with_frames(&[(b"TRCK", b"\x031/13"), (b"TPOS", b"\x031/2")]);

        let tags = read_path(file.path());

        assert_eq!(tags.values(ItemKey::TrackNumber), ["1"]);
        assert_eq!(tags.values(ItemKey::TrackTotal), ["13"]);
        assert_eq!(tags.values(ItemKey::DiscNumber), ["1"]);
        assert_eq!(tags.values(ItemKey::DiscTotal), ["2"]);
    }

    const ABBEY_ROAD: &[(ItemKey, &str)] = &[
        (ItemKey::AlbumTitle, "Abbey Road"),
        (ItemKey::AlbumArtist, "The Beatles"),
        (ItemKey::AlbumArtistSortOrder, "Beatles, The"),
        (ItemKey::AlbumArtists, "The Beatles"),
        (ItemKey::TrackArtist, "The Beatles"),
        (ItemKey::TrackArtistSortOrder, "Beatles, The"),
        (ItemKey::TrackArtists, "The Beatles"),
        (ItemKey::Engineer, "Geoff Emerick"),
        (ItemKey::Engineer, "Phil McDonald"),
        (ItemKey::Performer, "John Lennon (electric guitar)"),
        (ItemKey::Producer, "George Martin"),
        (ItemKey::TrackTitle, "Come Together"),
        (ItemKey::Work, "Come Together"),
        (ItemKey::Writer, "John Lennon"),
        (ItemKey::Writer, "Paul McCartney"),
        (ItemKey::Language, "eng"),
        (ItemKey::Label, "Apple Records"),
        (ItemKey::MusicBrainzReleaseType, "album"),
        (ItemKey::ReleaseCountry, "GB"),
        (ItemKey::Script, "Latn"),
        (ItemKey::CatalogNumber, "PCS 7088"),
        (ItemKey::RecordingDate, "1969-09-26"),
        (ItemKey::OriginalReleaseDate, "1969-09-26"),
        (ItemKey::MusicBrainzReleaseId, "05e77dbd-1c4f-4e5e-8461-caac6e5fbae7"),
        (ItemKey::MusicBrainzReleaseGroupId, "9162580e-5df4-32de-80cc-f45a8d8a9b1d"),
        (ItemKey::MusicBrainzReleaseArtistId, "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d"),
        (ItemKey::TrackNumber, "1"),
        (ItemKey::TrackTotal, "17"),
        (ItemKey::DiscNumber, "1"),
        (ItemKey::DiscTotal, "1"),
        (ItemKey::OriginalMediaType, "12\" Vinyl"),
        (ItemKey::Isrc, "GBAYE0000944"),
        (ItemKey::Isrc, "GBAYE0601690"),
        (ItemKey::MusicBrainzRecordingId, "485bbe7f-d0f7-4ffe-8adb-0f1093dd2dbf"),
        (ItemKey::MusicBrainzTrackId, "825e408d-f698-48a2-b5a8-02efe897d4ab"),
        (ItemKey::MusicBrainzWorkId, "bcd490e5-dac7-3b8a-b423-ae17e1209f3d"),
        (ItemKey::MusicBrainzArtistId, "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d"),
    ];

    fn tag_of(tag_type: TagType, items: Items) -> Tag {
        let mut tag = Tag::new(tag_type);
        for &(key, value) in items {
            tag.push(TagItem::new(key, ItemValue::Text(value.to_owned())));
        }
        tag
    }

    /// The tags of each format's file after writing the items to it are the
    /// ones it had and the items, under the key `stored` gives, if any.
    fn assert_every_format_reads(
        items: Items,
        stored: impl Fn(TagType, ItemKey) -> Option<ItemKey>,
    ) {
        use strum::IntoEnumIterator;

        let mut wrong = Vec::new();
        for extension in Format::iter().map(Format::extension) {
            let file = Builder::new().suffix(&format!(".{extension}")).tempfile().unwrap();
            std::fs::copy(
                format!("{}/fixtures/audio/empty.{extension}", env!("CARGO_MANIFEST_DIR")),
                file.path(),
            )
            .unwrap();
            let read = || read_tag(&mut File::open(file.path()).unwrap(), file.path()).unwrap().0;
            let Tags(mut expected) = Tags::from_tag(&read());
            write(file.path(), |tag| {
                for &(key, value) in items {
                    tag.push(TagItem::new(key, ItemValue::Text(value.to_owned())));
                }
            })
            .unwrap();

            let tag = read();
            let tag_type = tag.tag_type();
            for &(key, value) in items {
                if let Some(key) = stored(tag_type, key) {
                    expected.entry(name(key)).or_default().push(value.to_owned());
                }
            }

            let Tags(read) = Tags::from_tag(&tag);
            if read != expected {
                wrong
                    .push(format!("{extension} ({tag_type:?}): {read:#?}, expected {expected:#?}"));
            }
        }
        assert!(wrong.is_empty(), "wrong tags read:\n{}", wrong.join("\n"));
    }

    /// GIVEN: a file of each format tagged with every tag of a track of Abbey
    /// Road.
    ///
    /// EXPECTED: each tag is read under its name as tagged, except for the
    /// tags a format can't keep.
    #[test]
    fn every_format_reads_its_tags() {
        assert_every_format_reads(ABBEY_ROAD, |tag_type, key| match (tag_type, key) {
            // Not supported by ID3v2
            (TagType::Id3v2, ItemKey::Performer | ItemKey::Script) => None,
            // ID3v2 stores the writer in TEXT, which reads back as the lyricist
            (TagType::Id3v2, ItemKey::Writer) => Some(ItemKey::Lyricist),
            // Not supported by MP4
            (TagType::Mp4Ilst, ItemKey::Performer | ItemKey::Writer) => None,
            _ => Some(key),
        });
    }

    /// GIVEN: a file of each format with a release date that has a time of day.
    ///
    /// EXPECTED: the release date is kept as tagged.
    #[test]
    fn every_format_reads_a_date_with_time() {
        assert_every_format_reads(&[(ItemKey::ReleaseDate, "1969-09-26T12:15:01")], |_, key| {
            Some(key)
        });
    }

    /// GIVEN: a file of each format with only a year tag.
    ///
    /// EXPECTED: the year is kept as tagged, in the formats that keep a year
    /// apart from the dates.
    #[test]
    fn every_format_reads_a_year() {
        assert_every_format_reads(&[(ItemKey::Year, "1969")], |tag_type, key| {
            // Only Vorbis comments have a year apart from the dates
            (tag_type == TagType::VorbisComments).then_some(key)
        });
    }

    /// GIVEN: Vorbis comments with the totals in either spelling taggers use:
    /// TRACKTOTAL and DISCTOTAL, or TOTALTRACKS and TOTALDISCS.
    ///
    /// EXPECTED: both spellings are read as the track and disc total.
    #[test]
    fn total_tag_aliases() {
        for (track_total_key, disc_total_key) in
            [("TRACKTOTAL", "DISCTOTAL"), ("TOTALTRACKS", "TOTALDISCS")]
        {
            let mut comments = VorbisComments::default();
            comments.push(track_total_key.to_owned(), "17".to_owned());
            comments.push(disc_total_key.to_owned(), "2".to_owned());

            let tags = Tags::from_tag(&comments.into());

            assert_eq!(tags.text(ItemKey::TrackTotal), Some("17"), "{track_total_key}");
            assert_eq!(tags.text(ItemKey::DiscTotal), Some("2"), "{disc_total_key}");
        }
    }

    /// GIVEN: an ID3v2 tag with a publisher, which is where lofty reads the label
    /// of an ID3v2 file back from.
    ///
    /// EXPECTED: the publisher is the label.
    #[test]
    fn label_from_id3v2_publisher() {
        let tag = tag_of(TagType::Id3v2, &[(ItemKey::Publisher, "Apple Records")]);

        let tags = Tags::from_tag(&tag);

        assert_eq!(tags.values(ItemKey::Label), ["Apple Records"]);
        assert_eq!(tags.values(ItemKey::Publisher), [""; 0]);
    }

    /// GIVEN: tag values with whitespace around them, in decomposed Unicode (NFD),
    /// and values that are empty or only whitespace.
    ///
    /// EXPECTED: values are trimmed and in NFC, and empty values are left out, so
    /// a tag with nothing but empty values isn't kept.
    #[test]
    fn values_trimmed_and_in_nfc() {
        let tags = Tags::of(&[
            (ItemKey::AlbumArtist, "  Bjo\u{308}rk "),
            (ItemKey::Genre, "Rock"),
            (ItemKey::Genre, "  "),
            (ItemKey::Genre, " Pop"),
            (ItemKey::TrackTitle, "   "),
            (ItemKey::Isrc, ""),
        ]);

        let Tags(stored) = &tags;
        assert_eq!(
            stored,
            &BTreeMap::from([
                (name(ItemKey::AlbumArtist), vec!["Bj\u{f6}rk".to_owned()]),
                (name(ItemKey::Genre), vec!["Rock".to_owned(), "Pop".to_owned()]),
            ])
        );
    }

    /// GIVEN: a track number of "3/12", once on its own and once with a track
    /// total tag of its own.
    ///
    /// EXPECTED: the track number is 3, and the track total is the total tag if
    /// there is one, else the total in the track number.
    #[test]
    fn track_total_from_track_number() {
        let number_only = Tags::of(&[(ItemKey::TrackNumber, "3/12")]);
        let with_total = Tags::of(&[(ItemKey::TrackNumber, "3/12"), (ItemKey::TrackTotal, "14")]);

        assert_eq!(number_only.values(ItemKey::TrackNumber), ["3"]);
        assert_eq!(number_only.values(ItemKey::TrackTotal), ["12"]);
        assert_eq!(with_total.values(ItemKey::TrackNumber), ["3"]);
        assert_eq!(with_total.values(ItemKey::TrackTotal), ["14"]);
    }

    fn riff_chunk(id: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let len = u32::try_from(content.len()).unwrap();
        [&id[..], &len.to_le_bytes(), content].concat()
    }

    /// GIVEN: a WAV whose only tag is a RIFF INFO list with a track number of
    /// "3/12", which lofty doesn't split, unlike in the other tag types.
    ///
    /// EXPECTED: the number and total are split.
    #[test]
    fn number_and_total_in_riff_info() {
        let format = [
            &1u16.to_le_bytes()[..],
            &1u16.to_le_bytes(),
            &8000u32.to_le_bytes(),
            &16000u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            &16u16.to_le_bytes(),
        ]
        .concat();
        let info = [&b"INFO"[..], &riff_chunk(b"ITRK", b"3/12")].concat();
        let wave = [
            &b"WAVE"[..],
            &riff_chunk(b"fmt ", &format),
            &riff_chunk(b"LIST", &info),
            &riff_chunk(b"data", &[0; 4]),
        ]
        .concat();
        let file = Builder::new().suffix(".wav").tempfile().unwrap();
        std::fs::write(file.path(), riff_chunk(b"RIFF", &wave)).unwrap();

        let (tag, _) = read_tag(&mut File::open(file.path()).unwrap(), file.path()).unwrap();
        let tags = Tags::from_tag(&tag);

        assert_eq!(tag.tag_type(), TagType::RiffInfo);
        assert_eq!(tags.values(ItemKey::TrackNumber), ["3"]);
        assert_eq!(tags.values(ItemKey::TrackTotal), ["12"]);
    }
}
