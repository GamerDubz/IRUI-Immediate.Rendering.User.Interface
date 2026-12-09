//! Translations: message catalogs, `{name}` arguments, plural rules and
//! locale fallback, with no dependencies.
//!
//! A catalog is a small text file per locale:
//!
//! ```text
//! # comments start with '#'
//! app-title = Inbox
//! greeting = Hello, {name}!
//! unread[one] = {count} unread message
//! unread[other] = {count} unread messages
//! ```
//!
//! A key with `[category]` variants is a plural message; the variant is
//! picked from the `count` argument with the locale's CLDR plural rule
//! ([`plural_category`]). `{{` and `}}` write literal braces, and `\n` a
//! newline.
//!
//! ```
//! use irui_core::i18n::{Arg, Catalog, Localizer};
//!
//! let en = Catalog::parse("en", "unread[one] = {count} message\nunread[other] = {count} messages").unwrap();
//! let pl = Catalog::parse(
//!     "pl",
//!     "unread[one] = {count} wiadomość\nunread[few] = {count} wiadomości\nunread[many] = {count} wiadomości\nunread[other] = {count} wiadomości",
//! ).unwrap();
//! let mut l = Localizer::new("pl-PL");
//! l.add(en);
//! l.add(pl);
//! assert_eq!(l.tr("unread", &[("count", Arg::from(3))]), "3 wiadomości");
//! l.set_locale("en-GB");
//! assert_eq!(l.tr("unread", &[("count", Arg::from(1))]), "1 message");
//! ```
//!
//! Lookups walk the fallback chain: the full tag (`de-AT`), its language
//! (`de`), then the localizer's fallback locale (English by default). A key
//! missing everywhere renders as the key itself, so gaps are visible rather
//! than blank, and [`Localizer::missing`] lists them for tests.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

/// CLDR plural categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluralCategory {
    /// `zero` (Arabic 0, ...).
    Zero,
    /// `one` (English 1, French 0 and 1, ...).
    One,
    /// `two` (Arabic, Hebrew 2).
    Two,
    /// `few` (Polish/Russian 2-4, Czech 2-4, Arabic 3-10).
    Few,
    /// `many` (Polish/Russian 5-20, Arabic 11-99, Czech fractions).
    Many,
    /// `other`: every language has it, and it is the fallback.
    Other,
}

impl PluralCategory {
    /// Parse a category name as written in a catalog (`one`, `few`, ...).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "zero" => Self::Zero,
            "one" => Self::One,
            "two" => Self::Two,
            "few" => Self::Few,
            "many" => Self::Many,
            "other" => Self::Other,
            _ => return None,
        })
    }
    /// The category's catalog name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

