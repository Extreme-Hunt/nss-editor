use nss_eval::{
    DriveKind, Evaluator, FakeSystem, Outcome, Rgba, Scenario, ScenarioCtx, Target, Value,
    builtin_scenarios, load_scenarios, remove_scenario, save_scenario,
};
use std::collections::HashMap;

const FILE: &str = r"C:\Users\Public\Ünïcödé\fake.txt";
const BLACK: Rgba = Rgba {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

fn scenario(real: bool) -> Scenario {
    Scenario {
        name: "Fake".into(),
        target: Target::File,
        paths: vec![FILE.into()],
        use_real_paths: real,
        ..Scenario::default()
    }
}

fn eval(sys: &FakeSystem, sc: &Scenario, text: &str) -> Outcome {
    let loc = HashMap::new();
    let ctx = ScenarioCtx {
        scenario: sc,
        system: sys,
        this: None,
        loc: &loc,
        theme_dark: false,
        image_colors: [BLACK; 3],
    };
    Evaluator::new(&ctx).eval_text(text)
}

fn val(sys: &FakeSystem, sc: &Scenario, text: &str) -> Value {
    let o = eval(sys, sc, text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

#[test]
fn fake_paths_never_reach_system() {
    let sys = FakeSystem::new()
        .with_path(FILE, false)
        .with_path(r"C:\Users\Public\Ünïcödé\x.txt", false)
        .with_attributes(FILE, 0x2);
    let sc = scenario(false);
    assert_eq!(val(&sys, &sc, "path.exists(sel.path)"), Value::Bool(true));
    assert_eq!(
        val(&sys, &sc, r"path.exists(sel.dir + '\x.txt')"),
        Value::Bool(false)
    );
    assert_eq!(
        val(&sys, &sc, "io.attribute.hidden(sel.path)"),
        Value::Bool(false)
    );
    assert_eq!(
        val(&sys, &sc, "io.attributes(sel.path)"),
        Value::Number(0.0)
    );
    assert_eq!(val(&sys, &sc, "path.isfile(sel.path)"), Value::Bool(true));
    assert_eq!(val(&sys, &sc, "path.isdir(sel.dir)"), Value::Bool(true));
    assert_eq!(sys.calls(), Vec::<String>::new());

    let sc = scenario(true);
    assert_eq!(val(&sys, &sc, "path.exists(sel.path)"), Value::Bool(true));
    assert_eq!(
        val(&sys, &sc, r"io.file.exists(sel.dir + '\x.txt')"),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, "io.attribute.hidden(sel.path)"),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, "io.attribute.readonly(sel.path)"),
        Value::Bool(false)
    );
    let log = sys.calls();
    assert!(log.iter().any(|c| c.starts_with("path_exists")), "{log:?}");
    assert!(log.iter().any(|c| c.starts_with("attributes")), "{log:?}");
}

#[test]
fn unrelated_paths_reach_system() {
    let sys = FakeSystem::new()
        .with_path(r"C:\Windows", true)
        .with_attributes(r"C:\Windows", 0x10);
    let sc = scenario(false);
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\Windows')"),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, r"path.isdir('c:\windows')"),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, r"io.attributes('C:\Windows')"),
        Value::Number(16.0)
    );
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\Nope')"),
        Value::Bool(false)
    );
    let log = sys.calls();
    assert!(
        log.iter().any(|c| c == r"path_exists:C:\Windows"),
        "{log:?}"
    );
    assert!(log.iter().any(|c| c.starts_with("attributes:")), "{log:?}");
    assert!(log.iter().any(|c| c == r"path_exists:C:\Nope"), "{log:?}");
}

#[test]
fn sibling_prefix_is_not_under_the_scenario_folder() {
    let sys = FakeSystem::new().with_path(r"C:\Users\Public\Documents2\x", false);
    let sc = Scenario {
        paths: vec![r"C:\Users\Public\Documents\report.txt".into()],
        ..scenario(false)
    };
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\Users\Public\Documents2\x')"),
        Value::Bool(true)
    );
    assert_eq!(sys.calls().len(), 1);
    assert_eq!(
        val(
            &sys,
            &sc,
            r"path.exists('C:/users/public/documents/other.txt')"
        ),
        Value::Bool(false)
    );
    assert_eq!(
        val(
            &sys,
            &sc,
            r"path.exists('C:\Users\Public\Documents\report.txt')"
        ),
        Value::Bool(true)
    );
    assert_eq!(sys.calls().len(), 1, "scenario folder never reaches System");
}

