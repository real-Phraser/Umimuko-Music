use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::form_urlencoded;

const USER_AGENT: &str = "UmimukoMusic/0.26.1 ( https://github.com/real-Phraser )";
const MIN_IMAGE_BYTES: usize = 1024;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DownloadedCover {
    pub bytes: Vec<u8>,
    pub source: &'static str,
}

#[derive(Debug, Deserialize)]
struct ItunesSearchResponse {
    #[serde(default)]
    results: Vec<ItunesResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesResult {
    artwork_url100: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DeezerSearchResponse {
    #[serde(default)]
    data: Vec<DeezerAlbum>,
}

#[derive(Debug, Deserialize)]
struct DeezerAlbum {
    cover_xl: Option<String>,
    cover_big: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MusicBrainzReleaseResponse {
    #[serde(default)]
    releases: Vec<MusicBrainzEntity>,
    #[serde(default)]
    recordings: Vec<MusicBrainzEntity>,
}

#[derive(Debug, Deserialize)]
struct MusicBrainzEntity {
    id: Option<String>,
}

/// Resilient multi-provider Cover Art Downloader matching `CoverArtDownloader.kt`:
/// 1. iTunes Search API (1000x1000)
/// 2. Deezer Search API (cover_xl / cover_big)
/// 3. MusicBrainz & Cover Art Archive (CAA)
pub struct CoverArtDownloader {
    client: reqwest::Client,
}

impl Default for CoverArtDownloader {
    fn default() -> Self {
        Self::new()
    }
}

impl CoverArtDownloader {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .timeout(Duration::from_secs(12))
                    .build()
                    .unwrap_or_default()
            });
        Self { client }
    }

    pub async fn search_and_download_cover(
        &self,
        artist: &str,
        album: &str,
        title: &str,
    ) -> Option<DownloadedCover> {
        if let Some(bytes) = self.fetch_from_itunes(artist, album, title).await {
            return Some(DownloadedCover {
                bytes,
                source: "iTunes",
            });
        }
        if let Some(bytes) = self.fetch_from_deezer(artist, album, title).await {
            return Some(DownloadedCover {
                bytes,
                source: "Deezer",
            });
        }
        if let Some(bytes) = self.fetch_from_musicbrainz(artist, album, title).await {
            return Some(DownloadedCover {
                bytes,
                source: "MusicBrainz",
            });
        }
        None
    }

    pub async fn fetch_from_itunes(
        &self,
        artist: &str,
        album: &str,
        title: &str,
    ) -> Option<Vec<u8>> {
        let query = build_search_query(artist, album, title)?;
        let encoded: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!("https://itunes.apple.com/search?term={encoded}&entity=album&limit=3");

        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = resp.text().await.ok()?;
        let art_url = extract_itunes_art_url(&body)?;
        self.download_image_bytes(&art_url).await
    }

    pub async fn fetch_from_deezer(
        &self,
        artist: &str,
        album: &str,
        title: &str,
    ) -> Option<Vec<u8>> {
        let query = build_search_query(artist, album, title)?;
        let encoded: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!("https://api.deezer.com/search/album?q={encoded}&limit=3");

        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = resp.text().await.ok()?;
        let art_url = extract_deezer_art_url(&body)?;
        self.download_image_bytes(&art_url).await
    }

    pub async fn fetch_from_musicbrainz(
        &self,
        artist: &str,
        album: &str,
        title: &str,
    ) -> Option<Vec<u8>> {
        let mbid = self.find_release_mbid(artist, album, title).await?;
        self.download_cover_by_mbid(&mbid).await
    }

    async fn find_release_mbid(&self, artist: &str, album: &str, title: &str) -> Option<String> {
        let clean_artist = artist.trim();
        let clean_album = album.trim();
        let clean_title = title.trim();

        let (is_release, query) = if !clean_album.is_empty() && !clean_artist.is_empty() {
            (
                true,
                format!("release:\"{clean_album}\" AND artist:\"{clean_artist}\""),
            )
        } else if !clean_album.is_empty() {
            (true, format!("release:\"{clean_album}\""))
        } else if !clean_title.is_empty() && !clean_artist.is_empty() {
            (
                false,
                format!("recording:\"{clean_title}\" AND artist:\"{clean_artist}\""),
            )
        } else if !clean_title.is_empty() {
            (false, format!("recording:\"{clean_title}\""))
        } else {
            return None;
        };

        let encoded: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let endpoint = if is_release {
            format!("https://musicbrainz.org/ws/2/release/?query={encoded}&fmt=json&limit=5")
        } else {
            format!("https://musicbrainz.org/ws/2/recording/?query={encoded}&fmt=json&limit=5")
        };

        let resp = self
            .client
            .get(&endpoint)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = resp.text().await.ok()?;
        extract_mbid_from_json(&body)
    }

    async fn download_cover_by_mbid(&self, mbid: &str) -> Option<Vec<u8>> {
        let urls = [
            format!("https://coverartarchive.org/release/{mbid}/front-500"),
            format!("https://coverartarchive.org/release/{mbid}/front"),
        ];
        for url in urls {
            if let Some(bytes) = self.download_image_bytes(&url).await {
                return Some(bytes);
            }
        }
        None
    }

