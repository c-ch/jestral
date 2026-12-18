export type Role =
  | "albumartist"
  | "artist"
  | "composer"
  | "lyricist"
  | "producer"
  | "remixer"
  | "conductor"
  | "arranger";

export type CreditedArtist = {
  id: string;
  name: string;
  join: { position: number; join_phrase: string | null };
};

export type Credit = {
  id: number;
  role: Role;
  name: string;
  artists?: Array<CreditedArtist>;
};

export type Release = {
  id: string;
  title: string | null;
  type: "album" | "ep" | "single" | "broadcast" | "other" | null;
  mediums: Array<Medium>;
  genres: Array<string>;
  original_date: string | null;
  date: string | null;
  cover_version: number | null;
  credits: Array<Credit>;
};

export type Artist = {
  id: string;
  name: string;
};

export type Discography = {
  albums: Array<Release>;
  eps: Array<Release>;
  singles: Array<Release>;
  other: Array<Release>;
  appears_on: Array<Release>;
};

export type Medium = {
  position: number;
  format: string | null;
  title: string | null;
};

export type Recording = {
  id: string;
  medium_position: number;
  position: number | null;
  title: string | null;
  duration_ms: number | null;
  missing_since: string | null;
  credits: Array<Credit>;
};

export const creditOf = (credits: Array<Credit>, role: Role) =>
  credits.find((credit) => credit.role === role);

export const creditName = (credit: Credit | undefined, fallback = "Unknown artist") =>
  credit?.name ?? fallback;

export type CreditPart = { text: string; artist?: CreditedArtist };

export function creditParts(
  credit: Credit | undefined,
  fallback = "Unknown artist",
): Array<CreditPart> {
  if (!credit) return [{ text: fallback }];
  const { name, artists = [] } = credit;
  // A credit's artists have join phrases either all or none.
  if (artists[0]?.join.join_phrase == null) return [{ text: name }];
  return artists.flatMap((artist) => [
    { text: artist.name, artist },
    { text: artist.join.join_phrase ?? "" },
  ]);
}

export const releaseTitle = ({ title }: Release) => title ?? "Unknown album";

export const releaseYear = ({ original_date, date }: Release) =>
  (original_date ?? date)?.slice(0, 4);

export const recordingTitle = ({ title }: Recording) => title ?? "Unknown title";

export type PaginationLink = {
  url: string | null;
  label: string;
  active: boolean;
};

export type Paginator<T> = {
  data: Array<T>;
  current_page: number;
  last_page: number;
  total: number;
  links: Array<PaginationLink>;
};

export type SimplePaginator<T> = {
  data: Array<T>;
  current_page: number;
  per_page: number;
  prev_page_url: string | null;
  next_page_url: string | null;
};

export const releaseCoverUrl = ({ id, cover_version }: Release) =>
  cover_version === null ? null : `/releases/${id}/cover?v=${cover_version}`;

export const recordingStreamUrl = ({ id }: Recording) => `/recordings/${id}/stream`;
