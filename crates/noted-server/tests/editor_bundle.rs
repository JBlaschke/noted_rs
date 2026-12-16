//! The browser editor is built at refresh time. Cargo checks the shipped bytes without Node.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::Hash;
use noted_server::assets::ASSETS;
use serde_json::Value;

fn tools() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/web-editor")
}

#[test]
fn hashes_cover_the_bundle_and_all_its_sources() {
    let tools = tools();
    let mut expected: BTreeSet<_> = [
        "../../crates/noted-server/assets/editor.js",
        "../../crates/noted-server/assets/editor.js.gz",
        "../../crates/noted-server/assets/editor.js.br",
        "build.mjs",
        "notices.mjs",
        "check-fences.mjs",
        "package.json",
        "package-lock.json",
        "bundled.txt",
        "src/editor.js",
        "src/langs.js",
        "src/vim.js",
        "licenses/two-face/README",
        "licenses/two-face/syntaxes.txt",
        "licenses/two-face/themes.txt",
    ]
    .map(PathBuf::from)
    .into_iter()
    .collect();
    for dir in ["src", "licenses/two-face"] {
        for entry in fs::read_dir(tools.join(dir)).unwrap() {
            expected.insert(Path::new(dir).join(entry.unwrap().file_name()));
        }
    }
    for line in fs::read_to_string(tools.join("bundle.sha256"))
        .unwrap()
        .lines()
    {
        let (hash, file) = line.split_once("  ").unwrap();
        assert!(
            expected.remove(Path::new(file)),
            "unexpected or repeated: {file}"
        );
        assert_eq!(
            Hash::of(&fs::read(tools.join(file)).unwrap()).to_string(),
            hash,
            "{file}"
        );
    }
    assert!(expected.is_empty(), "missing hashes: {expected:?}");
    let asset = ASSETS.iter().find(|a| a.name == "editor.js").unwrap();
    // Measured at 1,027,947 bytes. Allow 10% growth, rounded up to the next 10,000.
    assert!(asset.bytes.len() <= 1_140_000);
    for (ext, bytes) in [
        ("", asset.bytes),
        (".br", asset.br.unwrap()),
        (".gz", asset.gzip.unwrap()),
    ] {
        assert_eq!(
            bytes,
            fs::read(tools.join(format!("../../crates/noted-server/assets/editor.js{ext}")))
                .unwrap()
        );
    }
}

#[test]
fn exact_dependencies_and_bundled_licences_match_the_lockfiles() {
    let tools = tools();
    let read = |f| fs::read_to_string(tools.join(f)).unwrap();
    let package: Value = serde_json::from_str(&read("package.json")).unwrap();
    let lock: Value = serde_json::from_str(&read("package-lock.json")).unwrap();
    assert_eq!(package["private"], true);
    assert_eq!(lock["lockfileVersion"], 3);
    for group in ["dependencies", "devDependencies"] {
        for (name, version) in package[group].as_object().unwrap() {
            let numbers: Vec<_> = version.as_str().unwrap().split('.').collect();
            assert_eq!(numbers.len(), 3, "{name}");
            assert!(
                numbers
                    .iter()
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
                "{name}"
            );
            assert_eq!(
                &lock["packages"][format!("node_modules/{name}")]["version"],
                version
            );
        }
    }
    let notices = read("../../THIRD_PARTY_NOTICES");
    let listing = read("bundled.txt");
    let packages: Vec<_> = listing.lines().collect();
    assert!(!packages.is_empty() && packages.windows(2).all(|w| w[0] < w[1]));
    for line in packages {
        let (name, version) = line.rsplit_once('@').unwrap();
        assert!(name != "esbuild" && !name.starts_with("@esbuild/"));
        let pkg = &lock["packages"][format!("node_modules/{name}")];
        assert_eq!(pkg["version"], version);
        let heading = format!("{line} ({})", pkg["license"].as_str().unwrap());
        assert!(notices.lines().any(|l| l == heading), "missing {heading}");
    }
    let cargo: toml::Table = toml::from_str(&read("../../Cargo.lock")).unwrap();
    let two_face = cargo["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some("two-face"))
        .unwrap();
    let provenance = read("licenses/two-face/README");
    assert!(provenance.contains(&format!(
        "two-face-{}.crate",
        two_face["version"].as_str().unwrap()
    )));
    assert!(provenance.contains(two_face["checksum"].as_str().unwrap()));
    for file in ["README", "syntaxes.txt", "themes.txt"] {
        let text = fs::read_to_string(tools.join("licenses/two-face").join(file)).unwrap();
        assert!(!text.trim().is_empty() && notices.contains(&text));
    }
}

#[test]
fn editor_fences_match_the_shared_language_table_in_order() {
    let source = fs::read_to_string(tools().join("src/langs.js")).unwrap();
    let rows: Vec<_> = source
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("[\""))
        .map(|line| {
            let (columns, _) = line.split_once("],").unwrap();
            serde_json::from_str::<(String, Vec<String>)>(&format!("{columns}]]")).unwrap()
        })
        .collect();
    assert_eq!(rows.len(), noted_highlight::LANGUAGES.len());
    for ((name, aliases), &(expected, other_names)) in rows.iter().zip(noted_highlight::LANGUAGES) {
        assert_eq!(name, expected);
        assert_eq!(aliases, other_names);
    }
}
