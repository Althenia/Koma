use koma_desktop::{
    caption::{Caption, Message},
    locale::Locale,
};
use koma_domain::{CardTags, RecordType};
use regex::Regex;
use std::{collections::BTreeSet, fs, path::Path};

const NOT_TEXT: &str = r"cannot read provider|different gallery|metadata did not match|metadata matched|multiple gallery tokens|provider rejected the request|provider response|redirect refused|rejected gallery metadata|doesn't open for this account|sign in required|session expired|invalid session|signed out|full color|story arc|rough translation|ExHentai|Ctrl+Shift+L|Ctrl+Shift+|Ctrl+|Alt+Left|Alt+Right|Alt+|Shift+|TextInput|Koma activation|Application Support|Koma|Fraunces|Fraunces 9pt|Geist Pixel Square|Geist Pixel|Geist|Yu Gothic UI|Microsoft YaHei UI|Malgun Gothic|Noto Sans CJK SC|Segoe UI Emoji|Segoe UI|Hiragino Sans|PingFang SC|Apple SD Gothic Neo|Apple Color Emoji|Koma\0|Althenia.Koma|EH / Ex|ExH|Meta+|Control+|Shift+F10|{site}|{name}|{n}|{page}|{pages}|Meta|Control|{tag}|{text}|{done}|{date}|{all}|{blank}|{from}|{to}|{total}|{title}|{group}|{e}|{size}|{folder}|{r}|{percent}|{place}|{code}|{here}|{there}|{kept}|{label}|{message}|Ctrl+A|Ctrl+O|Ctrl+R|Ctrl+L|Ctrl+Shift+F|Windows Hello|Touch ID|LocalAuthentication|LAContext|Koma-macOS|Koma-Windows|Accept|CoreGraphics|LICENSES.md|Resources|Ctrl+K|Ctrl+F|Ctrl+1–9|Home / End|Esc|SignIn.exe|KomaSignIn|SignIn|End|Enter|Ctrl+C|Ctrl+S|Models|Koma could not open a window. Start it in an interactive Windows desktop with Direct3D 11 available.|Koma could not open a window. Start it in an interactive macOS desktop session with Metal available.|Cannot open Koma. Check the gallery link or close the other copy of Koma and try again.|Koma could not save your library. Close anyway and lose unsaved changes?\0|Contents/MacOS/Koma|Koma.app|Koma-macos-arm64.zip|Contents/Info.plist|CFBundleIdentifier|KomaVersion|Koma.exe|Koma-x64.zip|ProductName|ProductVersion|SystemRoot|System32|ProgramFiles|Restoration|{available}|{first}|{found}|{free}|{item}|{last}|{needed}|{path}|{restored}|{score}|{seed}|{used}|{version}";

fn literals(source: &str) -> Vec<(String, usize)> {
    let token = Regex::new(
        r##"(?s)//[^\n]*|\br#*"|b?'(?:\\.[^']*|[^'\\])'|"(?:\\.|[^"\\])*"|[A-Za-z_][A-Za-z0-9_]*"##,
    )
    .unwrap();
    let continuation = Regex::new(r"\\\n\s*").unwrap();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(next) = token.find_at(source, at) {
        let text = next.as_str();
        at = next.end();
        if text.starts_with('r') && text.ends_with('"') {
            let close = format!("\"{}", "#".repeat(text.len() - 2));
            at += source[at..].find(&close).map_or(0, |end| end + close.len());
        } else if text.starts_with('"') {
            let value = continuation
                .replace_all(&text[1..text.len() - 1], "")
                .replace("\\n", "\n")
                .replace("\\\"", "\"");
            found.push((value, next.start()));
        }
    }
    found
}

/// The source without its tests, also from a checkout with Windows line ends.
fn shipped(path: &Path) -> String {
    let source = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    source
        .split("#[cfg(test)]\nmod tests {")
        .next()
        .unwrap()
        .to_owned()
}

