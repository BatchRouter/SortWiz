//! The small language for folders and names: `{year}/{month} {place}/{name}`.
//!
//! * `{artist}` is a fact about the file.
//! * `{album artist|artist|"Unknown artist"}` takes the first one that is known.
//! * `[{track} ]` is left out as a whole when a fact in it is missing.
//! * `/` starts a new folder.
//!
//! Text from a file never makes a folder of its own: a `/` in a song title is
//! replaced, and so is everything a Windows, macOS or Linux disk refuses.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Text(String),
    /// Facts in order of preference; the last can be fixed text.
    Fact(Vec<String>, Option<String>),
    Optional(Vec<Part>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern(Vec<Part>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unclosed(char),
    Stray(char),
    Unknown(String),
    Empty,
}

impl fmt::Display for Problem {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unclosed(open) => write!(out, "A {open} is not closed."),
            Self::Stray(close) => write!(out, "There is a {close} without a beginning."),
            Self::Unknown(name) => write!(out, "There is no fact called {{{name}}}."),
            Self::Empty => write!(out, "Write at least one fact, such as {{name}}."),
        }
    }
}

impl Pattern {
    /// Reads a pattern. `known` tells whether a fact exists.
    pub fn read(text: &str, known: impl Fn(&str) -> bool) -> Result<Self, Problem> {
        let mut letters = text.chars().peekable();
        let parts = Self::parts(&mut letters, None, &known)?;
        if parts.is_empty() {
            return Err(Problem::Empty);
        }
        Ok(Self(parts))
    }

    fn parts(
        letters: &mut std::iter::Peekable<std::str::Chars<'_>>,
        end: Option<char>,
        known: &impl Fn(&str) -> bool,
    ) -> Result<Vec<Part>, Problem> {
        let mut parts = Vec::new();
        let mut text = String::new();
        while let Some(letter) = letters.next() {
            match letter {
                '{' | '[' => {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(if letter == '[' {
                        Part::Optional(Self::parts(letters, Some(']'), known)?)
                    } else {
                        Self::fact(letters, known)?
                    });
                }
                _ if Some(letter) == end => {
                    if !text.is_empty() {
                        parts.push(Part::Text(text));
                    }
                    return Ok(parts);
                }
                '}' | ']' => return Err(Problem::Stray(letter)),
                _ => text.push(letter),
            }
        }
        if end.is_some() {
            return Err(Problem::Unclosed('['));
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(parts)
    }

    fn fact(
        letters: &mut impl Iterator<Item = char>,
        known: &impl Fn(&str) -> bool,
    ) -> Result<Part, Problem> {
        let mut inside = String::new();
        loop {
            match letters.next() {
                Some('}') => break,
                Some(letter) => inside.push(letter),
                None => return Err(Problem::Unclosed('{')),
            }
        }
        let (mut names, mut otherwise) = (Vec::new(), None);
        for choice in inside.split('|') {
            let choice = choice.trim();
            if let Some(text) = choice.strip_prefix('"').and_then(|c| c.strip_suffix('"')) {
                otherwise = Some(text.to_owned());
                break;
            }
            let name = choice.to_lowercase();
            if !known(&name) {
                return Err(Problem::Unknown(choice.to_owned()));
            }
            names.push(name);
        }
        Ok(Part::Fact(names, otherwise))
    }

    /// Fills the pattern in. `Err` names the first fact that is missing.
    pub fn fill(&self, fact: &impl Fn(&str) -> Option<String>) -> Result<Vec<String>, String> {
        let mut out = String::new();
        Self::fill_parts(&self.0, fact, &mut out)?;
        Ok(out
            .split('/')
            .map(clean)
            .filter(|p| !p.is_empty())
            .collect())
    }

    fn fill_parts(
        parts: &[Part],
        fact: &impl Fn(&str) -> Option<String>,
        out: &mut String,
    ) -> Result<(), String> {
        for part in parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Fact(names, otherwise) => {
                    let value = names
                        .iter()
                        .filter_map(|name| fact(name))
                        .find(|value| !value.trim().is_empty())
                        .or_else(|| otherwise.clone())
                        .ok_or_else(|| names.first().cloned().unwrap_or_default())?;
                    // Only the pattern itself makes folders.
                    out.push_str(value.trim().replace(['/', '\\'], "-").as_str());
                }
                Part::Optional(parts) => {
                    let mut inner = String::new();
                    if Self::fill_parts(parts, fact, &mut inner).is_ok() {
                        out.push_str(&inner);
                    }
                }
            }
        }
        Ok(())
    }

    /// The facts the pattern asks for.
    pub fn facts(&self) -> Vec<&str> {
        fn collect<'a>(parts: &'a [Part], into: &mut Vec<&'a str>) {
            for part in parts {
                match part {
                    Part::Text(_) => {}
                    Part::Fact(names, _) => into.extend(names.iter().map(String::as_str)),
                    Part::Optional(parts) => collect(parts, into),
                }
            }
        }
        let mut names = Vec::new();
        collect(&self.0, &mut names);
        names
    }
}

