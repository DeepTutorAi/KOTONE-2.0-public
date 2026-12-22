//! Game cover images. A cover is found automatically in the game folder or chosen by the
//! user, copied into the app's covers folder under a new file name for every change (so
//! the webview never shows a cached older image) and recorded per game in
//! `game_profile_covers`.

use crate::profiles::{DeleteGameProfileRequest, DeleteGameProfileResult, ProfileError};
use crate::translator::cache::TranslationCache;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

/// Folder under the app's local data folder. The asset protocol scope allows exactly the
/// files directly inside it.
pub const COVERS_DIR_NAME: &str = "covers";
pub const MAX_COVER_FILE_BYTES: u64 = 15 * 1024 * 1024;
pub const COVER_IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
/// Folder entries one automatic scan may visit, so a huge game folder cannot stall it.
const COVER_SCAN_MAX_ENTRIES: usize = 4_000;
/// Generic cover names are looked for in the game folder (depth 0) and its direct
/// subfolders (depth 1).
const COVER_SCAN_MAX_DEPTH: usize = 1;
/// Image headers one automatic scan may read.
const COVER_SCAN_MAX_CANDIDATES: usize = 64;
const MIN_LANDSCAPE_COVER_WIDTH: u32 = 640;
/// Largest width times height a cover may have, so the webview never decodes a huge
/// image for a small card.
const MAX_COVER_PIXELS: u64 = 40_000_000;
const MAX_JPEG_SEGMENTS: usize = 4_096;
/// 0xFF fill bytes one JPEG may hold in front of its markers. Encoders write few or none,
/// and the cap stops a file of fill bytes from being read to its end one byte at a time.
const MAX_JPEG_FILL_BYTES: usize = 4_096;
const MAX_PROFILE_ID_CHARS: usize = 128;
const COVER_FILE_NAME_ATTEMPTS: usize = 8;
/// Hex digits of the random part of a copied cover file name.
const COVER_FILE_SUFFIX_DIGITS: usize = 8;
/// Enough for the PNG, GIF, BMP and WebP size fields.
const IMAGE_HEADER_BYTES: usize = 32;
const GENERIC_COVER_NAME_HINTS: [&str; 5] = ["title", "cover", "banner", "key_visual", "thumbnail"];

/// Engine names as stored in `GameProfile::engine` (`game_analysis::EngineKind` in snake case).
const ENGINE_RENPY: &str = "renpy";
const ENGINE_TYRANO_SCRIPT: &str = "tyrano_script";
const ENGINE_RPG_MAKER: &str = "rpg_maker";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverSource {
    Auto,
    User,
    NoneFound,
}

impl CoverSource {
    fn as_db(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::User => "user",
            Self::NoneFound => "none_found",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "user" => Some(Self::User),
            "none_found" => Some(Self::NoneFound),
            _ => None,
        }
    }
}

/// A game's cover as the Control Center sees it. `file_path` is the absolute path of the
/// copied image, or `None` when no image was found or the copied file is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GameCover {
    pub profile_id: String,
    pub file_path: Option<String>,
    pub source: CoverSource,
    pub updated_at: String,
}

/// One row of `game_profile_covers`; `file_name` is relative to the covers folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCover {
    pub profile_id: String,
    pub file_name: Option<String>,
    pub source: CoverSource,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverError {
    InvalidProfileId,
    Profile(ProfileError),
    GameFolderUnreadable,
    FileUnreadable,
    FileTooLarge,
    TooManyPixels,
    NotAnImage,
    SaveFailed,
    Database(String),
    StateUnavailable,
}

impl CoverError {
    pub fn to_client_message(&self) -> String {
        match self {
            Self::InvalidProfileId => {
                "Game profile ID is invalid [COVER_PROFILE_ID_INVALID]".to_string()
            }
            Self::Profile(error) => error.to_client_message(),
            Self::GameFolderUnreadable => {
                "The game folder could not be read [COVER_GAME_FOLDER_UNREADABLE]".to_string()
            }
            Self::FileUnreadable => {
                "The image file could not be read [COVER_FILE_UNREADABLE]".to_string()
            }
            Self::FileTooLarge => format!(
                "The image is larger than {} MB [COVER_FILE_TOO_LARGE]",
                MAX_COVER_FILE_BYTES / (1024 * 1024)
            ),
            Self::TooManyPixels => format!(
                "The image is larger than {} megapixels [COVER_TOO_MANY_PIXELS]",
                MAX_COVER_PIXELS / 1_000_000
            ),
            Self::NotAnImage => {
                "The file is not a PNG, JPEG, WebP, BMP or GIF image [COVER_NOT_AN_IMAGE]"
                    .to_string()
            }
            Self::SaveFailed => {
                "The cover image could not be saved [COVER_SAVE_FAILED]".to_string()
            }
            Self::Database(_) => "The cover could not be stored [COVER_DB_ERROR]".to_string(),
            Self::StateUnavailable => "Cover storage is unavailable [COVER_STATE_LOCK]".to_string(),
        }
    }
}

fn database_error(error: rusqlite::Error) -> CoverError {
    CoverError::Database(error.to_string())
}

/// Profile IDs become part of cover file names, so only plain ASCII names are accepted.
pub fn validate_profile_id(profile_id: &str) -> Result<&str, CoverError> {
    let valid = !profile_id.is_empty()
        && profile_id.len() <= MAX_PROFILE_ID_CHARS
        && profile_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if valid {
        Ok(profile_id)
    } else {
        Err(CoverError::InvalidProfileId)
    }
}

/// A stored file name must name a file directly inside the covers folder.
fn is_plain_cover_file_name(file_name: &str) -> bool {
    !file_name.is_empty()
        && !file_name.starts_with('.')
        && file_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageFormat {
    Png,
    Jpeg,
    WebP,
    Bmp,
    Gif,
}

impl ImageFormat {
    const ALL: [Self; 5] = [Self::Png, Self::Jpeg, Self::WebP, Self::Bmp, Self::Gif];

    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
            Self::Gif => "gif",
        }
    }
}

fn copied_cover_file_name(profile_id: &str, suffix: u32, format: ImageFormat) -> String {
    format!(
        "{profile_id}-{suffix:0digits$x}.{}",
        format.extension(),
        digits = COVER_FILE_SUFFIX_DIGITS
    )
}

/// The game a copied cover file belongs to, for names in the form that
/// `copied_cover_file_name` writes; `None` for any other file.
fn cover_file_profile_id(file_name: &str) -> Option<&str> {
    let (stem, extension) = file_name.rsplit_once('.')?;
    let (profile_id, suffix) = stem.rsplit_once('-')?;
    let written_suffix = suffix.len() == COVER_FILE_SUFFIX_DIGITS
        && suffix
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let written_extension = ImageFormat::ALL
        .iter()
        .any(|format| format.extension() == extension);
    (written_suffix && written_extension && validate_profile_id(profile_id).is_ok())
        .then_some(profile_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ImageInfo {
    format: ImageFormat,
    width: u32,
    height: u32,
}

impl ImageInfo {
    fn is_wide_landscape(&self) -> bool {
        self.width > self.height && self.width >= MIN_LANDSCAPE_COVER_WIDTH
    }

    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

fn bytes_at<const N: usize>(bytes: &[u8], offset: usize) -> Option<[u8; N]> {
    bytes.get(offset..offset.checked_add(N)?)?.try_into().ok()
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes_at(bytes, offset).map(u32::from_be_bytes)
}

fn le_u16(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes_at(bytes, offset).map(|b| u32::from(u16::from_le_bytes(b)))
}

fn le_u24(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes_at::<3>(bytes, offset).map(|[a, b, c]| u32::from_le_bytes([a, b, c, 0]))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes_at(bytes, offset).map(u32::from_le_bytes)
}

fn png_size(header: &[u8]) -> Option<(u32, u32)> {
    // IHDR is the first chunk: length, type, width, height.
    if header.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be_u32(header, 16)?, be_u32(header, 20)?))
}

fn gif_size(header: &[u8]) -> Option<(u32, u32)> {
    Some((le_u16(header, 6)?, le_u16(header, 8)?))
}

fn bmp_size(header: &[u8]) -> Option<(u32, u32)> {
    match le_u32(header, 14)? {
        // BITMAPCOREHEADER
        12 => Some((le_u16(header, 18)?, le_u16(header, 20)?)),
        // BITMAPINFOHEADER and later; a negative height marks a top-down bitmap.
        size if size >= 40 => {
            let width = i32::from_le_bytes(bytes_at(header, 18)?);
            let height = i32::from_le_bytes(bytes_at(header, 22)?);
            Some((u32::try_from(width).ok()?, height.unsigned_abs()))
        }
        _ => None,
    }
}

fn webp_size(header: &[u8]) -> Option<(u32, u32)> {
    match header.get(12..16)? {
        b"VP8 " => {
            if header.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            Some((le_u16(header, 26)? & 0x3fff, le_u16(header, 28)? & 0x3fff))
        }
        b"VP8L" => {
            if *header.get(20)? != 0x2f {
                return None;
            }
            let bits = le_u32(header, 21)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le_u24(header, 24)? + 1, le_u24(header, 27)? + 1)),
        _ => None,
    }
}

