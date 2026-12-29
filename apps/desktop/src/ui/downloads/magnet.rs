pub fn copy_magnet(
    link: &str,
    clipboard: impl FnOnce(&str) -> bool,
    busy: &'static str,
) -> &'static str {
    if clipboard(link) {
        "Magnet copied. No client was started."
    } else {
        busy
    }
}
