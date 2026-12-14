//! The window's own settings, in the same `ui.json` v2 wrote, so an update in
//! place keeps them. Keys this version does not know are written back as they
//! were.

use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Language {
    #[default]
    System,
    En,
    Id,
    Zh,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub language: Language,
    pub greeting_name: String,
    pub detect_city: bool,
    pub city: String,
    /// ISO 3166, upper case.
    pub country_code: String,
    /// Stops the moving light and the scene animation.
    pub reduce_effects: bool,
    /// The first run was finished, or there was nothing for it to do.
    pub setup_done: bool,
    /// Where it is written. `None` keeps it in memory, as tests do.
    path: Option<PathBuf>,
    rest: Map<String, Value>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            language: Language::System,
            greeting_name: String::new(),
            detect_city: true,
            city: String::new(),
            country_code: String::new(),
            reduce_effects: false,
            setup_done: false,
            path: None,
            rest: Map::new(),
        }
    }
}

impl Prefs {
    /// A missing, oversized or broken file gives the default settings.
    pub fn load() -> Self {
        let path = match std::env::var_os("CHARON_UI_JSON") {
            Some(p) => Some(PathBuf::from(p)),
            None => std::env::var_os("APPDATA")
                .map(|root| PathBuf::from(root).join("Charon").join("ui.json")),
        };
        // A file this big is not ours.
        let json = path.as_ref().and_then(|p| {
            let small = std::fs::metadata(p).is_ok_and(|m| m.len() <= 16 * 1024);
            small.then(|| std::fs::read_to_string(p).ok()).flatten()
        });
        Self {
            path,
            ..json.map_or_else(Self::default, |s| Self::parse(&s))
        }
    }

    fn parse(json: &str) -> Self {
        let mut rest: Map<String, Value> = serde_json::from_str(json).unwrap_or_default();
        let mut text = |key: &str, max: usize| {
            rest.remove(key)
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|s| s.chars().count() <= max)
                .unwrap_or_default()
        };
        let theme = match text("theme", 16).as_str() {
            "dark" => ThemeChoice::Dark,
            "light" => ThemeChoice::Light,
            _ => ThemeChoice::System,
        };
        let language = match text("language", 16).as_str() {
            "en" => Language::En,
            "id" => Language::Id,
            "zh_Hans" => Language::Zh,
            _ => Language::System,
        };
        let greeting_name = text("greetingName", 80);
        let city = text("city", 80);
        let country_code = text("countryCode", 2).to_ascii_uppercase();
        let mut flag = |key: &str| rest.remove(key).and_then(|v| v.as_bool());
        let detect_city = flag("detectCity").unwrap_or(true);
        let reduce_effects = flag("reduceEffects").unwrap_or(false);
        let setup_done = flag("setupDone").unwrap_or(false);
        Self {
            theme,
            language,
            greeting_name,
            detect_city,
            city,
            country_code,
            reduce_effects,
            setup_done,
            path: None,
            rest,
        }
    }

    fn to_json(&self) -> String {
        let mut map = self.rest.clone();
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
        };
        let language = match self.language {
            Language::System => "system",
            Language::En => "en",
            Language::Id => "id",
            Language::Zh => "zh_Hans",
        };
        for (key, value) in [
            ("format", Value::from(1)),
            ("theme", theme.into()),
            ("language", language.into()),
            ("greetingName", self.greeting_name.as_str().into()),
            ("detectCity", self.detect_city.into()),
            ("city", self.city.as_str().into()),
            ("countryCode", self.country_code.as_str().into()),
            ("reduceEffects", self.reduce_effects.into()),
            ("setupDone", self.setup_done.into()),
        ] {
            map.insert(key.into(), value);
        }
        Value::Object(map).to_string()
    }

    /// Remembering is a convenience: a full disk or a locked file must not
    /// break the window.
    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, self.to_json()).is_err() || std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Forgets everything, the file too.
    pub fn erase(&mut self) {
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
        *self = Self {
            path: self.path.take(),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_v2_wrote_and_shrugs_at_the_rest() {
        let p = Prefs::parse(
            r#"{"format":1,"greetingName":"Sam","city":"Oslo","countryCode":"no",
                "theme":"light","language":"zh_Hans","detectCity":false}"#,
        );
        assert_eq!(
            (p.greeting_name.as_str(), p.country_code.as_str()),
            ("Sam", "NO")
        );
        assert_eq!((p.theme, p.language), (ThemeChoice::Light, Language::Zh));
        assert!(!p.detect_city && !p.reduce_effects);
        assert_eq!(Prefs::parse("not json"), Prefs::default());
        assert_eq!(
            Prefs::parse(r#"{"city":7,"countryCode":"abc"}"#),
            Prefs::default()
        );
    }

    #[test]
    fn writes_back_keys_it_does_not_know() {
        let p = Prefs::parse(r#"{"setupDone":true,"city":"Oslo","later":1}"#);
        let again = Prefs::parse(&p.to_json());
        assert_eq!(again.city, "Oslo");
        assert!(again.setup_done);
        assert_eq!(again.rest.get("later"), Some(&Value::from(1)));
    }
}
