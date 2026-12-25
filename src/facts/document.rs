//! Documents and books: the title, who wrote it, the date and what it is.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use quick_xml::events::Event;

use super::{Facts, Source};
use crate::scan::{self, File};

/// Larger files are only sorted by their names, because reading one takes it
/// whole into memory.
const LARGE_PDF: u64 = 40 << 20;
const SMALL: u64 = 4 << 20;

/// What a document is, with the words that give it away. The first match wins,
/// so the narrow ones come first.
const TYPES: &[(&str, &[&str])] = &[
    (
        "Payslips",
        &[
            "payslip",
            "pay slip",
            "lönespec",
            "lönebesked",
            "gehaltsabrechnung",
        ],
    ),
    (
        "Bank statements",
        &[
            "bank statement",
            "account statement",
            "kontoutdrag",
            "kontoauszug",
        ],
    ),
    (
        "Receipts",
        &[
            "receipt",
            "kvitto",
            "quittung",
            "orderbekräftelse",
            "order confirmation",
        ],
    ),
    ("Invoices", &["invoice", "faktura", "rechnung", "facture"]),
    (
        "Taxes",
        &[
            "tax return",
            "inkomstdeklaration",
            "skattebesked",
            "deklaration",
            "steuerbescheid",
        ],
    ),
    ("Insurance", &["insurance", "försäkring", "versicherung"]),
    (
        "Contracts",
        &["contract", "agreement", "avtal", "vertrag", "hyreskontrakt"],
    ),
    (
        "Tickets",
        &[
            "boarding pass",
            "e-ticket",
            "biljett",
            "ticket",
            "itinerary",
        ],
    ),
    (
        "Resumes",
        &[
            "curriculum vitae",
            "resume",
            "résumé",
            "meritförteckning",
            "cv",
            "personligt brev",
        ],
    ),
    (
        "Certificates",
        &["certificate", "diploma", "intyg", "betyg", "zeugnis"],
    ),
    (
        "Manuals",
        &[
            "user manual",
            "user guide",
            "bruksanvisning",
            "instruction manual",
            "manual",
            "bedienungsanleitung",
        ],
    ),
    ("Presentations", &[]),
    ("Spreadsheets", &[]),
];

pub fn read(file: &File, facts: &mut Facts) {
    let path = &file.path;
    let ending = scan::ending(path);
    let mut text = String::new();
    match ending.as_str() {
        "pdf" => pdf(file, facts, &mut text),
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" => {
            office(path, &ending, facts, &mut text)
        }
        "txt" | "md" | "rtf" | "eml" => {
            let mut bytes = Vec::new();
            if let Ok(file) = fs::File::open(path) {
                let _ = file.take(8192).read_to_end(&mut bytes);
            }
            text = String::from_utf8_lossy(&bytes).into_owned();
        }
        _ => {}
    }
    if let Some(kind) = what(
        &scan::stem(path),
        facts.known("title").unwrap_or(""),
        &text,
        &ending,
    ) {
        facts.set("document type", kind);
    }
}

/// The name and the title count anywhere, the text only where a heading is.
fn what(stem: &str, title: &str, text: &str, ending: &str) -> Option<&'static str> {
    let find = |text: &str| {
        let text = text.to_lowercase().replace(['_', '-', '.'], " ");
        TYPES
            .iter()
            .find(|(_, words)| words.iter().any(|word| has_word(&text, word)))
            .map(|t| t.0)
    };
    let top: String = text.chars().take(400).collect();
    find(stem)
        .or_else(|| find(title))
        .or_else(|| find(&top))
        .or(match ending {
            "ppt" | "pptx" | "odp" | "key" => Some("Presentations"),
            "xls" | "xlsx" | "ods" | "csv" | "numbers" => Some("Spreadsheets"),
            _ => None,
        })
}

/// `cv` is not in `cvs`, but `bill` is in `bills` and `faktura` is in
/// `Elfaktura`.
fn has_word(text: &str, word: &str) -> bool {
    let word = &word.replace('-', " ");
    if word.chars().count() > 6 || word.contains(' ') {
        return text.contains(word.as_str());
    }
    let one = |part: &str| part == word || (word.len() > 3 && part.strip_suffix('s') == Some(word));
    text.split(|c: char| !c.is_alphanumeric()).any(one)
}

fn pdf(file: &File, facts: &mut Facts, text: &mut String) {
    if file.size > LARGE_PDF {
        return;
    }
    let Ok(found) = lopdf::Document::load_metadata(&file.path) else {
        return;
    };
    title(found.title.as_deref(), &file.path, facts);
    author(found.author.as_deref(), facts);
    if let Some((time, clock)) = found.creation_date.as_deref().and_then(pdf_date) {
        facts.date(time, clock, Source::Inside);
    }
    if let Ok(document) = lopdf::Document::load(&file.path)
        && let Ok(found) = document.extract_text(&[1])
    {
        *text = found;
    }
}

