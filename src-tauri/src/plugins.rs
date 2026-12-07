use crate::config::{
    get_instance_bin, get_instance_home, get_instances, split_yaml_top_level_entries, AppPaths,
};
use crate::fs_utils::{desktop_dsh_home, write_utf8_no_bom};
use crate::models::{
    core_profile_bundles, InstanceConfig, PluginItem, PluginMigrationContext, PluginSourceOption,
    PluginTargetOption,
};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Discover both external npm plugins (`dependencies`) and enabled official built-in DSH plugins
/// (`dsh.profile.bundles` minus `dependencies` and core layers).
pub fn get_installed_plugins(home_path: &Path, include_desktop_profile: bool) -> Vec<PluginItem> {
    if home_path.as_os_str().is_empty() {
        return Vec::new();
    }
    let mut pkg_files = vec![home_path.join("profiles").join("web").join("package.json")];
    if include_desktop_profile {
        pkg_files.push(home_path.join("profiles").join("desktop").join("package.json"));
    }

    let mut ext_map: BTreeMap<String, String> = BTreeMap::new();
    let mut bundle_set: HashSet<String> = HashSet::new();
    let mut bundle_order: Vec<String> = Vec::new();

    for pkg_file in pkg_files {
        let Ok(raw) = fs::read_to_string(&pkg_file) else {
            continue;
        };
        let Ok(pkg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        if let Some(bundles) = pkg
            .get("dsh")
            .and_then(|d| d.get("profile"))
            .and_then(|p| p.get("bundles"))
            .and_then(|b| b.as_array())
        {
            for b in bundles {
                if let Some(bn) = b.as_str() {
                    if !bn.is_empty() && bundle_set.insert(bn.to_lowercase()) {
                        bundle_order.push(bn.to_string());
                    }
                }
            }
        }

        if let Some(deps) = pkg.get("dependencies").and_then(|d| d.as_object()) {
            for (k, v) in deps {
                if !k.is_empty() && !ext_map.contains_key(k) {
                    ext_map.insert(k.clone(), v.as_str().unwrap_or("").to_string());
                }
            }
        }
    }

    let core = core_profile_bundles();
    let mut list = Vec::new();

    for (name, spec) in &ext_map {
        list.push(PluginItem {
            name: name.clone(),
            spec: spec.clone(),
            kind: "External".to_string(),
            in_bundles: bundle_set.contains(&name.to_lowercase()),
        });
    }

    for bn in bundle_order {
        if ext_map.contains_key(&bn) {
            continue;
        }
        if core.contains(bn.as_str()) {
            continue;
        }
        list.push(PluginItem {
            name: bn,
            spec: "builtin".to_string(),
            kind: "Builtin".to_string(),
            in_bundles: true,
        });
    }

    list
}

/// Inspect the target instance's dsh package (or source repo) to determine which official built-in
/// bundles are supported in that version.
pub fn get_target_supported_builtins(
    paths: &AppPaths,
    inst: &InstanceConfig,
) -> Option<HashSet<String>> {
    if let Some(ref src_dir) = inst.source {
        let mut set = HashSet::new();
        let src_path = Path::new(src_dir);
        let cli_pkg = src_path.join("apps").join("cli").join("package.json");
        if let Ok(raw) = fs::read_to_string(&cli_pkg) {
            if let Ok(j) = serde_json::from_str::<Value>(&raw) {
                if let Some(deps) = j.get("dependencies").and_then(|d| d.as_object()) {
                    for k in deps.keys() {
                        set.insert(k.to_lowercase());
                    }
                }
            }
        }
        let pkgs_dir = src_path.join("packages");
        if let Ok(entries) = fs::read_dir(&pkgs_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                for candidate in [p.join("package.json")] {
                    if let Ok(raw) = fs::read_to_string(&candidate) {
                        if let Ok(j) = serde_json::from_str::<Value>(&raw) {
                            if let Some(name) = j.get("name").and_then(|v| v.as_str()) {
                                set.insert(name.to_lowercase());
                            }
                        }
                    }
                }
                if let Ok(subs) = fs::read_dir(&p) {
                    for s in subs.flatten() {
                        let pj = s.path().join("package.json");
                        if let Ok(raw) = fs::read_to_string(&pj) {
                            if let Ok(j) = serde_json::from_str::<Value>(&raw) {
                                if let Some(name) = j.get("name").and_then(|v| v.as_str()) {
                                    set.insert(name.to_lowercase());
                                }
                            }
                        }
                    }
                }
            }
        }
        return if set.is_empty() { None } else { Some(set) };
    }

    let bin = get_instance_bin(paths, inst)?;
    let dsh_dir = bin.parent()?.parent()?;
    let dsh_pkg = dsh_dir.join("package.json");
    let raw = fs::read_to_string(&dsh_pkg).ok()?;
    let j: Value = serde_json::from_str(&raw).ok()?;
    let mut set = HashSet::new();
    if let Some(deps) = j.get("dependencies").and_then(|d| d.as_object()) {
        for k in deps.keys() {
            set.insert(k.to_lowercase());
        }
    }
    Some(set)
}

