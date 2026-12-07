use lofty::tag::ItemKey;

use crate::models::Role;
use crate::tag::Tags;

/// A credit as tagged on one file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Credit<'a> {
    pub name: String,
    pub artists: Vec<CreditedArtist<'a>>,
    pub sort_name: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CreditedArtist<'a> {
    pub name: &'a str,
    pub join_phrase: Option<String>,
    pub musicbrainz_id: Option<&'a str>,
}

struct RoleTags {
    text: ItemKey,
    names: Option<ItemKey>,
    sort_name: Option<ItemKey>,
    musicbrainz_ids: Option<ItemKey>,
}

impl RoleTags {
    fn of(role: Role) -> Self {
        let only = |text| Self { text, names: None, sort_name: None, musicbrainz_ids: None };
        match role {
            Role::AlbumArtist => Self {
                text: ItemKey::AlbumArtist,
                names: Some(ItemKey::AlbumArtists),
                sort_name: Some(ItemKey::AlbumArtistSortOrder),
                musicbrainz_ids: Some(ItemKey::MusicBrainzReleaseArtistId),
            },
            Role::Artist => Self {
                text: ItemKey::TrackArtist,
                names: Some(ItemKey::TrackArtists),
                sort_name: Some(ItemKey::TrackArtistSortOrder),
                musicbrainz_ids: Some(ItemKey::MusicBrainzArtistId),
            },
            Role::Composer => {
                Self { sort_name: Some(ItemKey::ComposerSortOrder), ..only(ItemKey::Composer) }
            }
            Role::Lyricist => only(ItemKey::Lyricist),
            Role::Producer => only(ItemKey::Producer),
            Role::Remixer => only(ItemKey::Remixer),
            Role::Conductor => only(ItemKey::Conductor),
            Role::Arranger => only(ItemKey::Arranger),
        }
    }
}

const SEPARATOR: &str = ", ";

impl<'a> Credit<'a> {
    /// The credit for the role, with each name of the role's multi-value tag as
    /// an artist. Without one, the text is one artist, unless its tag has more
    /// than one value, which are then the artists and, joined, the text.
    pub fn read(tags: &'a Tags, role: Role) -> Option<Self> {
        let role_tags = RoleTags::of(role);
        let texts = tags.values(role_tags.text);
        let names = role_tags.names.map_or(&[][..], |key| tags.values(key));
        let name = match (texts, names) {
            ([], []) => return None,
            ([text], _) => text.clone(),
            ([], names) => names.join(SEPARATOR),
            (texts, _) => texts.join(SEPARATOR),
        };
        let names: Vec<&str> =
            if names.is_empty() { texts } else { names }.iter().map(String::as_str).collect();
        let musicbrainz_ids = role_tags.musicbrainz_ids.map_or(&[][..], |key| tags.values(key));
        // Paired by position, which only holds when there are as many.
        let musicbrainz_ids: Vec<Option<&str>> = if musicbrainz_ids.len() == names.len() {
            musicbrainz_ids.iter().map(|id| Some(id.as_str())).collect()
        } else {
            vec![None; names.len()]
        };
        let join_phrases: Vec<Option<&str>> = match join_phrases(&name, &names) {
            Some(join_phrases) => join_phrases.into_iter().map(Some).collect(),
            None => vec![None; names.len()],
        };
        let artists = names
            .into_iter()
            .zip(join_phrases)
            .zip(musicbrainz_ids)
            .map(|((name, join_phrase), musicbrainz_id)| CreditedArtist {
                name,
                join_phrase: join_phrase.map(str::to_owned),
                musicbrainz_id,
            })
            .collect();
        let sort_name = role_tags.sort_name.and_then(|key| tags.text(key));
        Some(Self { name, artists, sort_name })
    }
}

/// The text after each name up to the next, when the text starts with the
/// first name and has the others after it in order.
fn join_phrases<'t>(text: &'t str, names: &[&str]) -> Option<Vec<&'t str>> {
    let mut starts = Vec::with_capacity(names.len());
    let mut from = 0;
    for name in names {
        let start = from + text[from..].find(name)?;
        if starts.is_empty() && start > 0 {
            return None;
        }
        starts.push(start);
        from = start + name.len();
    }
    let ends = starts.iter().zip(names).map(|(start, name)| start + name.len());
    let next_starts = starts.iter().skip(1).copied().chain([text.len()]);
    Some(ends.zip(next_starts).map(|(end, next_start)| &text[end..next_start]).collect())
}
