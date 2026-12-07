use dsh_launcher_rs_lib::config::{
    merge_workspace_file, split_yaml_top_level_entries, AppPaths,
};
use dsh_launcher_rs_lib::fs_utils::{
    format_size, get_dirs_size, is_reparse_point, link_shared_directory, safe_delete_tree,
    unlink_directory_junction, write_utf8_no_bom,
};
use dsh_launcher_rs_lib::models::InstanceConfig;
use dsh_launcher_rs_lib::node_env::parse_semver_key;
use dsh_launcher_rs_lib::plugins::{
    ensure_web_profile_skeleton, get_installed_plugins, get_target_supported_builtins,
    merge_migrated_plugins_config,
};
use dsh_launcher_rs_lib::updater::is_newer_version;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dsh-rs-test-{}-{}",
        tag,
        &Uuid::new_v4().simple().to_string()[..8]
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_yaml_split_preserves_ids_and_blocks() {
    let raw = "# comment\n- id: llm-openai\n  model: gpt-4o\n- id: custom-plugin\n  enabled: true\n- id: agent-default-model\n  value: deepseek\n";
    let parsed = split_yaml_top_level_entries(raw);
    assert_eq!(parsed.header, vec!["# comment"]);
    assert_eq!(parsed.entries.len(), 3);
    assert_eq!(parsed.entries[0].id, "llm-openai");
    assert_eq!(parsed.entries[1].id, "custom-plugin");
    assert_eq!(parsed.entries[2].id, "agent-default-model");
}

#[test]
fn test_safe_delete_never_follows_junction() {
    let base = make_temp_dir("junction");
    let shared_target = base.join("shared-desktop-data");
    fs::create_dir_all(&shared_target).unwrap();
    let precious = shared_target.join("precious.txt");
    write_utf8_no_bom(&precious, "DO_NOT_DELETE").unwrap();

    let inst_home = base.join("instance-home");
    fs::create_dir_all(&inst_home).unwrap();
    let link = inst_home.join("storages");
    link_shared_directory(&link, &shared_target, None);
    assert!(is_reparse_point(&link));

    // Size computation must skip junction
    let size = get_dirs_size(&[inst_home.clone()]);
    assert_eq!(size, 0);

    // Safe delete must remove inst_home & junction without touching shared_target
    safe_delete_tree(&inst_home).unwrap();
    assert!(!inst_home.exists());
    assert!(precious.is_file());
    assert_eq!(fs::read_to_string(&precious).unwrap(), "DO_NOT_DELETE");

    let _ = safe_delete_tree(&base);
}

#[test]
fn test_unlink_junction_keeps_target() {
    let base = make_temp_dir("unlink");
    let target = base.join("target");
    let link = base.join("link");
    fs::create_dir_all(&target).unwrap();
    write_utf8_no_bom(&target.join("keep.txt"), "ok").unwrap();
    link_shared_directory(&link, &target, None);
    assert!(is_reparse_point(&link));
    unlink_directory_junction(&link);
    assert!(!link.exists());
    assert!(target.join("keep.txt").is_file());
    let _ = safe_delete_tree(&base);
}