/// `D:20240712153012+02'00'`
fn pdf_date(text: &str) -> Option<(NaiveDateTime, bool)> {
    let digits: String = text
        .trim_start_matches("D:")
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let day = NaiveDate::parse_from_str(digits.get(..8)?, "%Y%m%d").ok()?;
    let time = digits
        .get(8..14)
        .and_then(|time| NaiveTime::parse_from_str(time, "%H%M%S").ok());
    Some((day.and_time(time.unwrap_or(NaiveTime::MIN)), time.is_some()))
}

/// Word, Excel, OpenDocument and EPUB files are zip files with XML inside.
fn office(path: &Path, ending: &str, facts: &mut Facts, text: &mut String) {
    let Ok(file) = fs::File::open(path) else {
        return;
    };
    let Ok(mut zip) = zip::ZipArchive::new(std::io::BufReader::new(file)) else {
        return;
    };
    let about = match ending {
        "epub" => zip
            .file_names()
            .flatten()
            .find(|name| name.ends_with(".opf"))
            .map(|name| name.into_owned()),
        "odt" | "ods" | "odp" => Some("meta.xml".to_owned()),
        _ => Some("docProps/core.xml".to_owned()),
    };
    let mut part = |name: &str| {
        let mut bytes = Vec::new();
        zip.by_name(name)
            .ok()?
            .take(SMALL)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    };
    if let Some(bytes) = about.and_then(|name| part(&name)) {
        let found = xml(
            &bytes,
            &[
                "title",
                "creator",
                "initial-creator",
                "created",
                "creation-date",
                "date",
            ],
        );
        let get = |name| found.get(name).map(String::as_str);
        title(get("title"), path, facts);
        author(get("initial-creator").or(get("creator")), facts);
        let date = get("created")
            .or(get("creation-date"))
            .or(get("date"))
            .and_then(iso_date);
        if let Some((time, clock)) = date {
            facts.date(time, clock, Source::Inside);
        }
    }
    let body = match ending {
        "docx" => "word/document.xml",
        "odt" => "content.xml",
        _ => return,
    };
    if let Some(bytes) = part(body) {
        *text = words(&bytes, 400);
    }
}

/// Programs fill the title in with nonsense, so not every title is one.
fn title(title: Option<&str>, path: &Path, facts: &mut Facts) {
    let Some(title) = title.map(str::trim) else {
        return;
    };
    let low = title.to_lowercase();
    let nonsense = title.chars().count() < 4
        || !title.chars().any(char::is_alphabetic)
        || title.contains('\u{FFFD}')
        || low.starts_with("microsoft ")
        || [
            "untitled",
            "namnlös",
            "document",
            "dokument",
            "presentation",
            "print",
            "scan",
        ]
        .iter()
        .any(|word| low.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ') == *word)
        || [
            ".doc", ".docx", ".pdf", ".xls", ".xlsx", ".indd", ".qxd", ".tex", ".dvi",
        ]
        .iter()
        .any(|ending| low.ends_with(ending));
    if !nonsense && title != scan::stem(path) {
        facts.set("title", title);
    }
}

fn author(author: Option<&str>, facts: &mut Facts) {
    let Some(author) = author.map(str::trim) else {
        return;
    };
    let known = [
        "user",
        "administrator",
        "admin",
        "owner",
        "unknown",
        "python-docx",
        "anonymous",
    ];
    if !known.contains(&author.to_lowercase().as_str()) {
        facts.set("author", author);
    }
}

pub fn small_file(path: &Path) -> Option<Vec<u8>> {
    let small = fs::metadata(path).is_ok_and(|meta| meta.len() <= SMALL);
    small.then(|| fs::read(path).ok()).flatten()
}

/// `2024-07-12T15:30:12+02:00`, `2024-07-12` or `2024`.
pub fn iso_date(text: &str) -> Option<(NaiveDateTime, bool)> {
    let text = text.trim();
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some((time.naive_local(), true));
    }
    let plain = text.get(..19).and_then(|text| {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S")
            .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y:%m:%d %H:%M:%S"))
            .ok()
    });
    if let Some(time) = plain {
        return Some((time, true));
    }
    let day = NaiveDate::parse_from_str(text.get(..10).unwrap_or(text), "%Y-%m-%d").ok()?;
    Some((day.and_time(NaiveTime::MIN), false))
}

