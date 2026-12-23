//! Adding the history up for the Stats page.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Result;
use gpui::SharedString;
use serde::{Deserialize, Serialize};

use super::{
    DAY, EVER, Song, Tally,
    dates::{
        MONTHS, WEEKDAYS, civil, first_day_of, first_weekday, has_24_hour_clock, hour_name,
        month_of, short, weekday, year_and_month,
    },
    in_library, read, songs, tally,
};
use crate::{
    library::{AlbumKey, UNKNOWN_ARTIST},
    storage::app_data_dir,
};

/// How many songs, artists and albums are listed.
const LISTED: usize = 10;
/// With more months than this, there's a column for each year.
const MOST_MONTHS: i64 = 24;
/// At least this many columns, so that the first isn't on its own.
const FEWEST_COLUMNS: i64 = 6;
/// About how many of the columns have a name under them.
const NAMED_COLUMNS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Period {
    #[default]
    Week,
    Month,
    Year,
    All,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Week, Period::Month, Period::Year, Period::All];

    pub fn label(self) -> &'static str {
        match self {
            Period::Week => "This week",
            Period::Month => "This month",
            Period::Year => "This year",
            Period::All => "All time",
        }
    }
}

#[derive(Debug)]
pub struct Stats {
    pub period: Period,
    /// All of it, also of songs that weren't heard for long enough to count.
    pub heard: Duration,
    pub plays: usize,
    pub songs: usize,
    pub artists: usize,
    pub over_time: Vec<Column>,
    /// What [`Self::over_time`] has a column for each of.
    pub unit: &'static str,
    pub by_hour: Vec<Column>,
    pub top_songs: Vec<Top>,
    pub top_artists: Vec<Top>,
    pub top_albums: Vec<Top>,
}

#[derive(Debug)]
pub struct Column {
    /// Written under it, or nothing where that would be too much.
    pub label: String,
    pub name: String,
    pub heard: Duration,
}

/// One of the most played songs, artists or albums.
#[derive(Debug)]
pub struct Top {
    pub name: SharedString,
    /// Who it's by, unless it's an artist.
    pub by: Option<SharedString>,
    pub plays: u32,
    pub heard: Duration,
    /// Its most played song that's in the library, for the cover.
    pub song: Option<PathBuf>,
    pub key: TopKey,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TopKey {
    Song,
    Artist(String),
    Album(AlbumKey),
}

/// `None` if nothing was ever played.
pub fn stats(period: Period, library: &[Song]) -> Result<Option<Stats>> {
    match app_data_dir() {
        Some(dir) => stats_in(&dir, period, library),
        None => Ok(None),
    }
}

fn stats_in(dir: &Path, period: Period, library: &[Song]) -> Result<Option<Stats>> {
    let stats = read(dir, |db| {
        let now: i64 = db.query_row("SELECT unixepoch('now', 'localtime')", [], |r| r.get(0))?;
        let first: Option<i64> = db.query_row(
            "SELECT min(started_ms / 1000 + utc_offset * 60) FROM plays",
            [],
            |r| r.get(0),
        )?;
        let Some(first) = first else {
            return Ok(None);
        };
        let today = now.div_euclid(DAY);
        let mut dates = Dates::new(period, first.div_euclid(DAY), today, first_weekday());
        // All of it, even if a clock was set to some other time.
        let from = match period {
            Period::All => EVER,
            _ => dates.first_day * DAY,
        };
        let mut by_hour = [Duration::ZERO; 24];
        let tallies = tally(db, from, |local, heard| {
            by_hour[(local.rem_euclid(DAY) / 3600) as usize] += heard;
            dates.add(local.div_euclid(DAY), heard);
        })?;
        let played = songs(db, &tallies)?;
        let clock_24 = has_24_hour_clock();
        let (over_time, unit) = dates.columns();
        let by_hour = by_hour.into_iter().enumerate();
        Ok(Some(Stats {
            period,
            over_time,
            unit,
            by_hour: by_hour
                .map(|(hour, heard)| Column {
                    label: if hour % 6 == 0 {
                        hour_name(hour, clock_24)
                    } else {
                        String::new()
                    },
                    name: format!(
                        "{} to {}",
                        hour_name(hour, clock_24),
                        hour_name((hour + 1) % 24, clock_24)
                    ),
                    heard,
                })
                .collect(),
            ..add_up(&played, &tallies, library)
        }))
    });
    Ok(stats?.flatten())
}

/// The time heard on each day, month or year of a period.
struct Dates {
    first_day: i64,
    by: By,
    /// The first day, month or year, and then one after the other.
    first: i64,
    heard: Vec<Duration>,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    /// Days of a week.
    Weekday,
    Day,
    Month,
    Year,
}

impl Dates {
    fn new(period: Period, first_played: i64, today: i64, first_weekday: usize) -> Self {
        let month = month_of(today);
        let year = year_and_month(month).0;
        let (by, first, count) = match period {
            Period::Week => {
                let since = (weekday(today) + 7 - first_weekday) % 7;
                (By::Weekday, today - since as i64, 7)
            }
            Period::Month => {
                let first = first_day_of(month);
                (By::Day, first, first_day_of(month + 1) - first)
            }
            Period::Year => (By::Month, year * 12, 12),
            Period::All => {
                let since = month_of(first_played).min(month);
                if month - since < MOST_MONTHS {
                    let count = (month - since + 1).max(FEWEST_COLUMNS);
                    (By::Month, month - count + 1, count)
                } else {
                    let count = (year - year_and_month(since).0 + 1).max(FEWEST_COLUMNS);
                    (By::Year, year - count + 1, count)
                }
            }
        };
        Self {
            first_day: match by {
                By::Weekday | By::Day => first,
                By::Month => first_day_of(first),
                By::Year => first_day_of(first * 12),
            },
            by,
            first,
            heard: vec![Duration::ZERO; count as usize],
        }
    }

