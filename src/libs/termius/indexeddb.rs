//! The tables of Chromium's IndexedDB, kept in a LevelDB, and the values
//! that V8 wrote into them. Only the subset that appears in data records.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, Result};
use serde_json::{Map, Number, Value};

use super::leveldb::{little, read_all, Reader};

/// Objects inside objects: real data has two or three levels.
const MAX_DEPTH: usize = 32;

#[derive(Default)]
pub struct Databases {
    /// Records by database name. In Termius, each one has a single table.
    rows: HashMap<String, Vec<Value>>,
    /// Records that could not be understood, by database name.
    unreadable: HashMap<String, usize>,
}

impl Databases {
    pub fn open(folder: &Path) -> Result<Self> {
        let entries = read_all(folder)?;
        let mut names = HashMap::new();
        for (key, value) in &entries {
            if let Some(name) = database_name(key) {
                names.insert(little(value), name);
            }
        }
        let mut found = Self::default();
        for (key, value) in &entries {
            let Some((id, store, index, primary)) = prefix(key) else {
                continue;
            };
            // Index 1 holds the records; the others are ready-made searches.
            let (true, Some(name)) = (store != 0 && index == 1, names.get(&id)) else {
                continue;
            };
            match record(value) {
                Ok(mut row) => {
                    restore_number(&mut row, primary);
                    found.rows.entry(name.clone()).or_default().push(row);
                }
                Err(_) => *found.unreadable.entry(name.clone()).or_default() += 1,
            }
        }
        Ok(found)
    }

    pub fn rows(&self, name: &str) -> &[Value] {
        self.rows.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn unreadable(&self, name: &str) -> usize {
        self.unreadable.get(name).copied().unwrap_or_default()
    }
}

/// When it is the browser that numbers the record, the number stays only in the key of the
/// table: it gives it back to the field on every read, and here the same is done.
fn restore_number(row: &mut Value, primary: &[u8]) {
    const NUMBER: u8 = 3;
    let (Some(row), Some((&NUMBER, digits))) = (row.as_object_mut(), primary.split_first()) else {
        return;
    };
    let Ok(digits) = <[u8; 8]>::try_from(digits) else {
        return;
    };
    let number = f64::from_le_bytes(digits);
    if number >= 1.0 && number.fract() == 0.0 {
        row.entry("local_id").or_insert(Value::from(number as u64));
    }
}

/// Database, table and index the key belongs to, and the rest of it.
fn prefix(key: &[u8]) -> Option<(u64, u64, u64, &[u8])> {
    let (sizes, rest) = key.split_first()?;
    let (database, rest) = rest.split_at_checked(usize::from(sizes >> 5) + 1)?;
    let (store, rest) = rest.split_at_checked(usize::from((sizes >> 2) & 7) + 1)?;
    let (index, rest) = rest.split_at_checked(usize::from(sizes & 3) + 1)?;
    Some((little(database), little(store), little(index), rest))
}

/// The key that links the name of a database to its number.
fn database_name(key: &[u8]) -> Option<String> {
    const DATABASE_NAME: u8 = 201;
    let (0, 0, 0, rest) = prefix(key)? else {
        return None;
    };
    let mut reader = Reader(rest);
    if reader.byte().ok()? != DATABASE_NAME {
        return None;
    }
    let origin = reader.size().ok()?;
    reader.take(origin.checked_mul(2)?).ok()?;
    let size = reader.size().ok()?;
    let name = reader.take(size.checked_mul(2)?).ok()?;
    Some(utf16(name, u16::from_be_bytes))
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| unit(*pair)).collect();
    String::from_utf16_lossy(&units)
}

fn strange() -> anyhow::Error {
    anyhow!("Record in an unknown format")
}

/// Record version, Blink envelope and V8 envelope come before the value.
fn record(stored: &[u8]) -> Result<Value> {
    let mut reader = Reader(stored);
    reader.varint()?;
    let unpacked;
    // Large values: 0xFF 0x11 0x02 and the rest compressed.
    if let [0xff, 0x11, 0x02, packed @ ..] = reader.0 {
        unpacked = snap::raw::Decoder::new().decompress_vec(packed)?;
        reader = Reader(&unpacked);
    }
    let mut version = envelope(&mut reader)?;
    // From version 21 on, Blink stores here where an appendix is.
    if reader.0.first() == Some(&0xfe) {
        reader.take(13)?;
    }
    if reader.0.first() == Some(&0xff) {
        version = envelope(&mut reader)?;
    }
    if !(13..=16).contains(&version) {
        return Err(strange());
    }
    let mut values = Values {
        reader,
        seen: Vec::new(),
    };
    values.next(0)
}

