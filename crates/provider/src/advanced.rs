use super::{Feed, SearchPage, agent, discovery::counted_feed};
use anyhow::{Context, Result, bail, ensure};
use koma_domain::{
    Advanced, CATEGORY_MASK, Gallery, LanguageStatus, Query, SearchOrder, SearchScope, Site, Tag,
    TagPower,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::Path,
};

#[derive(Debug)]
pub struct SearchRequest {
    pub query: Query,
    pub params: Vec<(String, String)>,
}

fn age(value: &str) -> Result<(u32, char)> {
    let unit = value
        .chars()
        .last()
        .filter(|u| matches!(u, 'd' | 'm'))
        .context("Use days or months, for example 7d or 1m.")?;
    let digits = &value[..value.len() - 1];
    ensure!(
        digits.bytes().all(|b| b.is_ascii_digit()),
        "Use a whole number of days or months."
    );
    let count = digits
        .parse::<u32>()
        .ok()
        .filter(|&n| n > 0)
        .context("Enter a positive upload age.")?;
    Ok((count, unit))
}

pub(super) fn namespace(site: Site, kind: &str) -> bool {
    match kind {
        "tag" | "artist" | "group" | "character" | "parody" | "language" => true,
        "category" => site == Site::Nh,
        "uploader" | "female" | "male" | "mixed" | "other" | "reclass" | "location"
        | "cosplayer" | "temp" => site != Site::Nh,
        _ => false,
    }
}