/// Initialize minimal `profiles/web` skeleton so brand-new never-started instances can accept plugins.
pub fn ensure_web_profile_skeleton(home_path: &Path) -> Result<(), String> {
    let prof_dir = home_path.join("profiles").join("web");
    fs::create_dir_all(&prof_dir).map_err(|e| format!("创建 web profile 目录失败: {}", e))?;

    let pkg_file = prof_dir.join("package.json");
    if !pkg_file.is_file() {
        let init_pkg = json!({
            "name": "dsh-profile-web",
            "private": true,
            "dependencies": {},
            "dsh": {
                "profile": {
                    "bundles": ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"]
                }
            }
        });
        let text = format!("{}\n", serde_json::to_string_pretty(&init_pkg).unwrap());
        write_utf8_no_bom(&pkg_file, &text)?;
    }

    let cordis_yml = prof_dir.join("cordis.yml");
    if !cordis_yml.is_file() {
        write_utf8_no_bom(&cordis_yml, "[]\n")?;
    }

    let ws_yml = prof_dir.join("pnpm-workspace.yaml");
    if !ws_yml.is_file() {
        write_utf8_no_bom(
            &ws_yml,
            "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n",
        )?;
    }
    Ok(())
}

pub async fn resolve_plugin_target_spec(
    pkg_name: &str,
    source_spec: &str,
    target_dsh_version: &str,
    match_target_version: bool,
    registry_url: &str,
) -> String {
    let special_re = Regex::new(r"^(link:|file:|workspace:|git\+|https?://)").unwrap();
    if special_re.is_match(source_spec) {
        return source_spec.to_string();
    }
    if !match_target_version {
        return format!("{}@{}", pkg_name, source_spec);
    }
    if pkg_name.starts_with("@deepseek-ai/dsh-")
        && !target_dsh_version.is_empty()
        && target_dsh_version != "source"
    {
        let base = registry_url.trim_end_matches('/');
        let encoded = pkg_name.replace('/', "%2F");
        let url = format!("{}/{}", base, encoded);
        if let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .user_agent("dsh-launcher-rs")
            .build()
        {
            if let Ok(resp) = client.get(&url).send().await {
                if let Ok(meta) = resp.json::<Value>().await {
                    if let Some(versions) = meta.get("versions").and_then(|v| v.as_object()) {
                        if versions.contains_key(target_dsh_version) {
                            return format!("{}@{}", pkg_name, target_dsh_version);
                        }
                        if !source_spec.is_empty() && versions.contains_key(source_spec) {
                            return format!("{}@{}", pkg_name, source_spec);
                        }
                    }
                    if let Some(latest) = meta
                        .get("dist-tags")
                        .and_then(|t| t.get("latest"))
                        .and_then(|v| v.as_str())
                    {
                        return format!("{}@{}", pkg_name, latest);
                    }
                }
            }
        }
    }
    format!("{}@{}", pkg_name, source_spec)
}