fn envelope(reader: &mut Reader) -> Result<u64> {
    match reader.byte()? {
        0xff => reader.varint(),
        _ => Err(strange()),
    }
}

struct Values<'a> {
    reader: Reader<'a>,
    /// V8 writes a repeated object as a reference to its number.
    seen: Vec<Value>,
}

impl Values<'_> {
    fn next(&mut self, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(strange());
        }
        loop {
            let tag = self.reader.byte()?;
            return Ok(match tag {
                // Alignment.
                0 => continue,
                b'_' | b'0' => Value::Null,
                b'T' => Value::Bool(true),
                b'F' => Value::Bool(false),
                b'I' => {
                    let coded = self.reader.varint()?;
                    let half = i64::try_from(coded >> 1)?;
                    Value::from(if coded & 1 == 1 { -half - 1 } else { half })
                }
                b'U' => Value::from(self.reader.varint()?),
                b'N' => self.double()?,
                b'D' => {
                    let date = self.double()?;
                    self.remember(date)
                }
                b'"' => {
                    let size = self.reader.size()?;
                    let text = self.reader.take(size)?;
                    Value::String(text.iter().map(|byte| char::from(*byte)).collect())
                }
                b'S' => {
                    let size = self.reader.size()?;
                    let text = self.reader.take(size)?;
                    Value::String(String::from_utf8_lossy(text).into_owned())
                }
                b'c' => {
                    let size = self.reader.size()?;
                    Value::String(utf16(self.reader.take(size)?, u16::from_le_bytes))
                }
                b'^' => {
                    let number = self.reader.size()?;
                    self.seen.get(number).cloned().ok_or_else(strange)?
                }
                b'o' => self.object(depth)?,
                b'A' => self.array(depth)?,
                _ => return Err(strange()),
            });
        }
    }

    fn double(&mut self) -> Result<Value> {
        let bytes: [u8; 8] = self.reader.take(8)?.try_into()?;
        let number = Number::from_f64(f64::from_le_bytes(bytes));
        Ok(number.map_or(Value::Null, Value::Number))
    }

    fn remember(&mut self, value: Value) -> Value {
        self.seen.push(value.clone());
        value
    }

    fn object(&mut self, depth: usize) -> Result<Value> {
        let number = self.seen.len();
        self.seen.push(Value::Null);
        let mut fields = Map::new();
        self.fields(b'{', depth, |name, value| drop(fields.insert(name, value)))?;
        self.reader.varint()?;
        let object = Value::Object(fields);
        self.seen[number] = object.clone();
        Ok(object)
    }

    fn array(&mut self, depth: usize) -> Result<Value> {
        let number = self.seen.len();
        self.seen.push(Value::Null);
        let size = self.reader.size()?;
        let mut items = Vec::new();
        for _ in 0..size {
            items.push(self.next(depth + 1)?);
        }
        self.fields(b'$', depth, |_, _| {})?;
        self.reader.varint()?;
        self.reader.varint()?;
        let array = Value::Array(items);
        self.seen[number] = array.clone();
        Ok(array)
    }

    /// Pairs of name and value up to the end mark.
    fn fields(&mut self, end: u8, depth: usize, mut keep: impl FnMut(String, Value)) -> Result<()> {
        loop {
            while self.reader.0.first() == Some(&0) {
                self.reader.byte()?;
            }
            if self.reader.0.first() == Some(&end) {
                self.reader.byte()?;
                return Ok(());
            }
            let name = match self.next(depth + 1)? {
                Value::String(name) => name,
                Value::Number(name) => name.to_string(),
                _ => return Err(strange()),
            };
            keep(name, self.next(depth + 1)?);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    fn size(value: usize) -> Vec<u8> {
        let mut value = value;
        let mut out = Vec::new();
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }

    fn wide(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let bytes = units.iter().flat_map(|unit| unit.to_be_bytes());
        [size(units.len()), bytes.collect()].concat()
    }

    /// How V8 writes a simple value.
    fn v8(value: &Value) -> Vec<u8> {
        match value {
            Value::Null => vec![b'0'],
            Value::Bool(on) => vec![if *on { b'T' } else { b'F' }],
            Value::Number(number) => {
                let number = number.as_i64().expect("integer");
                let coded = ((number << 1) ^ (number >> 63)) as usize;
                [vec![b'I'], size(coded)].concat()
            }
            Value::String(text) if text.is_ascii() => {
                [vec![b'"'], size(text.len()), text.clone().into_bytes()].concat()
            }
            Value::String(text) => {
                let units = text.encode_utf16().flat_map(u16::to_le_bytes);
                let bytes: Vec<u8> = units.collect();
                [vec![0, b'c'], size(bytes.len()), bytes].concat()
            }
            Value::Array(items) => {
                let mut out = [vec![b'A'], size(items.len())].concat();
                out.extend(items.iter().flat_map(v8));
                [out, vec![b'$', 0], size(items.len())].concat()
            }
            Value::Object(fields) => {
                let mut out = vec![b'o'];
                for (name, value) in fields {
                    out.extend(v8(&json!(name)));
                    out.extend(v8(value));
                }
                [out, vec![b'{'], size(fields.len())].concat()
            }
        }
    }

    /// Keys and values of an IndexedDB with one database per name.
    pub fn encode(databases: &[(&str, Vec<Value>)]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut entries = Vec::new();
        for (number, (name, rows)) in (1u8..).zip(databases) {
            let key = [vec![0, 0, 0, 0, 201], wide("file__0"), wide(name)].concat();
            entries.push((key, vec![number]));
            for (row, value) in (1u8..).zip(rows) {
                let mut key = vec![0, number, 1, 1, 3];
                key.extend(f64::from(row).to_le_bytes());
                let stored = [vec![7, 0xff, 20, 0xff, 15], v8(value)].concat();
                entries.push((key, stored));
            }
        }
        entries
    }

    #[test]
    fn records_come_back_as_they_were() {
        let rows = vec![
            json!({ "nome": "ação", "n": -3, "grande": 70000, "nada": null }),
            json!({ "dentro": { "lista": [1, true, "x"] }, "fim": false }),
        ];
        for row in &rows {
            let stored = [vec![200, 1, 0xff, 20, 0xff, 15], v8(row)].concat();
            assert_eq!(&record(&stored).expect("read"), row);
            // Newer envelope, with appendix, and compressed value.
            let newer = [vec![0xff, 21, 0xfe], vec![0; 12], vec![0xff, 15], v8(row)].concat();
            let stored = [vec![1], newer.clone()].concat();
            assert_eq!(&record(&stored).expect("read"), row);
            let packed = snap::raw::Encoder::new().compress_vec(&newer);
            let packed = packed.expect("compress");
            let stored = [vec![1, 0xff, 0x11, 0x02], packed].concat();
            assert_eq!(&record(&stored).expect("read"), row);
        }
    }

    #[test]
    fn a_repeated_object_and_a_date_are_followed() {
        // {"a": {"id": 1}, "quando": date, "b": <the same object as "a">}
        let mut stored = vec![1, 0xff, 15, b'o'];
        stored.extend(v8(&json!("a")));
        stored.extend(v8(&json!({ "id": 1 })));
        stored.extend(v8(&json!("quando")));
        stored.push(b'D');
        stored.extend(5f64.to_le_bytes());
        stored.extend(v8(&json!("b")));
        stored.extend([b'^', 1, b'{', 3]);
        let expected = json!({ "a": { "id": 1 }, "quando": 5.0, "b": { "id": 1 } });
        assert_eq!(record(&stored).expect("read"), expected);
    }

    #[test]
    fn broken_records_are_errors_and_never_panics() {
        let stored = [
            vec![1, 0xff, 20, 0xff, 15],
            v8(&json!({ "a": [1, "b", { "c": null }] })),
        ]
        .concat();
        for end in 0..stored.len() {
            assert!(record(&stored[..end]).is_err(), "{end}");
        }
        for at in 0..stored.len() {
            let mut bad = stored.clone();
            bad[at] ^= 0x5a;
            let _ = record(&bad);
        }
        let deep = [vec![1, 0xff, 15], [b'A', 1].repeat(5000)].concat();
        assert!(record(&deep).is_err(), "endless nesting");
    }
}