/// The first text of each wanted element or attribute, without its prefix.
pub fn xml(bytes: &[u8], wanted: &[&'static str]) -> HashMap<&'static str, String> {
    let mut reader = quick_xml::Reader::from_reader(bytes);
    let mut found: HashMap<&'static str, String> = HashMap::new();
    let mut inside = None;
    let want = |name: &str| {
        let name = name.rsplit(':').next().unwrap_or(name);
        wanted.iter().find(|wanted| **wanted == name).copied()
    };
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(tag) | Event::Empty(tag)) => {
                if let Some(name) = want(tag.name().as_ref()) {
                    inside = Some(name);
                }
                for attribute in tag.attributes().flatten() {
                    if let Some(name) = want(attribute.key.as_ref()) {
                        found
                            .entry(name)
                            .or_insert_with(|| attribute.value.to_string());
                    }
                }
            }
            Ok(Event::Text(text)) => {
                if let Some(name) = inside
                    && !text.trim().is_empty()
                {
                    found.entry(name).or_default().push_str(&text);
                }
            }
            Ok(Event::GeneralRef(part)) => {
                if let Some(name) = inside {
                    found.entry(name).or_default().push_str(&letter(&part));
                }
            }
            Ok(Event::End(tag)) if want(tag.name().as_ref()).is_some() => inside = None,
            Ok(Event::Eof) | Err(_) => return found,
            Ok(_) => {}
        }
        buffer.clear();
    }
}

/// `&amp;` and `&#229;`
fn letter(part: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(letter)) = part.resolve_char_ref() {
        return letter.to_string();
    }
    quick_xml::escape::resolve_predefined_entity(part)
        .unwrap_or(" ")
        .to_owned()
}

/// The first letters of the text of an XML file.
fn words(bytes: &[u8], limit: usize) -> String {
    let mut reader = quick_xml::Reader::from_reader(bytes);
    let mut buffer = Vec::new();
    let mut out = String::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Text(text)) => out.push_str(&text),
            Ok(Event::GeneralRef(part)) => out.push_str(&letter(&part)),
            Ok(Event::End(tag)) if tag.name().as_ref().ends_with(":p") => out.push(' '),
            Ok(Event::Eof) | Err(_) => return out,
            Ok(_) => {}
        }
        if out.len() > limit * 4 {
            return out;
        }
        buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn documents_are_told_apart_by_their_words() {
        assert_eq!(what("Faktura 2024", "", "", "pdf"), Some("Invoices"));
        assert_eq!(
            what("scan0001", "", "Elfaktura\nBelopp", "pdf"),
            Some("Invoices")
        );
        assert_eq!(what("scan0001", "", "KVITTO nr 3", "pdf"), Some("Receipts"));
        assert_eq!(what("my_cv", "", "", "docx"), Some("Resumes"));
        assert_eq!(what("cvs-notes", "", "", "txt"), None);
        assert_eq!(what("budget", "", "", "xlsx"), Some("Spreadsheets"));
        assert_eq!(what("notes", "", "", "txt"), None);
    }

    #[test]
    fn dates_in_documents() {
        assert_eq!(
            pdf_date("D:20240712153012+02'00'").unwrap().0.to_string(),
            "2024-07-12 15:30:12"
        );
        assert_eq!(
            iso_date("2024-07-12T15:30:12Z").unwrap().0.to_string(),
            "2024-07-12 15:30:12"
        );
        assert_eq!(
            iso_date("2024-07-12").unwrap(),
            (iso_date("2024-07-12").unwrap().0, false)
        );
        assert_eq!(iso_date("soon"), None);
    }

    #[test]
    fn a_word_file_tells_its_title() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.docx");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("docProps/core.xml", options).unwrap();
        zip.write_all(br#"<cp:p xmlns:dc="x"><dc:title>Rent &amp; more</dc:title><dc:creator>Eva</dc:creator><dcterms:created>2024-07-12T10:00:00Z</dcterms:created></cp:p>"#).unwrap();
        zip.start_file("word/document.xml", options).unwrap();
        zip.write_all(b"<w:d><w:p><w:t>Hyreskontrakt</w:t></w:p></w:d>")
            .unwrap();
        zip.finish().unwrap();
        let mut facts = Facts::default();
        let file = File {
            size: 1,
            changed: std::time::SystemTime::now(),
            path,
        };
        read(&file, &mut facts);
        assert_eq!(facts.known("title"), Some("Rent & more"));
        assert_eq!(facts.known("author"), Some("Eva"));
        assert_eq!(facts.known("document type"), Some("Contracts"));
        assert_eq!(facts.by_time("date").as_deref(), Some("2024-07-12"));
    }

    #[test]
    fn a_very_large_pdf_is_not_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.pdf");
        let mut document = lopdf::Document::with_version("1.5");
        let info = lopdf::dictionary! { "Title" => lopdf::Object::string_literal("Rent and more") };
        let info = document.add_object(info);
        document.trailer.set("Info", info);
        document.save(&path).unwrap();
        for (size, title) in [(LARGE_PDF, Some("Rent and more")), (LARGE_PDF + 1, None)] {
            let mut facts = Facts::default();
            let file = File {
                size,
                changed: std::time::SystemTime::now(),
                path: path.clone(),
            };
            read(&file, &mut facts);
            assert_eq!(facts.known("title"), title);
        }
    }
}
