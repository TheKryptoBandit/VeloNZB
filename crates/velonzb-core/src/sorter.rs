use crate::nzb::sanitize_filename;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SorterKind {
    Tv,
    Movie,
    Date,
    Generic,
}

impl Default for SorterKind {
    fn default() -> Self {
        Self::Movie
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SorterConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub order: i32,
    pub kind: SorterKind,
    /// Categories this sorter applies to (empty = all categories)
    pub categories: Vec<String>,
    /// Output relative path template, e.g.
    /// TV: `{title}/Season {season:02}/{title} - S{season:02}E{episode:02} [{quality}].{ext}`
    /// Movie: `{title} ({year})/{title} ({year}) [{quality}].{ext}`
    /// Date: `{title}/{year}/{title} - {year}-{month:02}-{day:02}.{ext}`
    pub template: String,
    /// Minimum file size in MiB to consider for sorting (ignores tiny samples/extras)
    pub min_size_mb: u64,
    /// Optional space replacement character (e.g. "" to keep spaces, "." for dot style)
    pub replace_spaces: String,
    /// Also move/rename matching sidecar subtitles (`.srt`, `.ass`, `.sub`, `.idx`, `.vtt`)
    pub include_subtitles: bool,
    /// Keep release names lowercase/uppercase/unchanged
    pub lower_case: bool,
}

impl Default for SorterConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Media Sorter".to_string(),
            enabled: false,
            order: 0,
            kind: SorterKind::Movie,
            categories: vec!["movies".into()],
            template: "{title} ({year})/{title} ({year}) [{quality}].{ext}".to_string(),
            min_size_mb: 50,
            replace_spaces: String::new(),
            include_subtitles: true,
            lower_case: false,
        }
    }
}