#[test]
fn test_builtin_and_external_plugin_migration() {
    let base = make_temp_dir("plugins");
    let src_home = base.join("src-home");
    let dst_home = base.join("dst-home");
    fs::create_dir_all(src_home.join("profiles").join("web")).unwrap();
    fs::create_dir_all(&dst_home).unwrap();

    let src_pkg = r#"{
  "name": "dsh-profile-web",
  "private": true,
  "dependencies": {
    "my-ext-plugin": "1.2.3"
  },
  "dsh": {
    "profile": {
      "bundles": [
        "@deepseek-ai/dsh-base",
        "@deepseek-ai/dsh-web-app",
        "my-ext-plugin",
        "@deepseek-ai/dsh-experimental-terminal-bundle",
        "@deepseek-ai/dsh-timeline"
      ]
    }
  }
}"#;
    write_utf8_no_bom(&src_home.join("profiles").join("web").join("package.json"), src_pkg).unwrap();
    write_utf8_no_bom(
        &src_home.join("profiles").join("web").join("cordis.patch.yml"),
        "- id: llm-deepseek\n  key: secret\n- id: my-custom-ext\n  foo: bar\n",
    )
    .unwrap();

    let discovered = get_installed_plugins(&src_home, false);
    assert_eq!(discovered.len(), 3);
    assert_eq!(discovered[0].kind, "External");
    assert_eq!(discovered[0].name, "my-ext-plugin");
    assert_eq!(discovered[1].kind, "Builtin");
    assert_eq!(discovered[1].name, "@deepseek-ai/dsh-experimental-terminal-bundle");
    assert_eq!(discovered[2].kind, "Builtin");
    assert_eq!(discovered[2].name, "@deepseek-ai/dsh-timeline");

    // Simulate a target version supporting only terminal-bundle (not timeline)
    let paths = AppPaths {
        install_root: base.clone(),
        data_root: base.clone(),
        settings_path: base.join("settings.json"),
        versions_root: base.join("versions"),
        instances_root: base.join("instances"),
        logs_root: base.join("logs"),
        trash_root: base.join(".trash"),
        shared_home: base.join("shared-home"),
        shared_workspaces: base.join("shared-workspaces"),
        shared_sessions: base.join("shared-sessions"),
    };
    let ver_dsh = paths
        .versions_root
        .join("0.2.2-rc.5")
        .join("node_modules")
        .join("@deepseek-ai")
        .join("dsh");
    fs::create_dir_all(ver_dsh.join("lib")).unwrap();
    write_utf8_no_bom(&ver_dsh.join("lib").join("bin.js"), "// bin").unwrap();
    write_utf8_no_bom(
        &ver_dsh.join("package.json"),
        r#"{"name":"@deepseek-ai/dsh","version":"0.2.2-rc.5","dependencies":{"@deepseek-ai/dsh-experimental-terminal-bundle":"0.2.2-rc.5"}}"#,
    )
    .unwrap();

    let target_inst = InstanceConfig {
        name: "t1".into(),
        dsh_version: "0.2.2-rc.5".into(),
        port: 8890,
        cwd: String::new(),
        notes: String::new(),
        bin: None,
        source: None,
        node_path: None,
        home_mode: None,
        share_home: None,
        dir: String::new(),
    };
    let supported = get_target_supported_builtins(&paths, &target_inst).unwrap();
    assert!(supported.contains("@deepseek-ai/dsh-experimental-terminal-bundle"));
    assert!(!supported.contains("@deepseek-ai/dsh-timeline"));

    // Fast path: merge official built-in plugin to a brand-new empty target home
    merge_migrated_plugins_config(
        &src_home,
        &dst_home,
        &[],
        &["@deepseek-ai/dsh-experimental-terminal-bundle".to_string()],
        true,
        false,
    )
    .unwrap();

    let dst_pkg_raw = fs::read_to_string(dst_home.join("profiles").join("web").join("package.json")).unwrap();
    let dst_pkg: Value = serde_json::from_str(&dst_pkg_raw).unwrap();
    let bundles = dst_pkg["dsh"]["profile"]["bundles"].as_array().unwrap();
    assert_eq!(bundles.len(), 3);
    assert!(bundles.iter().any(|b| b.as_str() == Some("@deepseek-ai/dsh-experimental-terminal-bundle")));

    let dst_patch = fs::read_to_string(dst_home.join("profiles").join("web").join("cordis.patch.yml")).unwrap();
    assert!(dst_patch.contains("my-custom-ext"));
    assert!(!dst_patch.contains("llm-deepseek"));

    // Verify skeleton files created
    assert!(dst_home.join("profiles").join("web").join("cordis.yml").is_file());
    assert!(dst_home.join("profiles").join("web").join("pnpm-workspace.yaml").is_file());

    // Idempotent skeleton call
    ensure_web_profile_skeleton(&dst_home).unwrap();
    let _ = safe_delete_tree(&base);
}

#[test]
fn test_workspace_merge_and_helpers() {
    let base = make_temp_dir("ws");
    let src = base.join("src.json");
    let dst = base.join("dst.json");
    write_utf8_no_bom(
        &dst,
        r#"{"global":{"workspaceIds":["w1"]},"tables":{"workspaces":{"w1":{"name":"one"}}}}"#,
    )
    .unwrap();
    write_utf8_no_bom(
        &src,
        r#"{"global":{"workspaceIds":["w1","w2"]},"tables":{"workspaces":{"w1":{"name":"dup"},"w2":{"name":"two"}}}}"#,
    )
    .unwrap();
    merge_workspace_file(&src, &dst);
    let merged: Value = serde_json::from_str(&fs::read_to_string(&dst).unwrap()).unwrap();
    assert_eq!(merged["tables"]["workspaces"]["w1"]["name"], "one");
    assert_eq!(merged["tables"]["workspaces"]["w2"]["name"], "two");
    assert_eq!(merged["global"]["workspaceIds"].as_array().unwrap().len(), 2);

    assert_eq!(parse_semver_key("v26.14.0"), (26, 14, 0));
    assert!(is_newer_version("v3.5.0", "1.0.0"));
    assert!(!is_newer_version("v1.0.0", "1.0.0"));
    assert_eq!(format_size(1536), "2 KB");

    let home = dsh_launcher_rs_lib::fs_utils::user_home_dir();
    assert!(home.is_dir());

    let mut paths = AppPaths {
        install_root: base.clone(),
        data_root: base.join("data"),
        settings_path: base.join("data").join("settings.json"),
        versions_root: base.join("data").join("versions"),
        instances_root: base.join("data").join("instances"),
        logs_root: base.join("data").join("logs"),
        trash_root: base.join("data").join(".trash"),
        shared_home: base.join("data").join("shared-home"),
        shared_workspaces: base.join("data").join("shared-workspaces"),
        shared_sessions: base.join("data").join("shared-sessions"),
    };
    assert!(paths.is_versions_in_app_dir());
    paths.apply_versions_dir(&paths.app_versions_dir().to_string_lossy().to_string());
    assert!(paths.is_versions_in_app_dir());
    assert_eq!(paths.versions_root, base.join("versions"));

    let _ = safe_delete_tree(&base);
}