/// Walks the JPEG marker segments to the frame header, seeking over metadata so a large
/// EXIF or colour profile block cannot hide the image size.
fn jpeg_size<R: Read + Seek>(reader: &mut R) -> Option<(u32, u32)> {
    reader.seek(SeekFrom::Start(2)).ok()?;
    let mut fill_bytes = 0;
    for _ in 0..MAX_JPEG_SEGMENTS {
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte).ok()?;
        if byte[0] != 0xff {
            return None;
        }
        reader.read_exact(&mut byte).ok()?;
        while byte[0] == 0xff {
            fill_bytes += 1;
            if fill_bytes > MAX_JPEG_FILL_BYTES {
                return None;
            }
            reader.read_exact(&mut byte).ok()?;
        }
        let marker = byte[0];
        match marker {
            0x01 | 0xd0..=0xd8 => continue,
            0xd9 | 0xda => return None,
            _ => {}
        }
        let mut length = [0u8; 2];
        reader.read_exact(&mut length).ok()?;
        let length = u16::from_be_bytes(length);
        if length < 2 {
            return None;
        }
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let mut frame = [0u8; 5];
            reader.read_exact(&mut frame).ok()?;
            let height = u16::from_be_bytes([frame[1], frame[2]]);
            let width = u16::from_be_bytes([frame[3], frame[4]]);
            return Some((u32::from(width), u32::from(height)));
        }
        reader.seek_relative(i64::from(length) - 2).ok()?;
    }
    None
}

fn read_header<R: Read>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut header = Vec::with_capacity(IMAGE_HEADER_BYTES);
    reader
        .take(IMAGE_HEADER_BYTES as u64)
        .read_to_end(&mut header)?;
    Ok(header)
}

/// Format and size of a supported image, confirmed by its magic bytes and header fields.
/// `None` for anything else, including encrypted RPG Maker images and truncated headers.
fn read_image_info<R: Read + Seek>(reader: &mut R) -> Option<ImageInfo> {
    let header = read_header(reader).ok()?;
    let (format, (width, height)) = if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        (ImageFormat::Png, png_size(&header)?)
    } else if header.starts_with(&[0xff, 0xd8, 0xff]) {
        (ImageFormat::Jpeg, jpeg_size(reader)?)
    } else if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP") {
        (ImageFormat::WebP, webp_size(&header)?)
    } else if header.starts_with(b"BM") {
        (ImageFormat::Bmp, bmp_size(&header)?)
    } else if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        (ImageFormat::Gif, gif_size(&header)?)
    } else {
        return None;
    };
    (width > 0 && height > 0).then_some(ImageInfo {
        format,
        width,
        height,
    })
}

/// A supported image that is small enough to show as a cover.
fn cover_image_info(info: Option<ImageInfo>) -> Result<ImageInfo, CoverError> {
    let info = info.ok_or(CoverError::NotAnImage)?;
    if info.area() > MAX_COVER_PIXELS {
        return Err(CoverError::TooManyPixels);
    }
    Ok(info)
}

fn inspect_image_file(path: &Path) -> Result<ImageInfo, CoverError> {
    let file = File::open(path).map_err(|_| CoverError::FileUnreadable)?;
    let metadata = file.metadata().map_err(|_| CoverError::FileUnreadable)?;
    if !metadata.is_file() {
        return Err(CoverError::FileUnreadable);
    }
    if metadata.len() > MAX_COVER_FILE_BYTES {
        return Err(CoverError::FileTooLarge);
    }
    cover_image_info(read_image_info(&mut BufReader::new(file)))
}

/// The whole image, checked again from the bytes that will be stored.
fn read_image_bytes(path: &Path) -> Result<(Vec<u8>, ImageInfo), CoverError> {
    inspect_image_file(path)?;
    let file = File::open(path).map_err(|_| CoverError::FileUnreadable)?;
    let mut bytes = Vec::new();
    file.take(MAX_COVER_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CoverError::FileUnreadable)?;
    if bytes.len() as u64 > MAX_COVER_FILE_BYTES {
        return Err(CoverError::FileTooLarge);
    }
    let info = cover_image_info(read_image_info(&mut io::Cursor::new(&bytes)))?;
    Ok((bytes, info))
}

#[derive(Debug, Clone, Copy)]
enum TitleName {
    Stem(&'static str),
    Prefix(&'static str),
    AnyImage,
}

struct TitleLocation {
    engine: &'static str,
    folder: &'static [&'static str],
    name: TitleName,
}

/// Where each engine keeps its title screen art, best first.
static ENGINE_TITLE_LOCATIONS: [TitleLocation; 6] = [
    TitleLocation {
        engine: ENGINE_RENPY,
        folder: &["game", "gui"],
        name: TitleName::Stem("main_menu"),
    },
    TitleLocation {
        engine: ENGINE_RENPY,
        folder: &["game", "gui"],
        name: TitleName::Stem("game_menu"),
    },
    TitleLocation {
        engine: ENGINE_TYRANO_SCRIPT,
        folder: &["data", "bgimage"],
        name: TitleName::Prefix("title"),
    },
    TitleLocation {
        engine: ENGINE_TYRANO_SCRIPT,
        folder: &["data", "image"],
        name: TitleName::Prefix("title"),
    },
    TitleLocation {
        engine: ENGINE_RPG_MAKER,
        folder: &["img", "titles1"],
        name: TitleName::AnyImage,
    },
    TitleLocation {
        engine: ENGINE_RPG_MAKER,
        folder: &["www", "img", "titles1"],
        name: TitleName::AnyImage,
    },
];

/// Title locations for the game's engine. Games whose engine has no known location get
/// every engine's, because engine detection does not recognise every game.
fn title_locations_for(engine: &str) -> Vec<(usize, &'static TitleLocation)> {
    let known_engine = ENGINE_TITLE_LOCATIONS
        .iter()
        .any(|location| location.engine == engine);
    ENGINE_TITLE_LOCATIONS
        .iter()
        .enumerate()
        .filter(|(_, location)| !known_engine || location.engine == engine)
        .collect()
}

/// Lower-case stem of a file with a supported image extension.
fn image_stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let (stem, extension) = name.rsplit_once('.')?;
    COVER_IMAGE_EXTENSIONS
        .contains(&extension)
        .then(|| stem.to_string())
}

fn matches_title_name(name: TitleName, path: &Path) -> bool {
    image_stem(path).is_some_and(|stem| match name {
        TitleName::Stem(expected) => stem == expected,
        TitleName::Prefix(prefix) => stem.starts_with(prefix),
        TitleName::AnyImage => true,
    })
}

fn matches_generic_cover_name(path: &Path) -> bool {
    image_stem(path).is_some_and(|stem| {
        GENERIC_COVER_NAME_HINTS
            .iter()
            .any(|hint| stem.contains(hint))
    })
}

/// True when `path` resolves inside `root` (both canonical), so links and junctions that
/// lead out of the game folder are never followed.
fn resolves_inside(root: &Path, path: &Path) -> bool {
    path.canonicalize()
        .is_ok_and(|resolved| resolved.starts_with(root))
}

