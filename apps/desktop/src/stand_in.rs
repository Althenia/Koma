use crate::update::Outcome;
use std::ffi::OsString;

#[cfg(debug_assertions)]
fn on_this_computer(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let address = rest.split('/').next().unwrap_or_default();
    let (host, port) = address.split_once(':').unwrap_or((address, "80"));
    matches!(host, "127.0.0.1" | "localhost") && port.parse::<u16>().is_ok()
}

#[cfg(debug_assertions)]
pub(crate) fn take(
    arguments: &mut Vec<OsString>,
    flag: &str,
    refusal: &'static str,
) -> Outcome<Option<String>> {
    let Some(at) = arguments.iter().position(|given| given == flag) else {
        return Ok(None);
    };
    let given: Vec<_> = arguments.drain(at..arguments.len().min(at + 2)).collect();
    given
        .get(1)
        .and_then(|url| url.to_str())
        .filter(|url| on_this_computer(url))
        .map(|url| Some(url.trim_end_matches('/').to_owned()))
        .ok_or(refusal)
}

#[cfg(debug_assertions)]
pub fn sites(mut arguments: Vec<OsString>) -> Outcome<(Option<String>, Vec<OsString>)> {
    let address = take(
        &mut arguments,
        "--sites",
        "--sites takes only an http address on 127.0.0.1 or localhost.",
    )?;
    Ok((address, arguments))
}

#[cfg(not(debug_assertions))]
pub fn sites(arguments: Vec<OsString>) -> Outcome<(Option<String>, Vec<OsString>)> {
    Ok((None, arguments))
}