/// The primary language subtag of a BCP 47 tag, lower-cased:
/// `"pt-BR"` and `"pt_BR.UTF-8"` give `"pt"`.
pub fn language(tag: &str) -> String {
    tag.split(['-', '_', '.', '@'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Normalise a locale tag: `en_US.UTF-8` -> `en-US`. Language lower-case,
/// region upper-case, script title-case; encoding and modifiers dropped.
pub fn normalize_tag(tag: &str) -> String {
    let base = tag.split(['.', '@']).next().unwrap_or("");
    let mut out = String::new();
    for (i, part) in base.split(['-', '_']).filter(|p| !p.is_empty()).enumerate() {
        if i > 0 {
            out.push('-');
        }
        if i == 0 {
            out.push_str(&part.to_ascii_lowercase());
        } else if part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            let mut cs = part.chars();
            if let Some(f) = cs.next() {
                out.push(f.to_ascii_uppercase());
                out.push_str(&cs.as_str().to_ascii_lowercase());
            }
        } else if part.len() <= 3 {
            out.push_str(&part.to_ascii_uppercase());
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Fallback chain for a tag, most specific first: `zh-Hant-TW` gives
/// `["zh-Hant-TW", "zh-Hant", "zh"]`.
pub fn fallback_chain(tag: &str) -> Vec<String> {
    let tag = normalize_tag(tag);
    let mut out = Vec::new();
    let mut cur = tag.as_str();
    while !cur.is_empty() {
        out.push(cur.to_owned());
        match cur.rfind('-') {
            Some(i) => cur = &cur[..i],
            None => break,
        }
    }
    out
}

/// Whether the locale's script is written right to left (Arabic, Hebrew,
/// Persian, Urdu, Pashto, Yiddish, Dhivehi, Sindhi, Uyghur, Sorani).
/// Use it to mirror layouts (`Justify::End`, reversed rows).
pub fn is_rtl(tag: &str) -> bool {
    let t = normalize_tag(tag);
    if t.split('-')
        .any(|p| matches!(p, "Arab" | "Hebr" | "Thaa" | "Syrc" | "Nkoo" | "Adlm"))
    {
        return true;
    }
    if t.split('-')
        .any(|p| p.len() == 4 && p != "Arab" && p.chars().all(|c| c.is_ascii_alphabetic()))
    {
        // An explicit non-RTL script (sd-Deva, ku-Latn) wins over the language.
        return false;
    }
    matches!(
        language(&t).as_str(),
        "ar" | "he" | "iw" | "fa" | "ur" | "ps" | "yi" | "dv" | "sd" | "ug" | "ckb"
    )
}

/// The CLDR cardinal plural category of `n` in `tag`'s language.
///
/// Covers the rules of the most-used languages: one/other (English, German,
/// Dutch, Nordic, Italian, Spanish, Greek, Hungarian, Turkish, Bulgarian, ...),
/// French/Brazilian Portuguese (0 and 1 are `one`), East/Southeast Asian
/// languages with no plural, the Slavic rules (Russian, Ukrainian,
/// Belarusian, Serbian/Croatian/Bosnian, Polish, Czech, Slovak), Arabic,
/// Hebrew, Lithuanian, Latvian, Romanian, Irish and Welsh. Unknown languages
/// use the English rule.
///
/// A float cannot say how many fraction digits were *written*, so a value
/// with no fractional part counts as an integer (`v = 0`) and any other
/// value as a decimal. Pass the count you will display.
pub fn plural_category(tag: &str, n: f64) -> PluralCategory {
    use PluralCategory::*;
    let n = if n.is_finite() { n.abs() } else { 0.0 };
    let int = is_whole(n);
    // i: integer part; meaningful for integers and the `one` checks below.
    let i = if n < 1e15 { n as u64 } else { u64::MAX };
    let (i10, i100) = (i % 10, i % 100);
    match language(tag).as_str() {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "lo" | "my" | "km" | "yue" => Other,
        "fr" | "pt" => {
            // pt here is Brazilian; European Portuguese (pt-PT) follows English.
            if language(tag) == "pt" && normalize_tag(tag).ends_with("-PT") {
                if int && i == 1 {
                    One
                } else {
                    Other
                }
            } else if i <= 1 {
                One
            } else {
                Other
            }
        }
        "ru" | "uk" | "be" | "sr" | "hr" | "bs" => {
            let east = !matches!(language(tag).as_str(), "sr" | "hr" | "bs");
            if !int {
                Other
            } else if i10 == 1 && i100 != 11 {
                One
            } else if (2..=4).contains(&i10) && !(12..=14).contains(&i100) {
                Few
            } else if east {
                Many
            } else {
                Other
            }
        }
        "pl" => {
            if !int {
                Other
            } else if i == 1 {
                One
            } else if (2..=4).contains(&i10) && !(12..=14).contains(&i100) {
                Few
            } else {
                Many
            }
        }
        "cs" | "sk" => {
            if !int {
                Many
            } else if i == 1 {
                One
            } else if (2..=4).contains(&i) {
                Few
            } else {
                Other
            }
        }
        "ar" => {
            if !int {
                Other
            } else if i == 0 {
                Zero
            } else if i == 1 {
                One
            } else if i == 2 {
                Two
            } else if (3..=10).contains(&i100) {
                Few
            } else if (11..=99).contains(&i100) {
                Many
            } else {
                Other
            }
        }
        "he" | "iw" => {
            if (int && i == 1) || (i == 0 && !int) {
                One
            } else if int && i == 2 {
                Two
            } else {
                Other
            }
        }
        "lt" => {
            if !int {
                Many
            } else if i10 == 1 && !(11..=19).contains(&i100) {
                One
            } else if (2..=9).contains(&i10) && !(11..=19).contains(&i100) {
                Few
            } else {
                Other
            }
        }
        "lv" => {
            if int && (i10 == 0 || (11..=19).contains(&i100)) {
                Zero
            } else if int && i10 == 1 && i100 != 11 {
                One
            } else {
                Other
            }
        }
        "ro" => {
            if int && i == 1 {
                One
            } else if !int || i == 0 || (2..=19).contains(&i100) {
                Few
            } else {
                Other
            }
        }
        "ga" => match (int, i) {
            (true, 1) => One,
            (true, 2) => Two,
            (true, 3..=6) => Few,
            (true, 7..=10) => Many,
            _ => Other,
        },
        "cy" => match (int, i) {
            (true, 0) => Zero,
            (true, 1) => One,
            (true, 2) => Two,
            (true, 3) => Few,
            (true, 6) => Many,
            _ => Other,
        },
        _ => {
            if int && i == 1 {
                One
            } else {
                Other
            }
        }
    }
}

// `f64::fract` needs std; values past 2^53 are whole anyway.
fn is_whole(n: f64) -> bool {
    n.abs() >= 1e15 || (n as i64) as f64 == n
}

/// A message argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    /// Text, inserted as is.
    Str(String),
    /// A number: selects plural variants (as `count`) and is printed without
    /// a trailing `.0` when whole.
    Num(f64),
}

impl fmt::Display for Arg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Arg::Str(s) => f.write_str(s),
            Arg::Num(n) if n.abs() < 1e15 && is_whole(*n) => write!(f, "{}", *n as i64),
            Arg::Num(n) => write!(f, "{n}"),
        }
    }
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Str(s.to_owned())
    }
}
impl From<String> for Arg {
    fn from(s: String) -> Self {
        Arg::Str(s)
    }
}
macro_rules! arg_num {
    ($($t:ty),*) => {$(impl From<$t> for Arg { fn from(n: $t) -> Self { Arg::Num(n as f64) } })*};
}
arg_num!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

