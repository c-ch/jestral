use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::mem;
use std::path::Path;

use laravel::str::Uuid;
use lofty::tag::ItemKey;

use crate::models::{self, Medium, ReleaseLabel, ReleaseType, Role};
use crate::scanner::credit::Credit;
use crate::scanner::plan::PlannedFile;
use crate::scanner::read::ScannedFile;
use crate::tag::Tags;
use crate::uuid::{self, UuidHasher};

pub fn group<'planned, 'file>(
    files: &'planned [PlannedFile<'file>],
) -> Vec<Release<'planned, 'file>> {
    let mut seeds: BTreeMap<SeedKey<'file>, Vec<&'planned PlannedFile<'file>>> = BTreeMap::new();
    for file in files {
        let key = match file.scanned.tags().text(ItemKey::MusicBrainzReleaseId) {
            Some(id) => SeedKey::MusicBrainz(id),
            None => SeedKey::Identity(Identity::of_file(file.scanned)),
        };
        seeds.entry(key).or_default().push(file);
    }

    let mut mergeable: BTreeMap<_, Vec<Release<'planned, 'file>>> = BTreeMap::new();
    for group in seeds.into_values() {
        let release = Release::new(group);
        mergeable.entry(release.identity.merge_key()).or_default().push(release);
    }
    mergeable.into_values().flat_map(merge).collect()
}

pub struct Release<'planned, 'file> {
    pub files: Vec<&'planned PlannedFile<'file>>,
    pub fields: ReleaseFields<'file>,
    identity: Identity<'file>,
}

impl<'planned, 'file> Release<'planned, 'file> {
    fn new(mut files: Vec<&'planned PlannedFile<'file>>) -> Self {
        files.sort_by(|a, b| order(a.scanned).cmp(&order(b.scanned)));
        let scanned = || files.iter().map(|file| file.scanned);
        let tags = || scanned().map(ScannedFile::tags);

        let location = scanned()
            .map(directory)
            .reduce(common_ancestor)
            .unwrap_or_else(|| unreachable!("a release is made of at least one file"));
        let fields = ReleaseFields::resolve(tags());
        let track_totals = fields
            .mediums
            .iter()
            .filter_map(|medium| {
                let totals = tags()
                    .filter(|tags| tags.medium() == medium.position)
                    .map(|tags| tags.number(ItemKey::TrackTotal));
                Some((medium.position, most_common(totals)?))
            })
            .collect();

        let identity = Identity {
            location,
            album: fields.title,
            album_artist_or_artist: fields.album_artist_or_artist,
            identifying: fields.identifying.clone(),
            track_totals,
        };
        Self { files, fields, identity }
    }

    pub fn uuid(&self) -> Uuid {
        self.identity.uuid()
    }

    fn proximity(&self, other: &Release<'_, '_>) -> usize {
        let (a, b) = (self.identity.location, other.identity.location);
        a.components().zip(b.components()).take_while(|(a, b)| a == b).count()
    }
}

fn directory<'file>(file: &'file ScannedFile<'file>) -> &'file Path {
    Path::new(file.path()).parent().unwrap_or(Path::new(""))
}