fn source_keys(directory: &Path, keys: &mut BTreeSet<String>) {
    let label = Regex::new(r"^(?:[A-Z]|\{\w+\} ?)").unwrap();
    let phrase = Regex::new(r"^[a-z]+(?: [a-z]+)+\.?$").unwrap();
    let brace = Regex::new(r"\{[^}]*\}").unwrap();
    let named = Regex::new(r"^[^{]*(?:\{[a-z]+\}[^{]*)+$").unwrap();
    let formatting = Regex::new(
        r"(?:(?:format|write|writeln|println|eprintln|panic|unreachable)!\(|\.expect\(|css\()$",
    )
    .unwrap();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            // The runtime and pipeline report typed states; the interface words them.
            if !path.ends_with("src/restore") {
                source_keys(&path, keys);
            }
            continue;
        }
        let file = path.file_name().unwrap().to_str().unwrap();
        if ["locale.rs", "tests.rs", "profile.rs", "resolution.rs"].contains(&file) {
            continue;
        }
        let source = shipped(&path);
        for (value, at) in literals(&source) {
            let before = source[..at].trim_end();
            let shown = label.is_match(&value) && value.chars().any(|c| c.is_ascii_lowercase())
                || phrase.is_match(&value);
            let key = before.ends_with(".tr(")
                || shown
                    && !formatting.is_match(before)
                    && (!brace.is_match(&value) || named.is_match(&value));
            let search_words = file == "options.rs" && value == value.to_lowercase();
            if key && !search_words && !NOT_TEXT.split('|').any(|other| other == value) {
                keys.insert(value);
            }
        }
    }
}

fn placeholders(text: &str) -> BTreeSet<&str> {
    Regex::new(r"\{\w*\}")
        .unwrap()
        .find_iter(text)
        .map(|found| found.as_str())
        .collect()
}

#[test]
fn language_selection_round_trips_and_unknown_preferences_start_in_english() {
    let languages = [
        ("en", "English", "Settings"),
        ("zh-CN", "简体中文", "设置"),
        ("zh-TW", "繁體中文", "設定"),
        ("ko", "한국어", "설정"),
        ("pt-BR", "Português (Brasil)", "Configurações"),
        ("ru", "Русский", "Настройки"),
    ];
    assert_eq!(Locale::ALL.len(), languages.len());
    for (locale, (code, name, settings)) in Locale::ALL.into_iter().zip(languages) {
        assert_eq!(locale.code(), code);
        assert_eq!(locale.name(), name);
        assert_eq!(Locale::from_code(code), locale);
        assert_eq!(locale.text("Settings"), Some(settings));
        let stored = serde_json::to_value(locale).unwrap();
        assert_eq!(stored, code);
        assert_eq!(serde_json::from_value::<Locale>(stored).unwrap(), locale);
    }
    for code in ["", "unsupported", "zh-unknown"] {
        assert_eq!(Locale::from_code(code), Locale::English);
    }
    assert_eq!(Locale::default(), Locale::English);
}

