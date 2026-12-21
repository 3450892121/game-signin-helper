use regex::{Captures, Regex};
use std::sync::LazyLock;
static KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)token|cookie|stoken|ltoken|mid|secret|passwo?rd|authorization|auth|session|ticket|sign").unwrap()
});
static JSON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"("(?:[^"\\]|\\.)*?")(\s*:\s*")((?:[^"\\]|\\.)*?)(")"#).unwrap());
static QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)([?&](?:token|stoken|ltoken|mid|cookie|access_token|refresh_token|auth|authorization|sign|ticket|session)[a-z_]*=)[^&\s"'<]+"#).unwrap()
});
static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}").unwrap()
});
static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)\b[0-9a-f]{32,}\b").unwrap());
pub fn redact(input: &str) -> String {
    let j = JSON.replace_all(input, |cap: &Captures| {
        if KEY.is_match(&cap[1]) {
            format!("{}{}***\"", &cap[1], &cap[2])
        } else {
            cap[0].to_string()
        }
    });
    let q = QUERY.replace_all(&j, "$1***");
    let t = JWT.replace_all(&q, "***JWT***");
    HEX.replace_all(&t, "***").into_owned()
}
pub fn mask_id(x: &str) -> String {
    let a: Vec<char> = x.chars().collect();
    match a.len() {
        0 => String::new(),
        1..=4 => "***".into(),
        n => format!("{}{}****{}{}", a[0], a[1], a[n - 2], a[n - 1]),
    }
}
pub fn mask_mobile(x: &str) -> String {
    if x.is_empty() {
        "(未填写)".into()
    } else if x.len() == 11 && x.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}****{}", &x[..3], &x[7..])
    } else {
        x.into()
    }
}
#[test]
fn four_rules() {
    assert_eq!(
        redact(
            r#"{"accessToken":"abc\"def","x":"y"} ?auth_key=a&foo=b eyJabcdefgh.abcdefgh.abcdefgh 0123456789abcdef0123456789abcdef"#
        ),
        r#"{"accessToken":"***","x":"y"} ?auth_key=***&foo=b ***JWT*** ***"#
    );
    assert_eq!(mask_id("abcdef"), "ab****ef");
    assert_eq!(mask_mobile(&"0".repeat(11)), "000****0000");
}
