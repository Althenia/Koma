use super::recovery::escaped;
use koma_domain::Gallery;

pub(crate) const COMIC_INFO: &str = "ComicInfo.xml";

const LANGUAGES: [(&str, &str); 19] = [
    ("english", "en"),
    ("japanese", "ja"),
    ("chinese", "zh"),
    ("korean", "ko"),
    ("spanish", "es"),
    ("french", "fr"),
    ("german", "de"),
    ("russian", "ru"),
    ("italian", "it"),
    ("portuguese", "pt"),
    ("thai", "th"),
    ("vietnamese", "vi"),
    ("indonesian", "id"),
    ("polish", "pl"),
    ("turkish", "tr"),
    ("dutch", "nl"),
    ("czech", "cs"),
    ("hungarian", "hu"),
    ("arabic", "ar"),
];

pub(crate) fn comic_info(book: &Gallery) -> String {
    let named = |wanted: fn(&str) -> bool| {
        let names: Vec<_> = book
            .tags
            .iter()
            .filter(|tag| wanted(&tag.kind))
            .map(|tag| escaped(&tag.name))
            .collect();
        names.join(", ")
    };
    let language = LANGUAGES
        .iter()
        .find(|(name, _)| Some(*name) == book.effective_language())
        .map_or("", |(_, code)| *code);
    let fields = [
        ("Title", escaped(&book.title)),
        ("Writer", named(|kind| kind == "artist")),
        ("Genre", named(|kind| kind == "category")),
        (
            "Tags",
            named(|kind| {
                !matches!(
                    kind,
                    "artist"
                        | "category"
                        | "character"
                        | "group"
                        | "language"
                        | "uploader"
                        | "local"
                        | "private"
                        | "note"
                        | "notes"
                        | "favnote"
                )
            }),
        ),
        ("Web", escaped(&book.url)),
        ("PageCount", book.pages.to_string()),
        ("LanguageISO", language.to_owned()),
        ("Characters", named(|kind| kind == "character")),
        ("Teams", named(|kind| kind == "group")),
    ];
    let mut info = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n",
    );
    for (name, value) in fields.iter().filter(|(_, value)| !value.is_empty()) {
        info.push_str(&format!("  <{name}>{value}</{name}>\n"));
    }
    info.push_str("</ComicInfo>\n");
    info
}