#[test]
fn side_effects_return_null_and_never_touch_system() {
    let sys = FakeSystem::new();
    let sc = scenario(true);
    for text in [
        "command.copy(sel.path)",
        "command.togglehidden",
        "io.rename(sel.path, 'x')",
        "io.copy(sel.path, 'y')",
        "io.delete(sel.path)",
        "io.dir.create('c:\\x')",
        "msg('hi')",
        "msg.error('hi')",
        "input('t', 'p')",
        "reg.set('HKCU\\x', 'v', 1)",
        "reg.delete('HKCU\\x')",
        "clipboard.set('x')",
        "ini.set('f', 's', 'k', 'v')",
        "app.reload",
        "app.unload",
        "io.dt.modified(sel.path, 'now')",
    ] {
        let o = eval(&sys, &sc, text);
        assert!(o.side_effect, "{text}");
        assert_eq!(o.undetermined, None, "{text}");
        assert_eq!(o.value, Value::Null, "{text}");
    }
    let o = eval(&sys, &sc, "'@command.togglehidden'");
    assert!(o.side_effect);
    let o = eval(&sys, &sc, "'a @command.copy(sel.path) b'");
    assert!(o.side_effect);
    assert_eq!(sys.calls(), Vec::<String>::new());
}

#[test]
fn getters_are_undetermined() {
    let sys = FakeSystem::new();
    let sc = scenario(true);
    for text in [
        "clipboard.get",
        "ini.get('f', 's', 'k')",
        "io.dt.created(sel.path)",
    ] {
        let o = eval(&sys, &sc, text);
        assert!(!o.side_effect, "{text}");
        assert!(o.undetermined.is_some(), "{text}");
    }
}

