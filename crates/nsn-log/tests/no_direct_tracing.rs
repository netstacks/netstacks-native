//! Only `nsn-log` may depend on `tracing`, so every event goes through macros
//! that reject secret-looking field names (`docs/03` §3).

use std::fs;
use std::path::Path;

/// The names listed under `[dependencies]` (not dev- or build-dependencies).
fn runtime_dependencies(manifest: &str) -> Vec<String> {
    let mut in_dependencies = false;
    let mut names = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]";
        } else if in_dependencies && !line.is_empty() && !line.starts_with('#') {
            let name = line
                .split(['=', '.', ' '])
                .next()
                .unwrap_or_default()
                .to_owned();
            names.push(name);
        }
    }
    names
}

#[test]
fn no_other_crate_depends_on_tracing() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut manifests = vec![workspace.join("Cargo.toml")];
    for entry in fs::read_dir(workspace.join("crates")).expect("crates directory") {
        // Skip what is not a crate, such as the `.DS_Store` Finder leaves.
        let manifest = entry.expect("entry").path().join("Cargo.toml");
        if manifest.is_file() {
            manifests.push(manifest);
        }
    }
    let mut checked = 0;
    for manifest in manifests {
        let text = fs::read_to_string(&manifest).expect("manifest");
        let owner = text
            .lines()
            .find_map(|line| line.strip_prefix("name = "))
            .unwrap_or_default()
            .trim_matches('"')
            .to_owned();
        if owner == "nsn-log" {
            continue;
        }
        checked += 1;
        assert!(
            !runtime_dependencies(&text)
                .iter()
                .any(|name| name == "tracing" || name == "tracing-subscriber"),
            "{owner} depends on tracing directly; use nsn_log"
        );
    }
    assert!(checked > 10, "the scan found the workspace's crates");
}