#[test]
fn every_text_of_the_app_is_translated_and_keeps_its_placeholders() {
    let mut keys = BTreeSet::new();
    source_keys(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut keys,
    );
    keys.extend(RecordType::ALL.map(|kind| kind.label().to_owned()));
    keys.extend(CardTags::ALL.map(|tags| tags.label().to_owned()));
    assert!(keys.contains("Stay signed in on this Mac"));
    assert!(keys.contains("Stay signed in on this computer"));
    let mut wrong = Vec::new();
    for key in &keys {
        for locale in Locale::ALL {
            match locale.text(key) {
                Some(text)
                    if !text.trim().is_empty() && placeholders(text) == placeholders(key) => {}
                _ => wrong.push(format!("{}: {key}", locale.code())),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn provider_data_is_never_translated() {
    for locale in Locale::ALL {
        for data in [
            "",
            "Rain A",
            "artist:blue",
            "Home · 42",
            "E-Hentai",
            "nhentai",
            "Koma",
            "read",
            " Home",
            "Home ",
            "#006948",
        ] {
            assert_eq!(locale.text(data), None, "{locale:?}: {data}");
        }
        for (category, _) in koma_domain::advanced::CATEGORIES {
            assert_eq!(locale.text(category), None, "{locale:?}: {category}");
        }
    }
}

#[test]
fn only_a_permanent_deletion_is_worded_as_permanent() {
    for (locale, permanent) in [
        (Locale::SimplifiedChinese, "永久"),
        (Locale::TraditionalChinese, "永久"),
        (Locale::Korean, "영구"),
        (Locale::BrazilianPortuguese, "permanentemente"),
        (Locale::Russian, "навсегда"),
    ] {
        let says = |key| locale.text(key).unwrap().to_lowercase();
        for key in [
            "Delete files permanently",
            "Permanently delete {n} files with their Koma records and tasks? Only the listed files are deleted. Online library entries stay.",
        ] {
            assert!(says(key).contains(permanent), "{key}");
        }
        for key in [
            "Remove tasks only",
            "Cancel downloads",
            "Remove from Library",
            "Remove {n} tasks? Incomplete pages are discarded. Finished files and library entries stay.",
            "Cancel {n} downloads and discard their incomplete pages? Finished ZIPs stay.",
            "Remove from your library, shelves and history? Files stay on disk.",
        ] {
            assert!(!says(key).contains(permanent), "{key}");
        }
    }
}

fn messages(directory: &Path, found: &mut BTreeSet<String>) {
    let not_shown = Regex::new(
        r"^(?:Application Support$|Koma [{/]|Koma\.|Koma-|Bearer |User |Posted on|Username for HTTPS|Password for HTTPS|Sign in to the HTTPS|Published Time|Favorited Time|File Size:|Apply Changes|You currently have |No (?:hits|favorites) found\.?$|H@H · )|\\0$",
    )
    .unwrap();
    let starts = Regex::new(r"^[A-Z].* ").unwrap();
    let check =
        Regex::new(r"(?:\.expect\(|(?:panic|unreachable|assert\w*|println|eprintln)!\()$").unwrap();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            messages(&path, found);
            continue;
        }
        let file = path.file_name().unwrap().to_str().unwrap();
        if path.extension().is_none_or(|extension| extension != "rs")
            || [
                "tests.rs",
                "page_cases.rs",
                "cases.rs",
                "network_contract.rs",
            ]
            .iter()
            .any(|end| file.ends_with(end))
        {
            continue;
        }
        let source = shipped(&path);
        for (value, at) in literals(&source) {
            if starts.is_match(&value)
                && !not_shown.is_match(&value)
                && !check.is_match(source[..at].trim_end())
                && !["Artist CG", "Game CG", "Image Set", "Asian Porn"].contains(&value.as_str())
            {
                found.insert(value);
            }
        }
    }
}

#[test]
fn every_message_of_the_provider_and_the_domain_is_translated_with_its_values() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates");
    let mut found = BTreeSet::new();
    messages(&crates.join("provider/src"), &mut found);
    messages(&crates.join("domain/src"), &mut found);
    assert!(found.contains("All {total} pictures are damaged."));
    let value = Regex::new(r"\{[^}]*\}").unwrap();
    let mut wrong = Vec::new();
    for template in &found {
        let message = value.replace_all(template, "7041");
        for locale in Locale::ALL {
            let said = locale.say(&message);
            let kept = said.matches("7041").count() == message.matches("7041").count();
            let translated = locale == Locale::English || said != message;
            if !kept || !translated {
                wrong.push(format!("{}: {template}", locale.code()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn values_and_causes_are_kept_inside_the_translated_message() {
    assert_eq!(
        Locale::Russian.say("All 12 pictures are damaged."),
        "Все изображения повреждены: 12."
    );
    assert_eq!(
        Locale::SimplifiedChinese.say("Checking page 3: Picture is cut short"),
        "正在检查第 3 页: 图片不完整"
    );
    for title in ["Home · 42", "Rain A: the second night", "Sign in to "] {
        assert_eq!(Locale::Korean.say(title), title);
    }
    assert_eq!(
        Locale::English.say("All 12 pictures are damaged."),
        "All 12 pictures are damaged."
    );
}

#[test]
fn titles_and_names_stay_as_they_are_even_when_they_read_like_a_message() {
    let titles = [
        "Read later",
        "All 12 pictures are damaged.",
        "Checking page 3: Picture is cut short",
        "Settings: the second night",
    ];
    for locale in Locale::ALL {
        for title in titles {
            assert_eq!(title.to_owned().in_language(locale), title);
            for message in [
                "Site archive of “{title}”. All 12 pictures are damaged.",
                "Updating {title} · Previous ZIP protected",
                "Similar to {title}",
            ] {
                let said = Message(message.replace("{title}", title)).in_language(locale);
                assert!(said.contains(title), "{locale:?}: {said}");
            }
        }
    }
    assert_eq!(
        Message("All 12 pictures are damaged.".into()).in_language(Locale::Russian),
        "Все изображения повреждены: 12."
    );
    assert_eq!(
        Message("Site archive of “Read later”. All 12 pictures are damaged.".into())
            .in_language(Locale::Russian),
        "Архив сайта для «Read later». Все изображения повреждены: 12."
    );
}

#[test]
fn every_language_a_book_can_have_is_named_in_the_readers_language() {
    for (_, name) in koma_domain::LANGUAGES {
        for code in ["zh-CN", "zh-TW", "ko", "pt-BR", "ru"] {
            assert!(
                Locale::from_code(code)
                    .text(name)
                    .is_some_and(|said| said != *name),
                "{name} is not named in {code}"
            );
        }
    }
}