pub fn merge_migrated_plugins_config(
    source_home: &Path,
    target_home: &Path,
    external_names: &[String],
    builtin_names: &[String],
    sync_patch_config: bool,
    source_is_desktop: bool,
) -> Result<(), String> {
    ensure_web_profile_skeleton(target_home)?;
    let dst_pkg_file = target_home.join("profiles").join("web").join("package.json");
    if dst_pkg_file.is_file() {
        let mut src_bundles: HashSet<String> = HashSet::new();
        let mut src_pkg_files = vec![source_home.join("profiles").join("web").join("package.json")];
        if source_is_desktop {
            src_pkg_files.push(
                source_home
                    .join("profiles")
                    .join("desktop")
                    .join("package.json"),
            );
        }
        for sp in src_pkg_files {
            if let Ok(raw) = fs::read_to_string(&sp) {
                if let Ok(src_pkg) = serde_json::from_str::<Value>(&raw) {
                    if let Some(arr) = src_pkg
                        .get("dsh")
                        .and_then(|d| d.get("profile"))
                        .and_then(|p| p.get("bundles"))
                        .and_then(|b| b.as_array())
                    {
                        for b in arr {
                            if let Some(s) = b.as_str() {
                                src_bundles.insert(s.to_lowercase());
                            }
                        }
                    }
                }
            }
        }

        if let Ok(raw) = fs::read_to_string(&dst_pkg_file) {
            if let Ok(mut dst_pkg) = serde_json::from_str::<Value>(&raw) {
                if !dst_pkg.is_object() {
                    dst_pkg = Value::Object(Map::new());
                }
                let root_obj = dst_pkg.as_object_mut().unwrap();
                let dsh_obj = root_obj
                    .entry("dsh")
                    .or_insert_with(|| Value::Object(Map::new()));
                if !dsh_obj.is_object() {
                    *dsh_obj = Value::Object(Map::new());
                }
                let profile_obj = dsh_obj
                    .as_object_mut()
                    .unwrap()
                    .entry("profile")
                    .or_insert_with(|| Value::Object(Map::new()));
                if !profile_obj.is_object() {
                    *profile_obj = Value::Object(Map::new());
                }
                let bundles_val = profile_obj
                    .as_object_mut()
                    .unwrap()
                    .entry("bundles")
                    .or_insert_with(|| {
                        json!(["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"])
                    });
                if !bundles_val.is_array() {
                    *bundles_val = json!(["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"]);
                }
                let cur_bundles = bundles_val.as_array_mut().unwrap();
                let mut cur_lower: HashSet<String> = cur_bundles
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_lowercase()))
                    .collect();

                let mut changed = false;
                for name in external_names {
                    if name.is_empty() {
                        continue;
                    }
                    let low = name.to_lowercase();
                    let should_enable = src_bundles.is_empty() || src_bundles.contains(&low);
                    if should_enable && cur_lower.insert(low) {
                        cur_bundles.push(Value::String(name.clone()));
                        changed = true;
                    }
                }
                for bname in builtin_names {
                    if bname.is_empty() {
                        continue;
                    }
                    let low = bname.to_lowercase();
                    if cur_lower.insert(low) {
                        cur_bundles.push(Value::String(bname.clone()));
                        changed = true;
                    }
                }
                if changed {
                    let out = format!("{}\n", serde_json::to_string_pretty(&dst_pkg).unwrap());
                    write_utf8_no_bom(&dst_pkg_file, &out)?;
                }
            }
        }
    }

    if !sync_patch_config {
        return Ok(());
    }

    let mut src_patch = source_home
        .join("profiles")
        .join("web")
        .join("cordis.patch.yml");
    if source_is_desktop && !src_patch.is_file() {
        src_patch = source_home
            .join("profiles")
            .join("desktop")
            .join("cordis.patch.yml");
    }
    let Ok(src_raw) = fs::read_to_string(&src_patch) else {
        return Ok(());
    };

    let skip_re = Regex::new(
        r"^(llm-|agent-default-model$|subagent-model-selection-settings$|locale$|ui-theme$|ui-chat$|ui-settings|permission$|agent-preset-registry$)",
    )
    .unwrap();
    let src_parsed = split_yaml_top_level_entries(&src_raw);
    let custom_entries: Vec<_> = src_parsed
        .entries
        .into_iter()
        .filter(|e| e.id.is_empty() || !skip_re.is_match(&e.id))
        .collect();
    if custom_entries.is_empty() {
        return Ok(());
    }

    let dst_patch = target_home
        .join("profiles")
        .join("web")
        .join("cordis.patch.yml");
    let (dst_header, dst_entries) = if let Ok(dst_raw) = fs::read_to_string(&dst_patch) {
        let p = split_yaml_top_level_entries(&dst_raw);
        (p.header, p.entries)
    } else {
        (src_parsed.header, Vec::new())
    };

    let existing_ids: HashSet<String> = dst_entries
        .iter()
        .filter(|e| !e.id.is_empty())
        .map(|e| e.id.clone())
        .collect();
    let existing_text: HashSet<String> = dst_entries
        .iter()
        .map(|e| e.lines.join("\n").trim().to_string())
        .collect();

    let mut added = Vec::new();
    for e in custom_entries {
        if !e.id.is_empty() && existing_ids.contains(&e.id) {
            continue;
        }
        let raw = e.lines.join("\n").trim().to_string();
        if existing_text.contains(&raw) {
            continue;
        }
        added.push(e);
    }
    if added.is_empty() {
        return Ok(());
    }

    let mut out_lines = Vec::new();
    out_lines.extend(dst_header);
    for e in dst_entries {
        out_lines.extend(e.lines);
    }
    for e in added {
        out_lines.extend(e.lines);
    }
    let content = format!("{}\n", out_lines.join("\n"));
    write_utf8_no_bom(&dst_patch, &content)?;
    Ok(())
}