pub fn default_sorters() -> Vec<SorterConfig> {
    vec![
        SorterConfig {
            id: "preset-plex-movies".into(),
            name: "Plex / Jellyfin Movies".into(),
            enabled: false,
            order: 0,
            kind: SorterKind::Movie,
            categories: vec!["movies".into()],
            template: "{title} ({year})/{title} ({year}) [{quality}].{ext}".into(),
            min_size_mb: 100,
            replace_spaces: String::new(),
            include_subtitles: true,
            lower_case: false,
        },
        SorterConfig {
            id: "preset-plex-tv".into(),
            name: "Plex / Jellyfin TV Shows".into(),
            enabled: false,
            order: 1,
            kind: SorterKind::Tv,
            categories: vec!["tv".into()],
            template: "{title}/Season {season:02}/{title} - S{season:02}E{episode:02} [{quality}].{ext}".into(),
            min_size_mb: 30,
            replace_spaces: String::new(),
            include_subtitles: true,
            lower_case: false,
        },
        SorterConfig {
            id: "preset-dated-shows".into(),
            name: "Daily / Dated Shows".into(),
            enabled: false,
            order: 2,
            kind: SorterKind::Date,
            categories: vec!["tv".into()],
            template: "{title}/{year}/{title} - {year}-{month:02}-{day:02}.{ext}".into(),
            min_size_mb: 25,
            replace_spaces: String::new(),
            include_subtitles: true,
            lower_case: false,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedMediaMeta {
    pub detected_kind: SorterKind,
    pub title: String,
    pub year: Option<u32>,
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub resolution: String,
    pub source: String,
    pub codec: String,
    pub hdr: String,
    pub quality: String,
    pub group: String,
    pub original: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SorterPreviewResult {
    pub matched_sorter: Option<String>,
    pub parsed: ParsedMediaMeta,
    pub rendered_relative_path: Option<String>,
}

/// Parses common scene/P2P release naming into structured media metadata.
pub fn parse_release_name(raw: &str) -> ParsedMediaMeta {
    static RE_TV: OnceLock<Regex> = OnceLock::new();
    static RE_TV_X: OnceLock<Regex> = OnceLock::new();
    static RE_DATE: OnceLock<Regex> = OnceLock::new();
    static RE_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_RES: OnceLock<Regex> = OnceLock::new();
    static RE_SRC: OnceLock<Regex> = OnceLock::new();
    static RE_CODEC: OnceLock<Regex> = OnceLock::new();
    static RE_HDR: OnceLock<Regex> = OnceLock::new();
    static RE_GROUP: OnceLock<Regex> = OnceLock::new();

    let re_tv = RE_TV.get_or_init(|| Regex::new(r"(?i)\bS(\d{1,2})[._\-\s]?E(\d{1,3})\b").unwrap());
    let re_tv_x = RE_TV_X.get_or_init(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})\b").unwrap());
    let re_date =
        RE_DATE.get_or_init(|| Regex::new(r"\b((?:19|20)\d{2})[._\-](\d{2})[._\-](\d{2})\b").unwrap());
    let re_year = RE_YEAR.get_or_init(|| Regex::new(r"\b((?:19|20)\d{2})\b").unwrap());
    let re_res = RE_RES.get_or_init(|| Regex::new(r"(?i)\b(2160p|1080p|1080i|720p|576p|480p|4K|UHD)\b").unwrap());
    let re_src = RE_SRC.get_or_init(|| {
        Regex::new(r"(?i)\b(REMUX|BluRay|Blu-Ray|BDRip|WEB-DL|WEBDL|WEBRip|HDTV|DVDRip|DVD)\b").unwrap()
    });
    let re_codec =
        RE_CODEC.get_or_init(|| Regex::new(r"(?i)\b(x265|H\.?265|HEVC|x264|H\.?264|AVC|AV1|VP9)\b").unwrap());
    let re_hdr = RE_HDR.get_or_init(|| Regex::new(r"(?i)\b(DV|DoVi|HDR10\+|HDR10|HDR|HLG)\b").unwrap());
    let re_group = RE_GROUP.get_or_init(|| Regex::new(r"-([A-Za-z0-9]{2,18})$").unwrap());

    let trimmed = raw.trim();
    // Strip common video extension if caller passed a filename
    let stem = strip_media_ext(trimmed);

    let resolution = re_res
        .captures(stem)
        .map(|c| {
            let s = c[1].to_uppercase();
            if s == "4K" || s == "UHD" {
                "2160p".to_string()
            } else {
                s.to_lowercase()
            }
        })
        .unwrap_or_default();
    let source = re_src
        .captures(stem)
        .map(|c| normalize_source(&c[1]))
        .unwrap_or_default();
    let codec = re_codec
        .captures(stem)
        .map(|c| c[1].replace('.', "").to_uppercase())
        .unwrap_or_default();
    let hdr = re_hdr
        .captures(stem)
        .map(|c| c[1].to_uppercase())
        .unwrap_or_default();
    let group = re_group
        .captures(stem)
        .and_then(|c| {
            let lower = stem.to_ascii_lowercase();
            const NON_GROUP_SUFFIXES: &[&str] = &[
                "web-dl", "web-rip", "blu-ray", "hd-dvd", "dts-hd", "hd-ma", "dd-ex", "h-264",
                "h-265", "x-264", "x-265", "10-bit", "8-bit", "ac-3",
            ];
            if NON_GROUP_SUFFIXES.iter().any(|tag| lower.ends_with(tag)) {
                return None;
            }
            let cand = &c[1];
            if cand.chars().all(|ch| ch.is_ascii_digit()) {
                return None;
            }
            Some(cand.to_string())
        })
        .unwrap_or_default();

    let quality_parts: Vec<&str> = [resolution.as_str(), source.as_str(), hdr.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let quality = quality_parts.join(" ");

    let (detected_kind, title_cut, season, episode, year, month, day) =
        if let Some(m) = re_tv.captures(stem) {
            let full = m.get(0).unwrap();
            let s = m[1].parse().ok();
            let e = m[2].parse().ok();
            let y = re_year
                .captures(&stem[..full.start()])
                .and_then(|c| c[1].parse().ok());
            (SorterKind::Tv, full.start(), s, e, y, None, None)
        } else if let Some(m) = re_tv_x.captures(stem) {
            let full = m.get(0).unwrap();
            let s = m[1].parse().ok();
            let e = m[2].parse().ok();
            (SorterKind::Tv, full.start(), s, e, None, None, None)
        } else if let Some(m) = re_date.captures(stem) {
            let full = m.get(0).unwrap();
            let y = m[1].parse().ok();
            let mo = m[2].parse().ok();
            let d = m[3].parse().ok();
            (SorterKind::Date, full.start(), None, None, y, mo, d)
        } else if let Some(m) = re_year.captures_iter(stem).last() {
            let full = m.get(0).unwrap();
            let y = m[1].parse().ok();
            let cut = if full.start() > 1 { full.start() } else { stem.len() };
            (SorterKind::Movie, cut, None, None, y, None, None)
        } else {
            let cut = re_res
                .find(stem)
                .or_else(|| re_src.find(stem))
                .map(|m| m.start())
                .unwrap_or(stem.len());
            (SorterKind::Generic, cut, None, None, None, None, None)
        };

    let raw_title = &stem[..title_cut.min(stem.len())];
    let title = clean_title(raw_title);

    ParsedMediaMeta {
        detected_kind,
        title: if title.is_empty() {
            clean_title(stem)
        } else {
            title
        },
        year,
        month,
        day,
        season,
        episode,
        resolution,
        source,
        codec,
        hdr,
        quality,
        group,
        original: trimmed.to_string(),
    }
}

/// Renders a sorter template into a safe relative `PathBuf` (never escaping destination root).
pub fn render_template(sorter: &SorterConfig, meta: &ParsedMediaMeta, ext: &str, category: &str) -> PathBuf {
    let clean_ext = ext.trim().trim_start_matches('.');
    let mut rendered = sorter.template.clone();

    let replacements: &[(&str, String)] = &[
        ("{title}", meta.title.clone()),
        ("{year}", meta.year.map(|y| y.to_string()).unwrap_or_default()),
        ("{month:02}", meta.month.map(|m| format!("{m:02}")).unwrap_or_default()),
        ("{month}", meta.month.map(|m| m.to_string()).unwrap_or_default()),
        ("{day:02}", meta.day.map(|d| format!("{d:02}")).unwrap_or_default()),
        ("{day}", meta.day.map(|d| d.to_string()).unwrap_or_default()),
        ("{season:02}", meta.season.map(|s| format!("{s:02}")).unwrap_or_default()),
        ("{season}", meta.season.map(|s| s.to_string()).unwrap_or_default()),
        ("{episode:02}", meta.episode.map(|e| format!("{e:02}")).unwrap_or_default()),
        ("{episode}", meta.episode.map(|e| e.to_string()).unwrap_or_default()),
        ("{resolution}", meta.resolution.clone()),
        ("{source}", meta.source.clone()),
        ("{codec}", meta.codec.clone()),
        ("{hdr}", meta.hdr.clone()),
        ("{quality}", meta.quality.clone()),
        ("{group}", meta.group.clone()),
        ("{category}", category.to_string()),
        ("{original}", meta.original.clone()),
        ("{ext}", clean_ext.to_string()),
    ];

    for (token, val) in replacements {
        rendered = rendered.replace(token, val);
    }

    // Clean empty brackets/parens left behind when optional fields (like year/quality) are empty
    for empty in ["()", "[]", "{}", "( )", "[ ]"] {
        rendered = rendered.replace(empty, "");
    }

    let mut out = PathBuf::new();
    let segments: Vec<&str> = rendered.split(['/', '\\']).collect();
    for (idx, seg) in segments.iter().enumerate() {
        let mut s = collapse_whitespace(seg)
            .trim()
            .trim_matches('-')
            .trim()
            .to_string();
        // Tidy dangling space before extension (e.g. `Movie .mkv` -> `Movie.mkv`)
        if idx + 1 == segments.len() && !clean_ext.is_empty() {
            let dot_ext = format!(".{clean_ext}");
            if let Some(stem_part) = s.strip_suffix(&dot_ext) {
                s = format!("{}{dot_ext}", stem_part.trim().trim_end_matches('-').trim());
            }
        }
        if !sorter.replace_spaces.is_empty() {
            s = s.replace(' ', &sorter.replace_spaces);
        }
        if sorter.lower_case {
            s = s.to_lowercase();
        }
        let safe = sanitize_filename(&s);
        if !safe.is_empty() && safe != "." && safe != ".." {
            out.push(safe);
        }
    }

    if out.as_os_str().is_empty() {
        let fallback = if clean_ext.is_empty() {
            sanitize_filename(&meta.title)
        } else {
            format!("{}.{clean_ext}", sanitize_filename(&meta.title))
        };
        out.push(if fallback.is_empty() {
            "media.bin".to_string()
        } else {
            fallback
        });
    }
    out
}

/// Finds the first matching enabled sorter for a release name & category.
pub fn match_sorter<'a>(
    sorters: &'a [SorterConfig],
    meta: &ParsedMediaMeta,
    category: &str,
) -> Option<&'a SorterConfig> {
    let mut ordered: Vec<&SorterConfig> = sorters.iter().filter(|s| s.enabled).collect();
    ordered.sort_by_key(|s| s.order);

    for s in ordered {
        if !s.categories.is_empty()
            && !s
                .categories
                .iter()
                .any(|c| c == "*" || c.eq_ignore_ascii_case(category))
        {
            continue;
        }
        let kind_ok = match s.kind {
            SorterKind::Generic => true,
            SorterKind::Tv => meta.detected_kind == SorterKind::Tv,
            SorterKind::Date => meta.detected_kind == SorterKind::Date,
            SorterKind::Movie => {
                meta.detected_kind == SorterKind::Movie
                    || (meta.detected_kind == SorterKind::Generic && meta.year.is_some())
            }
        };
        if kind_ok {
            return Some(s);
        }
    }
    None
}

pub fn preview_sorter(
    sorters: &[SorterConfig],
    release_name: &str,
    category: &str,
    ext: &str,
    explicit_sorter: Option<&SorterConfig>,
) -> SorterPreviewResult {
    let parsed = parse_release_name(release_name);
    let chosen = explicit_sorter.or_else(|| match_sorter(sorters, &parsed, category));
    let rendered = chosen.map(|s| {
        render_template(s, &parsed, ext, category)
            .to_string_lossy()
            .replace('\\', "/")
    });
    SorterPreviewResult {
        matched_sorter: chosen.map(|s| s.name.clone()),
        parsed,
        rendered_relative_path: rendered,
    }
}

/// Applies the first matching enabled sorter to media files inside `source_dir`,
/// moving renamed media (+ optional matching subtitle sidecars) under `dest_base_dir`.
/// Returns `(sorter_name, moved_pairs)` if sorted, or `None` if no sorter applied.
pub fn apply_sorters_to_directory(
    sorters: &[SorterConfig],
    source_dir: &Path,
    dest_base_dir: &Path,
    job_name: &str,
    category: &str,
) -> Option<(String, Vec<(String, String)>)> {
    const VIDEO_EXTS: &[&str] = &[
        "mkv", "mp4", "avi", "m4v", "ts", "m2ts", "mov", "wmv", "webm",
    ];
    const SUB_EXTS: &[&str] = &["srt", "ass", "ssa", "sub", "idx", "vtt"];

    let job_meta = parse_release_name(job_name);
    let mut media_files = Vec::new();
    collect_media(source_dir, VIDEO_EXTS, &mut media_files);
    if media_files.is_empty() {
        return None;
    }

    let mut moved = Vec::new();
    let mut used_sorter: Option<String> = None;

    for (size, src_path) in media_files {
        let fname = src_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let ext = src_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mkv");

        // Prefer parsing individual episode filenames when multi-file pack; fallback to job metadata
        let file_meta = parse_release_name(&fname);
        let meta = if file_meta.detected_kind == SorterKind::Tv
            || file_meta.detected_kind == SorterKind::Date
            || (file_meta.detected_kind == SorterKind::Movie && file_meta.title.len() >= 3)
        {
            file_meta
        } else {
            job_meta.clone()
        };

        let Some(sorter) = match_sorter(sorters, &meta, category) else {
            continue;
        };
        if size < sorter.min_size_mb.saturating_mul(1024 * 1024) {
            continue;
        }

        let rel = render_template(sorter, &meta, ext, category);
        let target = unique_file_path(&dest_base_dir.join(&rel));
        if let Some(parent) = target.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        if move_file(&src_path, &target).is_ok() {
            used_sorter = Some(sorter.name.clone());
            moved.push((fname, rel.to_string_lossy().replace('\\', "/")));

            if sorter.include_subtitles {
                for sub_ext in SUB_EXTS {
                    let sub_src = src_path.with_extension(sub_ext);
                    if sub_src.is_file() {
                        let sub_dst = target.with_extension(sub_ext);
                        if !sub_dst.exists() {
                            let _ = move_file(&sub_src, &sub_dst);
                        }
                    }
                }
            }
        }
    }

    if moved.is_empty() {
        None
    } else {
        Some((used_sorter.unwrap_or_else(|| "sorter".into()), moved))
    }
}

fn collect_media(dir: &Path, exts: &[&str], out: &mut Vec<(u64, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            // Do not break optical disc structures
            if matches!(name.as_str(), "bdmv" | "video_ts" | "certificate") {
                continue;
            }
            collect_media(&p, exts, out);
        } else if p.is_file() {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                if exts.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
                    let sz = p.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push((sz, p));
                }
            }
        }
    }
}