fn eh_language_term(name: &str, prefix: &str) -> String {
    if name.contains(' ') {
        format!(r#"{prefix}language:"{name}$""#)
    } else {
        format!("{prefix}language:{name}$")
    }
}

fn count_positive_terms(query: &Query) -> usize {
    let mut count = 0usize;
    let mut in_quotes = false;
    let mut in_token = false;
    let mut token_excluded = false;
    for ch in query.text.chars() {
        if ch == '"' {
            if !in_token {
                in_token = true;
                token_excluded = false;
            }
            in_quotes = !in_quotes;
        } else if ch.is_whitespace() && !in_quotes {
            if in_token {
                if !token_excluded {
                    count += 1;
                }
                in_token = false;
                token_excluded = false;
            }
        } else if !in_token {
            in_token = true;
            token_excluded = ch == '-';
        }
    }
    if in_token && !token_excluded {
        count += 1;
    }
    count
        + query
            .chips
            .iter()
            .filter(|(_, excluded)| !*excluded)
            .count()
}

fn append_text_term(target: &mut String, term: &str) {
    if !target.trim().is_empty() {
        target.push(' ');
    }
    target.push_str(term);
}

pub fn compile(site: Site, feed: Feed, q: &Query, a: &Advanced) -> Result<SearchRequest> {
    ensure!(
        site != Site::Local && q.source.is_none_or(|s| s == site),
        "Source outside search scope."
    );
    ensure!(
        koma_domain::public_text(&q.text),
        "Select Favorite note for a private search. Local terms stay in Library."
    );
    ensure!(
        q.is_empty() || matches!(feed, Feed::Newest | Feed::Watched | Feed::Favorites),
        "Clear filters before opening this feed."
    );
    let nh = site == Site::Nh;
    let fav = feed == Feed::Favorites;
    let mut query = q.clone();
    let mut params = Vec::new();
    for (tag, _) in &q.chips {
        ensure!(
            namespace(site, &tag.kind) && tag.public_tag(),
            "{} does not support the {} namespace.",
            site.name(),
            tag.kind
        );
    }
    if *a == Advanced::default() {
        return Ok(SearchRequest { query, params });
    }
    ensure!(
        matches!(feed, Feed::Newest | Feed::Watched | Feed::Favorites),
        "Choose Newest, Watched or Favorites to use filters."
    );
    ensure!(
        !nh || feed == Feed::Newest,
        "Use Newest for advanced nhentai searches."
    );
    ensure!(
        a.min_pages != Some(0) && a.max_pages != Some(0),
        "Pages start at 1."
    );
    ensure!(
        !matches!((a.min_pages,a.max_pages),(Some(min),Some(max)) if min>max),
        "Minimum pages cannot exceed maximum pages."
    );
    ensure!(
        !matches!((a.min_favorites,a.max_favorites),(Some(min),Some(max)) if min>max),
        "Minimum favorites cannot exceed maximum favorites."
    );
    ensure!(
        a.excluded < CATEGORY_MASK,
        "Select at least one gallery category."
    );
    ensure!(
        a.rating.is_none_or(|v| (2..=5).contains(&v)),
        "Choose a minimum rating from 2 to 5."
    );
    ensure!(
        a.favorite_category.is_none_or(|v| v < 10 && fav),
        "Choose a remote Favorites category from 0 to 9."
    );
    ensure!(
        a.scope == SearchScope::Tags
            || (!a.exact && a.namespace.is_empty() && a.power == TagPower::Active),
        "Select Tags to use a namespace, tag power or exact match."
    );
    ensure!(
        a.scope != SearchScope::Notes || (fav && q.source == Some(site)),
        "Select one source and remote Favorites to search private notes."
    );
    ensure!(
        a.hash.is_empty()
            || (!nh
                && feed == Feed::Newest
                && a.hash.len() == 40
                && a.hash.bytes().all(|b| b.is_ascii_hexdigit())),
        "File lookup requires an E-Hentai or ExHentai gallery search and a valid SHA-1 digest."
    );
    ensure!(
        a.similar.is_none()
            || (!a.hash.is_empty() && q.source == Some(site) && a.similar == q.source),
        "Select the same source you uploaded the image to."
    );
    let text = q.text.trim();
    if a.scope != SearchScope::Anywhere || a.exclude {
        ensure!(
            !text.is_empty(),
            "Type a search term for the selected scope."
        );
        ensure!(
            !text.contains(['"', '\\', '$']) && !text.chars().any(char::is_control),
            "Remove quotes, backslashes and $ from the scoped term."
        );
        let kind = match a.scope {
            SearchScope::Anywhere => "",
            SearchScope::Title if !nh => "title",
            SearchScope::Uploader if !nh => "uploader",
            SearchScope::Description if !nh && !fav => "comment",
            SearchScope::Tags => {
                let kind = if a.namespace.is_empty() {
                    "tag"
                } else {
                    &a.namespace
                };
                ensure!(
                    namespace(site, kind),
                    "Unsupported tag namespace on {}.",
                    site.name()
                );
                ensure!(
                    !nh || a.exact,
                    "nhentai supports exact tag filters only. Choose Exact."
                );
                kind
            }
            SearchScope::Notes if !nh => "favnote",
            _ => bail!("{} does not support this search scope.", site.name()),
        };
        let mut term = String::new();
        if a.exclude {
            term.push('-');
        }
        if a.power != TagPower::Active {
            ensure!(
                !nh && !fav,
                "Tag power applies only to E-Hentai and ExHentai galleries."
            );
            match a.power {
                TagPower::Weak => {
                    ensure!(!a.exclude, "Low-power tags cannot be excluded.");
                    term.push_str("weak:");
                }
                TagPower::Downvoted => {
                    params.extend([
                        ("advsearch".into(), "1".into()),
                        ("f_stags".into(), "on".into()),
                        ("f_sdt2".into(), "on".into()),
                    ]);
                }
                TagPower::Active => {}
            }
        }
        if !kind.is_empty() {
            term.push_str(kind);
            term.push(':');
        }
        term.push('"');
        term.push_str(text);
        if a.exact && !nh {
            term.push('$');
        }
        term.push('"');
        query.text = term;
    }
    for raw in a.languages.iter() {
        let input = raw.trim().to_lowercase();
        ensure!(
            !input.is_empty()
                && input
                    .chars()
                    .all(|c| c.is_alphabetic() || c == ' ' || c == '-'),
            "Enter a language name."
        );
    }
    if !a.language.is_empty() {
        let input = a.language.trim().to_lowercase();
        ensure!(
            !input.is_empty()
                && input
                    .chars()
                    .all(|c| c.is_alphabetic() || c == ' ' || c == '-'),
            "Enter a language name."
        );
    }
    ensure!(
        !nh || a.language_status != LanguageStatus::Rewrite,
        "nhentai does not support Rewrite language status."
    );
    let langs = a.effective_languages();
    for lang in &langs {
        let mapped = if nh && lang == "textless narrative" {
            "speechless"
        } else {
            lang.as_str()
        };
        ensure!(
            !query.chips.contains(&(Tag::new("language", mapped), true))
                && !query.chips.contains(&(Tag::new("language", lang), true)),
            "The requested language is already excluded."
        );
    }
    match a.language_status {
        LanguageStatus::Translated => ensure!(
            !query
                .chips
                .contains(&(Tag::new("language", "translated"), true)),
            "The requested language is already excluded."
        ),
        LanguageStatus::Rewrite => ensure!(
            !query
                .chips
                .contains(&(Tag::new("language", "rewrite"), true)),
            "The requested language is already excluded."
        ),
        LanguageStatus::Original => ensure!(
            !query
                .chips
                .contains(&(Tag::new("language", "translated"), false)),
            "Original language status conflicts with an included translated tag."
        ),
        LanguageStatus::Any => {}
    }
    if nh {
        if langs.len() == 1 {
            let mapped = if langs[0] == "textless narrative" {
                "speechless"
            } else {
                langs[0].as_str()
            };
            query.add(Tag::new("language", mapped), false);
        }
        match a.language_status {
            LanguageStatus::Translated => query.add(Tag::new("language", "translated"), false),
            LanguageStatus::Original => query.add(Tag::new("language", "translated"), true),
            LanguageStatus::Any | LanguageStatus::Rewrite => {}
        }
    } else {
        if langs.len() == 1 {
            let tag = Tag::new("language", &langs[0]);
            if query.chips.contains(&(tag.clone(), false)) || count_positive_terms(&query) < 5 {
                query.add(tag, false);
            }
        } else if langs.len() > 1 && count_positive_terms(&query) + langs.len() <= 5 {
            for lang in &langs {
                append_text_term(&mut query.text, &eh_language_term(lang, "~"));
            }
        }
        match a.language_status {
            LanguageStatus::Translated => {
                let tag = Tag::new("language", "translated");
                if query.chips.contains(&(tag.clone(), false)) || count_positive_terms(&query) < 5 {
                    query.add(tag, false);
                }
            }
            LanguageStatus::Rewrite => {
                let tag = Tag::new("language", "rewrite");
                if query.chips.contains(&(tag.clone(), false)) || count_positive_terms(&query) < 5 {
                    query.add(tag, false);
                }
            }
            LanguageStatus::Original => {
                if count_positive_terms(&query) > 0 {
                    query.add(Tag::new("language", "translated"), true);
                }
            }
            LanguageStatus::Any => {}
        }
    }
    let flags = [
        ("f_sto", a.torrent),
        ("f_sh", a.expunged),
        ("f_sfl", a.ignore_language),
        ("f_sfu", a.ignore_uploader),
        ("f_sft", a.ignore_tags),
    ];
    ensure!(
        !fav || a.excluded == 0,
        "Gallery categories are unavailable in remote Favorites."
    );
    if nh || fav {
        ensure!(
            a.rating.is_none() && flags.iter().all(|(_, enabled)| !enabled),
            "Rating, torrents, expunged and filter overrides apply only to E-Hentai and ExHentai gallery searches."
        );
    }
    if nh {
        let mut words = vec![query.text.trim().to_owned()];
        for (key, n) in [
            ("pages:>=", a.min_pages),
            ("pages:<=", a.max_pages),
            ("favorites:>=", a.min_favorites),
            ("favorites:<=", a.max_favorites),
        ] {
            if let Some(n) = n {
                words.push(format!("{key}{n}"));
            }
        }
        let mut bounds = vec![];
        for (key, v) in [("uploaded:<", &a.newer), ("uploaded:>", &a.older)] {
            if !v.is_empty() {
                bounds.push(age(v)?);
                words.push(format!("{key}{v}"));
            }
        }
        if let [(new, n), (old, o)] = bounds.as_slice() {
            let days =
                |v: &u32, unit: &char, k: u64| u64::from(*v) * if *unit == 'm' { k } else { 1 };
            ensure!(
                if n == o {
                    new > old
                } else {
                    days(new, n, 31) > days(old, o, 28)
                },
                "The upload age range is reversed or empty."
            );
        }
        query.text = words.join(" ").trim().into();
        let sort = match a.order {
            SearchOrder::Default => None,
            SearchOrder::Published => Some("date"),
            SearchOrder::Popular => Some("popular"),
            SearchOrder::Today => Some("popular-today"),
            SearchOrder::Week => Some("popular-week"),
            SearchOrder::Month => Some("popular-month"),
            SearchOrder::Favorited => bail!("nhentai does not support favorited ordering here."),
        };
        if let Some(sort) = sort {
            if query.is_empty() {
                query.text = "pages:>0".into();
            }
            params.push(("sort".into(), sort.into()));
        }
    } else {
        ensure!(
            a.min_favorites.is_none()
                && a.max_favorites.is_none()
                && a.newer.is_empty()
                && a.older.is_empty(),
            "Favorite counts and upload ages require nhentai."
        );
        if fav {
            ensure!(
                a.min_pages.is_none() && a.max_pages.is_none(),
                "Page filters are unavailable in remote Favorites."
            );
            if let Some(n) = a.favorite_category {
                params.push(("favcat".into(), n.to_string()));
            }
            if !query.is_empty() {
                if matches!(a.scope, SearchScope::Anywhere | SearchScope::Title) {
                    params.push(("sn".into(), "on".into()));
                }
                if matches!(a.scope, SearchScope::Anywhere | SearchScope::Tags)
                    || !query.chips.is_empty()
                    || a.has_language_filter()
                {
                    params.push(("st".into(), "on".into()));
                }
                if a.scope == SearchScope::Notes {
                    params.push(("sf".into(), "on".into()));
                }
            }
        } else {
            if a.excluded != 0 {
                params.push(("f_cats".into(), a.excluded.to_string()));
            }
            if let Some(n) = a.min_pages {
                params.push(("f_spf".into(), n.to_string()));
            }
            if let Some(n) = a.max_pages {
                params.push(("f_spt".into(), n.to_string()));
            }
            if let Some(n) = a.rating {
                params.push(("f_srdd".into(), n.to_string()));
            }
            let emit_f_sfl = a.ignore_language || a.has_language_filter();
            for (key, on) in [
                ("f_sto", a.torrent),
                ("f_sh", a.expunged),
                ("f_sfl", emit_f_sfl),
                ("f_sfu", a.ignore_uploader),
                ("f_sft", a.ignore_tags),
            ] {
                if on {
                    params.push((key.into(), "on".into()));
                }
            }
            if !a.hash.is_empty() {
                params.push(("f_shash".into(), a.hash.to_ascii_lowercase()));
                if a.similar.is_some() {
                    params.push(("fs_similar".into(), "on".into()));
                    params.push(("fs_exp".into(), "on".into()));
                }
            }
        }
        match a.order {
            SearchOrder::Default => {}
            SearchOrder::Published if fav => params.push(("inline_set".into(), "fs_p".into())),
            SearchOrder::Published => {}
            SearchOrder::Favorited if fav => params.push(("inline_set".into(), "fs_f".into())),
            _ => bail!("This source or feed does not support the selected order."),
        }
    }
    Ok(SearchRequest { query, params })
}

pub fn search(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    a: &Advanced,
) -> Result<(Vec<Gallery>, Option<String>)> {
    let page = search_counted(site, feed, q, cursor, a)?;
    Ok((page.rows, page.next))
}

pub fn search_counted(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    a: &Advanced,
) -> Result<SearchPage> {
    let request = compile(site, feed, q, a)?;
    search_compiled(site, feed, q, cursor, a, request)
}

pub(super) fn search_compiled(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    a: &Advanced,
    request: SearchRequest,
) -> Result<SearchPage> {
    let mut page = counted_feed(site, feed, &request.query, cursor, &request.params, a)?;
    let before = page.rows.len();
    let text = q.text.trim().to_lowercase();
    let langs = a.effective_languages();
    let has_lang_filter = a.has_language_filter();
    let mut lang_misses = 0usize;
    page.rows.retain(|g| {
        let matches = match a.scope {
            SearchScope::Tags if a.power == TagPower::Active => Some(g.tags.iter().any(|t| {
                (a.namespace.is_empty()
                    || t.kind == a.namespace
                    || a.namespace == "other" && t.kind == "tag")
                    && if a.exact {
                        t.name == text
                    } else {
                        t.name.contains(&text)
                    }
            })),
            SearchScope::Uploader => Some(
                g.tags
                    .iter()
                    .any(|t| t.kind == "uploader" && t.name == text),
            ),
            _ => None,
        };
        let base_ok = matches.is_none_or(|m| m != a.exclude)
            && a.min_pages.is_none_or(|min| g.pages >= min as usize)
            && a.max_pages.is_none_or(|max| g.pages <= max as usize);
        let lang_ok = !has_lang_filter || g.matches_languages(&langs, a.language_status);
        if base_ok && !lang_ok {
            lang_misses += 1;
        }
        let keep = base_ok && lang_ok;
        if !keep {
            page.gallery_tags.remove(&g.url);
        }
        keep
    });
    if before != page.rows.len() {
        page.count = None;
        page.range = None;
    }
    ensure!(
        before == 0 || !page.rows.is_empty() || page.next.is_some() || lang_misses == before,
        "Returned metadata did not match the requested filters."
    );
    Ok(page)
}

pub fn image_lookup_result(site: Site, location: &str) -> Result<String> {
    let url = super::transport::https(location)?;
    ensure!(
        matches!(site, Site::Eh | Site::Ex)
            && url.host_str() == Some(site.host())
            && url.path() == "/"
            && url.fragment().is_none(),
        "Unexpected image search destination."
    );
    let mut hashes = url.query_pairs().filter(|(k, _)| k == "f_shash");
    let (_, hash) = hashes.next().context("No image search hash returned.")?;
    ensure!(
        hashes.next().is_none() && hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid image search result."
    );
    Ok(hash.into_owned())
}

pub fn upload_for_similarity(site: Site, path: &Path) -> Result<String> {
    let url = match site {
        Site::Eh => "https://upld.e-hentai.org/image_lookup.php",
        Site::Ex => "https://exhentai.org/upld/image_lookup.php",
        _ => bail!("Select E-Hentai or ExHentai for image lookup."),
    };
    let file = File::open(path).context("Cannot read the selected image.")?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.len() <= super::MAX_IMAGE_BYTES,
        "Choose an image no larger than 40 MB."
    );
    let mut image = Vec::new();
    file.take(super::MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut image)?;
    ensure!(
        image.len() as u64 == info.len(),
        "The image changed before upload."
    );
    let format = super::validate_image(&image)?;
    let extension = match format {
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Png => "png",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        _ => bail!("Choose JPEG, PNG, GIF or WebP."),
    };
    let boundary = format!("Koma{}", sha1_smol::Sha1::from(&image).digest());
    let mut body = vec![];
    for (field, value) in [
        ("f_sfile", "File Search"),
        ("fs_similar", "on"),
        ("fs_exp", "on"),
    ] {
        write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
        )?;
    }
    write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"sfile\"; filename=\"image.{extension}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )?;
    body.append(&mut image);
    write!(body, "\r\n--{boundary}--\r\n")?;
    let mut post = agent().post(url).header(
        "Content-Type",
        format!("multipart/form-data; boundary={boundary}"),
    );
    if site == Site::Ex {
        let (name, value) = super::account::header(site, &super::account::session(site)?)
            .context("Sign in to ExHentai first.")?;
        post = post.header(name, super::account::confidential(&value)?);
    }
    let response = post.send(body).map_err(|_| {
        anyhow::anyhow!("Image lookup failed. Check your source access before retrying.")
    })?;
    ensure!(
        response.status() == 302,
        "The source did not return image search results."
    );
    let location = response
        .headers()
        .get("location")
        .context("Missing image lookup destination.")?
        .to_str()?;
    image_lookup_result(site, location)
}

