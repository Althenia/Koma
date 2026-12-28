#![cfg(target_os = "macos")]

use koma_desktop::profile::data_dir_for;
use std::path::Path;

#[test]
fn macos_data_directory_uses_application_support_koma() {
    assert_eq!(
        data_dir_for(Path::new("/Users/tester")),
        Path::new("/Users/tester/Library/Application Support/Koma")
    );
}

#[test]
fn macos_cli_filters_launch_services_psn_argument_only() {
    use koma_desktop::instance::filter_platform_args;
    use std::ffi::OsString;

    let filtered: Vec<_> = filter_platform_args([
        OsString::from("-psn_0_123456"),
        OsString::from("--gallery"),
        OsString::from("https://nhentai.net/g/42/"),
    ])
    .collect();
    assert_eq!(
        filtered,
        vec![
            OsString::from("--gallery"),
            OsString::from("https://nhentai.net/g/42/")
        ]
    );
    let kept: Vec<_> = filter_platform_args([OsString::from("--delete")]).collect();
    assert_eq!(kept, vec![OsString::from("--delete")]);
}