#[derive(Default)]
struct FolderEntries {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

enum ListingState {
    NotOpened,
    Reading(Box<fs::ReadDir>),
    Done,
}

/// One folder listed in steps, skipping links and junctions, so a level can share out its
/// entry budget first and spend what is left afterwards.
struct FolderListing {
    folder: PathBuf,
    state: ListingState,
    entries: FolderEntries,
}

impl FolderListing {
    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            state: ListingState::NotOpened,
            entries: FolderEntries::default(),
        }
    }

    /// Reads entries until the folder ends or `budget` runs out; every entry read is taken
    /// from `budget`.
    fn read(&mut self, budget: &mut usize) {
        while *budget > 0 {
            let read_dir = match &mut self.state {
                ListingState::Done => return,
                ListingState::Reading(read_dir) => read_dir,
                ListingState::NotOpened => {
                    self.state = fs::read_dir(&self.folder)
                        .map_or(ListingState::Done, |read_dir| {
                            ListingState::Reading(Box::new(read_dir))
                        });
                    continue;
                }
            };
            let Some(entry) = read_dir.next() else {
                self.state = ListingState::Done;
                return;
            };
            *budget -= 1;
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                self.entries.folders.push(entry.path());
            } else if file_type.is_file() {
                self.entries.files.push(entry.path());
            }
        }
    }

    /// The entries read, sorted.
    fn into_entries(mut self) -> FolderEntries {
        self.entries.files.sort();
        self.entries.folders.sort();
        self.entries
    }
}

/// Lists one folder, sorted, skipping links and junctions, within the shared entry budget.
fn list_folder(folder: &Path, budget: &mut usize) -> FolderEntries {
    let mut listing = FolderListing::new(folder.to_path_buf());
    listing.read(budget);
    listing.into_entries()
}

struct CoverCandidate {
    path: PathBuf,
    /// Index into `ENGINE_TITLE_LOCATIONS`; `None` for a generic name match.
    title_location: Option<usize>,
}

fn cover_candidates(root: &Path, engine: &str) -> Vec<CoverCandidate> {
    let mut budget = COVER_SCAN_MAX_ENTRIES;
    let mut candidates: Vec<CoverCandidate> = Vec::new();
    for (index, location) in title_locations_for(engine) {
        let folder = location
            .folder
            .iter()
            .fold(root.to_path_buf(), |path, part| path.join(part));
        if !resolves_inside(root, &folder) {
            continue;
        }
        for file in list_folder(&folder, &mut budget).files {
            if matches_title_name(location.name, &file)
                && !candidates.iter().any(|candidate| candidate.path == file)
            {
                candidates.push(CoverCandidate {
                    path: file,
                    title_location: Some(index),
                });
            }
        }
    }

    let mut level = vec![root.to_path_buf()];
    for depth in 0..=COVER_SCAN_MAX_DEPTH {
        let mut listings: Vec<FolderListing> = level.into_iter().map(FolderListing::new).collect();
        // Each folder of a level first gets an equal share of the budget that is left, so one
        // very large folder cannot use up the scan before its siblings are listed. What the
        // smaller folders leave then goes to the folders that were cut off, in order.
        let folder_count = listings.len();
        for (listed, listing) in listings.iter_mut().enumerate() {
            let mut share = budget / (folder_count - listed);
            budget -= share;
            listing.read(&mut share);
            budget += share;
        }
        for listing in &mut listings {
            listing.read(&mut budget);
        }
        let mut next_level = Vec::new();
        for listing in listings {
            let entries = listing.into_entries();
            for file in entries.files {
                if matches_generic_cover_name(&file)
                    && !candidates.iter().any(|candidate| candidate.path == file)
                {
                    candidates.push(CoverCandidate {
                        path: file,
                        title_location: None,
                    });
                }
            }
            if depth < COVER_SCAN_MAX_DEPTH {
                next_level.extend(entries.folders);
            }
        }
        level = next_level;
    }
    candidates
}

/// Engine title art first, then wide landscape images, then larger images; remaining ties
/// go to the earlier title location and then the earlier path.
fn compare_candidates(
    (a, a_info): &(CoverCandidate, ImageInfo),
    (b, b_info): &(CoverCandidate, ImageInfo),
) -> Ordering {
    a.title_location
        .is_some()
        .cmp(&b.title_location.is_some())
        .then(a_info.is_wide_landscape().cmp(&b_info.is_wide_landscape()))
        .then(a_info.area().cmp(&b_info.area()))
        .then(b.title_location.cmp(&a.title_location))
        .then(b.path.cmp(&a.path))
}

/// The best cover image inside the game folder, or `None` when the bounded scan finds no
/// supported image. A game folder that cannot be read is an error, not "none found".
fn find_cover_in_game_folder(
    install_dir: &Path,
    engine: &str,
) -> Result<Option<PathBuf>, CoverError> {
    let root = install_dir
        .canonicalize()
        .map_err(|_| CoverError::GameFolderUnreadable)?;
    fs::read_dir(&root).map_err(|_| CoverError::GameFolderUnreadable)?;
    Ok(cover_candidates(&root, engine)
        .into_iter()
        .filter(|candidate| resolves_inside(&root, &candidate.path))
        .take(COVER_SCAN_MAX_CANDIDATES)
        .filter_map(|candidate| {
            let info = inspect_image_file(&candidate.path).ok()?;
            Some((candidate, info))
        })
        .max_by(compare_candidates)
        .map(|(candidate, _)| candidate.path))
}

pub(crate) fn migrate_v11(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS game_profile_covers (
            profile_id TEXT PRIMARY KEY REFERENCES game_profiles(profile_id) ON DELETE CASCADE,
            file_name TEXT,
            source TEXT NOT NULL CHECK(source IN ('auto','user','none_found')),
            updated_at TEXT NOT NULL
        );
        INSERT OR IGNORE INTO schema_version (version) VALUES (11);",
    )
}

fn row_to_stored_cover(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredCover> {
    let source: String = row.get(2)?;
    let source = CoverSource::from_db(&source).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown cover source '{source}'").into(),
        )
    })?;
    Ok(StoredCover {
        profile_id: row.get(0)?,
        file_name: row.get(1)?,
        source,
        updated_at: row.get(3)?,
    })
}

const STORED_COVER_COLUMNS: &str =
    "SELECT profile_id, file_name, source, updated_at FROM game_profile_covers";

pub(crate) fn select_cover(
    conn: &Connection,
    profile_id: &str,
) -> rusqlite::Result<Option<StoredCover>> {
    conn.query_row(
        &format!("{STORED_COVER_COLUMNS} WHERE profile_id = ?1"),
        [profile_id],
        row_to_stored_cover,
    )
    .optional()
}

pub(crate) fn select_all_covers(conn: &Connection) -> rusqlite::Result<Vec<StoredCover>> {
    let mut stmt = conn.prepare(&format!("{STORED_COVER_COLUMNS} ORDER BY profile_id"))?;
    let rows = stmt.query_map([], row_to_stored_cover)?;
    rows.collect()
}

