//! Which programs open what, in a desktop of its own: GIO reads its folders from the environment
//! once, so each test runs in a process started for it.

use std::path::Path;
use std::process::Command;

use fubako_core::apps::{self, App};

const KIND: &str = "text/x-special";
const TYPES: &str = r#"<?xml version="1.0"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="text/plain"/>
  <mime-type type="text/x-special"><sub-class-of type="text/plain"/></mime-type>
</mime-info>"#;

fn apart(test: &str, system_default: &str) {
    let home = tempfile::tempdir().unwrap();
    let (data, system) = (home.path().join("data"), home.path().join("system"));
    let programs = data.join("applications");
    for folder in [
        &programs,
        &data.join("mime/packages"),
        &system.join("applications"),
    ] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(data.join("mime/packages/test.xml"), TYPES).unwrap();
    std::fs::write(data.join("mime/subclasses"), "text/x-special text/plain\n").unwrap();
    for (name, kind) in [
        ("special", KIND),
        ("viewer", KIND),
        ("editor", "text/plain"),
        ("folders", "inode/directory"),
    ] {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true %f\nMimeType={kind};\n"
        );
        std::fs::write(programs.join(format!("{name}.desktop")), text).unwrap();
    }
    let associations = format!(
        "[MIME Cache]\n{KIND}=special.desktop;viewer.desktop;\ntext/plain=editor.desktop;\n\
         inode/directory=folders.desktop;\n"
    );
    std::fs::write(programs.join("mimeinfo.cache"), associations).unwrap();
    std::fs::write(
        system.join("applications/mimeapps.list"),
        format!("[Default Applications]\n{system_default}\n"),
    )
    .unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", &data)
        .env("XDG_DATA_DIRS", &system)
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_CONFIG_DIRS", Path::new("/nonexistent"))
        .env_remove("XDG_CURRENT_DESKTOP")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let wrong = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}{wrong}");
    assert!(said.contains("1 passed"), "{said}");
}

fn ids(apps: &[App]) -> Vec<&str> {
    let ids = apps.iter().map(|app| app.id.as_str());
    ids.map(|id| id.trim_end_matches(".desktop")).collect()
}

/// What is listed for a kind, in menus and in the dialog alike.
fn listed(kind: &str) -> Vec<String> {
    let (menu, choice) = (apps::for_types(&[kind]), apps::choice(kind));
    assert_eq!(menu, choice.listed);
    ids(&menu).into_iter().map(str::to_owned).collect()
}

#[test]
fn programs_are_removed_from_a_kind() {
    apart("removing", "");
}

#[test]
#[ignore = "run by another test"]
fn removing() {
    assert_eq!(listed(KIND).len(), 3, "one is for the more general type");
    apps::make_default("viewer.desktop", KIND).unwrap();
    assert_eq!(listed(KIND)[0], "viewer");

    apps::remove("editor.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["viewer", "special"]);
    assert_eq!(listed("text/plain"), ["editor"], "only for that kind");

    apps::remove("viewer.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["special"], "also the one it opened in");
    assert!(ids(&apps::choice(KIND).others).contains(&"viewer"));

    apps::make_default("special.desktop", KIND).unwrap();
    apps::remove("special.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), [""; 0], "and the last, without the others");
    assert!(!apps::choice(KIND).has_usual);

    apps::add("viewer.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["viewer"]);
    apps::reset(KIND);
    assert_eq!(listed(KIND).len(), 3);

    apps::remove("folders.desktop", "inode/directory").unwrap();
    assert_eq!(listed("inode/directory"), [""; 0]);
}

#[test]
fn programs_are_put_in_order() {
    apart("arranging", "text/x-special=special.desktop");
}

#[test]
#[ignore = "run by another test"]
fn arranging() {
    for order in [
        ["special", "editor", "viewer"],
        ["viewer", "editor", "special"],
        ["editor", "special", "viewer"],
    ] {
        let ids = order.map(|name| format!("{name}.desktop"));
        apps::arrange(&ids, KIND).unwrap();
        assert_eq!(listed(KIND), order);
    }
    assert_eq!(listed("text/plain"), ["editor"], "only for that kind");
    apps::remove("special.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["editor", "viewer"]);
    apps::add("special.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["editor", "viewer", "special"]);
}

#[test]
fn a_default_of_the_system_gives_way_to_another_only() {
    apart(
        "removing_what_the_system_chose",
        "text/x-special=special.desktop",
    );
}

#[test]
#[ignore = "run by another test"]
fn removing_what_the_system_chose() {
    assert_eq!(listed(KIND)[0], "special");
    apps::remove("special.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["viewer", "editor"]);

    apps::remove("viewer.desktop", KIND).unwrap();
    assert_eq!(listed(KIND), ["editor"]);
    assert!(apps::remove("editor.desktop", KIND).is_err());
    assert_eq!(listed(KIND), ["editor"], "it stays as it was");
}