/// A catalog syntax error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number.
    pub line: usize,
    /// What was wrong.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Simple(String),
    Plural(BTreeMap<PluralCategory, String>),
}

/// The messages of one locale.
#[derive(Debug, Clone, PartialEq)]
pub struct Catalog {
    locale: String,
    messages: BTreeMap<String, Message>,
}

impl Catalog {
    /// An empty catalog for `locale`.
    pub fn new(locale: &str) -> Self {
        Self {
            locale: normalize_tag(locale),
            messages: BTreeMap::new(),
        }
    }

    /// Parse catalog text (format in the [module docs](self)).
    pub fn parse(locale: &str, src: &str) -> Result<Self, ParseError> {
        let mut cat = Self::new(locale);
        for (n, raw) in src.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |message: &str| ParseError {
                line: n + 1,
                message: message.to_owned(),
            };
            let (lhs, value) = line
                .split_once('=')
                .ok_or_else(|| err("expected `key = value`"))?;
            let (lhs, value) = (lhs.trim(), unescape(value.trim()));
            check_placeholders(&value).map_err(|m| err(&m))?;
            if let Some(open) = lhs.find('[') {
                let cat_name = lhs[open + 1..]
                    .strip_suffix(']')
                    .ok_or_else(|| err("expected `key[category]`"))?;
                let pc = PluralCategory::parse(cat_name.trim())
                    .ok_or_else(|| err("unknown plural category"))?;
                let key = lhs[..open].trim();
                valid_key(key).map_err(&err)?;
                cat.insert_plural(key, pc, &value).map_err(&err)?;
            } else {
                valid_key(lhs).map_err(&err)?;
                if cat.messages.contains_key(lhs) {
                    return Err(err("duplicate key"));
                }
                cat.messages.insert(lhs.to_owned(), Message::Simple(value));
            }
        }
        for (k, m) in &cat.messages {
            if let Message::Plural(v) = m {
                if !v.contains_key(&PluralCategory::Other) {
                    return Err(ParseError {
                        line: 0,
                        message: format!("plural `{k}` has no [other] variant"),
                    });
                }
            }
        }
        Ok(cat)
    }

    fn insert_plural(
        &mut self,
        key: &str,
        pc: PluralCategory,
        v: &str,
    ) -> Result<(), &'static str> {
        match self
            .messages
            .entry(key.to_owned())
            .or_insert_with(|| Message::Plural(BTreeMap::new()))
        {
            Message::Plural(map) => {
                if map.insert(pc, v.to_owned()).is_some() {
                    return Err("duplicate plural variant");
                }
                Ok(())
            }
            Message::Simple(_) => Err("key is both plain and plural"),
        }
    }

    /// Add or replace a plain message.
    pub fn insert(&mut self, key: &str, value: &str) {
        self.messages
            .insert(key.to_owned(), Message::Simple(value.to_owned()));
    }

    /// The catalog's normalised locale tag.
    pub fn locale(&self) -> &str {
        &self.locale
    }
    /// Whether the catalog has `key`.
    pub fn contains(&self, key: &str) -> bool {
        self.messages.contains_key(key)
    }
    /// Every key, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.messages.keys().map(String::as_str)
    }
    /// Number of messages.
    pub fn len(&self) -> usize {
        self.messages.len()
    }
    /// Whether the catalog has no messages.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

