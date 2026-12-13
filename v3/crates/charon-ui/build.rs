//! Turns the three ARB files in `v3/l10n` into methods of `Lang`, so a missing or
//! misspelled key is a compile error. Only what the files use is understood:
//! `{name}` and `{name, plural, =N{..} other{..}}`.

use std::collections::BTreeMap;
use std::fmt::Write;

const LANGS: [(&str, &str); 3] = [("En", "en"), ("Id", "id"), ("Zh", "zh")];

enum Seg {
    Text(String),
    Var(String),
    Plural(String, Vec<(Option<u64>, Vec<Seg>)>),
}

/// Reads up to the end, or to the `}` that closes a plural case.
fn parse(s: &mut std::str::Chars) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut text = String::new();
    while let Some(c) = s.next() {
        match c {
            '}' => break,
            '{' => {
                if !text.is_empty() {
                    out.push(Seg::Text(std::mem::take(&mut text)));
                }
                let mut name = String::new();
                let mut end = ' ';
                for c in s.by_ref() {
                    if c == ',' || c == '}' {
                        end = c;
                        break;
                    }
                    name.push(c);
                }
                if end == '}' {
                    out.push(Seg::Var(name.trim().into()));
                } else {
                    out.push(Seg::Plural(name.trim().into(), plural(s)));
                }
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        out.push(Seg::Text(text));
    }
    out
}

fn plural(s: &mut std::str::Chars) -> Vec<(Option<u64>, Vec<Seg>)> {
    let kind: String = s.by_ref().take_while(|c| *c != ',').collect();
    assert_eq!(kind.trim(), "plural", "only plural is understood");
    let mut cases = Vec::new();
    loop {
        let mut selector = String::new();
        loop {
            match s.next().expect("unclosed plural") {
                '{' => break,
                '}' => return cases,
                c => selector.push(c),
            }
        }
        let n = match selector.trim() {
            "other" => None,
            x => Some(
                x.strip_prefix('=')
                    .and_then(|n| n.parse().ok())
                    .unwrap_or_else(|| panic!("plural case {x:?}")),
            ),
        };
        cases.push((n, parse(s)));
    }
}

fn vars(segs: &[Seg], out: &mut Vec<(String, bool)>) {
    for seg in segs {
        let (name, counts) = match seg {
            Seg::Text(_) => continue,
            Seg::Var(n) => (n, false),
            Seg::Plural(n, cases) => {
                for (_, c) in cases {
                    vars(c, out);
                }
                (n, true)
            }
        };
        match out.iter_mut().find(|(n, _)| n == name) {
            Some(v) => v.1 |= counts,
            None => out.push((name.clone(), counts)),
        }
    }
}

/// An expression of type `String`.
fn expr(segs: &[Seg]) -> String {
    if let [Seg::Plural(name, cases)] = segs {
        return match_plural(name, cases);
    }
    let (mut format, mut args) = (String::new(), String::new());
    for seg in segs {
        match seg {
            Seg::Text(t) => format.push_str(&t.replace('{', "{{").replace('}', "}}")),
            Seg::Var(n) => {
                format.push_str("{}");
                write!(args, ", r#{}", snake(n)).unwrap();
            }
            Seg::Plural(n, cases) => {
                format.push_str("{}");
                write!(args, ", {}", match_plural(n, cases)).unwrap();
            }
        }
    }
    format!("format!({format:?}{args})")
}

fn match_plural(name: &str, cases: &[(Option<u64>, Vec<Seg>)]) -> String {
    let mut out = format!("match r#{} {{ ", snake(name));
    for (n, segs) in cases.iter().filter(|c| c.0.is_some()) {
        write!(out, "{} => {}, ", n.unwrap(), expr(segs)).unwrap();
    }
    let other = cases.iter().find(|c| c.0.is_none()).expect("no other case");
    write!(out, "_ => {} }}", expr(&other.1)).unwrap();
    out
}

fn snake(key: &str) -> String {
    let mut out = String::new();
    for c in key.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn l10n() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../l10n");
    let files: Vec<BTreeMap<String, serde_json::Value>> = LANGS
        .iter()
        .map(|(_, code)| {
            let path = format!("{dir}/app_{code}.arb");
            println!("cargo:rerun-if-changed={path}");
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{path}: {e}"))
        })
        .collect();

    // Generated code: a plural whose cases hold no variable is not worth a lint.
    let mut out = String::from(
        "#[allow(clippy::useless_format, clippy::match_single_binding)]\nimpl Lang {\n",
    );
    for key in files[0].keys().filter(|k| !k.starts_with('@')) {
        let texts: Vec<Vec<Seg>> = files
            .iter()
            .zip(LANGS)
            .map(|(f, (_, code))| {
                let text = f.get(key).and_then(|v| v.as_str());
                parse(
                    &mut text
                        .unwrap_or_else(|| panic!("{key} missing in {code}"))
                        .chars(),
                )
            })
            .collect();
        let mut params = Vec::new();
        for t in &texts {
            vars(t, &mut params);
        }
        let name = snake(key);
        if params.is_empty() {
            let arms: String = texts
                .iter()
                .zip(LANGS)
                .map(|(segs, (lang, _))| {
                    let text = match segs.as_slice() {
                        [Seg::Text(t)] => t.as_str(),
                        [] => "",
                        _ => unreachable!("no variables"),
                    };
                    format!("Lang::{lang} => {text:?}, ")
                })
                .collect();
            writeln!(
                out,
                "pub fn {name}(self) -> &'static str {{ match self {{ {arms}}} }}"
            )
            .unwrap();
        } else {
            let args: String = params
                .iter()
                .map(|(n, counts)| {
                    let kind = if *counts { "u64" } else { "impl Display" };
                    format!(", r#{}: {kind}", snake(n))
                })
                .collect();
            let arms: String = texts
                .iter()
                .zip(LANGS)
                .map(|(segs, (lang, _))| format!("Lang::{lang} => {}, ", expr(segs)))
                .collect();
            writeln!(
                out,
                "pub fn {name}(self{args}) -> String {{ match self {{ {arms}}} }}"
            )
            .unwrap();
        }
    }
    out.push_str("}\n");
    let file = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("tr.rs");
    std::fs::write(file, out).unwrap();
}

fn main() {
    l10n();
    // On Android, link libxray.so (built from ../../xray-android) from jniLibs.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../android/app/src/main/jniLibs/arm64-v8a"
        );
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rerun-if-changed={dir}/libxray.so");
    }
}