#[test]
fn package_reg_font_follow_the_fake() {
    let sys = FakeSystem::new()
        .with_package("WindowsTerminal", r"C:\Pkgs\WindowsTerminal_1")
        .with_reg("HKCU\\Software\\X", "n", Value::Number(5.0))
        .with_font("Segoe UI");
    let sc = scenario(false);
    assert_eq!(
        val(&sys, &sc, r#"package.exists("windowsterminal")"#),
        Value::Bool(true)
    );
    assert_eq!(val(&sys, &sc, r#"appx.exists("Nope")"#), Value::Bool(false));
    assert_eq!(
        val(&sys, &sc, r#"'@package.path("WindowsTerminal")\wt.exe'"#),
        Value::Str(r"C:\Pkgs\WindowsTerminal_1\wt.exe".into())
    );
    assert_eq!(
        val(&sys, &sc, r#"reg.get("HKCU\Software\X", "n")"#),
        Value::Number(5.0)
    );
    assert_eq!(
        val(&sys, &sc, r#"reg.exists("HKCU\Software\X", "n")"#),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, r#"font.exists("segoe ui")"#),
        Value::Bool(true)
    );
    assert_eq!(val(&sys, &sc, r#"font.exists("Nope")"#), Value::Bool(false));
}

#[test]
fn env_and_folders_follow_the_fake() {
    let sys = FakeSystem::new()
        .with_env("USERNAME", "pat")
        .with_folder("desktop", r"C:\Users\example\Desktop");
    let sc = scenario(false);
    assert_eq!(
        val(&sys, &sc, r"'%USERNAME%\x'"),
        Value::Str(r"pat\x".into())
    );
    assert_eq!(
        val(&sys, &sc, "sys.var('username')"),
        Value::Str("pat".into())
    );
    assert_eq!(
        val(&sys, &sc, "user.desktop"),
        Value::Str(r"C:\Users\example\Desktop".into())
    );
}

#[test]
fn scenarios_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let (list, warn) = load_scenarios(dir.path());
    assert_eq!(list, builtin_scenarios());
    assert_eq!(warn, None);

    let mut custom = list.clone();
    custom.push(Scenario {
        name: "USB stick".into(),
        target: Target::Drive(DriveKind::Usb),
        paths: vec![r"E:\".into()],
        dark: true,
        ..Scenario::default()
    });
    custom[0].windows_build = 19045; // overrides the built-in "File"
    save_scenario(dir.path(), &custom[0]).unwrap();
    save_scenario(dir.path(), custom.last().unwrap()).unwrap();
    // An unchanged built-in is not written.
    save_scenario(dir.path(), &custom[4]).unwrap();
    let file = dir.path().join(".nss-editor/scenarios.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("Taskbar"), "{text}");
    let (again, warn) = load_scenarios(dir.path());
    assert_eq!(warn, None);
    assert_eq!(again, custom);

    std::fs::write(&file, "[[scenario\nbroken").unwrap();
    let (broken, warn) = load_scenarios(dir.path());
    assert_eq!(broken, builtin_scenarios());
    assert!(warn.is_some());
}

#[test]
fn network_path_helper_refuses_unc_and_device_paths() {
    use nss_eval::is_network_path;
    for p in [
        r"\\host\share\x",
        r"\\.\pipe\name",
        r"\\?\UNC\host\share",
        r"//host/share/x",
        r"\/host\share",
        r"  \\host\x",
        r"\??\UNC\host\x",
        r"\\?\GLOBALROOT\Device\Mup\host",
    ] {
        assert!(is_network_path(p), "{p}");
    }
    for p in [
        r"C:\Windows",
        r"\\?\C:\Windows",
        r"\\?\c:/x",
        r"relative\x",
        r"\Windows",
        "",
    ] {
        assert!(!is_network_path(p), "{p}");
    }
}

#[test]
fn network_paths_are_undetermined_and_never_reach_system() {
    let sys = FakeSystem::new().with_path(r"\\host\share\x", false);
    let sc = scenario(false);
    for text in [
        r"path.exists('\\host\share\x')",
        r"path.isdir('\\.\pipe\name')",
        r"path.isfile('\\?\UNC\host\share\x')",
        r"io.exists('//host/share/x')",
        r"io.attributes('\\host\x')",
        r"io.attribute.hidden('\\host\x')",
    ] {
        let o = eval(&sys, &sc, text);
        assert_eq!(
            o.undetermined.as_deref(),
            Some("network path not queried"),
            "{text}"
        );
    }
    assert_eq!(sys.calls(), Vec::<String>::new());

    // A real-path scenario on a share is not queried either.
    let unc = Scenario {
        paths: vec![r"\\host\share\a.txt".into()],
        ..scenario(true)
    };
    let o = eval(&sys, &unc, "sel.readonly");
    assert_eq!(o.undetermined.as_deref(), Some("network path not queried"));
    assert_eq!(sys.calls(), Vec::<String>::new());

    // A drive-letter path in the `\\?\` form is a local query.
    let sys = FakeSystem::new().with_path(r"\\?\C:\Windows", true);
    assert_eq!(
        val(&sys, &sc, r"path.exists('\\?\C:\Windows')"),
        Value::Bool(true)
    );
    assert_eq!(sys.calls(), [r"path_exists:\\?\C:\Windows"]);
}

#[test]
fn drive_root_scenario_does_not_fake_the_drive() {
    let sys = FakeSystem::new().with_path(r"C:\Program Files\x", false);
    let sc = Scenario {
        name: "Drive".into(),
        target: Target::Drive(DriveKind::Fixed),
        paths: vec![r"C:\".into()],
        ..Scenario::default()
    };
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\Program Files\x')"),
        Value::Bool(true)
    );
    assert_eq!(sys.calls(), [r"path_exists:C:\Program Files\x"]);
    // The drive itself is still the scenario's own path.
    assert_eq!(val(&sys, &sc, r"path.isdir('C:\')"), Value::Bool(true));
    assert_eq!(sys.calls().len(), 1);

    // A file directly under a drive root does not fake the drive through its folder.
    let sys = FakeSystem::new().with_path(r"C:\Program Files\x", false);
    let sc = Scenario {
        paths: vec![r"C:\x.txt".into()],
        ..scenario(false)
    };
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\Program Files\x')"),
        Value::Bool(true)
    );
    assert_eq!(
        val(&sys, &sc, r"path.exists('C:\x.txt')"),
        Value::Bool(true)
    );
    assert_eq!(sys.calls().len(), 1);
}

#[test]
fn attribute_checks_take_attribute_bits_as_a_number() {
    let sys = FakeSystem::new();
    let sc = scenario(false);
    // hidden 0x2 | system 0x4 | archive 0x20
    for (text, want) in [
        ("io.attribute.hidden(38)", true),
        ("io.attribute.system(38)", true),
        ("io.attribute.archive(38)", true),
        ("io.attribute.readonly(38)", false),
        ("io.attribute.readonly(1)", true),
        ("io.attribute.hidden(0)", false),
    ] {
        assert_eq!(val(&sys, &sc, text), Value::Bool(want), "{text}");
    }
    assert_eq!(sys.calls(), Vec::<String>::new());

    // The user's Attributes menu: `$atrr = io.attributes(sel.path)` then
    // `io.attribute.hidden(atrr)` with a real-path scenario.
    let sys = FakeSystem::new().with_attributes(FILE, 0x2 | 0x20);
    let sc = scenario(true);
    let loc = HashMap::new();
    let ctx = ScenarioCtx {
        scenario: &sc,
        system: &sys,
        this: None,
        loc: &loc,
        theme_dark: false,
        image_colors: [BLACK; 3],
    };
    let mut ev = Evaluator::new(&ctx);
    let bits = ev.eval_text("io.attributes(sel.path)").value;
    assert_eq!(bits, Value::Number(34.0));
    ev.set_var("atrr", bits);
    assert_eq!(
        ev.eval_text("io.attribute.hidden(atrr)").value,
        Value::Bool(true)
    );
    assert_eq!(
        ev.eval_text("io.attribute.readonly(atrr)").value,
        Value::Bool(false)
    );
    assert_eq!(sys.calls().len(), 1, "the bits are not a path to look up");
}

#[test]
fn memo_system_asks_the_inner_system_once_per_query() {
    use nss_eval::{MemoSystem, System};
    let inner = FakeSystem::new()
        .with_path(r"C:\a", true)
        .with_attributes(r"C:\a", 0x10)
        .with_env("x", "1")
        .with_folder("desktop", r"C:\D")
        .with_reg("HKCU\\k", "v", Value::Number(1.0))
        .with_font("Segoe UI")
        .with_package("calc", r"C:\P");
    let memo = MemoSystem::new(&inner);
    for _ in 0..3 {
        assert!(memo.path_exists(r"C:\a"));
        assert!(memo.is_dir(r"C:\a"));
        assert!(!memo.path_exists(r"C:\b"));
        assert_eq!(memo.attributes(r"C:\a"), Some(0x10));
        assert_eq!(memo.env("x").as_deref(), Some("1"));
        assert_eq!(memo.known_folder("desktop").as_deref(), Some(r"C:\D"));
        assert_eq!(memo.reg_get("HKCU\\k", "v"), Some(Value::Number(1.0)));
        assert_eq!(memo.reg_get("HKCU\\k", "w"), None);
        assert!(memo.font_exists("Segoe UI"));
        assert_eq!(memo.package_path("calc").as_deref(), Some(r"C:\P"));
    }
    assert_eq!(inner.calls().len(), 10, "{:?}", inner.calls());
    // The method is part of the key: is_dir and path_exists of one path are separate queries.
    assert!(inner.calls().contains(&r"is_dir:C:\a".to_string()));
}

#[test]
fn scenario_names_are_case_insensitive() {
    let dir = tempfile::tempdir().unwrap();
    let mut custom = builtin_scenarios();
    custom[0].name = "file".into();
    custom[0].windows_build = 19045;
    save_scenario(dir.path(), &custom[0]).unwrap();
    let (list, warn) = load_scenarios(dir.path());
    assert_eq!(warn, None);
    assert_eq!(list.len(), builtin_scenarios().len(), "no duplicate");
    assert_eq!(list[0].windows_build, 19045);
}

#[test]
fn reg_exists_asks_for_the_key_or_for_any_value() {
    let sys = FakeSystem::new().with_reg_key(r"HKCU\Software\X").with_reg(
        r"HKCU\Software\Y",
        "v",
        Value::Number(1.0),
    );
    let sc = scenario(false);
    for (text, want) in [
        (r"reg.exists('HKCU\Software\X')", true),
        (r"reg.exists('HKCU\Software\X', 'v')", false),
        (r"reg.exists('HKCU\Software\X', '')", false),
        (r"reg.exists('HKCU\Software\Y')", true),
        (r"reg.exists('HKCU\Software\Y', 'v')", true),
        (r"reg.exists('HKCU\Software\Z')", false),
        ("reg.exists('')", false),
    ] {
        assert_eq!(val(&sys, &sc, text), Value::Bool(want), "{text}");
    }
}

#[test]
fn a_mapped_network_drive_is_undetermined_and_never_queried() {
    use nss_eval::{MemoSystem, System};
    let sys = FakeSystem::new()
        .with_remote_drive('Z')
        .with_path(r"Z:\x", false);
    let sc = scenario(false);
    for text in [
        r"path.exists('Z:\x')",
        r"path.isdir('z:\x')",
        r"io.attributes('Z:\x')",
    ] {
        let o = eval(&sys, &sc, text);
        assert_eq!(
            o.undetermined.as_deref(),
            Some("network path not queried"),
            "{text}"
        );
    }
    assert_eq!(sys.calls(), Vec::<String>::new());
    assert!(MemoSystem::new(&sys).is_remote(r"Z:\x"));
    assert!(!MemoSystem::new(&sys).is_remote(r"C:\x"));
}

#[test]
fn sel_with_several_paths() {
    let sys = FakeSystem::new();
    let sc = Scenario {
        paths: vec![r"C:\d\a b.txt".into(), r"C:\d\c.txt".into()],
        ..scenario(false)
    };
    for (text, want) in [
        ("sel", r#""C:\d\a b.txt" "C:\d\c.txt""#),
        ("sel(false, '|')", r"C:\d\a b.txt|C:\d\c.txt"),
        ("sel.path", r"C:\d\a b.txt"),
        ("sel.get(1)", r"C:\d\c.txt"),
        ("sel.get(2)", ""),
        ("sel.paths[1]", r"C:\d\c.txt"),
        ("sel.file.ext", ".txt"),
        ("sel.dir", r"C:\d"),
    ] {
        assert_eq!(val(&sys, &sc, text), Value::Str(want.into()), "{text}");
    }
    assert_eq!(val(&sys, &sc, "len(sel.paths)"), Value::Number(2.0));
}

fn scenarios_file(dir: &std::path::Path, text: &str) -> std::path::PathBuf {
    let file = dir.join(".nss-editor/scenarios.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    file
}

#[test]
fn one_bad_scenario_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    scenarios_file(
        dir.path(),
        "[[scenario]]\nname = 'A'\n\
         [[scenario]]\nname = 'B'\ntarget = 'future'\n\
         [[scenario]]\npaths = ['x']\n\
         [[scenario]]\nname = 'C'\n",
    );
    let (list, warn) = load_scenarios(dir.path());
    let names: Vec<&str> = list[5..].iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["A", "C"]);
    let warn = warn.unwrap();
    assert!(warn.contains("'B'") && warn.contains("future"), "{warn}");
    assert!(warn.contains("situation 3 has no name"), "{warn}");
}

#[test]
fn saving_keeps_what_others_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let text = "# mine\nversion = 3\n\n\
                [[scenario]]\nname = 'ByHand' # keep\nnote = 'n'\n\n\
                [[scenario]]\nname = 'Odd'\ntarget = 'future'\n";
    let file = scenarios_file(dir.path(), text);
    let mine = Scenario {
        target: Target::Drive(DriveKind::Usb),
        name: "Mine".into(),
        ..scenario(false)
    };
    assert_eq!(save_scenario(dir.path(), &mine).unwrap(), None);
    // A new one is added after the text, which stays as it is.
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.starts_with(text), "{saved}");

    // Replacing one keeps its unknown keys, the other scenarios and the broken one.
    let by_hand = Scenario {
        name: "byhand".into(),
        target: Target::Dir,
        dark: true,
        ..scenario(false)
    };
    save_scenario(dir.path(), &by_hand).unwrap();
    let saved: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    assert_eq!(saved["version"].as_integer(), Some(3));
    let entries = saved["scenario"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["name"].as_str(), Some("ByHand"));
    assert_eq!(entries[0]["note"].as_str(), Some("n"));
    assert_eq!(entries[0]["dark"].as_bool(), Some(true));
    assert_eq!(entries[1]["target"].as_str(), Some("future"));
    let (list, _) = load_scenarios(dir.path());
    assert!(list.contains(&mine));

    // A table target replaces a table target.
    let mine = Scenario {
        target: Target::Back(nss_eval::BackOf::Dir),
        ..mine
    };
    save_scenario(dir.path(), &mine).unwrap();
    assert!(load_scenarios(dir.path()).0.contains(&mine));
}

#[test]
fn a_file_that_is_not_toml_is_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    for (bytes, backup) in [
        (&b"[[scenario\n"[..], "scenarios.toml.bad"),
        (&b"# \xFF\xFE"[..], "scenarios.toml.bad.1"),
        (&b"scenario = 1\n"[..], "scenarios.toml.bad.2"),
    ] {
        let file = scenarios_file(dir.path(), "");
        std::fs::write(&file, bytes).unwrap();
        assert!(load_scenarios(dir.path()).1.is_some());
        let moved = save_scenario(dir.path(), &scenario(false)).unwrap();
        assert_eq!(moved.as_deref(), Some(backup));
        assert_eq!(std::fs::read(file.with_file_name(backup)).unwrap(), bytes);
        let (list, warn) = load_scenarios(dir.path());
        assert_eq!((list.last(), warn), (Some(&scenario(false)), None));
    }
}

#[test]
fn the_default_install_folder_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    save_scenario(dir.path(), &scenario(false)).unwrap();
    let file = dir.path().join(".nss-editor/scenarios.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("install_dir"), "{text}");
    let set = Scenario {
        install_dir: r"D:\Shell".into(),
        ..scenario(false)
    };
    save_scenario(dir.path(), &set).unwrap();
    assert!(load_scenarios(dir.path()).0.contains(&set));
}

#[test]
fn a_removed_scenario_is_gone_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".nss-editor/scenarios.toml");
    // Nothing saved yet: nothing is written.
    remove_scenario(dir.path(), "x").unwrap();
    assert!(!file.exists());
    std::fs::create_dir(dir.path().join(".nss-editor")).unwrap();
    let saved = "other = 1\n[[scenario]]\nname = 'A'\nnew_key = 2\n[[scenario]]\nname = 'B'\n[[scenario]]\nname = 'b'\n";
    std::fs::write(&file, saved).unwrap();
    remove_scenario(dir.path(), "none").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    remove_scenario(dir.path(), "B").unwrap();
    let left: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    let wanted: toml::Table = "other = 1\n[[scenario]]\nname = 'A'\nnew_key = 2\n"
        .parse()
        .unwrap();
    assert_eq!(left, wanted);
    // One that can't be read is not written over.
    std::fs::write(&file, "[[scenario").unwrap();
    assert!(remove_scenario(dir.path(), "A").is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[[scenario");
}

/// The file as the user has it, with comments and keys of other programs.
const KEPT: &str = "# mine\nversion = 3 # of other\n\n\
[[scenario]] # first\nname = 'A' # keep\nnote = \"\"\"\n[[scenario]]\nname = 'B'\"\"\"\n\n\
# about B\n[[scenario]]\nname = 'B'\npaths = [\n  'x', # one\n]\nnote = 'n'\n\n[scenario.keys]\nshift = true\nmeta = 1\n\n\
# about C\n  [[scenario]]\n  name = 'C'\n\n[other]\nx = 1 # last";

#[test]
fn removing_one_leaves_the_rest_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let b = "[[scenario]]\nname = 'B'\npaths = [\n  'x', # one\n]\nnote = 'n'\n";
    let keys = "[scenario.keys]\nshift = true\nmeta = 1\n";
    for crlf in [false, true] {
        let ends = |s: &str| match crlf {
            true => s.replace('\n', "\r\n"),
            false => s.to_string(),
        };
        let file = scenarios_file(dir.path(), &ends(KEPT));
        remove_scenario(dir.path(), "b").unwrap();
        let (before, after) = KEPT.split_at(KEPT.find("# about B").unwrap());
        let wanted = format!("{before}{}", after.replacen(b, "", 1).replacen(keys, "", 1));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), ends(&wanted));
    }
}

/// Parts of one entry can have something else between them.
#[test]
fn removing_one_in_pieces_or_in_a_list() {
    let dir = tempfile::tempdir().unwrap();
    for (text, wanted) in [
        (
            "[[scenario]]\nname = 'B'\n[other]\nx = 1\n[scenario.keys]\nalt = true\n[[scenario]]\nname = 'A'\n",
            "[other]\nx = 1\n[[scenario]]\nname = 'A'\n",
        ),
        (
            "# a\nscenario = [ {name = 'A'}, {name = 'B'} , # b, c\n {name = 'C'} ] # d\n",
            "# a\nscenario = [ {name = 'A'},   # b, c\n {name = 'C'} ] # d\n",
        ),
        (
            "scenario = [{name = 'A'}, {name = 'B'}]\n",
            "scenario = [{name = 'A'}, ]\n",
        ),
        (
            "[[scenario]]\nname = 'B'\nkeys = {shift = true,\n alt = true\n} # b\n# c\n",
            "# c\n",
        ),
        ("# only\n[[scenario]]\nname = 'B'", "# only\n"),
    ] {
        let file = scenarios_file(dir.path(), text);
        remove_scenario(dir.path(), "B").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), wanted);
    }
}

#[test]
fn replacing_one_leaves_the_rest_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let new = Scenario {
        name: "b".into(),
        target: Target::Dir,
        ..scenario(false)
    };
    let (before, rest) = KEPT.split_at(KEPT.find("[[scenario]]\nname = 'B'\npaths").unwrap());
    let after = &rest[rest.find("# about C").unwrap()..];
    for crlf in [false, true] {
        let ends = |s: &str| match crlf {
            true => s.replace('\n', "\r\n"),
            false => s.to_string(),
        };
        let file = scenarios_file(dir.path(), &ends(KEPT));
        save_scenario(dir.path(), &new).unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.starts_with(&ends(before)), "{saved}");
        assert!(saved.ends_with(&ends(after)), "{saved}");
        assert_eq!(saved.matches('\n').count(), saved.lines().count() - 1);
        assert_eq!(saved.contains("\r\n"), crlf);
        // What it had that this version doesn't know stays.
        let table: toml::Table = saved.parse().unwrap();
        let b = &table["scenario"][1];
        assert_eq!(b["name"].as_str(), Some("B"));
        assert_eq!(b["note"].as_str(), Some("n"));
        assert_eq!(b["keys"]["meta"].as_integer(), Some(1));
        assert_eq!(b["keys"]["shift"].as_bool(), Some(false));
        let wanted = Scenario {
            name: "B".into(),
            ..new.clone()
        };
        assert!(load_scenarios(dir.path()).0.contains(&wanted));
    }
    let file = scenarios_file(
        dir.path(),
        "scenario = [\n {name = 'A'}, # a\n {name = 'B', n = 1}, # b\n]\n",
    );
    save_scenario(dir.path(), &new).unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        saved.starts_with("scenario = [\n {name = 'A'}, # a\n {"),
        "{saved}"
    );
    assert!(
        saved.ends_with("}, # b\n]\n") && saved.contains("n = 1"),
        "{saved}"
    );
}