fn move_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    let _ = std::fs::remove_file(src);
    Ok(())
}

fn unique_file_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    for i in 1..1000 {
        let cand = if ext.is_empty() {
            path.with_file_name(format!("{stem} ({i})"))
        } else {
            path.with_file_name(format!("{stem} ({i}).{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    path.to_path_buf()
}

fn strip_media_ext(s: &str) -> &str {
    for ext in [".mkv", ".mp4", ".avi", ".m4v", ".ts", ".mov", ".webm", ".nzb"] {
        if s.len() > ext.len() && s[s.len() - ext.len()..].eq_ignore_ascii_case(ext) {
            return &s[..s.len() - ext.len()];
        }
    }
    s
}

fn normalize_source(raw: &str) -> String {
    match raw.to_lowercase().as_str() {
        "remux" => "REMUX".into(),
        "bluray" | "blu-ray" => "BluRay".into(),
        "bdrip" => "BDRip".into(),
        "web-dl" | "webdl" => "WEB-DL".into(),
        "webrip" => "WEBRip".into(),
        "hdtv" => "HDTV".into(),
        "dvdrip" => "DVDRip".into(),
        _ => raw.to_string(),
    }
}

fn clean_title(raw: &str) -> String {
    let spaced = raw.replace(['.', '_'], " ");
    let trimmed = spaced
        .trim()
        .trim_end_matches(|c: char| matches!(c, '(' | '[' | '-' | ' '));
    collapse_whitespace(trimmed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeOrderKey {
    /// Normalized show title (lowercase, alphanumeric + single spaces) used to group episodes of the same series.
    pub show_key: String,
    /// Human-readable show title preserving original casing for Queue group headers (e.g. `"Charmed"`).
    pub display_title: String,
    /// Chronological watch-order tuple within the show:
    /// - Regular episodes (`S01E01`, `1x02`, `Season 1 Episode 2`, anime ep): `(0, season, 0, episode)`
    /// - Full season packs (`S01`, `Season 1`): `(0, season, 1, 0)` (after individual eps of same season, before next season)
    /// - Specials (`S00E01`, `0x01`, `S00` pack): `(1, 0, 0/1, episode)` (after regular seasons so S01E01 plays first)
    /// - Dated shows (`2026.05.14`): `(2, year, month, day)`
    pub sort_tuple: (u8, u32, u32, u32),
}

impl EpisodeOrderKey {
    /// Returns a compact display badge such as `"S01E02"`, `"S01 Pack"`, `"S00E01"`, or `"2026-05-14"`.
    pub fn episode_tag(&self) -> String {
        match self.sort_tuple {
            (0, s, 0, e) => format!("S{s:02}E{e:02}"),
            (0, s, 1, _) => format!("S{s:02} Pack"),
            (1, 0, 0, e) => format!("S00E{e:02}"),
            (1, 0, 1, _) => "S00 Pack".to_string(),
            (2, y, mo, d) => format!("{y:04}-{mo:02}-{d:02}"),
            _ => String::new(),
        }
    }
}

/// Extracts a normalized show key and chronological season/episode sort tuple from a release name.
/// Returns `None` for movies, obfuscated hashes, or releases without detectable episode/season info.
pub fn parse_episode_order_key(raw: &str) -> Option<EpisodeOrderKey> {
    static RE_SXXEYY: OnceLock<Regex> = OnceLock::new();
    static RE_NXNN: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_EP: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_S: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_WORD: OnceLock<Regex> = OnceLock::new();
    static RE_DATE: OnceLock<Regex> = OnceLock::new();
    static RE_EP_TAG: OnceLock<Regex> = OnceLock::new();
    static RE_ANIME_DASH: OnceLock<Regex> = OnceLock::new();

    let re_sxxeyy = RE_SXXEYY.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])S(\d{1,3})[.\s_\-]?E(\d{1,4})(?:[.\s_\-]?E?\d{1,4})*(?:$|[.\s_\-\]\)\+])").unwrap()
    });
    let re_nxnn = RE_NXNN.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])(\d{1,2})x(\d{2,3})(?:$|[.\s_\-\]\)])").unwrap()
    });
    let re_season_ep = RE_SEASON_EP.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])Season[.\s_\-]+(\d{1,3})[.\s_\-]+(?:Episode|Ep\.?)[.\s_\-]*(\d{1,4})(?:$|[.\s_\-\]\)])").unwrap()
    });
    let re_season_s = RE_SEASON_S.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])S(\d{1,3})(?:[.\s_\-]+(?:COMPLETE|FULL|PACK|PROPER|REPACK|1080p|2160p|720p|480p|576p|4K|UHD|WEB|BluRay|Blu-Ray|HDTV|DVDRip|BDRip|REMUX|MULTi|NF|AMZN|DSNP|HMAX|ATVP|iT|GERMAN|FRENCH|DUTCH|ENGLISH|x264|x265|H\.?264|H\.?265|HEVC|DDP|AAC|AC3|DTS|FLAC|S\d{1,3})|$)").unwrap()
    });
    let re_season_word = RE_SEASON_WORD.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])Season[.\s_\-]+(\d{1,3})(?:$|[.\s_\-\]\)])").unwrap()
    });
    let re_date = RE_DATE.get_or_init(|| {
        Regex::new(r"(?:^|[.\s_\-\[\(])((?:19|20)\d{2})[._\-](0[1-9]|1[0-2])[._\-](0[1-9]|[12]\d|3[01])(?:$|[.\s_\-\]\)])").unwrap()
    });
    let re_ep_tag = RE_EP_TAG.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[.\s_\-\[\(])(?:EP[.\s_\-]?(\d{1,4})|E(\d{2,4}))(?:v\d)?(?:$|[.\s_\-\]\)])").unwrap()
    });
    let re_anime_dash = RE_ANIME_DASH.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:\[[^\]]+\]\s*)+(.+?)\s+-\s+(\d{1,4})(?:v\d)?(?:\s*[\(\[]|\s+(?:1080p|720p|2160p|480p|WEB|BluRay|HEVC|x264|x265|END)\b|$)").unwrap()
    });

    let mut stem = raw.trim();
    if stem.len() > 3 && stem[stem.len() - 3..].eq_ignore_ascii_case(".gz") {
        stem = &stem[..stem.len() - 3];
    }
    stem = strip_media_ext(stem);

    let season_ep_tuple = |season: u32, episode: u32| {
        if season == 0 {
            (1, 0, 0, episode)
        } else {
            (0, season, 0, episode)
        }
    };
    let season_pack_tuple = |season: u32| {
        if season == 0 {
            (1, 0, 1, 0)
        } else {
            (0, season, 1, 0)
        }
    };

    let make_key = |raw_prefix: &str, sort_tuple: (u8, u32, u32, u32)| -> Option<EpisodeOrderKey> {
        let show_key = normalize_show_key(raw_prefix);
        if show_key.is_empty() {
            return None;
        }
        let display_title = format_display_show_title(raw_prefix, &show_key);
        Some(EpisodeOrderKey {
            show_key,
            display_title,
            sort_tuple,
        })
    };

    if let Some(cap) = re_sxxeyy.captures(stem) {
        let full = cap.get(0)?;
        let s: u32 = cap[1].parse().ok()?;
        let e: u32 = cap[2].parse().ok()?;
        if let Some(k) = make_key(&stem[..full.start()], season_ep_tuple(s, e)) {
            return Some(k);
        }
    }

    if let Some(cap) = re_nxnn.captures(stem) {
        let full = cap.get(0)?;
        let s: u32 = cap[1].parse().ok()?;
        let e: u32 = cap[2].parse().ok()?;
        if s <= 50 {
            if let Some(k) = make_key(&stem[..full.start()], season_ep_tuple(s, e)) {
                return Some(k);
            }
        }
    }

    if let Some(cap) = re_season_ep.captures(stem) {
        let full = cap.get(0)?;
        let s: u32 = cap[1].parse().ok()?;
        let e: u32 = cap[2].parse().ok()?;
        if let Some(k) = make_key(&stem[..full.start()], season_ep_tuple(s, e)) {
            return Some(k);
        }
    }

    if let Some(cap) = re_season_s.captures(stem) {
        let full = cap.get(0)?;
        let s: u32 = cap[1].parse().ok()?;
        if let Some(k) = make_key(&stem[..full.start()], season_pack_tuple(s)) {
            return Some(k);
        }
    }

    if let Some(cap) = re_season_word.captures(stem) {
        let full = cap.get(0)?;
        let s: u32 = cap[1].parse().ok()?;
        if let Some(k) = make_key(&stem[..full.start()], season_pack_tuple(s)) {
            return Some(k);
        }
    }

    if let Some(cap) = re_date.captures(stem) {
        let full = cap.get(0)?;
        let y: u32 = cap[1].parse().ok()?;
        let mo: u32 = cap[2].parse().ok()?;
        let d: u32 = cap[3].parse().ok()?;
        if let Some(k) = make_key(&stem[..full.start()], (2, y, mo, d)) {
            return Some(k);
        }
    }

    if let Some(cap) = re_ep_tag.captures(stem) {
        let full = cap.get(0)?;
        let ep_str = cap.get(1).or_else(|| cap.get(2))?.as_str();
        let e: u32 = ep_str.parse().ok()?;
        if !(1900..=2099).contains(&e) {
            if let Some(k) = make_key(&stem[..full.start()], season_ep_tuple(1, e)) {
                return Some(k);
            }
        }
    }

    if let Some(cap) = re_anime_dash.captures(stem) {
        let e: u32 = cap[2].parse().ok()?;
        if !(1900..=2099).contains(&e) {
            if let Some(k) = make_key(&cap[1], season_ep_tuple(1, e)) {
                return Some(k);
            }
        }
    }

    None
}

