//! Merge Firefox visits into a browser history file. Requires the `sqlite3` CLI.

#[path = "../src/app_id.rs"]
mod app_id;
#[path = "../src/history.rs"]
pub mod history;

use app_id::APP_ID;
#[path = "history_import/places.rs"]
mod places;
#[path = "history_import/running.rs"]
mod running;
#[cfg(test)]
#[path = "history_import/tests.rs"]
mod tests;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, ensure};
use history::access::{HistoryAccess, canonical_history_path, lock_history};
use history::{History, Record, replay_history_records};
use places::PlacesVisit;

const US_PER_MS: i64 = 1_000;
const EMBED: i64 = 4;
const DOWNLOAD: i64 = 7;
const FRAMED_LINK: i64 = 8;
const USAGE: &str = "usage: import_history [PLACES.SQLITE] [--force-out PATH]";

#[derive(Default, Debug, PartialEq, Eq)]
struct Counts {
    read: usize,
    non_http: usize,
    embed: usize,
    download: usize,
    framed_link: usize,
    duplicate: usize,
    imported: usize,
    date_range: Option<(i64, i64)>,
}

impl Counts {
    fn print(&self, output: &Path) {
        println!("Output: {}", output.display());
        println!("Visits read: {}", self.read);
        println!("Skipped non-HTTP(S): {}", self.non_http);
        println!("Skipped embed: {}", self.embed);
        println!("Skipped download: {}", self.download);
        println!("Skipped framed link: {}", self.framed_link);
        println!("Skipped duplicate: {}", self.duplicate);
        println!("Imported: {}", self.imported);
        match self.date_range {
            Some((first, last)) => println!(
                "Imported date range (UTC): {} to {}",
                date(first),
                date(last)
            ),
            None => println!("Imported date range (UTC): none"),
        }
    }
}

fn date(microseconds: i64) -> String {
    chrono::DateTime::from_timestamp_micros(microseconds).map_or_else(
        || format!("{microseconds} Unix µs"),
        |time| time.to_rfc3339(),
    )
}

struct Args {
    source: PathBuf,
    output: PathBuf,
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Args> {
    let mut source = None;
    let mut output = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--force-out") if output.is_none() => {
                output = Some(args.next().context(USAGE)?.into())
            }
            Some(arg) if arg.starts_with('-') => anyhow::bail!(USAGE),
            _ if source.is_none() => source = Some(PathBuf::from(arg)),
            _ => anyhow::bail!(USAGE),
        }
    }
    let source = source.map_or_else(default_places_path, Ok)?;
    let output = output.map_or_else(|| History::default_path().map_err(anyhow::Error::msg), Ok)?;
    Ok(Args { source, output })
}

fn default_places_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("locate Firefox profile: HOME is not set")?;
    Ok(PathBuf::from(home).join(".mozilla/firefox/mki81f0c.default/places.sqlite"))
}

fn import_history(source: &Path, output: &Path) -> Result<Counts> {
    let source = source
        .canonicalize()
        .with_context(|| format!("resolve Firefox Places {}", source.display()))?;
    let output = canonical_history_path(output)
        .with_context(|| format!("resolve output {}", output.display()))?;
    ensure!(
        !places::is_database_path(&source, &output),
        "output must not replace Firefox Places or its SQLite sidecar files"
    );
    running::refuse_running_browser(&output)?;
    let _lock = lock_history(&output, HistoryAccess::Import).map_err(anyhow::Error::msg)?;
    let existing = read_existing(&output)?;
    let rows = places::read_visits(&source)?;
    merge_visits(&output, existing.as_deref(), rows)
}

fn merge_visits(
    output: &Path,
    existing: Option<&[Record]>,
    rows: Vec<PlacesVisit>,
) -> Result<Counts> {
    let mut counts = Counts {
        read: rows.len(),
        ..Counts::default()
    };
    let candidates: Vec<_> = rows
        .into_iter()
        .filter_map(|row| translate_visit(row, &mut counts))
        .collect();
    let additions = deduplicate(existing.unwrap_or_default(), &candidates);
    counts.duplicate = candidates.len() - additions.len();
    counts.imported = additions.len();
    counts.date_range = imported_range(&additions);
    if existing.is_none() || !additions.is_empty() {
        write_merged(output, existing.unwrap_or_default(), additions)?;
    }
    Ok(counts)
}

fn read_existing(output: &Path) -> Result<Option<Vec<Record>>> {
    let file = match File::open(output) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("read existing history {}", output.display()));
        }
    };
    replay_history_records(output, file, Err)
        .map(Some)
        .map_err(anyhow::Error::msg)
}

fn translate_visit(row: PlacesVisit, counts: &mut Counts) -> Option<Record> {
    if !is_http(&row.url) {
        counts.non_http += 1;
        return None;
    }
    let excluded = match row.visit_type {
        EMBED => Some(&mut counts.embed),
        DOWNLOAD => Some(&mut counts.download),
        FRAMED_LINK => Some(&mut counts.framed_link),
        _ => None,
    };
    if let Some(counter) = excluded {
        *counter += 1;
        return None;
    }
    Some(Record {
        timestamp_ms: row.visit_date.div_euclid(US_PER_MS),
        t_us: Some(row.visit_date),
        url: row.url,
        title: row.title.unwrap_or_default(),
        kind: None,
    })
}

fn is_http(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn exact_timestamp(record: &Record) -> i128 {
    record.t_us.map_or_else(
        || i128::from(record.timestamp_ms) * i128::from(US_PER_MS),
        i128::from,
    )
}

fn visit_key(record: &Record) -> (&str, i128) {
    (&record.url, exact_timestamp(record))
}

fn deduplicate<'a>(existing: &'a [Record], incoming: &'a [Record]) -> Vec<&'a Record> {
    let mut seen: HashSet<_> = existing.iter().map(visit_key).collect();
    incoming
        .iter()
        .filter(|record| seen.insert(visit_key(record)))
        .collect()
}

fn imported_range(additions: &[&Record]) -> Option<(i64, i64)> {
    Some((additions.first()?.t_us?, additions.last()?.t_us?))
}

fn write_merged(output: &Path, existing: &[Record], additions: Vec<&Record>) -> Result<()> {
    // A stable sort keeps existing visits before imported ties, and the Places
    // query already orders imported visits by date and ID.
    let mut records: Vec<_> = existing.iter().chain(additions).collect();
    records.sort_by_key(|record| exact_timestamp(record));
    write_atomic(output, &records).with_context(|| format!("replace history {}", output.display()))
}

fn write_atomic(output: &Path, records: &[&Record]) -> Result<()> {
    let dir = output
        .parent()
        .ok_or_else(|| anyhow!("missing output directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).context("create temporary history file")?;
    write_records(temp.as_file_mut(), records).context("write merged JSON Lines")?;
    temp.as_file().sync_all().context("sync merged history")?;
    running::refuse_running_browser(output)?;
    temp.persist(output)
        .context("rename temporary history file")?;
    Ok(())
}

fn write_records(file: &mut File, records: &[&Record]) -> Result<()> {
    let mut writer = BufWriter::new(file);
    for record in records {
        serde_json::to_writer(&mut writer, record)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    let args = parse_args(std::env::args_os().skip(1))?;
    import_history(&args.source, &args.output)?.print(&args.output);
    Ok(())
}
