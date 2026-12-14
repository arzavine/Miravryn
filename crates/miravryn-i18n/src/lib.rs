use std::{
    collections::HashMap,
    fmt,
    sync::{
        LazyLock,
        atomic::{AtomicU8, Ordering},
    },
};

use serde::{Deserialize, Serialize};

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    English,
    Indonesian,
    Chinese,
    Spanish,
}

impl Locale {
    pub fn from_tag(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        let mut parts = tag.split(['-', '.', '@']);
        match parts.next() {
            Some("id") => Self::Indonesian,
            Some("es") => Self::Spanish,
            Some("zh") => {
                if matches!(parts.next(), Some("hans" | "cn" | "sg")) {
                    Self::Chinese
                } else {
                    Self::English
                }
            }
            _ => Self::English,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    System,
    English,
    Indonesian,
    Chinese,
    Spanish,
}

impl Language {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::English,
        Self::Indonesian,
        Self::Chinese,
        Self::Spanish,
    ];

    pub fn resolve(self) -> Locale {
        match self {
            Self::System => system_locale(),
            Self::English => Locale::English,
            Self::Indonesian => Locale::Indonesian,
            Self::Chinese => Locale::Chinese,
            Self::Spanish => Locale::Spanish,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::System => tr("language.system"),
            Self::English => "English",
            Self::Indonesian => "Bahasa Indonesia",
            Self::Chinese => "简体中文",
            Self::Spanish => "Español",
        })
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn system_locale() -> Locale {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: This Win32 function takes no arguments and returns the current user's UI LANGID.
    from_windows_language(unsafe { GetUserDefaultUILanguage() })
}

#[cfg(any(windows, test))]
fn from_windows_language(id: u16) -> Locale {
    match id & 0x03ff {
        0x0004 if matches!(id, 0x0004 | 0x0804 | 0x1004) => Locale::Chinese,
        0x0021 => Locale::Indonesian,
        0x000a => Locale::Spanish,
        _ => Locale::English,
    }
}

#[cfg(not(windows))]
fn system_locale() -> Locale {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .map_or(Locale::English, |tag| Locale::from_tag(&tag))
}

static ACTIVE: AtomicU8 = AtomicU8::new(Locale::English as u8);

pub fn set_locale(locale: Locale) {
    ACTIVE.store(locale as u8, Ordering::Relaxed);
}

pub fn locale() -> Locale {
    match ACTIVE.load(Ordering::Relaxed) {
        1 => Locale::Indonesian,
        2 => Locale::Chinese,
        3 => Locale::Spanish,
        _ => Locale::English,
    }
}

const RESOURCES: [&str; 4] = [
    include_str!("../locales/en.tsv"),
    include_str!("../locales/id-ID.tsv"),
    include_str!("../locales/zh-Hans.tsv"),
    include_str!("../locales/es.tsv"),
];

type Catalog = HashMap<&'static str, &'static str>;
static CATALOGS: LazyLock<[Catalog; 4]> = LazyLock::new(|| {
    RESOURCES.map(|resource| {
        resource
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect()
    })
});

pub fn tr(id: &str) -> &'static str {
    translate(locale(), id)
}

fn translate(locale: Locale, id: &str) -> &'static str {
    let catalogs = &*CATALOGS;
    catalogs[locale as usize]
        .get(id)
        .or_else(|| catalogs[0].get(id))
        .copied()
        .unwrap_or("…")
}

pub fn english(id: &'static str) -> &'static str {
    CATALOGS[0].get(id).copied().unwrap_or("…")
}

/// Parameters are inserted once. Braces or punctuation in filenames and device names are literal.
pub fn message(id: &'static str, args: &[(&str, &str)]) -> String {
    interpolate(tr(id), args)
}

fn interpolate(mut template: &str, args: &[(&str, &str)]) -> String {
    let mut result = String::with_capacity(template.len());
    while let Some((before, rest)) = template.split_once('{') {
        result.push_str(before);
        let Some((name, after)) = rest.split_once('}') else {
            result.push_str(rest);
            return result;
        };
        if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
            result.push_str(value);
        }
        template = after;
    }
    result.push_str(template);
    result
}

pub fn count(one: &'static str, other: &'static str, value: u64) -> String {
    let language = locale();
    let singular = value == 1 && matches!(language, Locale::English | Locale::Spanish);
    let template = translate(language, if singular { one } else { other });
    interpolate(template, &[("count", &integer(language, value))])
}