fn valid_key(k: &str) -> Result<(), &'static str> {
    if k.is_empty() {
        return Err("empty key");
    }
    if !k
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("keys may contain letters, digits, '-', '_' and '.'");
    }
    Ok(())
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn check_placeholders(s: &str) -> Result<(), String> {
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' if it.peek() == Some(&'{') => {
                it.next();
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match it.next() {
                        Some('}') => break,
                        Some(ch) => name.push(ch),
                        None => return Err("unclosed `{`".to_string()),
                    }
                }
                if valid_key(name.trim()).is_err() {
                    return Err(format!("bad placeholder `{{{name}}}`"));
                }
            }
            '}' => return Err("stray `}` (write `}}` for a literal brace)".to_string()),
            _ => {}
        }
    }
    Ok(())
}

fn format_into(out: &mut String, pattern: &str, args: &[(&str, Arg)]) {
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' if it.peek() == Some(&'{') => {
                it.next();
                out.push('{');
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
                out.push('}');
            }
            '{' => {
                let mut name = String::new();
                for ch in it.by_ref() {
                    if ch == '}' {
                        break;
                    }
                    name.push(ch);
                }
                let name = name.trim();
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => {
                        use core::fmt::Write;
                        let _ = write!(out, "{v}");
                    }
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
            }
            _ => out.push(c),
        }
    }
}

/// Looks messages up across catalogs for the current locale.
#[derive(Debug, Clone)]
pub struct Localizer {
    locale: String,
    fallback: String,
    catalogs: Vec<Catalog>,
    chain: Vec<String>,
    #[cfg(feature = "std")]
    missing: std::cell::RefCell<alloc::collections::BTreeSet<String>>,
}

