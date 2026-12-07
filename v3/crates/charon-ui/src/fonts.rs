//! The board fonts: Inter and Space Mono are built in, Han comes from the system
//! (spec "Type for Chinese": Microsoft YaHei UI, Noto Sans SC), memory mapped,
//! so a 20 MB font file is not copied into RAM. egui cannot embolden a face,
//! so each weight is its own family.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn mono_bold() -> FontFamily {
    FontFamily::Name("mono-bold".into())
}

pub fn install(ctx: &egui::Context) {
    let mut f = FontDefinitions::empty();
    macro_rules! built_in {
        ($($name:literal => $file:literal),*) => {$(
            f.font_data.insert(
                $name.into(),
                Arc::new(FontData::from_static(include_bytes!(concat!("../assets/fonts/", $file)))),
            );
        )*};
    }
    built_in!(
        "inter" => "Inter-Regular.ttf",
        "inter-md" => "Inter-Medium.ttf",
        "inter-sb" => "Inter-SemiBold.ttf",
        "mono" => "SpaceMono-Regular.ttf",
        "mono-b" => "SpaceMono-Bold.ttf"
    );
    let mut han = system_han([("han", false), ("han-b", true)], &mut f);
    let [regular, bold] = [han.next().unwrap(), han.next().unwrap()];
    for (family, latin, han) in [
        (FontFamily::Proportional, &["inter"][..], &regular),
        (medium(), &["inter-md"][..], &regular),
        (semibold(), &["inter-sb"][..], &bold),
        (FontFamily::Monospace, &["mono", "inter"][..], &regular),
        (mono_bold(), &["mono-b", "inter-sb"][..], &bold),
    ] {
        let mut chain: Vec<String> = latin.iter().map(|s| s.to_string()).collect();
        chain.extend(han.clone());
        f.families.insert(family, chain);
    }
    ctx.set_fonts(f);
}

/// Adds the system's Simplified Chinese face for each (name, bold) to `f`, and
/// returns the name of each one that was found. A system without one still gets
/// eframe's own per character fallback.
fn system_han<const N: usize>(
    wanted: [(&str, bool); N],
    f: &mut FontDefinitions,
) -> std::array::IntoIter<Option<String>, N> {
    use fontique::{
        Attributes, Collection, CollectionOptions, FallbackKey, FontWeight, Language, QueryFamily,
        QueryStatus, Script, SourceCache,
    };
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let mut cache = SourceCache::default();
    // fontique reads zh-CN as "any Han font", often a Japanese one; zh-SG means Simplified.
    let simplified = Language::parse("zh-SG").ok();
    wanted
        .map(|(name, bold)| {
            let mut query = collection.query(&mut cache);
            query.set_families([QueryFamily::Named("Microsoft YaHei UI")]);
            query.set_fallbacks(FallbackKey::new(
                Script::from_bytes(*b"Hani"),
                simplified.as_ref(),
            ));
            if bold {
                query.set_attributes(Attributes {
                    weight: FontWeight::BOLD,
                    ..Default::default()
                });
            }
            let mut found = None;
            query.matches_with(|font| {
                if font.charmap().and_then(|m| m.map('汉')).is_some() {
                    found = Some(font.clone());
                    QueryStatus::Stop
                } else {
                    QueryStatus::Continue
                }
            });
            let font = found?;
            log::info!(
                "{name}: face {} of a {} byte file",
                font.index,
                font.blob.len()
            );
            let (blob, _) = font.blob.into_raw_parts();
            f.font_data
                .insert(name.into(), Arc::new(FontData::from_blob(blob, font.index)));
            Some(name.to_owned())
        })
        .into_iter()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Every character of the three app languages has a glyph in every family.
    #[test]
    fn no_missing_glyph_in_any_language() {
        let l10n = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../v2/app/lib/l10n");
        let mut chars = std::collections::BTreeSet::new();
        for file in ["app_en.arb", "app_id.arb", "app_zh.arb"] {
            let text = std::fs::read_to_string(format!("{l10n}/{file}")).unwrap();
            chars.extend(text.chars().filter(|c| !c.is_control()));
        }
        assert!(chars.iter().any(|c| *c == '连'), "no Han in the copy");

        let ctx = egui::Context::default();
        install(&ctx);
        // One pass makes egui apply the fonts; nothing draws the textures here.
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        for family in [
            FontFamily::Proportional,
            medium(),
            semibold(),
            FontFamily::Monospace,
            mono_bold(),
        ] {
            let missing: String = ctx.fonts_mut(|f| {
                chars
                    .iter()
                    .filter(|c| !f.has_glyph(&egui::FontId::new(13.0, family.clone()), **c))
                    .collect()
            });
            assert_eq!(missing, "", "{family:?} lacks these");
        }
        println!("{} characters checked", chars.len());
    }
}
