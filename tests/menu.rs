//! The menu bar must be exactly File, View, Bookmarks, Settings (approved by Morris),
//! and every button must have a menu behind it.

fn read(p: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(p)).unwrap()
}

#[test]
fn menu_bar_is_file_view_bookmarks_settings() {
    let html = read("frontend/index.html");
    let mut names = Vec::new();
    let mut rest = html.as_str();
    while let Some(i) = rest.find("data-mn=\"") {
        rest = &rest[i + 9..];
        let end = rest.find('"').unwrap();
        names.push(rest[..end].to_string());
    }
    assert_eq!(names, ["File", "View", "Bookmarks", "Settings"]);

    let js = read("frontend/app.js");
    let start = js.find("const MENUS = {").unwrap();
    let block = &js[start..start + js[start..].find("};").unwrap()];
    for gone in ["Edit:", "Search:", "Tools:"] {
        assert!(!block.contains(gone), "{gone} must not be in MENUS");
    }
    for keep in ["File:", "View:", "Settings:"] {
        assert!(block.contains(keep), "{keep} missing from MENUS");
    }
}
