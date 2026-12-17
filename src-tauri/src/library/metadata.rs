use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::{Accessor, ItemKey, TagExt};
use lofty::tag::{Tag, TagType};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MetadataError {
    #[error("Lofty tag error: {0}")]
    Lofty(#[from] lofty::error::LoftyError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("No writable tag found on file")]
    NoTag,
}

pub type MetadataResult<T> = Result<T, MetadataError>;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioMetadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: Option<i32>,
    pub track_num: Option<i32>,
    pub disc_num: Option<i32>,
    pub duration_ms: i64,
    pub embedded_lyrics: Option<String>,
    pub cover_art: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MetadataUpdate {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    /// `None` = unchanged, `Some(None)` or `Some(Some(<=0))` = clear, `Some(Some(v))` = set.
    pub year: Option<Option<i32>>,
    /// `None` = unchanged, `Some(None)` or `Some(Some(<=0))` = clear, `Some(Some(v))` = set.
    pub track_num: Option<Option<i32>>,
    /// `None` = unchanged, `Some(None)` or `Some(Some(<=0))` = clear, `Some(Some(v))` = set.
    pub disc_num: Option<Option<i32>>,
    pub embedded_lyrics: Option<String>,
    pub cover_art: Option<Vec<u8>>,
}

/// Reads audio tags and duration from an audio file using `lofty`.
pub fn read_metadata(path: &Path) -> MetadataResult<AudioMetadata> {
    let tagged_file = lofty::read_from_path(path)?;
    let duration_ms = tagged_file.properties().duration().as_millis() as i64;
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_string();

    let tag = tagged_file
        .primary_tag()
        .or_else(|| tagged_file.first_tag());

    let mut meta = AudioMetadata {
        title: fallback_title,
        artist: "Unknown Artist".to_string(),
        album: "Unknown Album".to_string(),
        album_artist: String::new(),
        genre: String::new(),
        year: None,
        track_num: None,
        disc_num: None,
        duration_ms,
        embedded_lyrics: None,
        cover_art: None,
    };

    if let Some(tag) = tag {
        if let Some(t) = tag.title().filter(|s| !s.trim().is_empty()) {
            meta.title = t.to_string();
        }
        if let Some(a) = tag.artist().filter(|s| !s.trim().is_empty()) {
            meta.artist = a.to_string();
        }
        if let Some(al) = tag.album().filter(|s| !s.trim().is_empty()) {
            meta.album = al.to_string();
        }
        if let Some(aa) = tag.get_string(&ItemKey::AlbumArtist) {
            if !aa.trim().is_empty() {
                meta.album_artist = aa.to_string();
            }
        }
        if let Some(g) = tag.genre() {
            meta.genre = g.to_string();
        }
        meta.year = tag.year().map(|y| y as i32);
        meta.track_num = tag.track().map(|n| n as i32);
        meta.disc_num = tag.disk().map(|d| d as i32);

        if let Some(lyr) = tag.get_string(&ItemKey::Lyrics) {
            if !lyr.trim().is_empty() {
                meta.embedded_lyrics = Some(lyr.to_string());
            }
        }

        let front_pic = tag
            .pictures()
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| tag.pictures().first());
        if let Some(pic) = front_pic {
            meta.cover_art = Some(pic.data().to_vec());
        }
    }

    Ok(meta)
}

/// Writes updated tags back to the audio file using `lofty`, creating a temporary
/// backup copy first and rolling back if writing fails.
pub fn write_metadata(path: &Path, update: &MetadataUpdate) -> MetadataResult<()> {
    if !path.is_file() {
        return Err(MetadataError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Audio file does not exist: {}", path.display()),
        )));
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let backup_path = std::env::temp_dir().join(format!(
        "umimuko-tag-backup-{}-{}.tmp",
        std::process::id(),
        nanos
    ));
    std::fs::copy(path, &backup_path)?;

    let res = write_metadata_inner(path, update);
    if res.is_err() {
        if let Ok(meta) = std::fs::metadata(&backup_path) {
            if meta.len() > 0 {
                let _ = std::fs::copy(&backup_path, path);
            }
        }
    }
    let _ = std::fs::remove_file(&backup_path);
    res
}