/// Checks `name`, `original_name`, and `nzb_filename` in order to locate an episode key.
pub fn extract_job_episode_key(
    name: &str,
    original_name: &str,
    nzb_filename: &str,
) -> Option<EpisodeOrderKey> {
    parse_episode_order_key(name)
        .or_else(|| parse_episode_order_key(original_name))
        .or_else(|| parse_episode_order_key(nzb_filename))
}

/// Returns reordered indices `0..len` grouping episodic items by normalized show title at each
/// show's earliest queue slot, sorting episodes chronologically (`S01E01 -> S01E02 -> S02E01`,
/// with `S00` specials after regular seasons), while leaving movies and non-episodic items untouched.
pub fn sort_indices_by_season_order<F>(len: usize, key_fn: F, descending: bool) -> Vec<usize>
where
    F: Fn(usize) -> Option<EpisodeOrderKey>,
{
    let keys: Vec<Option<EpisodeOrderKey>> = (0..len).map(&key_fn).collect();
    let mut show_groups: std::collections::HashMap<String, Vec<(usize, (u8, u32, u32, u32))>> =
        std::collections::HashMap::new();
    for (idx, maybe_key) in keys.iter().enumerate() {
        if let Some(k) = maybe_key {
            show_groups
                .entry(k.show_key.clone())
                .or_default()
                .push((idx, k.sort_tuple));
        }
    }
    for group in show_groups.values_mut() {
        group.sort_by(|a, b| {
            let ord = a.1.cmp(&b.1);
            let ord = if descending { ord.reverse() } else { ord };
            ord.then_with(|| a.0.cmp(&b.0))
        });
    }

    let mut emitted_shows: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(len);
    for (idx, maybe_key) in keys.iter().enumerate() {
        match maybe_key {
            None => out.push(idx),
            Some(k) => {
                if emitted_shows.insert(k.show_key.clone()) {
                    if let Some(group) = show_groups.get(&k.show_key) {
                        for &(orig_idx, _) in group {
                            out.push(orig_idx);
                        }
                    }
                }
            }
        }
    }
    out
}

