use koma_provider::usage::FavoriteNames;

fn page() -> String {
    let names: String = (0..10)
        .map(|at| format!("<input type=text name=favorite_{at} value=\"List {at}\">"))
        .collect();
    format!(
        "<form method=post>{names}\
         <input type=hidden name=profile_set value=2>\
         <input type=radio name=uh value=y checked><input type=radio name=uh value=n>\
         <input type=checkbox name=ct_doujinshi checked>\
         <input type=checkbox name=ct_manga>\
         <select name=rx><option value=0>a</option><option value=2 selected>b</option></select>\
         <textarea name=ru>someone</textarea>\
         <input type=submit name=apply value=Apply></form>"
    )
}

#[test]
fn renaming_sends_every_other_setting_back_unchanged() {
    let found = FavoriteNames::parse(&page()).unwrap();
    assert_eq!(found.names[3], "List 3");
    let mut names = found.names.clone();
    names[3] = " Night reads ".into();
    let body = found.body(&names).unwrap();
    for kept in [
        "favorite_0=List+0",
        "favorite_3=Night+reads",
        "profile_set=2",
        "uh=y",
        "ct_doujinshi=on",
        "rx=2",
        "ru=someone",
        "apply=Apply",
    ] {
        assert!(body.split('&').any(|pair| pair == kept), "{kept}: {body}");
    }
    assert!(!body.contains("uh=n") && !body.contains("ct_manga"));
}

#[test]
fn an_empty_or_overlong_name_and_a_page_without_names_are_refused() {
    let found = FavoriteNames::parse(&page()).unwrap();
    for bad in ["", "   ", "a name longer than twenty"] {
        let mut names = found.names.clone();
        names[0] = bad.into();
        assert!(found.body(&names).is_err(), "{bad:?}");
    }
    assert!(FavoriteNames::parse("<form method=post></form>").is_err());
}
