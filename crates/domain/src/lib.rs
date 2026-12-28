use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Site {
    Eh,
    Ex,
    Nh,
}
impl Site {
    pub const ALL: [Site; 3] = [Site::Eh, Site::Ex, Site::Nh];
    pub fn host(self) -> &'static str {
        match self {
            Self::Eh => "e-hentai.org",
            Self::Ex => "exhentai.org",
            Self::Nh => "nhentai.net",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub kind: String,
    pub name: String,
}
impl Tag {
    pub fn new(kind: &str, name: &str) -> Self {
        Self {
            kind: if kind == "other" { "tag" } else { kind }.into(),
            name: name.trim().to_lowercase(),
        }
    }
    pub fn matches(&self, text: &str) -> bool {
        let s = text.to_lowercase().replace(['-', '_'], " ");
        let alias = match s.trim() {
            "colour" | "full colour" | "fullcolor" | "colourized" => "full color",
            "jp" | "jpn" | "ja" => "japanese",
            "en" | "eng" => "english",
            "zh" | "cn" => "chinese",
            "web toon" => "webtoon",
            v => v,
        };
        self.name.replace('-', " ").contains(alias)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub chips: Vec<(Tag, bool)>,
    pub source: Option<Site>,
}
impl Query {
    pub fn add(&mut self, t: Tag, exclude: bool) {
        self.chips.retain(|(x, _)| x != &t);
        self.chips.push((t, exclude))
    }
    pub fn compile(&self, site: Site) -> String {
        let mut parts = vec![self.text.trim().to_owned()];
        for (tag, exclude) in &self.chips {
            let sign = if *exclude { "-" } else { "" };
            let kind = if site != Site::Nh
                && tag.kind == "tag"
                && matches!(
                    tag.name.as_str(),
                    "full color" | "story arc" | "webtoon" | "rough translation"
                ) {
                "other"
            } else {
                &tag.kind
            };
            let mut name = tag.name.replace('"', "");
            if site != Site::Nh {
                name.push('$')
            }
            if name.contains(' ') {
                name = format!("\"{name}\"")
            }
            parts.push(format!("{sign}{kind}:{name}"));
        }
        parts.join(" ").trim().to_owned()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gallery {
    pub site: Site,
    pub url: String,
    pub title: String,
    pub cover: String,
    pub pages: usize,
    pub tags: Vec<Tag>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub entries: Vec<Gallery>,
    pub favorites: Vec<String>,
    pub later: Vec<String>,
    pub history: Vec<String>,
    pub progress: std::collections::HashMap<String, usize>,
    pub searches: Vec<Query>,
    pub dark: bool,
    pub png: bool,
    pub rtl: bool,
    pub spread: bool,
    pub list: bool,
}
impl Library {
    pub fn keep(&mut self, g: &Gallery) {
        if !self.entries.iter().any(|e| e.url == g.url) {
            self.entries.push(g.clone())
        }
    }
    pub fn read(&mut self, g: &Gallery, p: usize) {
        self.keep(g);
        self.history.retain(|x| *x != g.url);
        self.history.insert(0, g.url.clone());
        self.progress.insert(g.url.clone(), p);
    }
}
pub fn toggle(list: &mut Vec<String>, url: String) {
    if list.contains(&url) {
        list.retain(|x| *x != url)
    } else {
        list.push(url)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translations() {
        let mut q = Query::default();
        let t = Tag::new("other", "Full Color");
        assert!(t.matches("full-colour"));
        q.add(t, false);
        let j = Tag::new("language", "japanese");
        q.add(j.clone(), false);
        q.add(j, true);
        assert_eq!(
            q.compile(Site::Ex),
            r#"other:"full color$" -language:japanese$"#
        );
        assert_eq!(
            q.compile(Site::Nh),
            r#"tag:"full color" -language:japanese"#
        )
    }
    #[test]
    fn no_duplicates() {
        let mut v = vec![];
        for _ in 0..2 {
            toggle(&mut v, "id".into())
        }
        assert!(v.is_empty())
    }
}
