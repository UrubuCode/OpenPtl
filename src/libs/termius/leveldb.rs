//! Complete reading of a stopped LevelDB, without opening it for writing.
//!
//! A LevelDB library would recover the database on open, and that writes into the
//! folder of another program. Here we only read: the manifest says which files count,
//! and of each key the newest version is kept.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{anyhow, Context, Result};

const BLOCK: usize = 32 * 1024;
/// Far above what is expected; avoids reserving whatever a corrupted file asks for.
const MAX_FILE: u64 = 512 * 1024 * 1024;

pub type Entries = Vec<(Vec<u8>, Vec<u8>)>;

#[derive(Default)]
struct Latest(HashMap<Vec<u8>, (u64, Option<Vec<u8>>)>);

impl Latest {
    fn put(&mut self, key: &[u8], sequence: u64, value: Option<&[u8]>) {
        let newer = self.0.get(key).is_none_or(|(seen, _)| sequence >= *seen);
        if newer {
            let value = value.map(<[u8]>::to_vec);
            self.0.insert(key.to_vec(), (sequence, value));
        }
    }
}

pub fn read_all(folder: &Path) -> Result<Entries> {
    let live = live_files(folder)?;
    let mut latest = Latest::default();
    for number in &live.tables {
        let table = read(&folder.join(format!("{number:06}.ldb")))?;
        read_table(&table, &mut latest)?;
    }
    for item in fs::read_dir(folder)? {
        let path = item?.path();
        let number = path
            .file_stem()
            .and_then(|name| name.to_str()?.parse().ok());
        let is_log = path.extension().is_some_and(|kind| kind == "log");
        if is_log && number.is_some_and(|number: u64| number >= live.first_log) {
            for record in log_records(&read(&path)?) {
                read_batch(&record, &mut latest)?;
            }
        }
    }
    let alive = latest.0.into_iter();
    Ok(alive
        .filter_map(|(key, (_, value))| Some((key, value?)))
        .collect())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let failed = || "Could not read the Termius data. Close it and try again.";
    let size = fs::metadata(path).with_context(failed)?.len();
    if size > MAX_FILE {
        return Err(damaged());
    }
    fs::read(path).with_context(failed)
}

fn damaged() -> anyhow::Error {
    anyhow!("The Termius data is in an unexpected format")
}

/// Cursor over bytes, which fails instead of going past the end.
pub(super) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or_else(damaged)?;
        self.0 = rest;
        Ok(taken)
    }

    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(damaged())
    }

    pub fn size(&mut self) -> Result<usize> {
        Ok(usize::try_from(self.varint()?)?)
    }

    fn slice(&mut self) -> Result<&'a [u8]> {
        let size = self.size()?;
        self.take(size)
    }
}