impl Localizer {
    /// A localizer for `locale` with English (`en`) as the last fallback.
    pub fn new(locale: &str) -> Self {
        let mut l = Self {
            locale: String::new(),
            fallback: "en".to_owned(),
            catalogs: Vec::new(),
            chain: Vec::new(),
            #[cfg(feature = "std")]
            missing: Default::default(),
        };
        l.set_locale(locale);
        l
    }

    /// Switch locale; the next frame's `tr` calls use it.
    pub fn set_locale(&mut self, locale: &str) {
        self.locale = normalize_tag(locale);
        self.rebuild_chain();
    }

    /// Set the locale used when nothing in the current chain has a key.
    pub fn set_fallback(&mut self, locale: &str) {
        self.fallback = normalize_tag(locale);
        self.rebuild_chain();
    }

    fn rebuild_chain(&mut self) {
        let mut chain = fallback_chain(&self.locale);
        for t in fallback_chain(&self.fallback) {
            if !chain.contains(&t) {
                chain.push(t);
            }
        }
        self.chain = chain;
    }

    /// Add a catalog. A later catalog for the same locale overrides earlier
    /// keys (load app defaults first, then user overrides).
    pub fn add(&mut self, catalog: Catalog) {
        if let Some(c) = self
            .catalogs
            .iter_mut()
            .find(|c| c.locale == catalog.locale)
        {
            c.messages.extend(catalog.messages);
        } else {
            self.catalogs.push(catalog);
        }
    }

    /// The current, normalised locale.
    pub fn locale(&self) -> &str {
        &self.locale
    }
    /// Whether the current locale is right to left (see [`is_rtl`]).
    pub fn is_rtl(&self) -> bool {
        is_rtl(&self.locale)
    }
    /// Locales that have a catalog, in the order added.
    pub fn available(&self) -> impl Iterator<Item = &str> {
        self.catalogs.iter().map(|c| c.locale.as_str())
    }

    fn lookup(&self, key: &str) -> Option<(&str, &Message)> {
        self.chain.iter().find_map(|t| {
            self.catalogs
                .iter()
                .find(|c| &c.locale == t)
                .and_then(|c| c.messages.get(key).map(|m| (c.locale.as_str(), m)))
        })
    }

    /// Whether any catalog in the chain has `key`.
    pub fn has(&self, key: &str) -> bool {
        self.lookup(key).is_some()
    }

    /// Translate `key` with `args`. Plural messages choose their variant from
    /// the `count` argument (missing `count` means `other`). Unknown
    /// placeholders stay as `{name}`; an unknown key returns the key.
    pub fn tr(&self, key: &str, args: &[(&str, Arg)]) -> String {
        let mut out = String::new();
        self.tr_into(&mut out, key, args);
        out
    }

    /// [`tr`](Self::tr) into a reused buffer (cleared first).
    pub fn tr_into(&self, out: &mut String, key: &str, args: &[(&str, Arg)]) {
        out.clear();
        let Some((loc, msg)) = self.lookup(key) else {
            #[cfg(feature = "std")]
            self.missing.borrow_mut().insert(key.to_owned());
            out.push_str(key);
            return;
        };
        let pattern = match msg {
            Message::Simple(s) => s.as_str(),
            Message::Plural(v) => {
                let n = args.iter().find_map(|(k, a)| match (k, a) {
                    (&"count", Arg::Num(n)) => Some(*n),
                    _ => None,
                });
                let pc = n.map_or(PluralCategory::Other, |n| {
                    // An exact `zero` variant also serves languages whose rule
                    // has no zero category ("No messages" instead of "0 messages").
                    if n == 0.0 && v.contains_key(&PluralCategory::Zero) {
                        PluralCategory::Zero
                    } else {
                        plural_category(loc, n)
                    }
                });
                v.get(&pc)
                    .or_else(|| v.get(&PluralCategory::Other))
                    .map(String::as_str)
                    .unwrap_or("")
            }
        };
        format_into(out, pattern, args);
    }

