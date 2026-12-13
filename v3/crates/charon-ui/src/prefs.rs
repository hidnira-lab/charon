//! The window's own settings, in the same `ui.json` v2 wrote, so an update in
//! place keeps them. Read only until Settings exists (F3 stage 5).

use serde_json::Value;
use std::path::PathBuf;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub greeting_name: String,
    pub city: String,
    /// ISO 3166, upper case.
    pub country_code: String,
}

impl Prefs {
    /// A missing, oversized or broken file gives the empty settings.
    pub fn load() -> Self {
        let path = match std::env::var_os("CHARON_UI_JSON") {
            Some(p) => PathBuf::from(p),
            None => match std::env::var_os("APPDATA") {
                Some(root) => PathBuf::from(root).join("Charon").join("ui.json"),
                None => return Self::default(),
            },
        };
        // A file this big is not ours.
        match std::fs::metadata(&path) {
            Ok(m) if m.len() <= 16 * 1024 => {}
            _ => return Self::default(),
        }
        std::fs::read_to_string(&path).map_or_else(|_| Self::default(), |s| Self::parse(&s))
    }

    fn parse(json: &str) -> Self {
        let v: Value = serde_json::from_str(json).unwrap_or_default();
        let text = |key: &str, max: usize| {
            v.get(key)
                .and_then(Value::as_str)
                .filter(|s| s.chars().count() <= max)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            greeting_name: text("greetingName", 80),
            city: text("city", 80),
            country_code: text("countryCode", 2).to_ascii_uppercase(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_v2_wrote_and_shrugs_at_the_rest() {
        let p =
            Prefs::parse(r#"{"format":1,"greetingName":"Sam","city":"Oslo","countryCode":"no"}"#);
        assert_eq!(
            (p.greeting_name.as_str(), p.country_code.as_str()),
            ("Sam", "NO")
        );
        assert_eq!(Prefs::parse("not json"), Prefs::default());
        assert_eq!(
            Prefs::parse(r#"{"city":7,"countryCode":"abc"}"#),
            Prefs::default()
        );
    }
}
