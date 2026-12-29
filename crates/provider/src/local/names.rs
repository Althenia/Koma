use koma_domain::{LANGUAGES, Tag, normalize_language};

const PAIRS: [(char, char); 6] = [
    ('[', ']'),
    ('(', ')'),
    ('{', '}'),
    ('【', '】'),
    ('（', '）'),
    ('［', '］'),
];

const EDITIONS: [&str; 12] = [
    "digital",
    "dl版",
    "ongoing",
    "incomplete",
    "complete",
    "decensored",
    "uncensored",
    "colorized",
    "censored",
    "hd",
    "raw",
    "scan",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookName {
    pub title: String,
    pub artist: Option<String>,
    pub group: Option<String>,
    pub parody: Option<String>,
    pub language: Option<String>,
}

fn language(text: &str) -> Option<String> {
    const NATIVE: [(&str, &str); 16] = [
        ("中国", "chinese"),
        ("中國", "chinese"),
        ("中文", "chinese"),
        ("汉化", "chinese"),
        ("漢化", "chinese"),
        ("日本語", "japanese"),
        ("英訳", "english"),
        ("英語", "english"),
        ("한국", "korean"),
        ("한글", "korean"),
        ("韓国", "korean"),
        ("ไทย", "thai"),
        ("español", "spanish"),
        ("français", "french"),
        ("deutsch", "german"),
        ("русск", "russian"),
    ];
    let lower = text.trim().to_lowercase();
    if let Some((_, name)) = NATIVE.iter().find(|(sign, _)| lower.contains(sign)) {
        return Some((*name).to_owned());
    }
    let plain = lower
        .strip_suffix(" translation")
        .or_else(|| lower.strip_suffix(" translated"))
        .or_else(|| lower.strip_suffix(" ver."))
        .unwrap_or(&lower);
    let name = normalize_language(plain);
    LANGUAGES
        .iter()
        .any(|(known, _)| *known == name)
        .then_some(name)
}

fn opening(text: &str) -> Option<(char, &str, &str)> {
    let first = text.chars().next()?;
    let (_, close) = PAIRS.iter().find(|(open, _)| *open == first)?;
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        if c == first {
            depth += 1;
        } else if c == *close {
            depth -= 1;
            if depth == 0 {
                let inner = text[first.len_utf8()..at].trim();
                return Some((first, inner, text[at + c.len_utf8()..].trim_start()));
            }
        }
    }
    None
}

fn closing(text: &str) -> Option<(char, &str, &str)> {
    let last = text.chars().next_back()?;
    let (open, _) = PAIRS.iter().find(|(_, close)| *close == last)?;
    let mut depth = 0;
    for (at, c) in text.char_indices().rev() {
        if c == last {
            depth += 1;
        } else if c == *open {
            depth -= 1;
            if depth == 0 {
                let inner = text[at + c.len_utf8()..text.len() - last.len_utf8()].trim();
                return Some((*open, inner, text[..at].trim_end()));
            }
        }
    }
    None
}

fn square(open: char) -> bool {
    matches!(open, '[' | '【' | '［')
}

fn round(open: char) -> bool {
    matches!(open, '(' | '（')
}

fn named(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

impl BookName {
    pub fn read(name: &str) -> Self {
        let name = name.trim();
        let spaced = if name.contains(' ') || name.matches('_').count() < 2 {
            name.to_owned()
        } else {
            name.replace('_', " ")
        };
        let mut found = Self::default();
        let mut rest = spaced.trim();
        let mut maker = false;
        while let Some((open, inner, after)) = opening(rest) {
            if after.is_empty() {
                break;
            }
            if let Some(spoken) = language(inner) {
                found.language.get_or_insert(spoken);
            } else if square(open) && !maker {
                maker = true;
                match closing(inner) {
                    Some((inside, artist, group)) if round(inside) && !group.is_empty() => {
                        found.group = named(group);
                        found.artist = named(artist);
                    }
                    _ if inner.chars().any(char::is_alphabetic) => found.artist = named(inner),
                    _ => (),
                }
            } else if maker || !after.starts_with(square) {
                break;
            }
            rest = after;
        }
        while let Some((open, inner, before)) = closing(rest) {
            if before.is_empty() {
                break;
            }
            let lower = inner.to_lowercase();
            if let Some(spoken) = language(inner) {
                found.language.get_or_insert(spoken);
            } else if !EDITIONS.contains(&lower.as_str()) {
                if plain_part(inner) || round(open) && (!maker || found.parody.is_some()) {
                    break;
                }
                if round(open) {
                    found.parody = named(inner);
                }
            }
            rest = before;
        }
        found.title = if rest.is_empty() { name } else { rest }.to_owned();
        found
    }

    pub fn tags(&self) -> Vec<Tag> {
        [
            ("artist", &self.artist),
            ("group", &self.group),
            ("parody", &self.parody),
            ("language", &self.language),
        ]
        .into_iter()
        .filter_map(|(kind, name)| Some(Tag::new(kind, name.as_ref()?)))
        .collect()
    }

    pub fn key(&self) -> Option<String> {
        let title = self.title.split(" · ").next().unwrap_or_default();
        let key: String = title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        (!plain_part(title) && key.chars().any(char::is_alphabetic)).then_some(key)
    }
}

pub fn plain_part(name: &str) -> bool {
    const PARTS: [&str; 28] = [
        "", "ch", "chap", "chapter", "c", "ep", "episode", "vol", "volume", "v", "part", "pt",
        "book", "extra", "omake", "pages", "page", "images", "image", "img", "scans", "scan",
        "jpg", "png", "jpeg", "bmp", "tif", "tiff",
    ];
    let letters: String = name
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    PARTS.contains(&letters.as_str())
        || matches!(
            letters.as_str(),
            "第話" | "第巻" | "第章" | "第话" | "第卷" | "話" | "巻" | "章"
        )
}
