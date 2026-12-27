use ipaly::{Mode, inspect, plan};
use std::{
    fs,
    io::{Cursor, Write},
    process::Command,
};
use zip::{ZipWriter, write::SimpleFileOptions};

const MAIN: &str = "Payload/A.app/Info.plist";
fn metadata(name: &str, id: Option<&str>, binary: bool) -> Vec<u8> {
    let mut dict = plist::Dictionary::new();
    for (key, value) in [
        ("CFBundleDisplayName", name),
        ("CFBundleShortVersionString", "1.2"),
        ("MinimumOSVersion", "16.0"),
    ] {
        dict.insert(key.into(), value.into());
    }
    if let Some(id) = id {
        dict.insert("CFBundleIdentifier".into(), id.into());
    }
    let mut bytes = vec![];
    let value = plist::Value::Dictionary(dict);
    if binary {
        value.to_writer_binary(&mut bytes).unwrap()
    } else {
        value.to_writer_xml(&mut bytes).unwrap()
    }
    bytes
}
fn archive(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in entries {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}
fn sample() -> Vec<u8> {
    archive(&[
        (MAIN, metadata("Example", Some("org.example.app"), false)),
        (
            "Payload/A.app/PlugIns/Widget.appex/Info.plist",
            metadata("Widget", Some("org.example.app.widget"), true),
        ),
        (
            "Payload/A.app/PlugIns/Share.appex/Info.plist",
            metadata("Share", Some("org.example.app.share"), false),
        ),
        ("Payload/A.app/Frameworks/F.framework/F", vec![]),
        ("Payload/A.app/Frameworks/lib.dylib", vec![]),
    ])
}
#[test]
fn preview_both_policies() {
    let inv = inspect(Cursor::new(sample())).unwrap();
    assert_eq!(inv.app.info.version.as_deref(), Some("1.2"));
    assert_eq!(inv.app.info.minimum_os.as_deref(), Some("16.0"));
    assert_eq!(
        inv.extensions.iter().map(|b| b.label()).collect::<Vec<_>>(),
        ["Share", "Widget"]
    );
    assert_eq!((inv.frameworks.len(), inv.libraries.len()), (1, 1));
    let p = plan(&inv, Mode::default());
    assert_eq!(p.ids_requested, ["org.example.app"]);
    assert_eq!(p.new_registrations_max, Some(1));
    assert_eq!(p.warnings.len(), 2);
    let p = plan(&inv, Mode::SeparateProfiles);
    assert_eq!(
        p.ids_requested,
        [
            "org.example.app",
            "org.example.app.share",
            "org.example.app.widget"
        ]
    );
    assert_eq!(p.new_registrations_max, Some(3));
    assert_eq!(p.remaining_capacity, None);
}
#[test]
fn missing_id_does_not_imply_zero_cost() {
    let inv = inspect(Cursor::new(archive(&[(MAIN, metadata("App", None, true))]))).unwrap();
    assert!(inv.extensions.is_empty());
    assert!(!inv.warnings.is_empty());
    assert_eq!(plan(&inv, Mode::MainOnly).new_registrations_max, None);
}
#[test]
fn unsupported_components_do_not_cost_ids() {
    let inv = inspect(Cursor::new(archive(&[
        (MAIN, metadata("App", Some("a.b"), true)),
        ("Payload/A.app/Watch/W.app/file", vec![]),
        ("Payload/A.app/PlugIns/X.foo/code", vec![]),
    ])))
    .unwrap();
    assert_eq!((inv.unknown.len(), inv.nested_apps.len()), (1, 1));
    assert_eq!(plan(&inv, Mode::SeparateProfiles).ids_requested, ["a.b"]);
}
#[test]
fn invalid_archives() {
    assert!(inspect(Cursor::new(b"oops")).is_err());
    for data in [b"bad plist".to_vec(), vec![0; 1024 * 1024 + 1]] {
        assert!(inspect(Cursor::new(archive(&[(MAIN, data)]))).is_err());
    }
    for name in [
        "Payload/B.app/file",
        "../evil",
        "/absolute",
        "a//b",
        "a/./b",
        "a\\b",
        "Payload/A.app/INFO.plist",
        "Payload/A.app/Info.plist/file",
        "Payload/A.app",
    ] {
        let bytes = archive(&[(MAIN, metadata("A", Some("a"), false)), (name, vec![])]);
        assert!(inspect(Cursor::new(bytes)).is_err(), "{name}");
    }
}
#[test]
fn duplicate_names() {
    let mut data = archive(&[
        (MAIN, metadata("App", Some("a"), true)),
        ("one", vec![]),
        ("two", vec![]),
    ]);
    for i in 0..data.len() - 2 {
        if &data[i..i + 3] == b"two" {
            data[i..i + 3].copy_from_slice(b"one")
        }
    }
    assert!(inspect(Cursor::new(data)).is_err());
}
#[test]
fn cli_preserves_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.ipa");
    let data = sample();
    fs::write(&path, &data).unwrap();
    for (command, args, count) in [
        ("inspect", vec![], 0),
        ("plan", vec![], 1),
        ("plan", vec!["--mode", "main-only", "--json"], 1),
        ("plan", vec!["--mode", "separate-profiles", "--json"], 3),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ipaly"))
            .arg(command)
            .arg(&path)
            .args(&args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        if args.is_empty() {
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.contains("Example (org.example.app)"));
            if count == 1 {
                assert!(text.contains("0–1"))
            }
        } else {
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(
                json["plan"]["ids_requested"].as_array().unwrap().len(),
                count
            );
        }
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}

#[test]
fn rejects_deeply_nested_unknown_fields() {
    let xml = format!(
        "<plist><dict><key>other</key>{}{}</dict></plist>",
        "<array>".repeat(80),
        "</array>".repeat(80)
    );
    let err = inspect(Cursor::new(archive(&[(MAIN, xml.into_bytes())]))).unwrap_err();
    assert!(err.to_string().contains("complexity"), "{err}");
}

#[test]
fn duplicate_identifiers_make_separate_estimate_incomplete() {
    let inv = inspect(Cursor::new(archive(&[
        (MAIN, metadata("A", Some("a.b"), true)),
        (
            "Payload/A.app/PlugIns/F.appex/Info.plist",
            metadata("F", Some("a.b"), true),
        ),
    ])))
    .unwrap();
    assert_eq!(
        plan(&inv, Mode::SeparateProfiles).new_registrations_max,
        None
    );
    assert_eq!(plan(&inv, Mode::MainOnly).new_registrations_max, Some(1));
}

#[test]
fn camera_extension_is_planned_only_in_a_direct_extension_folder() {
    let camera = "Payload/A.app/Extensions/LockScreenCamera.appex";
    let data = archive(&[
        (MAIN, metadata("Example", Some("org.example.app"), false)),
        (
            &format!("{camera}/Info.plist"),
            metadata("Camera", Some("org.example.app.camera"), true),
        ),
        (
            "Payload/A.app/PlugIns/Share.appex/Info.plist",
            metadata("Share", Some("org.example.app.share"), false),
        ),
    ]);
    let inv = inspect(Cursor::new(data)).unwrap();
    assert!(inv.unknown.is_empty());
    assert_eq!(inv.extensions.len(), 2);
    let main = plan(&inv, Mode::MainOnly);
    assert_eq!(main.ids_requested, ["org.example.app"]);
    assert!(main.profile_warning_paths.values().any(|p| p == camera));
    let separate = plan(&inv, Mode::SeparateProfiles);
    assert_eq!(separate.new_registrations_max, Some(3));
    assert!(
        separate
            .ids_requested
            .iter()
            .any(|id| id == "org.example.app.camera")
    );

    let data = archive(&[
        (MAIN, metadata("Example", Some("org.example.app"), false)),
        (
            "Payload/A.app/Resources/Extensions/Nested.appex/Info.plist",
            vec![],
        ),
        ("Payload/A.app/Extensions/Unknown.bundle/code", vec![]),
    ]);
    let inv = inspect(Cursor::new(data)).unwrap();
    assert!(inv.extensions.is_empty());
    assert_eq!(inv.unknown.len(), 2);
}

#[test]
fn same_path_replacements_stop_before_account_access() {
    let dir = tempfile::tempdir().unwrap();
    let ipa = dir.path().join("app.ipa");
    let lib = dir.path().join("Example.dylib");
    let original = sample();
    fs::write(&ipa, &original).unwrap();
    fs::write(&lib, b"one").unwrap();
    let (_, inspected) = ipaly::workflow::inspect_snapshot(&ipa).unwrap();
    let libraries = ipaly::workflow::library_digests(std::slice::from_ref(&lib)).unwrap();
    let rejected = || {
        for action in ["resolve", "prepare"] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ipaly"));
            command
                .env("HOME", dir.path())
                .args(["account", action])
                .arg(&ipa)
                .args([
                    "--team",
                    "TEST",
                    "--device",
                    "fixture",
                    "--adapt",
                    "--library",
                ])
                .arg(&lib)
                .args(["--inspected", &inspected, "--inspected", &libraries[0]]);
            if action == "prepare" {
                command.args(["--confirm", "old"]);
            }
            let output = command.output().unwrap();
            assert!(!output.status.success());
            let text = String::from_utf8_lossy(&output.stderr);
            assert!(text.contains("selected libraries changed"), "{text}");
        }
    };
    fs::write(&lib, b"two").unwrap();
    rejected();
    fs::write(&lib, b"one").unwrap();
    fs::write(
        &ipa,
        archive(&[(MAIN, metadata("Example", Some("org.example.app"), false))]),
    )
    .unwrap();
    rejected();
}
