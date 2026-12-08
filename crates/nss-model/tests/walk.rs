use nss_model::project::Project;
use nss_model::walk_entries;
use std::path::Path;

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

#[test]
fn walk_entries_visits_imports_and_menu_bodies_with_depth() {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        "shell.nss",
        "$g=1\nmenu(title='M'){\n item(title='a')\n import 'part.nss'\n menu(title='N'){ item(title='deep') }\n}\nimport 'top.nss'\nitem(title='last')\n",
    );
    write(td.path(), "part.nss", "item(title='from part')\n");
    write(td.path(), "top.nss", "item(title='from top')\n");
    let project = Project::open(td.path()).unwrap();
    let mut seen = Vec::new();
    walk_entries(&project, &mut |file, entry, depth| {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let title = entry
            .prop("title")
            .and_then(|p| p.value_text())
            .unwrap_or_default();
        seen.push((name, entry.kind_name(), title, depth));
    });
    let got: Vec<(&str, &str, &str, usize)> = seen
        .iter()
        .map(|(f, k, t, d)| (f.as_str(), *k, t.as_str(), *d))
        .collect();
    assert_eq!(
        got,
        vec![
            ("shell.nss", "variable", "", 0),
            ("shell.nss", "menu", "'M'", 0),
            ("shell.nss", "item", "'a'", 1),
            ("shell.nss", "import", "", 1),
            ("part.nss", "item", "'from part'", 1),
            ("shell.nss", "menu", "'N'", 1),
            ("shell.nss", "item", "'deep'", 2),
            ("shell.nss", "import", "", 0),
            ("top.nss", "item", "'from top'", 0),
            ("shell.nss", "item", "'last'", 0),
        ]
    );
}
