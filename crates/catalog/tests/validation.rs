use oxideshelf_catalog::parse;
use std::path::Path;

#[test]
fn fixture_parses_and_validates() {
    let a = parse(Path::new("../../fixtures/catalog/sample.toml")).unwrap();
    assert_eq!(a.id, "sample");
}
#[test]
fn rejects_unknown_fields() {
    let mut raw = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap();
    raw.push_str("\nunknown = true\n");
    let path = std::env::temp_dir().join("oxideshelf-unknown.toml");
    std::fs::write(&path, raw).unwrap();
    assert!(parse(&path).is_err());
    let _ = std::fs::remove_file(path);
}