/// Integer in increasing byte order.
pub(super) fn little(bytes: &[u8]) -> u64 {
    let digits = bytes.iter().rev();
    digits.fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

struct Live {
    tables: HashSet<u64>,
    first_log: u64,
}

/// A table that has already been replaced may remain in the folder, and reading it would bring back
/// deleted records.
fn live_files(folder: &Path) -> Result<Live> {
    let current = read(&folder.join("CURRENT"))?;
    let name = std::str::from_utf8(&current)?.trim();
    if !name.starts_with("MANIFEST-") || name.contains(['/', '\\']) {
        return Err(damaged());
    }
    let mut live = Live {
        tables: HashSet::new(),
        first_log: 0,
    };
    for record in log_records(&read(&folder.join(name))?) {
        let mut edit = Reader(&record);
        while !edit.0.is_empty() {
            match edit.varint()? {
                1 => drop(edit.slice()?),
                2 => live.first_log = edit.varint()?,
                3 | 4 | 9 => drop(edit.varint()?),
                5 => {
                    edit.varint()?;
                    edit.slice()?;
                }
                6 => {
                    edit.varint()?;
                    live.tables.remove(&edit.varint()?);
                }
                7 => {
                    edit.varint()?;
                    live.tables.insert(edit.varint()?);
                    edit.varint()?;
                    edit.slice()?;
                    edit.slice()?;
                }
                _ => return Err(damaged()),
            }
        }
    }
    Ok(live)
}

/// Records of a journal file. The last one may be half written, if the
/// program crashed while writing: it is ignored, as LevelDB does.
fn log_records(file: &[u8]) -> Vec<Vec<u8>> {
    let mut records = Vec::new();
    let mut partial: Vec<u8> = Vec::new();
    for block in file.chunks(BLOCK) {
        let mut rest = block;
        while let Some((header, body)) = rest.split_at_checked(7) {
            let size = usize::from(u16::from_le_bytes([header[4], header[5]]));
            let Some((data, after)) = body.split_at_checked(size) else {
                break;
            };
            rest = after;
            match header[6] {
                1 => records.push(data.to_vec()),
                2 => partial = data.to_vec(),
                3 => partial.extend_from_slice(data),
                4 => {
                    partial.extend_from_slice(data);
                    records.push(std::mem::take(&mut partial));
                }
                _ => break,
            }
        }
    }
    records
}

fn read_batch(record: &[u8], latest: &mut Latest) -> Result<()> {
    let mut batch = Reader(record);
    let first = little(batch.take(8)?);
    let count = little(batch.take(4)?);
    for sequence in first..first.saturating_add(count) {
        match batch.byte()? {
            0 => latest.put(batch.slice()?, sequence, None),
            1 => {
                let key = batch.slice()?;
                latest.put(key, sequence, Some(batch.slice()?));
            }
            _ => return Err(damaged()),
        }
    }
    Ok(())
}

fn read_table(table: &[u8], latest: &mut Latest) -> Result<()> {
    let footer = table.len().checked_sub(48).ok_or_else(damaged)?;
    let mut footer = Reader(&table[footer..]);
    footer.varint()?;
    footer.varint()?;
    let index = read_block(table, footer.size()?, footer.size()?)?;
    for (_, handle) in entries(&index)? {
        let mut handle = Reader(&handle);
        let block = read_block(table, handle.size()?, handle.size()?)?;
        for (key, value) in entries(&block)? {
            let (name, tail) = key
                .len()
                .checked_sub(8)
                .map(|end| key.split_at(end))
                .ok_or_else(damaged)?;
            let tail = little(tail);
            let kept = (tail & 0xff == 1).then_some(value.as_slice());
            latest.put(name, tail >> 8, kept);
        }
    }
    Ok(())
}

fn read_block(table: &[u8], start: usize, size: usize) -> Result<Vec<u8>> {
    let end = start.checked_add(size).ok_or_else(damaged)?;
    let data = table.get(start..end).ok_or_else(damaged)?;
    match table.get(end) {
        Some(0) => Ok(data.to_vec()),
        Some(1) => Ok(snap::raw::Decoder::new().decompress_vec(data)?),
        _ => Err(damaged()),
    }
}

fn entries(block: &[u8]) -> Result<Entries> {
    let tail = block.len().checked_sub(4).ok_or_else(damaged)?;
    let restarts = usize::try_from(little(&block[tail..]))?;
    let end = restarts
        .checked_mul(4)
        .and_then(|size| tail.checked_sub(size))
        .ok_or_else(damaged)?;
    let mut reader = Reader(&block[..end]);
    let mut key: Vec<u8> = Vec::new();
    let mut found = Vec::new();
    while !reader.0.is_empty() {
        let (shared, unshared, size) = (reader.size()?, reader.size()?, reader.size()?);
        if shared > key.len() {
            return Err(damaged());
        }
        key.truncate(shared);
        key.extend_from_slice(reader.take(unshared)?);
        found.push((key.clone(), reader.take(size)?.to_vec()));
    }
    Ok(found)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }

    fn slice(data: &[u8]) -> Vec<u8> {
        [varint(data.len() as u64), data.to_vec()].concat()
    }

    /// Journal with each record split into pieces that respect the blocks.
    fn log(records: &[Vec<u8>]) -> Vec<u8> {
        let mut file = Vec::new();
        for record in records {
            let mut rest = record.as_slice();
            let mut first = true;
            loop {
                let room = BLOCK - file.len() % BLOCK;
                if room < 8 {
                    file.resize(file.len() + room, 0);
                    continue;
                }
                let (now, later) = rest.split_at(rest.len().min(room - 7));
                let kind = match (first, later.is_empty()) {
                    (true, true) => 1,
                    (true, false) => 2,
                    (false, false) => 3,
                    (false, true) => 4,
                };
                file.extend([0; 4]);
                file.extend((now.len() as u16).to_le_bytes());
                file.push(kind);
                file.extend(now);
                (rest, first) = (later, false);
                if rest.is_empty() {
                    break;
                }
            }
        }
        file
    }

    type Change<'a> = (&'a [u8], Option<&'a [u8]>);

    fn batch(sequence: u64, changes: &[Change]) -> Vec<u8> {
        let mut out = sequence.to_le_bytes().to_vec();
        out.extend((changes.len() as u32).to_le_bytes());
        for (key, value) in changes {
            out.push(u8::from(value.is_some()));
            out.extend(slice(key));
            out.extend(value.map(slice).unwrap_or_default());
        }
        out
    }

    fn block(items: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut last: &[u8] = &[];
        for (key, value) in items {
            let shared = key.iter().zip(last).take_while(|(a, b)| a == b).count();
            out.extend(varint(shared as u64));
            out.extend(varint((key.len() - shared) as u64));
            out.extend(varint(value.len() as u64));
            out.extend(&key[shared..]);
            out.extend(value);
            last = key;
        }
        out.extend([0, 0, 0, 0, 1, 0, 0, 0]);
        out
    }

    fn table(sequence: u64, changes: &[Change]) -> Vec<u8> {
        let items: Vec<_> = changes
            .iter()
            .map(|(key, value)| {
                let tail = (sequence << 8) | u64::from(value.is_some());
                let key = [key.to_vec(), tail.to_le_bytes().to_vec()].concat();
                (key, value.unwrap_or_default().to_vec())
            })
            .collect();
        let data = snap::raw::Encoder::new().compress_vec(&block(&items));
        let data = data.expect("compress");
        let handle = [varint(0), varint(data.len() as u64)].concat();
        let index = block(&[(b"z".to_vec(), handle)]);
        let mut file = data.clone();
        file.extend([1, 0, 0, 0, 0]);
        let start = file.len() as u64;
        file.extend(&index);
        file.extend([0; 5]);
        let mut footer = [varint(0), varint(0)].concat();
        footer.extend(varint(start));
        footer.extend(varint(index.len() as u64));
        footer.resize(48, 0);
        file.extend(footer);
        file
    }

    /// Database with the changes in the journal. Also used by the tests above.
    pub fn write_log(folder: &Path, changes: &[Change]) {
        fs::write(folder.join("CURRENT"), "MANIFEST-000001\n").expect("CURRENT");
        let edit = [varint(2), varint(3)].concat();
        fs::write(folder.join("MANIFEST-000001"), log(&[edit])).expect("manifest");
        fs::write(folder.join("000003.log"), log(&[batch(1, changes)])).expect("journal");
    }

    fn sorted(folder: &Path) -> Entries {
        let mut all = read_all(folder).expect("read");
        all.sort();
        all
    }

    #[test]
    fn the_newest_value_wins_and_replaced_files_are_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path();
        fs::write(folder.join("CURRENT"), "MANIFEST-000001\n").expect("CURRENT");
        let new_file = |number| {
            let sizes = [varint(7), varint(0), varint(number), varint(9)].concat();
            [sizes, slice(b"a"), slice(b"z")].concat()
        };
        let edits = [
            new_file(4),
            [varint(6), varint(0), varint(4)].concat(),
            [new_file(5), varint(2), varint(7)].concat(),
        ];
        fs::write(folder.join("MANIFEST-000001"), log(&edits)).expect("manifest");
        // No. 4 went out of use: whatever exists only in it was deleted.
        let old = table(1, &[(b"aa", Some(b"velho")), (b"ab", Some(b"excluido"))]);
        fs::write(folder.join("000004.ldb"), old).expect("table");
        let now = table(
            5,
            &[(b"aa", Some(b"novo")), (b"ac", Some(b"c")), (b"ad", None)],
        );
        fs::write(folder.join("000005.ldb"), now).expect("table");
        let stale = log(&[batch(2, &[(b"ae", Some(b"antigo"))])]);
        fs::write(folder.join("000006.log"), stale).expect("journal");
        let big = vec![b'x'; 70_000];
        let recent = [batch(8, &[(b"ac", None), (b"af", Some(&big))])];
        let mut recent = log(&recent);
        // A crash in the middle of a write.
        recent.extend([0, 0, 0, 0, 200, 0, 1, 9]);
        fs::write(folder.join("000007.log"), recent).expect("journal");

        let expected = [(b"aa".to_vec(), b"novo".to_vec()), (b"af".to_vec(), big)];
        assert_eq!(sorted(folder), expected);
    }

    #[test]
    fn damaged_files_are_errors_and_never_panics() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path();
        assert!(read_all(folder).is_err(), "without CURRENT");
        fs::write(folder.join("CURRENT"), "../fora\n").expect("CURRENT");
        assert!(read_all(folder).is_err(), "name that leaves the folder");
        let good = table(1, &[(b"aa", Some(b"valor"))]);
        for end in 0..good.len() {
            let _ = read_table(&good[..end], &mut Latest::default());
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0xff;
            let _ = read_table(&bad, &mut Latest::default());
        }
    }
}