/// What is added ends its lines as the file does, also after a last line without an end.
#[test]
fn adding_one_keeps_the_line_ends() {
    let dir = tempfile::tempdir().unwrap();
    let new = Scenario {
        name: "New".into(),
        ..scenario(false)
    };
    for text in [KEPT.to_string(), format!("{KEPT}\n")] {
        for end in ["\n", "\r\n"] {
            let before = text.replace('\n', end);
            let file = scenarios_file(dir.path(), &before);
            save_scenario(dir.path(), &new).unwrap();
            let saved = std::fs::read_to_string(&file).unwrap();
            let added = saved.strip_prefix(before.trim_end()).unwrap();
            assert!(
                added.starts_with(&format!("{end}{end}[[scenario]]")),
                "{added:?}"
            );
            assert_eq!(
                saved.matches('\n').count() == saved.matches("\r\n").count(),
                end == "\r\n",
                "{saved:?}"
            );
            assert!(load_scenarios(dir.path()).0.contains(&new));
        }
    }
    // A list in brackets is written anew.
    let file = scenarios_file(dir.path(), "scenario = [\r\n {name = 'A'},\r\n]\r\n");
    save_scenario(dir.path(), &new).unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(saved.matches('\n').count(), saved.matches("\r\n").count());
    assert!(load_scenarios(dir.path()).0.contains(&new));
}