/// Stores a game's cover and returns it with the file name it replaced. Returns `None`
/// when the game no longer exists; this does not depend on foreign keys being enabled.
pub(crate) fn save_cover_row(
    conn: &Connection,
    profile_id: &str,
    file_name: Option<&str>,
    source: CoverSource,
) -> rusqlite::Result<Option<(StoredCover, Option<String>)>> {
    let tx = conn.unchecked_transaction()?;
    let replaced: Option<String> = tx
        .query_row(
            "SELECT file_name FROM game_profile_covers WHERE profile_id = ?1",
            [profile_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let changed = tx.execute(
        "INSERT INTO game_profile_covers (profile_id, file_name, source, updated_at)
         SELECT ?1, ?2, ?3, datetime('now')
         WHERE EXISTS (SELECT 1 FROM game_profiles WHERE profile_id = ?1)
         ON CONFLICT(profile_id) DO UPDATE SET
            file_name = excluded.file_name,
            source = excluded.source,
            updated_at = excluded.updated_at",
        params![profile_id, file_name, source.as_db()],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    let stored = select_cover(&tx, profile_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(Some((stored, replaced)))
}

/// Deletes a game's cover row and returns its file name.
pub(crate) fn delete_cover_row(
    conn: &Connection,
    profile_id: &str,
) -> rusqlite::Result<Option<String>> {
    let file_name: Option<String> = conn
        .query_row(
            "SELECT file_name FROM game_profile_covers WHERE profile_id = ?1",
            [profile_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    conn.execute(
        "DELETE FROM game_profile_covers WHERE profile_id = ?1",
        [profile_id],
    )?;
    Ok(file_name)
}

/// Copied cover files and one lock per game. A game's lock serializes its cover changes, so
/// concurrent calls for one game never store two files, while other games do not wait.
pub struct CoverStore {
    covers_dir: PathBuf,
    profile_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl CoverStore {
    pub fn new(covers_dir: PathBuf) -> Self {
        Self {
            covers_dir,
            profile_locks: Mutex::new(HashMap::new()),
        }
    }

    // The locks guard no data, so a panic while one was held leaves nothing to repair.
    fn profile_lock(&self, profile_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self
            .profile_locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A lock that only the map holds is free and guards nothing, so it can go.
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        Arc::clone(locks.entry(profile_id.to_string()).or_default())
    }

    fn with_profile_lock<T>(&self, profile_id: &str, change: impl FnOnce() -> T) -> T {
        let lock = self.profile_lock(profile_id);
        let _changes = lock.lock().unwrap_or_else(PoisonError::into_inner);
        change()
    }

    fn cover_file_path(&self, file_name: &str) -> Option<PathBuf> {
        is_plain_cover_file_name(file_name).then(|| self.covers_dir.join(file_name))
    }

    fn stored_file_is_present(&self, stored: &StoredCover) -> bool {
        match stored.source {
            CoverSource::NoneFound => true,
            CoverSource::Auto | CoverSource::User => stored
                .file_name
                .as_deref()
                .and_then(|name| self.cover_file_path(name))
                .is_some_and(|path| path.is_file()),
        }
    }

    fn game_cover(&self, stored: StoredCover) -> GameCover {
        let file_path = stored
            .file_name
            .as_deref()
            .filter(|_| stored.source != CoverSource::NoneFound)
            .and_then(|name| self.cover_file_path(name))
            .filter(|path| path.is_file())
            .map(|path| path.to_string_lossy().into_owned());
        GameCover {
            profile_id: stored.profile_id,
            file_path,
            source: stored.source,
            updated_at: stored.updated_at,
        }
    }

    fn remove_cover_file(&self, file_name: &str) {
        let Some(path) = self.cover_file_path(file_name) else {
            eprintln!("[Kotone][Covers] stored cover file name is not plain: {file_name:?}");
            return;
        };
        if let Err(error) = fs::remove_file(&path) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "[Kotone][Covers] could not remove cover file {}: {error}",
                    path.display()
                );
            }
        }
    }

    fn write_cover_file(
        &self,
        profile_id: &str,
        bytes: &[u8],
        format: ImageFormat,
    ) -> Result<String, CoverError> {
        fs::create_dir_all(&self.covers_dir).map_err(|_| CoverError::SaveFailed)?;
        for _ in 0..COVER_FILE_NAME_ATTEMPTS {
            let file_name = copied_cover_file_name(profile_id, rand::random::<u32>(), format);
            let path = self.covers_dir.join(&file_name);
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(CoverError::SaveFailed),
            };
            if file
                .write_all(bytes)
                .and_then(|()| file.sync_all())
                .is_err()
            {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(CoverError::SaveFailed);
            }
            return Ok(file_name);
        }
        Err(CoverError::SaveFailed)
    }

    /// Saves the row, then removes the file it replaced. The old file is only removed
    /// once the new row is committed.
    fn save_row(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
        file_name: Option<&str>,
        source: CoverSource,
    ) -> Result<GameCover, CoverError> {
        let saved = lock_cache(cache)?
            .save_game_cover(profile_id, file_name, source)
            .map_err(database_error)?;
        let Some((stored, replaced)) = saved else {
            return Err(CoverError::Profile(ProfileError::NotFound));
        };
        if let Some(replaced) = replaced.filter(|replaced| Some(replaced.as_str()) != file_name) {
            self.remove_cover_file(&replaced);
        }
        Ok(self.game_cover(stored))
    }

    fn store_image(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
        image_path: &Path,
        source: CoverSource,
    ) -> Result<GameCover, CoverError> {
        let (bytes, info) = read_image_bytes(image_path)?;
        let file_name = self.write_cover_file(profile_id, &bytes, info.format)?;
        let saved = self.save_row(cache, profile_id, Some(&file_name), source);
        if saved.is_err() {
            self.remove_cover_file(&file_name);
        }
        saved
    }

    fn store_automatic_cover(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
    ) -> Result<GameCover, CoverError> {
        let profile = existing_profile(cache, profile_id)?;
        let found = find_cover_in_game_folder(
            Path::new(&profile.canonical_installation_path),
            &profile.engine,
        )?;
        match found {
            Some(image_path) => self.store_image(cache, profile_id, &image_path, CoverSource::Auto),
            None => self.save_row(cache, profile_id, None, CoverSource::NoneFound),
        }
    }

    /// Every stored cover. Games without a row have not been scanned yet. Copied files that
    /// no stored cover names are removed on the way.
    pub fn list(&self, cache: &Mutex<TranslationCache>) -> Result<Vec<GameCover>, CoverError> {
        let stored = lock_cache(cache)?
            .list_game_covers()
            .map_err(database_error)?;
        self.remove_unreferenced_files(cache, &stored);
        Ok(stored
            .into_iter()
            .map(|stored| self.game_cover(stored))
            .collect())
    }

    /// Removes copied files that no stored cover names. They are left when removing a
    /// replaced file failed, or when the app stopped between copying a file and storing it.
    /// A game whose cover is changing right now is skipped, so a file about to be stored
    /// stays, and nothing is removed when the stored covers cannot be read.
    fn remove_unreferenced_files(&self, cache: &Mutex<TranslationCache>, stored: &[StoredCover]) {
        let Ok(read_dir) = fs::read_dir(&self.covers_dir) else {
            return;
        };
        for entry in read_dir.flatten() {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let Some(profile_id) = cover_file_profile_id(file_name) else {
                continue;
            };
            let names_file = |cover: &StoredCover| cover.file_name.as_deref() == Some(file_name);
            if stored.iter().any(names_file) || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            let lock = self.profile_lock(profile_id);
            let _changes = match lock.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => continue,
            };
            // Read again under the game's lock: a change may have stored this file since.
            let current = lock_cache(cache)
                .and_then(|cache| cache.get_game_cover(profile_id).map_err(database_error));
            match current {
                Ok(current) if current.as_ref().is_some_and(names_file) => {}
                Ok(_) => self.remove_cover_file(file_name),
                Err(error) => {
                    eprintln!("[Kotone][Covers] unused cover files were kept: {error:?}");
                    return;
                }
            }
        }
    }

    /// The stored cover, or the automatic choice when there is none or its file is
    /// missing. "None found" is stored too, so a game is not rescanned on every launch.
    pub fn ensure(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
    ) -> Result<GameCover, CoverError> {
        let profile_id = validate_profile_id(profile_id)?;
        self.with_profile_lock(profile_id, || {
            let stored = lock_cache(cache)?
                .get_game_cover(profile_id)
                .map_err(database_error)?;
            if let Some(stored) = stored.filter(|stored| self.stored_file_is_present(stored)) {
                return Ok(self.game_cover(stored));
            }
            self.store_automatic_cover(cache, profile_id)
        })
    }

    /// Copies an image the user chose and makes it the game's cover.
    pub fn set_user_cover(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
        image_path: &Path,
    ) -> Result<GameCover, CoverError> {
        let profile_id = validate_profile_id(profile_id)?;
        self.with_profile_lock(profile_id, || {
            existing_profile(cache, profile_id)?;
            self.store_image(cache, profile_id, image_path, CoverSource::User)
        })
    }

    /// Replaces the stored cover with a fresh automatic choice. The previous cover and
    /// its file are kept when the game folder cannot be read.
    pub fn reset(
        &self,
        cache: &Mutex<TranslationCache>,
        profile_id: &str,
    ) -> Result<GameCover, CoverError> {
        let profile_id = validate_profile_id(profile_id)?;
        self.with_profile_lock(profile_id, || self.store_automatic_cover(cache, profile_id))
    }

    /// Deletes a game together with its cover row, then the cover file.
    pub fn delete_game_profile(
        &self,
        cache: &TranslationCache,
        request: DeleteGameProfileRequest,
    ) -> Result<DeleteGameProfileResult, ProfileError> {
        let (deleted, cover_file) = cache.delete_game_profile(request)?;
        if let Some(cover_file) = cover_file {
            self.remove_cover_file(&cover_file);
        }
        Ok(deleted)
    }
}

fn lock_cache(
    cache: &Mutex<TranslationCache>,
) -> Result<MutexGuard<'_, TranslationCache>, CoverError> {
    cache.lock().map_err(|_| CoverError::StateUnavailable)
}

fn existing_profile(
    cache: &Mutex<TranslationCache>,
    profile_id: &str,
) -> Result<crate::profiles::GameProfile, CoverError> {
    lock_cache(cache)?
        .get_game_profile(profile_id)
        .map_err(CoverError::Profile)?
        .ok_or(CoverError::Profile(ProfileError::NotFound))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{CreateGameProfileRequest, PreferredDeliveryMode};
    use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::sync::Barrier;
    use std::time::Duration;

    static FIXTURE_COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A temporary folder holding a fake game folder, the covers folder and any files
    /// outside the game. Removed on drop.
    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "kotone-covers-{}-{}-{name}",
                std::process::id(),
                FIXTURE_COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("game")).expect("create fixture game folder");
            Self { root }
        }

        fn game(&self) -> PathBuf {
            self.root.join("game")
        }

        fn covers(&self) -> PathBuf {
            self.root.join("covers")
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().expect("fixture parent")).expect("create parent");
            fs::write(&path, bytes).expect("write fixture file");
            path
        }

        fn cover_files(&self) -> Vec<String> {
            let Ok(read_dir) = fs::read_dir(self.covers()) else {
                return Vec::new();
            };
            let mut names: Vec<String> = read_dir
                .map(|entry| entry.expect("cover entry").file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        bytes
    }

    /// A JPEG whose frame header follows `metadata_segments` full-size APP1 blocks.
    fn jpeg(width: u16, height: u16, metadata_segments: usize) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        for _ in 0..metadata_segments {
            bytes.extend_from_slice(&[0xff, 0xe1, 0xff, 0xff]);
            bytes.extend(std::iter::repeat_n(0u8, 0xffff - 2));
        }
        bytes.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        bytes.extend_from_slice(&[0xff, 0xd9]);
        bytes
    }

    fn webp_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    fn webp_lossy(width: u16, height: u16) -> Vec<u8> {
        let mut payload = vec![0x50, 0x2e, 0x00, 0x9d, 0x01, 0x2a];
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        webp_chunk(b"VP8 ", &payload)
    }

    fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![0x2f];
        payload.extend_from_slice(&((width - 1) | ((height - 1) << 14)).to_le_bytes());
        payload.push(0);
        webp_chunk(b"VP8L", &payload)
    }

    fn webp_extended(width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![0x10, 0, 0, 0];
        payload.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        payload.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        webp_chunk(b"VP8X", &payload)
    }

    fn bmp(width: i32, height: i32) -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 24, 0]);
        bytes
    }

    fn bmp_core(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&12u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 24, 0]);
        bytes
    }

    fn gif(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes
    }

    fn encrypted_rpg_maker_image(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"RPGMV\0\0\0\0\x03\x01\0\0\0\0\0".to_vec();
        bytes.extend_from_slice(&png(width, height));
        bytes
    }

    fn info_of(bytes: &[u8]) -> Option<(ImageFormat, u32, u32)> {
        read_image_info(&mut io::Cursor::new(bytes))
            .map(|info| (info.format, info.width, info.height))
    }

    fn file_name_of(path: &Path) -> String {
        path.file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned()
    }

    fn found_cover(game: &Path, engine: &str) -> Option<String> {
        find_cover_in_game_folder(game, engine)
            .expect("game folder is readable")
            .map(|path| file_name_of(&path))
    }

    fn cache_with_game(game: &Path, engine: &str) -> (Mutex<TranslationCache>, String) {
        let cache = TranslationCache::new_in_memory().expect("cache");
        let profile_id = add_game(&cache, game, engine);
        (Mutex::new(cache), profile_id)
    }

    fn add_game(cache: &TranslationCache, game: &Path, engine: &str) -> String {
        cache
            .create_game_profile(CreateGameProfileRequest {
                analysis_id: "analysis-cover".to_string(),
                display_name: "Cover Fixture".to_string(),
                canonical_installation_path: game.to_string_lossy().into_owned(),
                canonical_executable_path: None,
                executable_filename: None,
                engine: engine.to_string(),
                engine_confidence: "high".to_string(),
                safety_classification: "safe_offline".to_string(),
                capability_static_patch: "candidate".to_string(),
                capability_game_bridge: "manual_review".to_string(),
                capability_overlay: "available".to_string(),
                executable_architecture: None,
                executable_file_size: None,
                executable_last_modified_unix_secs: None,
                executable_sha256: None,
                preferred_delivery_mode: PreferredDeliveryMode::Auto,
                source_language_override: None,
                user_notes: None,
            })
            .expect("create profile")
            .profile
            .profile_id
    }

    fn cover_file_name(cover: &GameCover) -> String {
        file_name_of(Path::new(
            cover.file_path.as_deref().expect("cover has a file"),
        ))
    }

    #[test]
    fn image_headers_give_format_and_size_for_every_supported_type() {
        assert_eq!(
            info_of(&png(1280, 720)),
            Some((ImageFormat::Png, 1280, 720))
        );
        assert_eq!(
            info_of(&jpeg(1920, 1080, 2)),
            Some((ImageFormat::Jpeg, 1920, 1080)),
            "the frame header after 128 KiB of metadata must still be found"
        );
        assert_eq!(
            info_of(&webp_lossy(1280, 720)),
            Some((ImageFormat::WebP, 1280, 720))
        );
        assert_eq!(
            info_of(&webp_lossless(800, 600)),
            Some((ImageFormat::WebP, 800, 600))
        );
        assert_eq!(
            info_of(&webp_extended(4000, 3000)),
            Some((ImageFormat::WebP, 4000, 3000))
        );
        assert_eq!(
            info_of(&bmp(1024, -768)),
            Some((ImageFormat::Bmp, 1024, 768))
        );
        assert_eq!(
            info_of(&bmp_core(640, 480)),
            Some((ImageFormat::Bmp, 640, 480))
        );
        assert_eq!(info_of(&gif(320, 200)), Some((ImageFormat::Gif, 320, 200)));
        assert_eq!(
            ImageFormat::ALL.map(ImageFormat::extension),
            ["png", "jpg", "webp", "bmp", "gif"]
        );
    }

    /// Counts the bytes a reader hands out.
    struct CountingReader<R> {
        inner: R,
        bytes_read: usize,
    }

    impl<R: Read> Read for CountingReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let read = self.inner.read(buf)?;
            self.bytes_read += read;
            Ok(read)
        }
    }

    impl<R: Seek> Seek for CountingReader<R> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn jpeg_fill_bytes_are_capped() {
        let mut fill_bytes = vec![0xff, 0xd8];
        fill_bytes.resize(MAX_COVER_FILE_BYTES as usize, 0xff);
        let mut reader = CountingReader {
            inner: io::Cursor::new(&fill_bytes),
            bytes_read: 0,
        };
        assert_eq!(read_image_info(&mut reader), None);
        assert!(
            reader.bytes_read <= IMAGE_HEADER_BYTES + MAX_JPEG_FILL_BYTES + 2,
            "a file of fill bytes must be given up after the cap, not read to its end ({} bytes read)",
            reader.bytes_read
        );

        let fixture = Fixture::new("jpeg-fill");
        let fill_file = fixture.write("picked/fill.jpg", &fill_bytes);
        assert_eq!(inspect_image_file(&fill_file), Err(CoverError::NotAnImage));

        let mut padded = jpeg(1280, 720, 0);
        padded.splice(2..2, [0xff; 8]);
        assert_eq!(info_of(&padded), Some((ImageFormat::Jpeg, 1280, 720)));
        let with_metadata = fixture.write("picked/metadata.jpg", &jpeg(1920, 1080, 2));
        let info = inspect_image_file(&with_metadata).expect("buffered JPEG read");
        assert_eq!(
            (info.format, info.width, info.height),
            (ImageFormat::Jpeg, 1920, 1080),
            "seeking past metadata larger than the read buffer still finds the frame header"
        );
    }

    #[test]
    fn images_with_too_many_pixels_are_refused() {
        let fixture = Fixture::new("pixels");
        let huge = fixture.write("game/title.png", &png(40_000, 20_000));
        fixture.write("game/cover.png", &png(1280, 720));
        assert_eq!(inspect_image_file(&huge), Err(CoverError::TooManyPixels));
        assert_eq!(
            found_cover(&fixture.game(), "unknown").as_deref(),
            Some("cover.png"),
            "the scan skips an image with too many pixels"
        );

        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());
        assert_eq!(
            store.set_user_cover(&cache, &profile_id, &huge),
            Err(CoverError::TooManyPixels)
        );
        assert!(fixture.cover_files().is_empty());
        assert_eq!(
            CoverError::TooManyPixels.to_client_message(),
            "The image is larger than 40 megapixels [COVER_TOO_MANY_PIXELS]"
        );

        let at_limit = ImageInfo {
            format: ImageFormat::Png,
            width: 8_000,
            height: 5_000,
        };
        assert_eq!(cover_image_info(Some(at_limit)), Ok(at_limit));
        assert_eq!(
            cover_image_info(Some(ImageInfo {
                height: 5_001,
                ..at_limit
            })),
            Err(CoverError::TooManyPixels)
        );
        assert_eq!(cover_image_info(None), Err(CoverError::NotAnImage));
    }

    #[test]
    fn image_headers_match_real_repository_images() {
        // Sizes measured independently with ffprobe; the files are only read.
        for (path, expected) in [
            (
                "../src/assets/ui/kotone-app.webp",
                (ImageFormat::WebP, 128, 128),
            ),
            (
                "../src/assets/ui/kotone-setup-background.webp",
                (ImageFormat::WebP, 1280, 720),
            ),
            ("../assets/kotone_app.png", (ImageFormat::Png, 1254, 1254)),
            (
                "../assets/kotone_splash_1920x1080.png",
                (ImageFormat::Png, 1672, 941),
            ),
            (
                "nsis/generated/kotone_sidebar.bmp",
                (ImageFormat::Bmp, 164, 314),
            ),
        ] {
            let info = inspect_image_file(Path::new(path)).expect(path);
            assert_eq!((info.format, info.width, info.height), expected, "{path}");
        }
    }

    #[test]
    fn non_images_and_encrypted_rpg_maker_files_are_rejected() {
        for (label, bytes) in [
            ("text", b"plain text named like an image".to_vec()),
            (
                "encrypted RPG Maker image",
                encrypted_rpg_maker_image(816, 624),
            ),
            ("truncated PNG", png(1280, 720)[..18].to_vec()),
            ("zero-width PNG", png(0, 720)),
            ("JPEG without a frame header", vec![0xff, 0xd8, 0xff, 0xd9]),
            ("WebP without an image chunk", webp_chunk(b"ALPH", &[0; 16])),
            ("empty file", Vec::new()),
        ] {
            assert_eq!(info_of(&bytes), None, "{label}");
        }
    }

    #[test]
    fn engine_names_match_the_analysis_engine_ids() {
        use crate::game_analysis::EngineKind;
        for (engine, name) in [
            (EngineKind::Renpy, ENGINE_RENPY),
            (EngineKind::TyranoScript, ENGINE_TYRANO_SCRIPT),
            (EngineKind::RpgMaker, ENGINE_RPG_MAKER),
        ] {
            assert_eq!(
                serde_json::to_value(engine).unwrap(),
                serde_json::json!(name)
            );
        }
    }

    #[test]
    fn renpy_title_screen_wins_over_larger_generic_art() {
        let fixture = Fixture::new("renpy");
        fixture.write("game/game/gui/game_menu.png", &png(1280, 720));
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        fixture.write("game/title.png", &png(1920, 1080));

        assert_eq!(
            found_cover(&fixture.game(), ENGINE_RENPY).as_deref(),
            Some("main_menu.png")
        );

        fixture.write("game/game/gui/main_menu.png", &png(600, 900));
        assert_eq!(
            found_cover(&fixture.game(), ENGINE_RENPY).as_deref(),
            Some("game_menu.png"),
            "a wide landscape title screen ranks above a portrait one"
        );
    }

    #[test]
    fn tyrano_and_rpg_maker_title_folders_are_used() {
        let tyrano = Fixture::new("tyrano");
        tyrano.write("game/data/bgimage/title_bg.jpg", &jpeg(1280, 720, 0));
        tyrano.write("game/data/image/title_logo.png", &png(400, 200));
        tyrano.write("game/data/bgimage/room.jpg", &jpeg(1920, 1080, 0));
        assert_eq!(
            found_cover(&tyrano.game(), ENGINE_TYRANO_SCRIPT).as_deref(),
            Some("title_bg.jpg")
        );

        let rpg_maker = Fixture::new("rpg-maker-mv");
        rpg_maker.write("game/www/img/titles1/Castle.png", &png(816, 624));
        rpg_maker.write(
            "game/www/img/titles1/Book.rpgmvp",
            &encrypted_rpg_maker_image(1920, 1080),
        );
        rpg_maker.write("game/www/img/titles1/Night.png_", &png(1920, 1080));
        assert_eq!(
            found_cover(&rpg_maker.game(), ENGINE_RPG_MAKER).as_deref(),
            Some("Castle.png")
        );

        let undetected = Fixture::new("rpg-maker-mz");
        undetected.write("game/img/titles1/Fountain.png", &png(816, 624));
        assert_eq!(
            found_cover(&undetected.game(), "unknown").as_deref(),
            Some("Fountain.png"),
            "every engine's title folders are checked when the engine is not one of them"
        );
    }

    #[test]
    fn generic_scan_prefers_wide_landscape_then_larger_area() {
        let fixture = Fixture::new("generic");
        fixture.write("game/cover_art.png", &png(900, 1400));
        fixture.write("game/extras/banner.webp", &webp_lossy(1280, 720));
        fixture.write("game/a/b/title.png", &png(4000, 2000));
        fixture.write("game/readme.png", &png(4000, 2000));
        assert_eq!(
            found_cover(&fixture.game(), "kirikiri").as_deref(),
            Some("banner.webp"),
            "a wide landscape image beats a larger portrait; deeper folders and other names are ignored"
        );

        fixture.write("game/Key_Visual.BMP", &bmp(1920, 1080));
        assert_eq!(
            found_cover(&fixture.game(), "kirikiri").as_deref(),
            Some("Key_Visual.BMP")
        );
    }

    #[test]
    fn scan_skips_fake_and_oversized_images() {
        let fixture = Fixture::new("rejects");
        let fake = fixture.write("game/title.png", b"not really a png");
        let oversized = fixture.write("game/cover.png", &png(1920, 1080));
        File::options()
            .write(true)
            .open(&oversized)
            .expect("open oversized fixture")
            .set_len(MAX_COVER_FILE_BYTES + 1)
            .expect("grow oversized fixture");
        fixture.write("game/banner.gif", &gif(320, 200));

        assert_eq!(inspect_image_file(&fake), Err(CoverError::NotAnImage));
        assert_eq!(
            inspect_image_file(&oversized),
            Err(CoverError::FileTooLarge)
        );
        assert_eq!(
            found_cover(&fixture.game(), "unknown").as_deref(),
            Some("banner.gif")
        );
    }

    #[cfg(windows)]
    fn link_folder(link: &Path, target: &Path) {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("run mklink");
        assert!(status.success(), "the test junction must be created");
    }

    #[cfg(unix)]
    fn link_folder(link: &Path, target: &Path) {
        std::os::unix::fs::symlink(target, link).expect("create the test symlink");
    }

    #[test]
    fn scan_never_follows_links_out_of_the_game_folder() {
        let fixture = Fixture::new("links");
        let outside = fixture.root.join("outside");
        fixture.write("outside/gui/main_menu.png", &png(1920, 1080));
        fixture.write("outside/title.png", &png(1920, 1080));
        link_folder(&fixture.game().join("game"), &outside);
        link_folder(&fixture.game().join("extras"), &outside);
        assert!(
            fixture.game().join("game/gui/main_menu.png").is_file()
                && fixture.game().join("extras/title.png").is_file(),
            "the links lead to real images outside the game folder"
        );

        assert_eq!(found_cover(&fixture.game(), ENGINE_RENPY), None);

        let root = fixture
            .game()
            .canonicalize()
            .expect("canonical game folder");
        assert!(!resolves_inside(&root, &root.join("..").join("outside")));
        assert!(!resolves_inside(&root, &root.join("game").join("gui")));
    }

    #[test]
    fn unreadable_game_folder_is_an_error_and_nothing_is_stored() {
        let fixture = Fixture::new("missing-folder");
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        fs::remove_dir_all(fixture.game()).expect("remove game folder");
        let store = CoverStore::new(fixture.covers());

        assert_eq!(
            store.ensure(&cache, &profile_id),
            Err(CoverError::GameFolderUnreadable)
        );
        assert!(store.list(&cache).unwrap().is_empty());
    }

    #[test]
    fn none_found_is_stored_once_and_reset_scans_again() {
        let fixture = Fixture::new("none-found");
        fixture.write("game/readme.txt", b"no images here");
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());

        let first = store.ensure(&cache, &profile_id).unwrap();
        assert_eq!(
            (first.source, first.file_path.as_deref()),
            (CoverSource::NoneFound, None)
        );

        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        assert_eq!(
            store.ensure(&cache, &profile_id).unwrap(),
            first,
            "a stored 'none found' is not rescanned"
        );
        assert!(fixture.cover_files().is_empty());

        let reset = store.reset(&cache, &profile_id).unwrap();
        assert_eq!(reset.source, CoverSource::Auto);
        let file_name = cover_file_name(&reset);
        assert!(file_name.starts_with(&format!("{profile_id}-")) && file_name.ends_with(".png"));
        assert_eq!(fixture.cover_files(), std::slice::from_ref(&file_name));
        assert_eq!(
            Path::new(reset.file_path.as_deref().unwrap()),
            fixture.covers().join(file_name)
        );
    }

    #[test]
    fn user_choice_replaces_the_old_file_and_reset_restores_the_automatic_cover() {
        let fixture = Fixture::new("replace");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let picked = fixture.write("picked/key art.jpg", &jpeg(1920, 1080, 0));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());

        let automatic = store.ensure(&cache, &profile_id).unwrap();
        assert_eq!(automatic.source, CoverSource::Auto);

        let user = store.set_user_cover(&cache, &profile_id, &picked).unwrap();
        assert_eq!(user.source, CoverSource::User);
        assert!(cover_file_name(&user).ends_with(".jpg"));
        assert_eq!(fixture.cover_files(), [cover_file_name(&user)]);
        let stored = cache
            .lock()
            .unwrap()
            .get_game_cover(&profile_id)
            .unwrap()
            .expect("stored user cover");
        assert_eq!(
            (stored.source, stored.file_name),
            (CoverSource::User, Some(cover_file_name(&user)))
        );

        let again = store.set_user_cover(&cache, &profile_id, &picked).unwrap();
        assert_ne!(
            cover_file_name(&again),
            cover_file_name(&user),
            "every change gets a new file name so the webview cannot show a cached image"
        );
        assert_eq!(fixture.cover_files(), [cover_file_name(&again)]);

        let not_an_image = fixture.write("picked/notes.png", b"notes");
        assert_eq!(
            store.set_user_cover(&cache, &profile_id, &not_an_image),
            Err(CoverError::NotAnImage)
        );
        assert_eq!(
            store.list(&cache).unwrap(),
            std::slice::from_ref(&again),
            "a rejected file keeps the current cover"
        );

        let reset = store.reset(&cache, &profile_id).unwrap();
        assert_eq!(reset.source, CoverSource::Auto);
        assert_eq!(fixture.cover_files(), [cover_file_name(&reset)]);
    }

    #[test]
    fn deleting_a_game_removes_its_cover_with_or_without_foreign_keys() {
        for foreign_keys in [true, false] {
            let fixture = Fixture::new("delete");
            fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
            let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
            let store = CoverStore::new(fixture.covers());
            store.ensure(&cache, &profile_id).unwrap();
            assert_eq!(fixture.cover_files().len(), 1);

            let cache = cache.lock().unwrap();
            assert_eq!(
                cache.query_profile_test_i64("PRAGMA foreign_keys").unwrap(),
                1
            );
            if !foreign_keys {
                cache
                    .execute_profile_test_sql("PRAGMA foreign_keys=OFF")
                    .unwrap();
                assert_eq!(
                    cache.query_profile_test_i64("PRAGMA foreign_keys").unwrap(),
                    0
                );
            }
            let revision = cache
                .get_game_profile(&profile_id)
                .unwrap()
                .expect("profile")
                .revision;

            let stale = store.delete_game_profile(
                &cache,
                DeleteGameProfileRequest {
                    profile_id: profile_id.clone(),
                    expected_revision: revision + 1,
                },
            );
            assert!(matches!(stale, Err(ProfileError::StaleRevision)));
            assert!(cache.get_game_cover(&profile_id).unwrap().is_some());
            assert_eq!(
                fixture.cover_files().len(),
                1,
                "a refused delete keeps the cover"
            );

            store
                .delete_game_profile(
                    &cache,
                    DeleteGameProfileRequest {
                        profile_id: profile_id.clone(),
                        expected_revision: revision,
                    },
                )
                .unwrap();
            assert!(cache.get_game_cover(&profile_id).unwrap().is_none());
            assert!(fixture.cover_files().is_empty());
        }
    }

    #[test]
    fn a_cover_saved_after_its_game_was_deleted_is_discarded() {
        let fixture = Fixture::new("deleted-game");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());
        {
            let cache = cache.lock().unwrap();
            cache
                .execute_profile_test_sql("PRAGMA foreign_keys=OFF")
                .unwrap();
            let revision = cache
                .get_game_profile(&profile_id)
                .unwrap()
                .unwrap()
                .revision;
            store
                .delete_game_profile(
                    &cache,
                    DeleteGameProfileRequest {
                        profile_id: profile_id.clone(),
                        expected_revision: revision,
                    },
                )
                .unwrap();
        }
        let picked = fixture.write("picked/cover.png", &png(1280, 720));

        assert_eq!(
            store.store_image(&cache, &profile_id, &picked, CoverSource::User),
            Err(CoverError::Profile(ProfileError::NotFound))
        );
        assert!(fixture.cover_files().is_empty());
        assert!(store.list(&cache).unwrap().is_empty());
    }

    #[test]
    fn concurrent_ensure_calls_store_one_file() {
        const CALLERS: usize = 4;
        let fixture = Fixture::new("concurrent");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let cache = Arc::new(cache);
        let store = Arc::new(CoverStore::new(fixture.covers()));
        let barrier = Arc::new(Barrier::new(CALLERS));

        let callers: Vec<_> = (0..CALLERS)
            .map(|_| {
                let (cache, store, barrier, profile_id) = (
                    Arc::clone(&cache),
                    Arc::clone(&store),
                    Arc::clone(&barrier),
                    profile_id.clone(),
                );
                std::thread::spawn(move || {
                    barrier.wait();
                    store.ensure(&cache, &profile_id)
                })
            })
            .collect();
        let covers: Vec<GameCover> = callers
            .into_iter()
            .map(|caller| caller.join().expect("caller thread").expect("ensure"))
            .collect();

        assert!(covers.iter().all(|cover| cover == &covers[0]));
        assert_eq!(fixture.cover_files(), [cover_file_name(&covers[0])]);
    }

    #[test]
    fn a_missing_cover_file_is_chosen_again() {
        let fixture = Fixture::new("missing-file");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());

        let first = store.ensure(&cache, &profile_id).unwrap();
        fs::remove_file(first.file_path.as_deref().unwrap()).unwrap();
        let listed = store.list(&cache).unwrap();
        assert_eq!(
            (listed[0].source, listed[0].file_path.as_deref()),
            (CoverSource::Auto, None)
        );

        let repaired = store.ensure(&cache, &profile_id).unwrap();
        assert!(Path::new(repaired.file_path.as_deref().unwrap()).is_file());
        assert_eq!(fixture.cover_files(), [cover_file_name(&repaired)]);
    }

    #[test]
    fn a_user_cover_whose_file_went_missing_is_replaced_by_the_automatic_cover() {
        let fixture = Fixture::new("missing-user-file");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let picked = fixture.write("picked/cover.jpg", &jpeg(1920, 1080, 0));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());

        let user = store.set_user_cover(&cache, &profile_id, &picked).unwrap();
        fs::remove_file(user.file_path.as_deref().unwrap()).unwrap();
        let listed = store.list(&cache).unwrap();
        assert_eq!(
            (listed[0].source, listed[0].file_path.as_deref()),
            (CoverSource::User, None)
        );

        let repaired = store.ensure(&cache, &profile_id).unwrap();
        assert_eq!(
            repaired.source,
            CoverSource::Auto,
            "the game folder is scanned again; the path of the picked image is not kept"
        );
        assert!(cover_file_name(&repaired).ends_with(".png"));
        assert_eq!(fixture.cover_files(), [cover_file_name(&repaired)]);
    }

    #[test]
    fn one_large_folder_does_not_use_up_the_scan_for_its_siblings() {
        let fixture = Fixture::new("large-folder");
        let audio = fixture.game().join("aaa_audio");
        fs::create_dir_all(&audio).expect("create audio folder");
        for index in 0..COVER_SCAN_MAX_ENTRIES + 100 {
            File::create(audio.join(format!("voice_{index:05}.ogg"))).expect("create audio file");
        }
        fixture.write("game/zzz_extras/title.png", &png(1280, 720));

        assert_eq!(
            found_cover(&fixture.game(), "kirikiri").as_deref(),
            Some("title.png")
        );
    }

    #[test]
    fn budget_left_by_small_folders_finishes_a_folder_over_its_share() {
        const SIBLINGS: usize = 10;
        let fixture = Fixture::new("leftover-budget");
        let art = fixture.game().join("a_art");
        fs::create_dir_all(&art).expect("create art folder");
        let over_share = COVER_SCAN_MAX_ENTRIES / SIBLINGS + 200;
        for index in 0..over_share {
            File::create(art.join(format!("scene_{index:04}.ogg"))).expect("create art file");
        }
        fixture.write("game/a_art/title.png", &png(1280, 720));
        for sibling in 1..SIBLINGS {
            fixture.write(&format!("game/folder_{sibling}/readme.txt"), b"small");
        }

        assert_eq!(
            found_cover(&fixture.game(), "kirikiri").as_deref(),
            Some("title.png"),
            "a game well under the entry cap is still listed in full"
        );
    }

    #[test]
    fn a_cover_change_waits_only_for_its_own_game() {
        let fixture = Fixture::new("per-game-lock");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        fixture.write("other/game/gui/main_menu.png", &png(1280, 720));
        let (cache, busy_game) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let other_game = add_game(
            &cache.lock().unwrap(),
            &fixture.root.join("other"),
            ENGINE_RENPY,
        );
        let cache = Arc::new(cache);
        let store = Arc::new(CoverStore::new(fixture.covers()));
        let ensure_in_background = |profile_id: &str| {
            let (cache, store, profile_id) = (
                Arc::clone(&cache),
                Arc::clone(&store),
                profile_id.to_string(),
            );
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(store.ensure(&cache, &profile_id));
            });
            receiver
        };

        // Holding the busy game's lock stands in for a slow scan of its folder.
        let busy_lock = store.profile_lock(&busy_game);
        let slow_scan = busy_lock.lock().unwrap();
        let other = ensure_in_background(&other_game)
            .recv_timeout(Duration::from_secs(10))
            .expect("another game's cover is not held up");
        assert_eq!(other.map(|cover| cover.source), Ok(CoverSource::Auto));

        let waiting = ensure_in_background(&busy_game);
        assert_eq!(
            waiting.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout),
            "a second change for the busy game waits for the first"
        );
        drop(slow_scan);
        let busy = waiting
            .recv_timeout(Duration::from_secs(10))
            .expect("the change runs once the game is free");
        assert_eq!(busy.map(|cover| cover.source), Ok(CoverSource::Auto));
    }

    #[test]
    fn listing_removes_copied_files_that_no_stored_cover_names() {
        assert_eq!(
            copied_cover_file_name("gp_1-a", 0xab, ImageFormat::Jpeg),
            "gp_1-a-000000ab.jpg"
        );
        assert_eq!(cover_file_profile_id("gp_1-a-000000ab.jpg"), Some("gp_1-a"));

        let fixture = Fixture::new("unreferenced");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());
        let cover = store.ensure(&cache, &profile_id).unwrap();

        let left_by_this_game = format!("{profile_id}-0badf00d.png");
        let left_by_a_removed_game = "gp_removed-0123abcd.jpg";
        let other_files = [
            "notes.txt",
            "gp_x-123.png",
            "gp_x-0123ABCD.png",
            "gp_x-0123abcd.tmp",
            ".x-0123abcd.png",
            "gp x-0123abcd.png",
        ];
        for name in [left_by_this_game.as_str(), left_by_a_removed_game]
            .into_iter()
            .chain(other_files)
        {
            fixture.write(&format!("covers/{name}"), b"left over");
        }

        {
            let lock = store.profile_lock(&profile_id);
            let _changing = lock.lock().unwrap();
            assert_eq!(store.list(&cache).unwrap(), std::slice::from_ref(&cover));
            assert!(
                fixture.covers().join(&left_by_this_game).is_file(),
                "a game whose cover is changing keeps its files"
            );
            assert!(!fixture.covers().join(left_by_a_removed_game).exists());
        }

        assert_eq!(store.list(&cache).unwrap(), std::slice::from_ref(&cover));
        // A cover stored after the list was read is found by the second read.
        store.remove_unreferenced_files(&cache, &[]);
        let mut kept: Vec<String> = other_files
            .iter()
            .map(|name| name.to_string())
            .chain([cover_file_name(&cover)])
            .collect();
        kept.sort();
        assert_eq!(fixture.cover_files(), kept);
    }

    #[test]
    fn covers_are_stored_in_a_table_that_still_has_the_dropped_original_path_column() {
        let fixture = Fixture::new("old-table");
        fixture.write("game/game/gui/main_menu.png", &png(1280, 720));
        let (cache, profile_id) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        cache
            .lock()
            .unwrap()
            .execute_profile_test_sql(
                "DROP TABLE game_profile_covers;
                 CREATE TABLE game_profile_covers (
                    profile_id TEXT PRIMARY KEY REFERENCES game_profiles(profile_id) ON DELETE CASCADE,
                    file_name TEXT,
                    source TEXT NOT NULL CHECK(source IN ('auto','user','none_found')),
                    original_path TEXT,
                    updated_at TEXT NOT NULL
                 );",
            )
            .unwrap();
        let store = CoverStore::new(fixture.covers());

        let cover = store.ensure(&cache, &profile_id).unwrap();
        assert_eq!(cover.source, CoverSource::Auto);
        assert_eq!(store.list(&cache).unwrap(), [cover]);
    }

    #[test]
    fn profile_ids_and_stored_file_names_must_be_plain() {
        let too_long = "g".repeat(MAX_PROFILE_ID_CHARS + 1);
        for profile_id in ["", ".", "../gp", "gp/x", "gp\\x", "gp x", "gp:1", &too_long] {
            assert_eq!(
                validate_profile_id(profile_id),
                Err(CoverError::InvalidProfileId),
                "{profile_id:?}"
            );
        }
        assert_eq!(validate_profile_id("gp_0123abcd-EF"), Ok("gp_0123abcd-EF"));
        for file_name in [
            "",
            "..",
            ".hidden.png",
            "../x.png",
            "a/b.png",
            "a\\b.png",
            "c:x.png",
        ] {
            assert!(!is_plain_cover_file_name(file_name), "{file_name:?}");
        }
        assert!(is_plain_cover_file_name("gp_1-0a0b0c0d.png"));

        let fixture = Fixture::new("invalid-id");
        let (cache, _) = cache_with_game(&fixture.game(), ENGINE_RENPY);
        let store = CoverStore::new(fixture.covers());
        assert_eq!(
            store.ensure(&cache, "../evil"),
            Err(CoverError::InvalidProfileId)
        );
        assert_eq!(
            store.ensure(&cache, "gp_missing"),
            Err(CoverError::Profile(ProfileError::NotFound))
        );
    }

    #[test]
    fn game_cover_json_matches_the_frontend_contract() {
        let cover = GameCover {
            profile_id: "gp_1".to_string(),
            file_path: None,
            source: CoverSource::NoneFound,
            updated_at: "2026-11-15 10:00:00".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&cover).unwrap(),
            serde_json::json!({
                "profile_id": "gp_1",
                "file_path": null,
                "source": "none_found",
                "updated_at": "2026-11-15 10:00:00"
            })
        );
    }
}
