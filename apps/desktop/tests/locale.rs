use koma_desktop::locale::Locale;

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
fn static_controls_have_translations_but_unrecognized_provider_data_never_does() {
    for locale in Locale::ALL {
        for key in [
            "Home",
            "Discover",
            "Library",
            "Downloads",
            "History",
            "Favorites",
            "Read later",
            "Settings",
            "Commands",
            "Focus search",
            "Switch to light",
            "Switch to dark",
            "Toggle navigation",
            "Toggle full screen",
            "Library view",
            "Open gallery link from clipboard",
            "Find your first book",
            "Discover galleries",
            "Set up sources",
            "Continue reading",
            "Recently added",
            "Saved for later",
            "Appearance",
            "Reading",
            "Storage",
            "Sources",
            "Privacy",
            "Backups",
            "Connection",
            "About",
            "Sign in",
            "Unlock",
            "App password",
            "Quick searches",
            "All sources",
            "Newest",
            "Browse",
            "Search",
            "Saved searches",
            "Reading options",
            "Go to page",
            "Next book",
            "Read",
            "Resume",
            "Save to Library",
            "Copy gallery link",
            "Add folders",
            "Save image",
            "Retry",
            "Download",
            "Pause",
            "Delete file",
            "Block rules",
            "Comments",
            "Block author locally",
            "Local backups",
            "Synchronized folder",
            "Review share code",
            "Merge records",
        ] {
            let translated = locale
                .text(key)
                .unwrap_or_else(|| panic!("{locale:?}: {key}"));
            assert!(!translated.trim().is_empty());
            if locale == Locale::English {
                assert_eq!(translated, key);
            }
        }
        for key in [
            "",
            "Rain A",
            "artist:blue",
            "Home · 42",
            "E-Hentai",
            "nhentai",
            "Koma",
            "read",
        ] {
            assert_eq!(locale.text(key), None);
        }
    }
}

#[test]
fn new_controls_and_recovery_messages_are_localized_as_whole_labels() {
    for locale in Locale::ALL {
        for key in [
            "Close Koma",
            "Return to top",
            "Clear history",
            "Split details",
            "Apply preview",
            "Press Back twice to exit",
            "Follow Windows",
            "Animation frame limit",
            "Check at launch: on",
            "Check at launch: off",
            "Local diagnostics",
            "Permanently delete all log entries?",
            "Incorrect app password. Try again.",
            "Windows Hello canceled. Koma is still locked.",
            "Copy and switch",
            "Switch only",
            "Cancel test",
            "Save selected locally",
            "Tag directory",
            "Copy draft",
            "Refresh comments",
            "Clear image cache · Ctrl+Shift+I",
            "Open forum gallery links",
            "Confirm reset and cost",
            "Snapshot removed locally. Library unchanged.",
            "Edit local tags",
            "No matching provider tags.",
            "Copy title",
            "Tap zones",
            "Save in…",
            "Show this book",
            "Pause all site tasks",
            "Resume paused site tasks",
            "Review sources / re-unlock",
            "Cancel locally",
            "Estimate archive cost",
            "Remove this key from Windows",
            "Remove selected · Keep files",
            "Delete files permanently",
            "Cancel downloads",
            "Selection changed. No files were deleted.",
            "Download selected again",
            "Changes could not be saved. Check the data folder and free space.",
            "Cannot open this gallery link. Check the address and source access.",
        ] {
            let value = locale
                .text(key)
                .unwrap_or_else(|| panic!("{locale:?}: {key}"));
            assert!(!value.trim().is_empty());
            assert_eq!(value == key, locale == Locale::English, "{locale:?}: {key}");
        }
        for data in [
            "Close Koma · 1",
            "artist:Original",
            "Tag directory 2",
            "#006948",
            " Home",
            "Home ",
        ] {
            assert_eq!(locale.text(data), None);
        }
    }
}

#[test]
fn archive_and_download_actions_distinguish_local_changes_from_permanent_deletion() {
    for (locale, cancel, keep, delete) in [
        (
            Locale::English,
            "Cancel locally",
            "Remove selected · Keep files",
            "Delete files permanently",
        ),
        (
            Locale::SimplifiedChinese,
            "在本地取消",
            "移除所选项 · 保留文件",
            "永久删除文件",
        ),
        (
            Locale::TraditionalChinese,
            "在本機取消",
            "移除所選項目 · 保留檔案",
            "永久刪除檔案",
        ),
        (
            Locale::Korean,
            "로컬에서 취소",
            "선택 항목 제거 · 파일 유지",
            "파일 영구 삭제",
        ),
        (
            Locale::BrazilianPortuguese,
            "Cancelar localmente",
            "Remover seleção · Manter arquivos",
            "Excluir arquivos permanentemente",
        ),
        (
            Locale::Russian,
            "Отменить локально",
            "Убрать выбранное · Оставить файлы",
            "Удалить файлы навсегда",
        ),
    ] {
        assert_eq!(locale.text("Cancel locally"), Some(cancel));
        assert_eq!(locale.text("Remove selected · Keep files"), Some(keep));
        assert_eq!(locale.text("Delete files permanently"), Some(delete));
    }
}

#[test]
fn discover_localizes_shared_category_controls_but_keeps_provider_names() {
    for (locale, selected, not_selected) in [
        (Locale::English, "Selected", "Not selected"),
        (Locale::SimplifiedChinese, "已选择", "未选择"),
        (Locale::TraditionalChinese, "已選取", "未選取"),
        (Locale::Korean, "선택됨", "선택 안 됨"),
        (
            Locale::BrazilianPortuguese,
            "Selecionado",
            "Não selecionado",
        ),
        (Locale::Russian, "Выбрано", "Не выбрано"),
    ] {
        assert_eq!(locale.text("Selected"), Some(selected));
        assert_eq!(locale.text("Not selected"), Some(not_selected));
        for key in ["Category", "All", "All categories"] {
            let label = locale
                .text(key)
                .unwrap_or_else(|| panic!("{locale:?}: {key}"));
            assert!(!label.trim().is_empty());
            assert_eq!(label == key, locale == Locale::English, "{locale:?}: {key}");
        }
        for (category, _) in koma_domain::advanced::CATEGORIES {
            assert_eq!(locale.text(category), None, "{locale:?}: {category}");
        }
    }
}