    fn add(&mut self, day: i64, heard: Duration) {
        let at = match self.by {
            By::Weekday | By::Day => day,
            By::Month => month_of(day),
            By::Year => year_and_month(month_of(day)).0,
        };
        let column = usize::try_from(at - self.first).ok();
        if let Some(sum) = column.and_then(|ix| self.heard.get_mut(ix)) {
            *sum += heard;
        }
    }

    /// The columns, and what each is.
    fn columns(self) -> (Vec<Column>, &'static str) {
        let (by, first) = (self.by, self.first);
        let every = self.heard.len().div_ceil(NAMED_COLUMNS);
        let columns = self.heard.into_iter().enumerate().map(|(ix, heard)| {
            let at = first + ix as i64;
            let date = |weekday_name: &str| {
                let (_, month, day) = civil(at);
                format!("{weekday_name}, {} {day}", short(MONTHS[month]))
            };
            let (label, name) = match by {
                By::Weekday => {
                    let name = WEEKDAYS[weekday(at)];
                    (short(name).to_string(), date(name))
                }
                By::Day => {
                    // The same day of the week each time.
                    let label = if ix % 7 == 0 {
                        (ix + 1).to_string()
                    } else {
                        String::new()
                    };
                    (label, date(short(WEEKDAYS[weekday(at)])))
                }
                By::Month => {
                    let (year, month) = year_and_month(at);
                    let name = MONTHS[month];
                    let label = if ix % every.min(3) == 0 {
                        short(name).to_string()
                    } else {
                        String::new()
                    };
                    (label, format!("{name} {year}"))
                }
                By::Year => (at.to_string(), at.to_string()),
            };
            Column { label, name, heard }
        });
        let unit = match by {
            By::Weekday | By::Day => "day",
            By::Month => "month",
            By::Year => "year",
        };
        (columns.collect(), unit)
    }
}

/// Everything but the columns.
fn add_up(played: &[(i64, Song)], tallies: &HashMap<i64, Tally>, library: &[Song]) -> Stats {
    // The library knows best what a song is called now.
    let mut now: HashMap<usize, &Song> = HashMap::new();
    for (song, row) in in_library(played, library) {
        now.entry(row).or_insert(&library[song]);
    }

    let mut heard = Duration::ZERO;
    let mut lists: [HashMap<TopKey, Top>; 2] = Default::default();
    let mut top_songs = Vec::new();
    for (row, (id, song)) in played.iter().enumerate() {
        let sum = tallies[id];
        heard += sum.heard;
        if sum.plays.count == 0 {
            continue;
        }
        let known = now.get(&row).copied();
        let song = known.unwrap_or(song);
        let path = known.map(|song| song.path.clone());
        let artist = song.artist.clone();
        let artist = artist.unwrap_or_else(|| UNKNOWN_ARTIST.into());
        let top = |key, name, by| Top {
            name,
            by,
            plays: sum.plays.count,
            heard: sum.heard,
            song: path.clone(),
            key,
        };
        top_songs.push(top(TopKey::Song, song.title.clone(), Some(artist.clone())));

        let by = song.album_artist.clone().unwrap_or_else(|| artist.clone());
        let album = song.album.clone().map(|album| {
            let key = TopKey::Album((album.to_lowercase(), by.to_lowercase()));
            top(key, album, Some(by))
        });
        let artist = song.artist.clone().map(|artist| {
            let key = TopKey::Artist(artist.to_lowercase());
            top(key, artist, None)
        });
        for (list, one) in lists.iter_mut().zip([artist, album]) {
            let Some(one) = one else { continue };
            match list.get_mut(&one.key) {
                Some(sum) => {
                    sum.plays += one.plays;
                    sum.heard += one.heard;
                }
                None => {
                    list.insert(one.key.clone(), one);
                }
            }
        }
    }
    let most_played = |mut list: Vec<Top>| {
        list.sort_by(|a, b| {
            (b.plays, b.heard)
                .cmp(&(a.plays, a.heard))
                .then_with(|| a.name.cmp(&b.name))
        });
        list.truncate(LISTED);
        list
    };
    let songs = top_songs.len();
    let [artists, albums] = lists;
    Stats {
        period: Period::default(),
        heard,
        plays: top_songs.iter().map(|top| top.plays as usize).sum(),
        songs,
        artists: artists.len(),
        over_time: Vec::new(),
        unit: "",
        by_hour: Vec::new(),
        top_songs: most_played(top_songs),
        top_artists: most_played(artists.into_values().collect()),
        top_albums: most_played(albums.into_values().collect()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{
        super::{
            FILE, count_plays_in, now_ms, open, save_in, song_id,
            tests::{Dir, play, song},
        },
        *,
    };
    use crate::{
        audio::playback::Rng,
        library::{LibraryStore, LibraryTrack},
        storage::LIBRARY,
    };

    fn day(year: i64, month: i64, day: i64) -> i64 {
        first_day_of(year * 12 + month - 1) + day - 1
    }

    fn labels(dates: Dates) -> Vec<String> {
        dates.columns().0.into_iter().map(|c| c.label).collect()
    }

    #[test]
    fn a_period_has_a_column_for_each_part_of_it() {
        let today = day(2026, 12, 22);
        let dates = |period, first| Dates::new(period, first, today, 1);

        let mut week = dates(Period::Week, today);
        assert_eq!(week.first_day, day(2026, 12, 21));
        week.add(today, Duration::from_secs(60));
        week.add(day(2026, 12, 20), Duration::from_secs(5));
        week.add(day(2026, 12, 28), Duration::from_secs(5));
        let (columns, unit) = week.columns();
        assert_eq!(unit, "day");
        assert_eq!(columns[1].name, "Tuesday, Dec 22");
        let heard: u64 = columns.iter().map(|c| c.heard.as_secs()).sum();
        assert_eq!((heard, columns[1].heard.as_secs()), (60, 60));
        let sunday_first = Dates::new(Period::Week, today, today, 0);
        assert_eq!(sunday_first.first_day, day(2026, 12, 20));

        let month = labels(dates(Period::Month, today));
        assert_eq!(
            (month.len(), month[7].as_str(), month[8].as_str()),
            (31, "8", "")
        );
        assert_eq!(labels(dates(Period::Year, today)).len(), 12);

        // From half a year, over two years of months, to years.
        let all = |first| dates(Period::All, first).columns();
        assert_eq!(all(today).0[0].name, "July 2026");
        assert_eq!(all(day(2025, 1, 31)).0.len(), 24);
        let (years, unit) = all(day(2016, 12, 31));
        assert_eq!((years.len(), unit), (11, "year"));
        assert_eq!(years[0].name, "2016");
    }

    /// Makes up years of plays, and times looking through them. Left out of
    /// normal test runs.
    ///
    /// ```powershell
    /// cargo test --profile dist big_history -- --ignored --nocapture
    /// ```
    ///
    /// To see them in the player, first set `VIV_HISTORY_OUT` to an app-data
    /// folder with a `library.json`, whose songs are used.
    #[test]
    #[ignore = "slow, and only worth timing in a release build"]
    fn big_history() {
        let made = std::env::var_os("VIV_HISTORY_OUT").map(PathBuf::from);
        let temp = Dir::new("big");
        let dir = made.as_deref().unwrap_or(&temp.0);
        let plays: i64 =
            std::env::var("VIV_HISTORY_PLAYS").map_or(265_000, |count| count.parse().unwrap());
        let store = LIBRARY.load_from::<LibraryStore>(Some(dir), false).value;
        let mut library: Vec<Song> = store
            .tag_cache
            .iter()
            .map(|(path, tags)| {
                let mut track = LibraryTrack::new(path.clone());
                track.apply_tags(tags.to_basic());
                Song::of(&track)
            })
            .collect();
        if library.is_empty() {
            library = (0..500)
                .map(|n| song(&format!("{n}.flac"), &format!("Song {n}"), 212))
                .collect();
        }

        let _ = std::fs::remove_file(dir.join(FILE));
        let started = Instant::now();
        let mut db = open(dir).unwrap();
        let tx = db.transaction().unwrap();
        let ids: Vec<i64> = library.iter().map(|s| song_id(&tx, s).unwrap()).collect();
        let mut insert = tx
            .prepare("INSERT OR IGNORE INTO plays VALUES (?1, ?2, -300, ?3, ?4)")
            .unwrap();
        // Workdays from 8 to 20 o'clock, going back from now.
        let (mut at, mut rng) = (now_ms() / 1000, Rng::new(7));
        for _ in 0..plays {
            let any = rng.below(1000) as f32 / 1000.;
            // Some songs far more than others.
            let ix = (any * any * library.len() as f32) as usize;
            let length = library[ix].length.map_or(200, |d| d.as_secs() as i64);
            let skipped = rng.below(12) == 0;
            let heard = if skipped { length / 5 } else { length };
            at -= heard.max(1);
            let local = at - 5 * 3600;
            if local.rem_euclid(DAY) < 8 * 3600 {
                at -= 12 * 3600;
            }
            while matches!(weekday(at.div_euclid(DAY)), 0 | 6) {
                at -= DAY;
            }
            insert
                .execute((at * 1000, ids[ix], heard * 1000, !skipped))
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
        drop(db);
        let size = std::fs::metadata(dir.join(FILE)).unwrap().len();
        println!(
            "{plays} plays made in {:?}, {size} bytes",
            started.elapsed()
        );

        let started = Instant::now();
        let counts = count_plays_in(dir, &library).unwrap();
        println!(
            "{} songs counted in {:?}",
            counts.songs.len(),
            started.elapsed()
        );
        for period in Period::ALL {
            let started = Instant::now();
            let stats = stats_in(dir, period, &library).unwrap().unwrap();
            println!(
                "{period:?}: {} plays in {:?}",
                stats.plays,
                started.elapsed()
            );
        }
        let started = Instant::now();
        save_in(dir, &[play(&library[0], now_ms(), 300)]).unwrap();
        println!("one play saved in {:?}", started.elapsed());
    }

    #[test]
    fn plays_add_up_by_song_artist_and_album() {
        let dir = Dir::new("stats");
        let (a, b) = (
            song("a.flac", "Ghost Page", 200),
            song("b.flac", "Stranded", 200),
        );
        let mut guest = song("c.flac", "Settle for Less", 200);
        guest.artist = Some("Red Vox & Friends".into());
        guest.album_artist = Some("Red Vox".into());
        let now = now_ms();
        let plays = [
            play(&a, now - 4000, 200),
            play(&a, now - 3000, 150),
            play(&b, now - 2000, 200),
            play(&guest, now - 1000, 200),
            // Skipped, but heard for a while.
            play(&b, now, 50),
            // Long ago.
            play(&b, 1000, 200),
        ];
        save_in(&dir.0, &plays).unwrap();

        // Its title was corrected since.
        let mut renamed = a;
        renamed.title = "Ghost Page!".into();
        let all = stats_in(&dir.0, Period::All, &[renamed]).unwrap().unwrap();
        assert_eq!(all.heard, Duration::from_secs(1000));
        assert_eq!((all.plays, all.songs, all.artists), (5, 3, 2));
        assert_eq!(all.unit, "year");
        // As many plays, but heard for longer.
        assert_eq!((all.top_songs[0].plays, &all.top_songs[0].song), (2, &None));
        assert_eq!(all.top_songs[1].name, "Ghost Page!");
        assert_eq!(all.top_songs[1].song.as_deref(), Some(Path::new("a.flac")));
        assert_eq!((all.top_albums.len(), all.top_albums[0].plays), (1, 5));
        assert_eq!(all.top_artists[0].plays, 4);
        let over_time: Duration = all.over_time.iter().map(|c| c.heard).sum();
        let by_hour: Duration = all.by_hour.iter().map(|c| c.heard).sum();
        assert_eq!((over_time, by_hour), (all.heard, all.heard));

        let year = stats_in(&dir.0, Period::Year, &[]).unwrap().unwrap();
        assert!(year.heard <= Duration::from_secs(800));
        assert!(
            stats_in(&dir.0.join("none"), Period::All, &[])
                .unwrap()
                .is_none()
        );
    }
}