fn format_display_show_title(raw_title: &str, fallback_key: &str) -> String {
    static RE_LEADING_TAG: OnceLock<Regex> = OnceLock::new();
    let re_leading = RE_LEADING_TAG
        .get_or_init(|| Regex::new(r"^\s*(?:\[[^\]]+\]|\([^)]+\))\s*").unwrap());
    let mut s = raw_title.trim();
    while let Some(m) = re_leading.find(s) {
        let next = s[m.end()..].trim();
        if next.is_empty() {
            break;
        }
        s = next;
    }
    let cleaned = clean_title(s);
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.len() >= 2 {
        if let Some(last) = words.last() {
            let stripped = last.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'));
            if stripped.len() == 4
                && stripped.chars().all(|c| c.is_ascii_digit())
                && (stripped.starts_with("19") || stripped.starts_with("20"))
            {
                words.pop();
            }
        }
    }
    let out = words.join(" ");
    if out.is_empty() {
        fallback_key.to_string()
    } else {
        out
    }
}

fn normalize_show_key(raw_title: &str) -> String {
    static RE_LEADING_TAG: OnceLock<Regex> = OnceLock::new();
    let re_leading = RE_LEADING_TAG
        .get_or_init(|| Regex::new(r"^\s*(?:\[[^\]]+\]|\([^)]+\))\s*").unwrap());
    let mut s = raw_title.trim();
    while let Some(m) = re_leading.find(s) {
        let next = s[m.end()..].trim();
        if next.is_empty() {
            break;
        }
        s = next;
    }

    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let mut tokens: Vec<&str> = cleaned.split_whitespace().collect();
    if tokens.len() >= 2 {
        if let Some(last) = tokens.last() {
            if last.len() == 4
                && last.chars().all(|c| c.is_ascii_digit())
                && (last.starts_with("19") || last.starts_with("20"))
            {
                tokens.pop();
            }
        }
    }
    tokens.join(" ")
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_renders_plex_movie_tv_and_dated() {
        let mut sorters = default_sorters();
        for s in &mut sorters {
            s.enabled = true;
        }

        let m = preview_sorter(
            &sorters,
            "Dune.Part.Two.2024.2160p.UHD.BluRay.HDR10.x265-GROUP",
            "movies",
            "mkv",
            None,
        );
        assert_eq!(m.parsed.detected_kind, SorterKind::Movie);
        assert_eq!(m.parsed.title, "Dune Part Two");
        assert_eq!(m.parsed.year, Some(2024));
        assert_eq!(
            m.rendered_relative_path.as_deref(),
            Some("Dune Part Two (2024)/Dune Part Two (2024) [2160p BluRay HDR10].mkv")
        );

        let tv = preview_sorter(
            &sorters,
            "Severance.S02E04.1080p.WEB-DL.DDP5.1.H264-NTb.mkv",
            "tv",
            "mkv",
            None,
        );
        assert_eq!(tv.parsed.detected_kind, SorterKind::Tv);
        assert_eq!(tv.parsed.season, Some(2));
        assert_eq!(tv.parsed.episode, Some(4));
        assert_eq!(
            tv.rendered_relative_path.as_deref(),
            Some("Severance/Season 02/Severance - S02E04 [1080p WEB-DL].mkv")
        );

        let dated = preview_sorter(
            &sorters,
            "The.Daily.Show.2026.05.14.720p.HDTV.x264-SYNCOPY",
            "tv",
            "mp4",
            None,
        );
        assert_eq!(dated.parsed.detected_kind, SorterKind::Date);
        assert_eq!(dated.parsed.group, "SYNCOPY");
        assert_eq!(
            dated.rendered_relative_path.as_deref(),
            Some("The Daily Show/2026/The Daily Show - 2026-05-14.mp4")
        );

        let no_grp = parse_release_name("Severance.S02E03.2160p.WEB-DL.mkv");
        assert_eq!(no_grp.group, "");
        let no_grp_date = parse_release_name("Daily.Show.2026-05-14.mkv");
        assert_eq!(no_grp_date.group, "");
    }

    #[test]
    fn parses_episode_order_keys_and_groups_per_show_preserving_movies() {
        // Basic TV + multi-ep + specials + season pack + year normalization
        let k1 = parse_episode_order_key("Charmed.S01E01.1080p.WEB.H264-GROUP").unwrap();
        let k2 = parse_episode_order_key("Charmed.1998.S01E02E03.1080p.WEB").unwrap();
        let k_pack = parse_episode_order_key("Charmed.S01.COMPLETE.1080p.BluRay").unwrap();
        let k_s2 = parse_episode_order_key("Charmed.2x01.720p.HDTV").unwrap();
        let k_spec = parse_episode_order_key("Charmed.S00E01.Unaired.Pilot.1080p").unwrap();
        assert_eq!(k1.show_key, "charmed");
        assert_eq!(k2.show_key, "charmed");
        assert_eq!(k_pack.show_key, "charmed");
        assert_eq!(k_s2.show_key, "charmed");
        assert_eq!(k_spec.show_key, "charmed");
        assert!(k1.sort_tuple < k2.sort_tuple);
        assert!(k2.sort_tuple < k_pack.sort_tuple);
        assert!(k_pack.sort_tuple < k_s2.sort_tuple);
        assert!(k_s2.sort_tuple < k_spec.sort_tuple);

        // Anime across different fansub groups share the same show_key
        let a1 = parse_episode_order_key("[SubsPlease] Frieren - 01 (1080p) [ABC12345].mkv").unwrap();
        let a2 = parse_episode_order_key("[Erai-raws] Frieren - 12v2 [1080p][HEVC].mkv").unwrap();
        assert_eq!(a1.show_key, "frieren");
        assert_eq!(a2.show_key, "frieren");
        assert!(a1.sort_tuple < a2.sort_tuple);

        // Verbose Season/Episode and dated shows
        let v = parse_episode_order_key("Severance.Season.01.Episode.04.2160p").unwrap();
        assert_eq!(v.show_key, "severance");
        assert_eq!(v.sort_tuple, (0, 1, 0, 4));
        let d1 = parse_episode_order_key("The.Daily.Show.2026.01.10.720p").unwrap();
        let d2 = parse_episode_order_key("The.Daily.Show.2026.01.15.720p").unwrap();
        assert_eq!(d1.show_key, "the daily show");
        assert!(d1.sort_tuple < d2.sort_tuple);

        // Movies & obfuscated hashes return None
        assert!(parse_episode_order_key("Dune.Part.Two.2024.2160p.UHD.BluRay").is_none());
        assert!(parse_episode_order_key("84050F66F05g2a18P2P8e86y56T25497.mkv").is_none());

        // Per-show grouping preserves show anchor slots and leaves movies untouched
        let queue = [
            "Inception.2010.2160p.BluRay",
            "ShowA.S02E01.1080p",
            "ShowB.S01E05.1080p",
            "ShowA.S01E02.1080p",
            "Matrix.1999.2160p.REMUX",
            "ShowB.S01E01.1080p",
            "ShowA.S01E01.1080p",
            "ShowA.S00E01.Special.1080p",
        ];
        let order = sort_indices_by_season_order(
            queue.len(),
            |i| parse_episode_order_key(queue[i]),
            false,
        );
        let ordered_names: Vec<&str> = order.into_iter().map(|i| queue[i]).collect();
        assert_eq!(
            ordered_names,
            vec![
                "Inception.2010.2160p.BluRay",
                "ShowA.S01E01.1080p",
                "ShowA.S01E02.1080p",
                "ShowA.S02E01.1080p",
                "ShowA.S00E01.Special.1080p",
                "ShowB.S01E01.1080p",
                "ShowB.S01E05.1080p",
                "Matrix.1999.2160p.REMUX",
            ]
        );
    }
}
