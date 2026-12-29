use crate::locale::Locale;
use std::borrow::Cow;

pub trait Caption {
    fn caption(self) -> Cow<'static, str>;
    fn in_language(self, locale: Locale) -> Cow<'static, str>
    where
        Self: Sized,
    {
        match self.caption() {
            Cow::Borrowed(key) => Cow::Borrowed(locale.text(key).unwrap_or(key)),
            value => value,
        }
    }
}
pub struct Message(pub String);
impl Caption for Message {
    fn caption(self) -> Cow<'static, str> {
        Cow::Owned(self.0)
    }
    fn in_language(self, locale: Locale) -> Cow<'static, str> {
        locale.say(&self.0)
    }
}
impl Caption for &'static str {
    fn caption(self) -> Cow<'static, str> {
        Cow::Borrowed(self)
    }
}
impl Caption for String {
    fn caption(self) -> Cow<'static, str> {
        Cow::Owned(self)
    }
}
impl Caption for &String {
    fn caption(self) -> Cow<'static, str> {
        Cow::Owned(self.clone())
    }
}
#[cfg(any(windows, target_os = "macos"))]
impl Caption for gpui::SharedString {
    fn caption(self) -> Cow<'static, str> {
        Cow::Owned(self.to_string())
    }
}