fn integer(language: Locale, value: u64) -> String {
    let digits = value.to_string();
    let separator = match language {
        Locale::English | Locale::Chinese => ',',
        Locale::Indonesian => '.',
        Locale::Spanish => '\u{202f}',
    };
    let mut result = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            result.push(separator);
        }
        result.push(digit);
    }
    result
}

/// Formats display decimals. Keep protocol values, paths and addresses as supplied.
pub fn decimal(value: f64, precision: usize) -> String {
    let value = format!("{value:.precision$}");
    match locale() {
        Locale::Indonesian | Locale::Spanish => value.replace('.', ","),
        _ => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn placeholders(mut text: &str) -> Vec<&str> {
        let mut names = Vec::new();
        while let Some((before, rest)) = text.split_once('{') {
            assert!(!before.contains('}'), "unmatched closing brace in {text}");
            let (name, next) = rest.split_once('}').expect("unclosed parameter");
            assert!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            );
            names.push(name);
            text = next;
        }
        assert!(!text.contains('}'), "unmatched closing brace");
        names.sort_unstable();
        names
    }

    #[test]
    fn catalogs_have_identical_keys_and_parameters() {
        let catalogs = RESOURCES.map(|resource| {
            let mut expected = BTreeMap::new();
            for line in resource.lines() {
                let (id, value) = line.split_once('\t').expect("invalid catalog row");
                assert!(
                    !id.is_empty()
                        && !value.trim().is_empty()
                        && !value.contains(['\t', '\u{fffd}'])
                );
                assert!(
                    expected.insert(id, placeholders(value)).is_none(),
                    "duplicate {id}"
                );
            }
            expected
        });
        assert!(!catalogs[0].is_empty());
        for catalog in &catalogs[1..] {
            assert_eq!(catalog, &catalogs[0]);
        }
    }

    #[test]
    fn interface_message_references_exist() {
        let sources = [
            include_str!("../../miravryn-gui/src/app.rs"),
            include_str!("../../miravryn-gui/src/backend.rs"),
            include_str!("../../miravryn-gui/src/connectivity.rs"),
            include_str!("../../miravryn-gui/src/folder.rs"),
            include_str!("../../miravryn-gui/src/profile.rs"),
            include_str!("../../miravryn-gui/src/views.rs"),
            include_str!("../../miravryn-adb/src/wireless.rs"),
            include_str!("../../miravryn-render/src/transfer_overlay.rs"),
        ];
        for source in sources {
            for part in source.split('"').skip(1).step_by(2) {
                let id = part.trim_start_matches('@');
                let namespace = id.split_once('.').map(|(namespace, _)| namespace);
                if matches!(
                    namespace,
                    Some(
                        "ui" | "preset"
                            | "transfer"
                            | "camera"
                            | "language"
                            | "adb"
                            | "format"
                            | "session"
                            | "time"
                    )
                ) && id.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'.' | b'_')
                }) {
                    assert!(CATALOGS[0].contains_key(id), "missing English key {id}");
                }
            }
        }
    }

    #[test]
    fn windows_mapping_respects_chinese_script_and_falls_back() {
        for id in [0x0004, 0x0804, 0x1004] {
            assert_eq!(from_windows_language(id), Locale::Chinese);
        }
        for id in [0x0404, 0x0c04, 0x1404, 0x7c04, 0x0411, 0x0809] {
            assert_eq!(from_windows_language(id), Locale::English);
        }
        assert_eq!(from_windows_language(0x0421), Locale::Indonesian);
        assert_eq!(from_windows_language(0x0c0a), Locale::Spanish);
        assert_eq!(Locale::from_tag("zh-Hant-TW"), Locale::English);
        assert_eq!(Locale::from_tag("zh-Hans-CN"), Locale::Chinese);
        assert_eq!(Locale::from_tag("es_MX.UTF-8"), Locale::Spanish);
    }

    #[test]
    fn message_arguments_and_numbers_are_safe() {
        assert_eq!(
            interpolate(
                "{right} / {left}",
                &[("left", "{right}"), ("right", "100%")]
            ),
            "100% / {right}"
        );
        assert_eq!(translate(Locale::Chinese, "ui.ready"), "就绪");
        assert_eq!(translate(Locale::Spanish, "language.title"), "Idioma");
        assert_eq!(translate(Locale::Indonesian, "language.title"), "Bahasa");
        assert_eq!(integer(Locale::English, 12345), "12,345");
        assert_eq!(integer(Locale::Indonesian, 12345), "12.345");
        assert_eq!(integer(Locale::Spanish, 12345), "12\u{202f}345");
    }
}