/// Room for a number such as " (12)" and an ending in the 255 bytes a name can have.
const LONGEST: usize = 200;

/// Makes one folder or file name that every system accepts. A sorted folder
/// often ends up on a USB stick or a shared drive, so the strictest rules
/// (those of Windows) count everywhere.
pub fn clean(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut space = false;
    for letter in name.chars() {
        let letter = match letter {
            ':' => '-',
            '"' => '\'',
            '<' | '>' | '|' | '?' | '*' | '/' | '\\' => ' ',
            letter if letter.is_control() || is_invisible(letter) => ' ',
            letter => letter,
        };
        // A character that was taken out leaves no double space behind.
        if letter == ' ' && (space || out.is_empty()) {
            continue;
        }
        space = letter == ' ';
        out.push(letter);
    }
    while out.len() > LONGEST {
        out.pop();
    }
    // Windows drops dots and spaces at the end without a word, and a dot at the
    // beginning hides the file on Linux and macOS.
    let mut out = out.trim_matches(['.', ' ']).to_owned();
    if is_reserved(&out) {
        out.insert(0, '_');
    }
    out
}

/// Marks that turn the direction of text or cannot be seen. A name can use them
/// to look like something else.
fn is_invisible(letter: char) -> bool {
    matches!(letter, '\u{00AD}' | '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        // Windows reads the small raised digits as digits too.
        || port.is_some_and(|port| {
            let mut letters = port.chars();
            matches!(letters.next(), Some('1'..='9' | '¹' | '²' | '³')) && letters.next().is_none()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(pattern: &str, facts: &[(&str, &str)]) -> Result<String, String> {
        Pattern::read(pattern, |_| true)
            .unwrap()
            .fill(&|name| {
                let found = facts.iter().find(|(key, _)| *key == name)?;
                Some(found.1.to_owned())
            })
            .map(|parts| parts.join("/"))
    }

    #[test]
    fn facts_become_folders_and_names() {
        let facts = [("year", "2024"), ("month", "07"), ("name", "IMG_1")];
        assert_eq!(
            fill("{year}/{month}/{name}", &facts).unwrap(),
            "2024/07/IMG_1"
        );
        assert_eq!(fill("{ Year }-{month}", &facts).unwrap(), "2024-07");
    }

    #[test]
    fn a_missing_fact_is_named_unless_there_is_another_way() {
        let facts = [("artist", "Robyn"), ("title", "Honey")];
        assert_eq!(fill("{album}/{title}", &facts), Err("album".into()));
        assert_eq!(
            fill("{album artist|artist}/{title}", &facts).unwrap(),
            "Robyn/Honey"
        );
        assert_eq!(
            fill("{album|\"Singles\"}/{title}", &facts).unwrap(),
            "Singles/Honey"
        );
        assert_eq!(fill("[{track} - ]{title}", &facts).unwrap(), "Honey");
        // A fact that is there but empty is missing too.
        assert_eq!(fill("{album}", &[("album", "  ")]), Err("album".into()));
    }

    #[test]
    fn text_from_a_file_makes_no_folders() {
        assert_eq!(fill("{artist}", &[("artist", "AC/DC")]).unwrap(), "AC-DC");
        assert_eq!(fill("a/{x}", &[("x", "../../etc")]).unwrap(), "a/-..-etc");
        assert_eq!(fill("a/{x}/b", &[("x", "..")]).unwrap(), "a/b");
    }

    #[test]
    fn names_fit_every_system() {
        assert_eq!(clean("What? \"Yes\": <no>."), "What 'Yes'- no");
        assert_eq!(clean("con.txt"), "_con.txt");
        assert_eq!(clean("conin$"), "_conin$");
        assert_eq!(clean("ConOut$ .txt"), "_ConOut$ .txt");
        assert_eq!(clean("CONOUT$2"), "CONOUT$2");
        assert_eq!(clean("COM1"), "_COM1");
        assert_eq!(clean("lpt²"), "_lpt²");
        assert_eq!(clean("COM0"), "COM0");
        assert_eq!(clean("console"), "console");
        assert_eq!(clean("...And You"), "And You");
        assert_eq!(clean("a\u{61C}b\u{2028}c"), "a b c");
        assert_eq!(clean("photo\u{202E}gpj.exe"), "photo gpj.exe");
        assert_eq!(clean(" . "), "");
        let long = clean(&"å".repeat(300));
        assert!(long.len() <= LONGEST && long.chars().all(|c| c == 'å'));
    }

    #[test]
    fn mistakes_are_explained() {
        let read = |text| Pattern::read(text, |name| name == "year").unwrap_err();
        assert_eq!(read("{year"), Problem::Unclosed('{'));
        assert_eq!(read("[{year}"), Problem::Unclosed('['));
        assert_eq!(read("year}"), Problem::Stray('}'));
        assert_eq!(read("{yaer}"), Problem::Unknown("yaer".into()));
        assert_eq!(read(""), Problem::Empty);
    }
}
