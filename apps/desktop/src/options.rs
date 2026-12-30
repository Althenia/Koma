#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Section {
    #[default]
    Accounts,
    Appearance,
    Library,
    Reading,
    Downloads,
    Enhancement,
    Blocked,
    Privacy,
    Network,
    Storage,
    Help,
}

impl Section {
    pub const ALL: [Self; 11] = [
        Self::Accounts,
        Self::Appearance,
        Self::Library,
        Self::Reading,
        Self::Downloads,
        Self::Enhancement,
        Self::Blocked,
        Self::Privacy,
        Self::Network,
        Self::Storage,
        Self::Help,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Accounts => "Sites and accounts",
            Self::Appearance => "Appearance",
            Self::Library => "Library",
            Self::Reading => "Reading",
            Self::Downloads => "Downloads",
            Self::Enhancement => "Enhancement",
            Self::Blocked => "Blocked",
            Self::Privacy => "Privacy and lock",
            Self::Network => "Network",
            Self::Storage => "Storage and backup",
            Self::Help => "Updates and help",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Accounts => {
                "exhentai nhentai sign in out account quota limits balance gp hath profile favorite watched tags reminders dawn encounters"
            }
            Self::Appearance => {
                "theme dark light color accent language cover size tags titles motion full screen crop edge exit"
            }
            Self::Library => {
                "books folders import start home menu order japanese chinese tag names links clipboard"
            }
            Self::Reading => {
                "pages direction fit strips load ahead turn automatically next book zoom keys tap areas brightness width wheel enhance"
            }
            Self::Downloads => "folder pictures archives webp png speed limit restart zip",
            Self::Enhancement => {
                "enhance restore mosaic reconstruct deblur upscale sharpen models runtime graphics gpu cuda metal storage previews recipe auto"
            }
            Self::Blocked => "block rules hide comments uploader title",
            Self::Privacy => {
                "lock password touch id hello hide window covers images flagged history"
            }
            Self::Network => "connection proxy dns addresses test timeout retry cache",
            Self::Storage => "saved pictures cache data backup restore shared sync export import",
            Self::Help => "version updates keys shortcuts log diagnostics licenses animation frame",
        }
    }
}

pub fn found(query: &str) -> Vec<Section> {
    let query = query.trim().to_lowercase();
    Section::ALL
        .into_iter()
        .filter(|section| {
            section.label().to_lowercase().contains(&query) || section.words().contains(&query)
        })
        .collect()
}

pub fn account_line(opens: Option<bool>) -> &'static str {
    match opens {
        Some(true) => "With your E-Hentai account. ExHentai opens.",
        Some(false) => "With your E-Hentai account. ExHentai does not open.",
        None => "With your E-Hentai account. ExHentai is not checked yet.",
    }
}

pub fn neighbor<T: Copy + Ord>(values: &[T], current: T, delta: i32) -> T {
    let next = if delta > 0 {
        values.iter().copied().find(|value| *value > current)
    } else {
        values.iter().copied().rev().find(|value| *value < current)
    };
    next.unwrap_or(current)
}