fn write_metadata_inner(path: &Path, update: &MetadataUpdate) -> MetadataResult<()> {
    let mut tagged_file = lofty::read_from_path(path)?;
    let tag_type = tagged_file.primary_tag_type();

    if tagged_file.primary_tag().is_none() {
        let fallback_type = match tag_type {
            TagType::Id3v2 | TagType::Mp4Ilst | TagType::VorbisComments | TagType::Ape => tag_type,
            _ => TagType::Id3v2,
        };
        tagged_file.insert_tag(Tag::new(fallback_type));
    }

    let tag = tagged_file.primary_tag_mut().ok_or(MetadataError::NoTag)?;

    if let Some(ref title) = update.title {
        tag.set_title(title.clone());
    }
    if let Some(ref artist) = update.artist {
        tag.set_artist(artist.clone());
    }
    if let Some(ref album) = update.album {
        tag.set_album(album.clone());
    }
    if let Some(ref album_artist) = update.album_artist {
        if album_artist.trim().is_empty() {
            tag.remove_key(&ItemKey::AlbumArtist);
        } else {
            tag.insert_text(ItemKey::AlbumArtist, album_artist.trim().to_string());
        }
    }
    if let Some(ref genre) = update.genre {
        if genre.trim().is_empty() {
            tag.remove_genre();
        } else {
            tag.set_genre(genre.trim().to_string());
        }
    }
    if let Some(year_opt) = update.year {
        match year_opt {
            Some(year) if year > 0 => tag.set_year(year as u32),
            _ => tag.remove_year(),
        }
    }
    if let Some(track_opt) = update.track_num {
        match track_opt {
            Some(track_num) if track_num > 0 => tag.set_track(track_num as u32),
            _ => tag.remove_track(),
        }
    }
    if let Some(disc_opt) = update.disc_num {
        match disc_opt {
            Some(disc_num) if disc_num > 0 => tag.set_disk(disc_num as u32),
            _ => tag.remove_disk(),
        }
    }
    if let Some(ref lyrics) = update.embedded_lyrics {
        if lyrics.trim().is_empty() {
            tag.remove_key(&ItemKey::Lyrics);
        } else {
            tag.insert_text(ItemKey::Lyrics, lyrics.trim().to_string());
        }
    }
    if let Some(ref cover_bytes) = update.cover_art {
        tag.remove_picture_type(PictureType::CoverFront);
        if !cover_bytes.is_empty() {
            let mime = detect_mime_type(cover_bytes);
            let pic = Picture::new_unchecked(
                PictureType::CoverFront,
                Some(mime),
                None,
                cover_bytes.clone(),
            );
            tag.push_picture(pic);
        }
    }

    tag.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

fn detect_mime_type(bytes: &[u8]) -> MimeType {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        MimeType::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        MimeType::Jpeg
    } else {
        MimeType::Png
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_write_metadata_rollback_on_invalid_audio_file() {
        let tmp = std::env::temp_dir().join(format!("umimuko_meta_rb_{}.mp3", std::process::id()));
        let original = b"not-a-valid-mp3-payload-keep-intact";
        std::fs::write(&tmp, original).unwrap();

        let update = MetadataUpdate {
            title: Some("New Title".to_string()),
            ..Default::default()
        };
        let err = write_metadata(&tmp, &update);
        assert!(err.is_err());
        assert_eq!(std::fs::read(&tmp).unwrap(), original);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_write_and_clear_tags_on_minimal_wav() {
        // Minimal valid PCM WAV (44-byte header + 4 bytes silence)
        let tmp = std::env::temp_dir().join(format!("umimuko_meta_wav_{}.wav", std::process::id()));
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // 1 ch
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 4]);
        std::fs::write(&tmp, &wav).unwrap();

        let update = MetadataUpdate {
            title: Some("Test Song".to_string()),
            artist: Some("Test Artist".to_string()),
            year: Some(Some(2024)),
            track_num: Some(Some(3)),
            disc_num: Some(Some(2)),
            embedded_lyrics: Some("[00:01.00] Hello".to_string()),
            ..Default::default()
        };
        write_metadata(&tmp, &update).unwrap();

        let read_back = read_metadata(&tmp).unwrap();
        assert_eq!(read_back.title, "Test Song");
        assert_eq!(read_back.artist, "Test Artist");
        assert_eq!(read_back.year, Some(2024));
        assert_eq!(read_back.track_num, Some(3));
        assert_eq!(read_back.disc_num, Some(2));
        assert_eq!(
            read_back.embedded_lyrics.as_deref(),
            Some("[00:01.00] Hello")
        );

        // Now clear year, track_num, disc_num, and embedded_lyrics
        let clear = MetadataUpdate {
            year: Some(None),
            track_num: Some(None),
            disc_num: Some(None),
            embedded_lyrics: Some(String::new()),
            ..Default::default()
        };
        write_metadata(&tmp, &clear).unwrap();

        let cleared = read_metadata(&tmp).unwrap();
        assert_eq!(cleared.year, None);
        assert_eq!(cleared.track_num, None);
        assert_eq!(cleared.disc_num, None);
        assert_eq!(cleared.embedded_lyrics, None);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_write_metadata_missing_file_returns_not_found() {
        let missing = std::env::temp_dir().join("umimuko_definitely_missing_12345.mp3");
        let res = write_metadata(&missing, &MetadataUpdate::default());
        assert!(res.is_err());
    }

    #[test]
    fn test_detect_mime_type_for_png_jpeg_and_fallback() {
        assert_eq!(detect_mime_type(&[0x89, 0x50, 0x4E, 0x47]), MimeType::Png);
        assert_eq!(detect_mime_type(&[0xFF, 0xD8, 0xFF, 0xE0]), MimeType::Jpeg);
        assert_eq!(detect_mime_type(&[0x00, 0x01]), MimeType::Png);
    }
}
