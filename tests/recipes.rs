use sha2::{Digest, Sha256};
use std::{fs, process::Command};

#[test]
fn isolated_refresh_storage_lists_and_forgets_only_requested_recipe() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ipaly"))
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let first = run(&["refresh-list"]);
    assert!(first.status.success());
    assert_eq!(first.stdout, b"[]\n");
    let root = home
        .path()
        .join("Library/Application Support/IPA Inspect/Recipes");
    let key = Sha256::digest(br#"["phone","org.example"]"#)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let dir = root.join(&key);
    fs::create_dir(&dir).unwrap();
    let recipe = serde_json::json!({"key":key,"bundle_id":"org.example","device":"phone","expires":456,"team":"TEAM123456","options":{"identity":"example","device":"phone","separate":false,"remove_extensions":false,"remove_paths":[],"wifi_refresh":false},"source_digest":"fixture","digest":"fixture","profiles":1,"libraries":[],"paused":true});
    fs::write(dir.join("recipe.json"), recipe.to_string()).unwrap();
    let bad = root.join("a".repeat(64));
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("recipe.json"), b"{").unwrap();
    let list = run(&["refresh-list", "--report"]);
    let mut report: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(report["unreadable"], 1);
    let revision = report["items"][0]
        .as_object_mut()
        .unwrap()
        .remove("revision")
        .unwrap();
    let revision = revision.as_str().unwrap();
    assert_eq!(report["items"], serde_json::json!([recipe]));
    assert!(!run(&["check-due"]).status.success());
    let last: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".last-check.json")).unwrap()).unwrap();
    assert_eq!(last["paused"], 1);
    assert_eq!(last["failed"], 1);
    assert_eq!(fs::read(bad.join("recipe.json")).unwrap(), b"{");
    let mut changed = recipe.clone();
    changed["expires"] = 789.into();
    fs::write(dir.join("recipe.json"), changed.to_string()).unwrap();
    for action in ["forget", "refresh"] {
        let result = run(&[action, &key, "--revision", revision]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("changed"));
        assert!(dir.is_dir());
    }
    fs::write(dir.join("recipe.json"), recipe.to_string()).unwrap();
    assert!(
        !run(&["forget", "../Recipes", "--revision", revision])
            .status
            .success()
    );
    assert!(dir.is_dir());
    assert!(
        run(&["forget", &key, "--revision", revision])
            .status
            .success()
    );
    assert!(!dir.exists());
    assert!(root.exists());
    fs::rename(&root, root.with_extension("backup")).unwrap();
    fs::write(&root, b"blocked").unwrap();
    assert!(!run(&["refresh-list", "--report"]).status.success());
}

#[test]
fn provisioning_refuses_without_approval_before_any_device_access() {
    let result = Command::new(env!("CARGO_BIN_EXE_ipaly"))
        .args([
            "provision",
            "--team",
            "TEAM123456",
            "--device",
            "phone",
            "--bundle-id",
            "org.example",
            "--output",
            "example.mobileprovision",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("approving Xcode"));
}