    /// Keys looked up so far that no catalog had, sorted. Assert it is empty
    /// in a test that renders every screen to catch untranslated strings.
    #[cfg(feature = "std")]
    pub fn missing(&self) -> Vec<String> {
        self.missing.borrow().iter().cloned().collect()
    }

    /// Keys present in the fallback locale's catalog but absent from
    /// `locale`'s chain: what a translator still has to do.
    pub fn untranslated(&self, locale: &str) -> Vec<String> {
        let Some(base) = self.catalogs.iter().find(|c| c.locale == self.fallback) else {
            return Vec::new();
        };
        let chain = fallback_chain(locale);
        base.keys()
            .filter(|k| {
                !chain.iter().any(|t| {
                    self.catalogs
                        .iter()
                        .any(|c| &c.locale == t && c.contains(k))
                })
            })
            .map(str::to_owned)
            .collect()
    }
}

/// The user's preferred locale from the environment (`LC_ALL`,
/// `LC_MESSAGES`, `LANG`, then `LANGUAGE`), normalised, or `None`
/// when unset or `C`/`POSIX`. Windows and macOS GUI apps usually have none of
/// these set: pass the locale from your platform layer in that case.
#[cfg(feature = "std")]
pub fn env_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.split(':').next().unwrap_or("").to_owned())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX" && !v.starts_with("C."))
        .map(|v| normalize_tag(&v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use PluralCategory::*;

    #[test]
    fn tags_normalise_and_chain() {
        assert_eq!(normalize_tag("en_us.UTF-8"), "en-US");
        assert_eq!(normalize_tag("zh-hant-tw"), "zh-Hant-TW");
        assert_eq!(normalize_tag("sr_RS@latin"), "sr-RS");
        assert_eq!(
            fallback_chain("zh_Hant_TW"),
            ["zh-Hant-TW", "zh-Hant", "zh"]
        );
        assert_eq!(language("pt-BR"), "pt");
        assert!(is_rtl("ar-EG") && is_rtl("he") && is_rtl("fa_IR") && is_rtl("az-Arab"));
        assert!(!is_rtl("en") && !is_rtl("sd-Deva") && !is_rtl("az"));
    }

    #[test]
    fn plural_rules() {
        let cats = |tag: &str, ns: &[f64]| -> Vec<PluralCategory> {
            ns.iter().map(|&n| plural_category(tag, n)).collect()
        };
        assert_eq!(
            cats("en", &[0.0, 1.0, 2.0, 1.5]),
            [Other, One, Other, Other]
        );
        assert_eq!(cats("fr", &[0.0, 1.0, 1.5, 2.0]), [One, One, One, Other]);
        assert_eq!(cats("pt-PT", &[0.0, 1.0]), [Other, One]);
        assert_eq!(cats("pt-BR", &[0.0, 1.0]), [One, One]);
        assert_eq!(cats("ja", &[1.0, 2.0]), [Other, Other]);
        assert_eq!(
            cats("ru", &[1.0, 2.0, 5.0, 11.0, 21.0, 22.0, 25.0, 112.0, 1.5]),
            [One, Few, Many, Many, One, Few, Many, Many, Other]
        );
        assert_eq!(cats("hr", &[1.0, 3.0, 5.0, 21.0]), [One, Few, Other, One]);
        assert_eq!(
            cats("pl", &[1.0, 2.0, 5.0, 12.0, 22.0, 21.0, 0.0, 1.5]),
            [One, Few, Many, Many, Few, Many, Many, Other]
        );
        assert_eq!(cats("cs", &[1.0, 3.0, 5.0, 1.5]), [One, Few, Other, Many]);
        assert_eq!(
            cats("ar", &[0.0, 1.0, 2.0, 3.0, 11.0, 100.0, 103.0]),
            [Zero, One, Two, Few, Many, Other, Few]
        );
        assert_eq!(cats("he", &[1.0, 2.0, 3.0]), [One, Two, Other]);
        assert_eq!(
            cats("lt", &[1.0, 2.0, 11.0, 10.0]),
            [One, Few, Other, Other]
        );
        assert_eq!(cats("lv", &[0.0, 1.0, 2.0, 11.0]), [Zero, One, Other, Zero]);
        assert_eq!(cats("ro", &[1.0, 2.0, 20.0]), [One, Few, Other]);
        assert_eq!(
            cats("cy", &[0.0, 1.0, 2.0, 3.0, 6.0, 4.0]),
            [Zero, One, Two, Few, Many, Other]
        );
        assert_eq!(cats("xx", &[1.0, 2.0]), [One, Other]);
        assert_eq!(plural_category("en", f64::NAN), Other);
        assert_eq!(plural_category("en", -1.0), One);
    }

    #[test]
    fn parse_and_translate() {
        let src = "# test\ntitle = Inbox\ngreet = Hello, {name}! {{literal}}\nmulti = a\\nb\n\
                   n[zero] = No mail\nn[one] = {count} mail\nn[other] = {count} mails\n";
        let mut l = Localizer::new("en-US");
        l.add(Catalog::parse("en", src).unwrap());
        assert_eq!(l.tr("title", &[]), "Inbox");
        assert_eq!(
            l.tr("greet", &[("name", "Rey".into())]),
            "Hello, Rey! {literal}"
        );
        assert_eq!(l.tr("greet", &[]), "Hello, {name}! {literal}");
        assert_eq!(l.tr("multi", &[]), "a\nb");
        assert_eq!(l.tr("n", &[("count", 0.into())]), "No mail");
        assert_eq!(l.tr("n", &[("count", 1.into())]), "1 mail");
        assert_eq!(l.tr("n", &[("count", 2.5.into())]), "2.5 mails");
        assert_eq!(l.tr("n", &[]), "{count} mails");
        assert_eq!(l.tr("nope", &[]), "nope");
        #[cfg(feature = "std")]
        assert_eq!(l.missing(), ["nope"]);
    }

    #[test]
    fn fallback_and_overrides() {
        let mut l = Localizer::new("de-AT");
        l.add(Catalog::parse("en", "a = A\nb = B\nc = C").unwrap());
        l.add(Catalog::parse("de", "a = A-de\nb = B-de").unwrap());
        l.add(Catalog::parse("de-AT", "a = A-at").unwrap());
        assert_eq!(
            [l.tr("a", &[]), l.tr("b", &[]), l.tr("c", &[])],
            ["A-at", "B-de", "C"]
        );
        assert_eq!(l.untranslated("de-AT"), ["c"]);
        assert_eq!(l.untranslated("fr"), ["a", "b", "c"]);
        l.add(Catalog::parse("de", "b = B-override").unwrap());
        assert_eq!(l.tr("b", &[]), "B-override");
        l.set_locale("fr");
        assert_eq!(l.tr("a", &[]), "A");
        assert_eq!(l.available().collect::<Vec<_>>(), ["en", "de", "de-AT"]);
        l.set_fallback("de");
        assert_eq!(l.tr("a", &[]), "A-de");
        assert!(!l.has("c"));
    }

    #[test]
    fn parse_errors_have_lines() {
        let e = |s: &str| Catalog::parse("en", s).unwrap_err();
        assert_eq!(e("ok = 1\nbroken").line, 2);
        assert_eq!(e("a = 1\na = 2").message, "duplicate key");
        assert!(e("a[lots] = x").message.contains("category"));
        assert!(e("a[one] = x").message.contains("other"));
        assert!(e("a = {oops").message.contains("unclosed"));
        assert!(e("a = }").message.contains("stray"));
        assert!(e("a b = c").message.contains("keys"));
        assert!(e("a = 1\na[other] = 2").message.contains("both"));
    }
}
