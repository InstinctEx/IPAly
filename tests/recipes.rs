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
    let list = run(&["refresh-list"]);
    assert_eq!(
        serde_json::from_slice::<Vec<serde_json::Value>>(&list.stdout).unwrap(),
        [recipe]
    );
    assert!(!run(&["forget", "../Recipes"]).status.success());
    assert!(dir.is_dir());
    assert!(run(&["forget", &key]).status.success());
    assert!(!dir.exists());
    assert!(root.exists());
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
