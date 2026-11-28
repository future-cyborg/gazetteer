//! Guards against drift between the `default = [...]` feature lists in
//! `gazetteer-core/Cargo.toml` and `gazetteer-cli/Cargo.toml`.
//!
//! Cargo cannot let one crate inherit another crate's feature list as its own
//! named features, so the two lists are maintained by hand. This test reads
//! both manifests and fails if they name different language features.

use std::collections::BTreeSet;

const CORE_MANIFEST: &str = include_str!("../../gazetteer-core/Cargo.toml");
const CLI_MANIFEST: &str = include_str!("../../gazetteer-cli/Cargo.toml");

/// Extract the feature names listed in the `default = [ ... ]` array of a
/// Cargo manifest. Each entry is expected to be a quoted string on its own
/// line; trailing `#` comments are ignored.
fn default_features(manifest: &str, crate_name: &str) -> BTreeSet<String> {
    let mut lines = manifest.lines().map(str::trim);

    let found = lines.by_ref().any(|line| line == "default = [");
    assert!(
        found,
        "{crate_name}/Cargo.toml has no `default = [` feature array"
    );

    let mut features = BTreeSet::new();
    for line in lines {
        if line.starts_with(']') {
            return features;
        }
        let content = line.split('#').next().unwrap_or("");
        for name in content.split('"').skip(1).step_by(2) {
            features.insert(name.to_string());
        }
    }
    panic!("{crate_name}/Cargo.toml: `default = [` array is never closed");
}

#[test]
fn core_and_cli_default_feature_lists_match() {
    let core = default_features(CORE_MANIFEST, "gazetteer-core");
    let cli = default_features(CLI_MANIFEST, "gazetteer-cli");

    assert!(
        !core.is_empty(),
        "gazetteer-core default feature list parsed as empty"
    );

    let only_in_core: Vec<&String> = core.difference(&cli).collect();
    let only_in_cli: Vec<&String> = cli.difference(&core).collect();

    assert!(
        only_in_core.is_empty() && only_in_cli.is_empty(),
        "default feature lists diverged between gazetteer-core and gazetteer-cli.\n  \
         only in gazetteer-core/Cargo.toml: {only_in_core:?}\n  \
         only in gazetteer-cli/Cargo.toml:  {only_in_cli:?}\n\
         Both `default = [...]` lists must name the same language features; \
         update the other crate's list to match."
    );
}