pub fn file_hash(path: &Path) -> Result<String> {
    let mut file = File::open(path).context("Cannot open the selected file.")?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() > 0, "Choose a nonempty file.");
    let mut sha = sha1_smol::Sha1::new();
    let mut buf = [0; 65536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= meta.len(), "The file changed during lookup.");
        sha.update(&buf[..n]);
    }
    ensure!(total == meta.len(), "The file changed during lookup.");
    Ok(sha.digest().to_string())
}

#[derive(Default)]
pub struct Translations {
    names: HashMap<Tag, String>,
}

const MAX_TRANSLATIONS: u64 = 16_000_000;

impl Translations {
    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() as u64 <= MAX_TRANSLATIONS,
            "Translation file is too large."
        );
        let root: Value = serde_json::from_slice(bytes).context("Invalid translation file.")?;
        let mut names = HashMap::new();
        for group in root["data"].as_array().context("Missing translations.")? {
            let kind = group["namespace"]
                .as_str()
                .context("Missing tag namespace.")?;
            if kind == "rows" {
                continue;
            }
            ensure!(namespace(Site::Eh, kind), "Unknown translation namespace.");
            for (key, record) in group["data"].as_object().context("Missing tag names.")? {
                let raw = record["name"]
                    .as_str()
                    .context("Missing translation.")?
                    .trim();
                let label = if raw.contains('<') {
                    scraper::Html::parse_fragment(raw)
                        .root_element()
                        .text()
                        .collect::<String>()
                } else {
                    raw.to_string()
                };
                if label.trim().is_empty() {
                    continue;
                }
                ensure!(
                    !key.trim().is_empty()
                        && !key.contains(['"', '\\', '$'])
                        && !key.chars().any(char::is_control),
                    "Invalid translated tag."
                );
                names.insert(Tag::new(kind, key), label);
            }
        }
        ensure!(!names.is_empty(), "Empty translation file.");
        Ok(Self { names })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_TRANSLATIONS + 1)
            .read_to_end(&mut bytes)?;
        Self::parse(&bytes)
    }

    pub fn install(path: &Path, bytes: &[u8]) -> Result<Self> {
        let dict = Self::parse(bytes)?;
        let dir = path.parent().context("Missing translation directory.")?;
        std::fs::create_dir_all(dir)?;
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        staged.persist(path)?;
        Ok(dict)
    }

    pub fn update(path: &Path) -> Result<Self> {
        let mut response = agent()
            .get("https://fastly.jsdelivr.net/gh/EhTagTranslation/DatabaseReleases/db.text.json")
            .call()
            .map_err(|_| anyhow::anyhow!("Cannot download the translation update."))?;
        ensure!(
            response.status().is_success(),
            "Translation download refused."
        );
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_TRANSLATIONS)
            .read_to_vec()?;
        Self::install(path, &bytes)
    }

    pub fn label(&self, tag: &Tag) -> Option<&str> {
        self.names.get(tag).map(String::as_str)
    }

    pub fn suggest(&self, q: &Query, chinese_first: bool) -> Vec<Tag> {
        self.scores(q, chinese_first)
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    }
    pub fn scores(&self, q: &Query, chinese_first: bool) -> Vec<(Tag, u8)> {
        if matches!(q.source, Some(Site::Nh | Site::Local)) {
            return vec![];
        }
        let text = q.text.trim().trim_start_matches(['-', '+']).to_lowercase();
        let (kind, needle) = text.split_once(':').unwrap_or(("", &text));
        let needle = needle.trim();
        if needle.is_empty() {
            return vec![];
        }
        let mut hits = Vec::new();
        for (tag, zh) in &self.names {
            if !(kind.is_empty() || kind == tag.kind || (kind == "other" && tag.kind == "tag")) {
                continue;
            }
            let score = |s: &str| {
                if s == needle {
                    0
                } else if s.starts_with(needle) {
                    1
                } else if s.contains(needle) {
                    2
                } else {
                    3
                }
            };
            let (en, cn) = (score(&tag.name), score(zh));
            let best = en.min(cn);
            if best < 3 && !q.chips.iter().any(|(t, _)| t == tag) {
                let weight = if best == 0 {
                    0
                } else if chinese_first {
                    cn
                } else {
                    en
                };
                hits.push(((best, weight, &tag.name, &tag.kind), tag));
            }
        }
        if hits.len() > 12 {
            hits.select_nth_unstable_by_key(12, |v| v.0);
            hits.truncate(12);
        }
        hits.sort_unstable_by_key(|v| v.0);
        hits.into_iter()
            .map(|((score, _, _, _), tag)| (tag.clone(), score))
            .collect()
    }
}
