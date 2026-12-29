pub fn in_view<T>(
    lines: impl IntoIterator<Item = (T, f32, f32)>,
    top: f32,
    bottom: f32,
) -> impl Iterator<Item = T> {
    lines
        .into_iter()
        .filter(move |(_, start, end)| top < bottom && *start < bottom && *end > top)
        .map(|(line, ..)| line)
}