pub fn format_plugin_count_summary(plugins: &[PluginItem]) -> String {
    let ext_cnt = plugins.iter().filter(|p| p.kind == "External").count();
    let bi_cnt = plugins.iter().filter(|p| p.kind == "Builtin").count();
    if ext_cnt > 0 && bi_cnt > 0 {
        format!("{} 外部 / {} 官方", ext_cnt, bi_cnt)
    } else if ext_cnt > 0 {
        format!("{} 个外部插件", ext_cnt)
    } else if bi_cnt > 0 {
        format!("{} 个官方插件", bi_cnt)
    } else {
        "0 个插件".to_string()
    }
}

pub fn build_migration_context(paths: &AppPaths) -> PluginMigrationContext {
    let instances = get_instances(paths);
    let desktop_home = desktop_dsh_home();
    let desktop_plugins = get_installed_plugins(&desktop_home, true);

    let mut sources = Vec::new();
    let mut targets = Vec::new();

    for inst in &instances {
        let hp = get_instance_home(paths, inst);
        let pl = get_installed_plugins(&hp, false);
        let summary = format_plugin_count_summary(&pl);
        let hp_str = hp.to_string_lossy().to_string();

        sources.push(PluginSourceOption {
            key: inst.name.clone(),
            label: format!("{}  ({} · {})", inst.name, inst.dsh_version, summary),
            home_path: hp_str.clone(),
            version: inst.dsh_version.clone(),
            plugins: pl.clone(),
            is_desktop: false,
        });

        let supported = get_target_supported_builtins(paths, inst)
            .map(|s| s.into_iter().collect::<Vec<String>>());

        targets.push(PluginTargetOption {
            key: inst.name.clone(),
            label: format!(
                "{}  (dsh {} · 已有 {})",
                inst.name, inst.dsh_version, summary
            ),
            home_path: hp_str,
            version: inst.dsh_version.clone(),
            plugins: pl,
            supported_builtins: supported,
            is_source: inst.source.is_some(),
        });
    }

    if !desktop_plugins.is_empty() {
        let summary = format_plugin_count_summary(&desktop_plugins);
        sources.push(PluginSourceOption {
            key: "__desktop__".to_string(),
            label: format!("桌面端 ~/.dsh  ({})", summary),
            home_path: desktop_home.to_string_lossy().to_string(),
            version: String::new(),
            plugins: desktop_plugins,
            is_desktop: true,
        });
    }

    PluginMigrationContext { sources, targets }
}

pub fn resolve_source_home_by_key(paths: &AppPaths, key: &str) -> Option<(PathBuf, bool)> {
    if key == "__desktop__" {
        return Some((desktop_dsh_home(), true));
    }
    let inst = get_instances(paths)
        .into_iter()
        .find(|i| i.name == key)?;
    Some((get_instance_home(paths, &inst), false))
}
