#[test]
fn optimized_highlighting_dependencies() {
    let manifest: toml::Table = toml::from_str(include_str!("../../../Cargo.toml")).unwrap();
    let packages = manifest["profile"]["dev"]["package"].as_table().unwrap();
    for name in [
        "syntect",
        "two-face",
        "fancy-regex",
        "regex-automata",
        "regex-syntax",
        "aho-corasick",
        "bit-set",
        "bit-vec",
    ] {
        assert_eq!(
            packages
                .get(name)
                .and_then(|v| v.get("opt-level"))
                .and_then(toml::Value::as_integer),
            Some(3),
            "{name}"
        );
    }
}