    async fn download_image_bytes(&self, url: &str) -> Option<Vec<u8>> {
        let resp = self
            .client
            .get(url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        if resp.content_length().is_some_and(|len| len > MAX_IMAGE_BYTES as u64) {
            return None;
        }
        let bytes = resp.bytes().await.ok()?.to_vec();
        if bytes.len() > MIN_IMAGE_BYTES && bytes.len() <= MAX_IMAGE_BYTES {
            Some(bytes)
        } else {
            None
        }
    }
}

/// Saves downloaded artwork next to the audio file as `cover.jpg` (or `cover.png` for PNGs).
pub fn save_as_folder_cover(folder: &Path, image_bytes: &[u8]) -> std::io::Result<PathBuf> {
    let file_name = if image_bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "cover.png"
    } else {
        "cover.jpg"
    };
    let target = folder.join(file_name);
    std::fs::write(&target, image_bytes)?;
    Ok(target)
}

fn build_search_query(artist: &str, album: &str, title: &str) -> Option<String> {
    let a = artist.trim();
    let al = album.trim();
    let t = title.trim();
    let query = if !al.is_empty() && !al.eq_ignore_ascii_case("Unknown Album") {
        format!("{a} {al}")
    } else {
        format!("{a} {t}")
    };
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn extract_itunes_art_url(json: &str) -> Option<String> {
    let parsed: ItunesSearchResponse = serde_json::from_str(json).ok()?;
    parsed
        .results
        .into_iter()
        .find_map(|r| r.artwork_url100)
        .filter(|u| !u.trim().is_empty())
        .map(|u| u.replace("100x100bb", "1000x1000bb"))
}

pub fn extract_deezer_art_url(json: &str) -> Option<String> {
    let parsed: DeezerSearchResponse = serde_json::from_str(json).ok()?;
    parsed
        .data
        .into_iter()
        .find_map(|a| a.cover_xl.or(a.cover_big))
        .filter(|u| !u.trim().is_empty())
}

pub fn extract_mbid_from_json(json: &str) -> Option<String> {
    let parsed: MusicBrainzReleaseResponse = serde_json::from_str(json).ok()?;
    parsed
        .releases
        .into_iter()
        .chain(parsed.recordings)
        .find_map(|e| e.id)
        .filter(|id| is_uuid_like(id))
}

fn is_uuid_like(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts[0].len() == 8
        && parts[1].len() == 4
        && parts[2].len() == 4
        && parts[3].len() == 4
        && parts[4].len() == 12
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_itunes_art_url_upgrades_resolution() {
        let json = r#"{
            "resultCount": 1,
            "results": [
                {"artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/Music115/v4/100x100bb.jpg"}
            ]
        }"#;
        assert_eq!(
            extract_itunes_art_url(json).as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/Music115/v4/1000x1000bb.jpg")
        );
    }

    #[test]
    fn test_extract_deezer_art_url_prefers_xl() {
        let json = r#"{
            "data": [
                {"cover_big": "https://cdn.deezer.com/big.jpg", "cover_xl": "https://cdn.deezer.com/xl.jpg"}
            ]
        }"#;
        assert_eq!(
            extract_deezer_art_url(json).as_deref(),
            Some("https://cdn.deezer.com/xl.jpg")
        );
    }

    #[test]
    fn test_extract_mbid_from_json_parses_release_uuid() {
        let json = r#"{
            "releases": [
                {"id": "a1b2c3d4-e5f6-7890-abcd-ef1234567890", "title": "Test"}
            ]
        }"#;
        assert_eq!(
            extract_mbid_from_json(json).as_deref(),
            Some("a1b2c3d4-e5f6-7890-abcd-ef1234567890")
        );
    }

    #[test]
    fn test_extract_deezer_art_url_falls_back_to_cover_big() {
        let json = r#"{"data": [{"cover_big": "https://cdn.deezer.com/big.jpg", "cover_xl": null}]}"#;
        assert_eq!(
            extract_deezer_art_url(json).as_deref(),
            Some("https://cdn.deezer.com/big.jpg")
        );
    }

    #[test]
    fn test_extract_mbid_rejects_invalid_and_falls_back_to_recordings() {
        let invalid = r#"{"releases": [{"id": "../../etc/passwd"}]}"#;
        assert_eq!(extract_mbid_from_json(invalid), None);

        let recording = r#"{"releases": [], "recordings": [{"id": "01234567-89ab-cdef-0123-456789abcdef"}]}"#;
        assert_eq!(
            extract_mbid_from_json(recording).as_deref(),
            Some("01234567-89ab-cdef-0123-456789abcdef")
        );
    }

    #[test]
    fn test_build_search_query_and_save_as_folder_cover() {
        assert_eq!(
            build_search_query("M83", "Unknown Album", "Midnight City").as_deref(),
            Some("M83 Midnight City")
        );
        assert_eq!(
            build_search_query("M83", "Junk", "Do It").as_deref(),
            Some("M83 Junk")
        );
        assert_eq!(build_search_query(" ", " ", " "), None);

        let tmp = std::env::temp_dir().join(format!("umimuko_cover_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let png = save_as_folder_cover(&tmp, &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A]).unwrap();
        assert_eq!(png.file_name().and_then(|n| n.to_str()), Some("cover.png"));
        let jpg = save_as_folder_cover(&tmp, &[0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert_eq!(jpg.file_name().and_then(|n| n.to_str()), Some("cover.jpg"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
