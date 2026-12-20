use vo_core::prefs::Prefs;

#[test]
fn values_are_read_written_and_the_rest_is_kept() {
    let dir = std::env::temp_dir().join(format!("vo-prefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = Prefs::at(dir.join("virt-oxide/settings"));
    assert_eq!(p.get("theme"), None, "no file yet");
    p.set("theme", "light");
    p.set("xml-history", "off");
    p.set("theme", "dark");
    assert_eq!(p.get("theme").as_deref(), Some("dark"));
    assert_eq!(p.get("xml-history").as_deref(), Some("off"));
    let text = std::fs::read_to_string(p.path()).unwrap();
    assert_eq!(text.matches("theme").count(), 1, "{text}");
}

#[test]
fn default_location_follows_xdg() {
    assert_eq!(
        Prefs::default_path_from(Some("/x/cfg".into()), Some("/home/u".into())),
        Some("/x/cfg/virt-oxide/settings".into())
    );
    assert_eq!(
        Prefs::default_path_from(None, Some("/home/u".into())),
        Some("/home/u/.config/virt-oxide/settings".into())
    );
}
