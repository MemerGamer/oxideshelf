use oxideshelf_catalog::{
    parse, validate, Account, Arch, Category, Install, InstallKind, Signature, Status,
};
use std::path::Path;
fn sample() -> oxideshelf_catalog::App {
    parse(Path::new("../../fixtures/catalog/sample.toml")).unwrap()
}
#[test]
fn valid_fixture() {
    let a = sample();
    assert_eq!(a.id, "sample");
    assert_eq!(a.category, Category::Chat);
}
#[test]
fn rejects_unknown_fields() {
    let raw = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap()
        + "\nunknown = true\n";
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sample.toml");
    std::fs::write(&p, raw).unwrap();
    assert!(parse(&p).is_err());
}
#[test]
fn each_validation_has_good_and_bad_case() {
    let a = sample();
    assert!(validate(&a, "sample").is_ok());
    let mut b = a.clone();
    b.id = "BAD".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.replaces.clear();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.summary = "x".repeat(120);
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.license = "not-a-license".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.repo = "owner/name/extra".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.homepage = Some("http://example.org".into());
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.checked = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.status_reason = " ".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install.clear();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install[0].asset = Some("unanchored".into());
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install[0] = Install {
        kind: InstallKind::Aur,
        arch: Arch::Any,
        asset: Some("^x$".into()),
        package: Some("pkg".into()),
    };
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.verify.signature = Signature::Gpg;
    b.verify.signature_note.clear();
    assert!(validate(&b, "sample").is_err());
    b.verify.signature_note = "key source".into();
    assert!(validate(&b, "sample").is_ok());
    let mut b = a.clone();
    b.verify.signature = Signature::None;
    b.verify.signature_note = "note".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.category = Category::Office;
    b.status = Status::Usable;
    b.account = Account::Required;
    assert!(validate(&b, "sample").is_ok());
}
#[test]
fn rejects_bad_enum_values() {
    let source = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap();
    for (from, to) in [
        ("category = \"chat\"", "category = \"invalid\""),
        ("status = \"early\"", "status = \"invalid\""),
        ("account = \"optional\"", "account = \"invalid\""),
        ("signature = \"gpg\"", "signature = \"invalid\""),
        ("kind = \"appimage\"", "kind = \"invalid\""),
        ("arch = \"x86_64\"", "arch = \"invalid\""),
    ] {
        let raw = source.replace(from, to);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sample.toml");
        std::fs::write(&p, raw).unwrap();
        assert!(parse(&p).is_err(), "accepted invalid value {to}");
    }
}