fn order<'file>(file: &'file ScannedFile<'file>) -> (i64, i64, &'file str) {
    let tags = file.tags();
    models::release_order(tags.medium(), tags.number(ItemKey::TrackNumber), file.path())
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SeedKey<'file> {
    MusicBrainz(&'file str),
    Identity(Identity<'file>),
}

fn merge<'planned, 'file>(
    mut releases: Vec<Release<'planned, 'file>>,
) -> Vec<Release<'planned, 'file>> {
    if releases.len() <= 1 {
        return releases;
    }
    while let Some((a, b)) = next_merge(&releases) {
        // `b` is the higher index, so removing it leaves `a` where it is.
        let b = releases.swap_remove(b);
        let files = mem::take(&mut releases[a].files).into_iter().chain(b.files).collect();
        releases[a] = Release::new(files);
    }
    releases
}

fn next_merge(releases: &[Release<'_, '_>]) -> Option<(usize, usize)> {
    let mut candidates = Vec::new();
    for a in 0..releases.len() {
        for b in a + 1..releases.len() {
            if !releases[a].identity.conflicts_with(&releases[b].identity) {
                candidates.push((releases[a].proximity(&releases[b]), a, b));
            }
        }
    }
    candidates.sort_by_key(|&(proximity, a, b)| Reverse((proximity, a, b)));
    candidates
        .into_iter()
        .find(|&(proximity, a, b)| {
            is_certain(releases, a, proximity) && is_certain(releases, b, proximity)
        })
        .map(|(_, a, b)| (a, b))
}

fn is_certain(releases: &[Release<'_, '_>], index: usize, proximity: usize) -> bool {
    let fitting: Vec<usize> = (0..releases.len())
        .filter(|&other| {
            other != index
                && releases[index].proximity(&releases[other]) >= proximity
                && !releases[index].identity.conflicts_with(&releases[other].identity)
        })
        .collect();
    for (i, &a) in fitting.iter().enumerate() {
        for &b in &fitting[i + 1..] {
            if releases[a].identity.conflicts_with(&releases[b].identity) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Identity<'file> {
    location: &'file Path,
    album: Option<&'file str>,
    album_artist_or_artist: Option<&'file str>,
    identifying: Identifying<'file>,
    track_totals: BTreeMap<i64, i64>,
}

impl<'file> Identity<'file> {
    fn of_file(file: &'file ScannedFile<'file>) -> Self {
        let tags = file.tags();
        let track_totals = tags
            .number(ItemKey::TrackTotal)
            .map(|total| BTreeMap::from([(tags.medium(), total)]))
            .unwrap_or_default();
        Self {
            location: directory(file),
            album: tags.text(ItemKey::AlbumTitle),
            album_artist_or_artist: album_artist_of_file(tags).map(|(text, _)| text),
            identifying: Identifying::of_file(tags),
            track_totals,
        }
    }

    fn merge_key(&self) -> (Option<&'file str>, Option<&'file str>, Option<&'file Path>) {
        (self.album, self.album_artist_or_artist, self.album.is_none().then_some(self.location))
    }

    fn conflicts_with(&self, other: &Identity) -> bool {
        self.identifying.conflicts_with(&other.identifying)
            || self
                .track_totals
                .iter()
                .any(|(disc, total)| differ(Some(total), other.track_totals.get(disc)))
    }

    fn uuid(&self) -> Uuid {
        if let Some(musicbrainz_id) = self.identifying.musicbrainz_id {
            return uuid::v8(uuid::RELEASE_MBID, musicbrainz_id.as_bytes());
        }
        let mut hasher = UuidHasher::new(uuid::RELEASE);
        hasher.opt_str(self.album);
        hasher.opt_str(self.album_artist_or_artist);
        hasher.opt_str_list(self.identifying.release_type);
        hasher.opt_str(self.identifying.barcode);
        hasher.opt_str(self.identifying.country);
        hasher.opt_str_list(self.identifying.label);
        hasher.opt_str_list(self.identifying.catalog_number);
        hasher.opt_str(self.identifying.media);
        hasher.opt_str(self.identifying.date);
        hasher.u64(self.track_totals.len() as u64);
        for (&medium, &total) in &self.track_totals {
            hasher.i64(medium);
            hasher.i64(total);
        }
        if self.album.is_none() {
            hasher.str(&self.location.to_string_lossy());
        }
        hasher.finish()
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Identifying<'file> {
    release_type: Option<&'file [String]>,
    barcode: Option<&'file str>,
    country: Option<&'file str>,
    label: Option<&'file [String]>,
    catalog_number: Option<&'file [String]>,
    media: Option<&'file str>,
    date: Option<&'file str>,
    musicbrainz_id: Option<&'file str>,
}

impl<'file> Identifying<'file> {
    fn of_file(tags: &'file Tags) -> Self {
        Self {
            release_type: tags.list(ItemKey::MusicBrainzReleaseType),
            barcode: tags.text(ItemKey::Barcode),
            country: tags.text(ItemKey::ReleaseCountry),
            label: tags.list(ItemKey::Label),
            catalog_number: tags.list(ItemKey::CatalogNumber),
            media: tags.text(ItemKey::OriginalMediaType),
            date: release_date(tags),
            musicbrainz_id: tags.text(ItemKey::MusicBrainzReleaseId),
        }
    }

    fn resolve(tags: impl Iterator<Item = &'file Tags> + Clone) -> Self {
        let text = |key| most_common(tags.clone().map(|tags| tags.text(key)));
        let list = |key| most_common(tags.clone().map(|tags| tags.list(key)));
        Self {
            release_type: list(ItemKey::MusicBrainzReleaseType),
            barcode: text(ItemKey::Barcode),
            country: text(ItemKey::ReleaseCountry),
            label: list(ItemKey::Label),
            catalog_number: list(ItemKey::CatalogNumber),
            media: text(ItemKey::OriginalMediaType),
            date: most_common(tags.clone().map(release_date)),
            musicbrainz_id: text(ItemKey::MusicBrainzReleaseId),
        }
    }

    fn conflicts_with(&self, other: &Self) -> bool {
        differ(self.release_type, other.release_type)
            || differ(self.barcode, other.barcode)
            || differ(self.country, other.country)
            || differ(self.label, other.label)
            || differ(self.catalog_number, other.catalog_number)
            || differ(self.media, other.media)
            || differ(self.date, other.date)
            || differ(self.musicbrainz_id, other.musicbrainz_id)
    }
}

fn common_ancestor<'a>(a: &'a Path, b: &'a Path) -> &'a Path {
    a.ancestors().find(|ancestor| b.starts_with(ancestor)).unwrap_or(Path::new(""))
}

fn differ<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a != b)
}

pub struct ReleaseFields<'a> {
    pub title: Option<&'a str>,
    pub release_type: Option<ReleaseType>,
    pub date: Option<&'a str>,
    pub original_date: Option<&'a str>,
    pub country: Option<&'a str>,
    pub barcode: Option<&'a str>,
    pub labels: Vec<ReleaseLabel>,
    pub genres: Vec<&'a str>,
    pub musicbrainz_id: Option<&'a str>,
    pub musicbrainz_release_group_id: Option<&'a str>,
    pub album_artist: Option<Credit<'a>>,
    pub mediums: Vec<Medium>,
    album_artist_or_artist: Option<&'a str>,
    identifying: Identifying<'a>,
}

impl<'a> ReleaseFields<'a> {
    fn resolve(tags: impl Iterator<Item = &'a Tags> + Clone) -> Self {
        let text = |key| most_common(tags.clone().map(|tags| tags.text(key)));
        let identifying = Identifying::resolve(tags.clone());

        let album_artist_or_artist =
            most_common(tags.clone().map(|tags| Some(album_artist_of_file(tags)?.0)));
        let album_artist = album_artist_or_artist.and_then(|chosen| {
            let credits: Vec<Credit> = tags
                .clone()
                .filter_map(|tags| {
                    let (text, role) = album_artist_of_file(tags)?;
                    Credit::read(tags, role).filter(|_| text == chosen)
                })
                .collect();
            most_common(credits.iter().map(Some)).cloned()
        });
        let positions: BTreeSet<i64> = tags.clone().map(Tags::medium).collect();
        let mediums = positions
            .into_iter()
            .map(|position| {
                let on_medium = || tags.clone().filter(move |tags| tags.medium() == position);
                Medium {
                    position,
                    format: most_common(
                        on_medium().map(|tags| tags.text(ItemKey::OriginalMediaType)),
                    )
                    .map(str::to_owned),
                    title: most_common(on_medium().map(|tags| tags.text(ItemKey::SetSubtitle)))
                        .map(str::to_owned),
                }
            })
            .collect();
        Self {
            title: text(ItemKey::AlbumTitle),
            release_type: identifying
                .release_type
                .unwrap_or(&[])
                .iter()
                .find_map(|release_type| release_type.parse().ok()),
            date: identifying.date,
            original_date: text(ItemKey::OriginalReleaseDate),
            country: identifying.country,
            barcode: identifying.barcode,
            labels: labels(
                identifying.label.unwrap_or(&[]),
                identifying.catalog_number.unwrap_or(&[]),
            ),
            genres: genres(tags.clone()),
            musicbrainz_id: identifying.musicbrainz_id,
            musicbrainz_release_group_id: text(ItemKey::MusicBrainzReleaseGroupId),
            album_artist,
            mediums,
            album_artist_or_artist,
            identifying,
        }
    }
}

/// Paired by position.
fn labels(labels: &[String], catalog_numbers: &[String]) -> Vec<ReleaseLabel> {
    (0..labels.len().max(catalog_numbers.len()))
        .map(|index| ReleaseLabel {
            label: labels.get(index).cloned(),
            catalog_number: catalog_numbers.get(index).cloned(),
        })
        .collect()
}

/// A file's album artist, else its track artist unless it is on a
/// compilation, with the role it is credited in.
fn album_artist_of_file(tags: &Tags) -> Option<(&str, Role)> {
    if let Some(album_artist) = tags.text(ItemKey::AlbumArtist) {
        return Some((album_artist, Role::AlbumArtist));
    }
    let artist = tags.text(ItemKey::TrackArtist)?;
    (tags.text(ItemKey::FlagCompilation) != Some("1")).then_some((artist, Role::Artist))
}

/// The release date, else the recording date, else the year, without a time of day.
fn release_date(tags: &Tags) -> Option<&str> {
    [ItemKey::ReleaseDate, ItemKey::RecordingDate, ItemKey::Year]
        .into_iter()
        .find_map(|key| tags.text(key))
        .and_then(|date| date.split([' ', 'T']).next())
}

fn genres<'a>(tags: impl Iterator<Item = &'a Tags>) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    let mut genres = Vec::new();
    for tags in tags {
        for genre in tags.values(ItemKey::Genre) {
            if seen.insert(genre.to_lowercase()) {
                genres.push(genre.as_str());
            }
        }
    }
    genres
}

fn most_common<T: Eq + Hash + Copy>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    // Each value once, in the order they first come.
    let mut distinct = Vec::new();
    for value in values.flatten() {
        let count = counts.entry(value).or_default();
        if *count == 0 {
            distinct.push(value);
        }
        *count += 1;
    }
    // max_by_key returns the last of equal elements, so reversing makes it
    // the first.
    distinct.into_iter().rev().max_by_key(|value| counts[value])
}
