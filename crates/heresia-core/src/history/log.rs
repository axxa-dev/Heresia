//! The frames on disk: one file for each day, only ever added to, every record with a checksum.
//!
//! A file starts with eight bytes that name the format and is followed by records. A record is its length, its
//! kind, its content and the CRC-32 of kind and content. A frame refers to measurements, names and processes by
//! numbers that earlier records of the same file defined, and holds only the values that changed since the frame
//! before it. A `Start` record forgets every number and every value: one is written each time a writer opens the
//! file, so what a writer that stopped abruptly left behind never reaches into what the next one writes.
//!
//! A reader stops at the first record that is incomplete or does not match its checksum; a writer cuts the file
//! there before adding to it. What is read is checked like any other input: no count, number or length in a file
//! is trusted.
use super::frames::{
    Frame, MOST_NAMES, MOST_SERIES, NAME_BYTES, Names, ProcessUse, Series, Value, clip, coarsen,
};
use crate::{ProcessKey, performance::Unit};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"HRSHIST1";
/// The largest content of one record.
const RECORD_BYTES: usize = 1 << 20;
/// The processes one file gives numbers to between two `Start` records.
const MOST_PROCESSES: usize = 1 << 20;
const MILLIS_A_DAY: u64 = 86_400_000;
const EXTENSION: &str = "hist";

const START: u8 = 1;
const SERIES: u8 = 2;
const NAME: u8 = 3;
const PROCESS: u8 = 4;
const FRAME: u8 = 5;

const UNITS: [Unit; 9] = [
    Unit::Percent,
    Unit::Bytes,
    Unit::BytesPerSecond,
    Unit::Celsius,
    Unit::Rpm,
    Unit::Megahertz,
    Unit::Watts,
    Unit::Count,
    Unit::Seconds,
];

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    let text = clip(text);
    put_varint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

/// Reads the content of one record; every read past its end is a refusal.
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn number(&mut self) -> Option<u32> {
        u32::try_from(self.varint()?).ok()
    }

    fn float(&mut self) -> Option<f32> {
        let (bytes, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(f32::from_le_bytes(*bytes))
    }

    fn double(&mut self) -> Option<f64> {
        let (bytes, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        Some(f64::from_le_bytes(*bytes))
    }

    fn text(&mut self) -> Option<&str> {
        let length = usize::try_from(self.varint()?).ok()?;
        if length > NAME_BYTES || length > self.0.len() {
            return None;
        }
        let (bytes, rest) = self.0.split_at(length);
        self.0 = rest;
        std::str::from_utf8(bytes).ok()
    }
}

/// Writes frames as the records of one file, since its last `Start`.
#[derive(Default)]
struct Encoder {
    /// By identifier: the number given and what was written of it.
    series: HashMap<String, (u32, Series)>,
    names: HashMap<Box<str>, u32>,
    processes: HashMap<(u32, ProcessKey), u32>,
    /// By number: the value the last frame left.
    carried: Vec<Option<(f32, f32)>>,
    present: Vec<bool>,
    content: Vec<u8>,
}

impl Encoder {
    fn record(out: &mut Vec<u8>, kind: u8, content: &[u8]) {
        out.extend_from_slice(&((content.len() + 1) as u32).to_le_bytes());
        let from = out.len();
        out.push(kind);
        out.extend_from_slice(content);
        let sum = crc32fast::hash(&out[from..]);
        out.extend_from_slice(&sum.to_le_bytes());
    }

    fn start(&mut self, out: &mut Vec<u8>) {
        *self = Self::default();
        Self::record(out, START, &[]);
    }

    /// Add to `out` the records of `frame`, whose numbers are those of `names`. A frame that names more than a
    /// file may hold is written without what is past it.
    fn frame(&mut self, names: &Names, frame: &Frame, out: &mut Vec<u8>) {
        let mut content = std::mem::take(&mut self.content);
        let mut changed: Vec<(u32, f32, f32)> = Vec::with_capacity(frame.values.len());
        self.present.clear();
        self.present.resize(self.carried.len(), false);
        for value in &frame.values {
            let Some(series) = names.series(value.metric) else {
                continue;
            };
            let number = match self.series.get(&series.id) {
                Some((number, written)) if written == series => *number,
                known => {
                    let number = match known {
                        Some((number, _)) => *number,
                        None if self.series.len() < MOST_SERIES => self.series.len() as u32,
                        None => continue,
                    };
                    content.clear();
                    put_varint(&mut content, u64::from(number));
                    put_text(&mut content, &series.id);
                    put_text(&mut content, &series.device);
                    put_text(&mut content, &series.name);
                    content.push(
                        UNITS
                            .iter()
                            .position(|unit| *unit == series.unit)
                            .unwrap_or(0) as u8,
                    );
                    match series.maximum {
                        Some(maximum) => {
                            content.push(1);
                            content.extend_from_slice(&maximum.to_le_bytes());
                        }
                        None => content.push(0),
                    }
                    Self::record(out, SERIES, &content);
                    self.series
                        .insert(series.id.clone(), (number, series.clone()));
                    number
                }
            };
            let at = number as usize;
            if self.carried.len() <= at {
                self.carried.resize(at + 1, None);
                self.present.resize(at + 1, false);
            }
            self.present[at] = true;
            let now = (value.mean, value.peak);
            // Compared as bits, so that a value is never taken for another that prints the same.
            let same = self.carried[at].is_some_and(|kept| {
                kept.0.to_bits() == now.0.to_bits() && kept.1.to_bits() == now.1.to_bits()
            });
            if !same {
                self.carried[at] = Some(now);
                changed.push((number, now.0, now.1));
            }
        }
        changed.sort_unstable_by_key(|entry| entry.0);
        let mut absent: Vec<u32> = Vec::new();
        for (at, kept) in self.carried.iter_mut().enumerate() {
            if kept.is_some() && !self.present[at] {
                *kept = None;
                absent.push(at as u32);
            }
        }
        let mut processes: Vec<(u32, &ProcessUse)> = Vec::with_capacity(frame.processes.len());
        for process in &frame.processes {
            let text = names.name(process.name);
            let name = match self.names.get(text) {
                Some(&name) => name,
                None if text.is_empty() || self.names.len() + 1 >= MOST_NAMES => 0,
                None => {
                    let name = self.names.len() as u32 + 1;
                    content.clear();
                    put_text(&mut content, text);
                    Self::record(out, NAME, &content);
                    self.names.insert(text.into(), name);
                    name
                }
            };
            let number = match self.processes.get(&(name, process.key)) {
                Some(&number) => number,
                None if self.processes.len() >= MOST_PROCESSES => continue,
                None => {
                    let number = self.processes.len() as u32;
                    content.clear();
                    put_varint(&mut content, u64::from(name));
                    put_varint(&mut content, u64::from(process.key.pid));
                    put_varint(&mut content, process.key.start_time);
                    Self::record(out, PROCESS, &content);
                    self.processes.insert((name, process.key), number);
                    number
                }
            };
            processes.push((number, process));
        }
        content.clear();
        put_varint(&mut content, frame.start_millis);
        put_varint(&mut content, u64::from(frame.span_millis));
        put_varint(&mut content, changed.len() as u64);
        let mut last = 0;
        for (number, mean, peak) in changed {
            let both = mean.to_bits() != peak.to_bits();
            put_varint(
                &mut content,
                u64::from(number - last) << 1 | u64::from(both),
            );
            content.extend_from_slice(&mean.to_le_bytes());
            if both {
                content.extend_from_slice(&peak.to_le_bytes());
            }
            last = number;
        }
        put_varint(&mut content, absent.len() as u64);
        last = 0;
        for number in absent {
            put_varint(&mut content, u64::from(number - last));
            last = number;
        }
        put_varint(&mut content, processes.len() as u64);
        for (number, process) in processes {
            put_varint(&mut content, u64::from(number));
            let fields = [
                process.cpu,
                process.memory,
                process.io,
                process.gpu,
                process.gpu_memory,
            ];
            let mut mask = 0u8;
            for (bit, value) in fields.iter().enumerate() {
                mask |= u8::from(!value.is_nan()) << bit;
            }
            content.push(mask);
            for value in fields.iter().filter(|value| !value.is_nan()) {
                content.extend_from_slice(&value.to_le_bytes());
            }
        }
        // Never reached with the most a frame may name, which is far below what a record holds; a frame that large
        // would be left out, and a `Start` written so that the next one does not build on it.
        if content.len() < RECORD_BYTES {
            Self::record(out, FRAME, &content);
        } else {
            self.content = content;
            return self.start(out);
        }
        self.content = content;
    }
}

/// What a file has defined since its last `Start`, for reading it.
#[derive(Default)]
struct Decoder {
    names: Names,
    processes: Vec<(u32, ProcessKey)>,
    carried: Vec<Option<(f32, f32)>>,
    /// How many times the numbers were forgotten: whoever remembers a number compares this first.
    epoch: u64,
}

impl Decoder {
    /// Take one record in. Gives the frame it holds, if it is one; `Err` when the record is not what a writer of
    /// this format writes.
    fn accept(&mut self, kind: u8, content: &[u8]) -> Result<Option<Frame>, ()> {
        let mut cursor = Cursor(content);
        match kind {
            START => {
                self.names = Names::default();
                self.processes.clear();
                self.carried.clear();
                self.epoch += 1;
                Ok(None)
            }
            SERIES => (|| {
                let number = cursor.number()?;
                let series = Series {
                    id: cursor.text()?.to_owned(),
                    device: cursor.text()?.to_owned(),
                    name: cursor.text()?.to_owned(),
                    unit: *UNITS.get(usize::from(cursor.byte()?))?,
                    maximum: match cursor.byte()? {
                        0 => None,
                        _ => Some(cursor.double()?),
                    },
                };
                self.names.define_series(number, series).then_some(None)
            })()
            .ok_or(()),
            NAME => (|| {
                let text = cursor.text()?;
                let number = self.names.intern_name(text);
                (number != 0).then_some(None)
            })()
            .ok_or(()),
            PROCESS => (|| {
                let name = cursor.number()?;
                let key = ProcessKey {
                    pid: cursor.number()?,
                    start_time: cursor.varint()?,
                };
                (self.processes.len() < MOST_PROCESSES).then(|| {
                    self.processes.push((name, key));
                    None
                })
            })()
            .ok_or(()),
            FRAME => self.frame(cursor).map(Some).ok_or(()),
            // A kind a later version adds is passed over.
            _ => Ok(None),
        }
    }

    fn frame(&mut self, mut cursor: Cursor) -> Option<Frame> {
        let start_millis = cursor.varint()?;
        let span_millis = cursor.number()?;
        let changed = cursor.varint()?;
        let mut number = 0u32;
        for _ in 0..changed {
            let step = cursor.varint()?;
            number = number.checked_add(u32::try_from(step >> 1).ok()?)?;
            let mean = cursor.float()?;
            let peak = if step & 1 == 1 { cursor.float()? } else { mean };
            let at = number as usize;
            self.names.series(number)?;
            if self.carried.len() <= at {
                self.carried.resize(at + 1, None);
            }
            self.carried[at] = Some((mean, peak));
        }
        let absent = cursor.varint()?;
        number = 0;
        for _ in 0..absent {
            number = number.checked_add(cursor.number()?)?;
            *self.carried.get_mut(number as usize)? = None;
        }
        let count = cursor.varint()?;
        // Every process takes at least two bytes, so a count the content cannot hold is refused before anything
        // is reserved for it.
        if count > cursor.0.len() as u64 / 2 {
            return None;
        }
        let mut processes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (name, key) = *self.processes.get(cursor.number()? as usize)?;
            let mask = cursor.byte()?;
            let mut fields = [f32::NAN; 5];
            for (bit, field) in fields.iter_mut().enumerate() {
                if mask >> bit & 1 == 1 {
                    *field = cursor.float()?;
                }
            }
            let [cpu, memory, io, gpu, gpu_memory] = fields;
            processes.push(ProcessUse {
                name,
                key,
                cpu,
                memory,
                io,
                gpu,
                gpu_memory,
            });
        }
        Some(Frame {
            start_millis,
            span_millis,
            values: self
                .carried
                .iter()
                .enumerate()
                .filter_map(|(metric, kept)| {
                    kept.map(|(mean, peak)| Value {
                        metric: metric as u32,
                        mean,
                        peak,
                    })
                })
                .collect(),
            processes,
        })
    }
}

/// The names a frame read from a file refers to, and how often the file has started its numbers again.
pub struct Scope<'a> {
    pub names: &'a Names,
    /// Changes whenever a number may mean something else than before.
    pub epoch: u64,
}

/// How the reading of a file ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ending {
    /// How many bytes of the file are whole records.
    pub valid: u64,
    /// Whether a record that is not the last thing in the file is wrong: more than a writer that stopped in the
    /// middle of a write leaves behind.
    pub damaged: bool,
}

/// Read the frames of the file at `path` in the order they were written, giving each to `each` with the names it
/// refers to.
pub fn read(path: &Path, mut each: impl FnMut(&Scope, Frame)) -> io::Result<Ending> {
    let length = fs::metadata(path)?.len();
    let mut input = BufReader::with_capacity(1 << 16, File::open(path)?);
    let mut magic = [0; MAGIC.len()];
    if input.read_exact(&mut magic).is_err() {
        return Ok(Ending::default());
    }
    if &magic != MAGIC {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut valid = MAGIC.len() as u64;
    let mut damaged = false;
    let mut decoder = Decoder::default();
    let mut record = Vec::new();
    loop {
        let mut head = [0; 4];
        if input.read_exact(&mut head).is_err() {
            break;
        }
        let size = u32::from_le_bytes(head) as usize;
        if size == 0 || size > RECORD_BYTES + 1 || valid + 8 + size as u64 > length {
            break;
        }
        record.resize(size + 4, 0);
        if input.read_exact(&mut record).is_err() {
            break;
        }
        let (body, sum) = record.split_at(size);
        let more = valid + 8 + (size as u64) < length;
        if crc32fast::hash(body).to_le_bytes() != sum {
            damaged = more;
            break;
        }
        match decoder.accept(body[0], &body[1..]) {
            Ok(Some(frame)) => each(
                &Scope {
                    names: &decoder.names,
                    epoch: decoder.epoch,
                },
                frame,
            ),
            Ok(None) => {}
            Err(()) => {
                damaged = more;
                break;
            }
        }
        valid += 8 + size as u64;
    }
    Ok(Ending { valid, damaged })
}

/// The day, counted from the Unix epoch, that holds `millis`.
pub fn day_of(millis: u64) -> u64 {
    millis / MILLIS_A_DAY
}

/// The first millisecond of `day`.
pub fn day_start(day: u64) -> u64 {
    day.saturating_mul(MILLIS_A_DAY)
}

/// Year, month and day of the month of `day`, counted from the Unix epoch.
pub fn date_of(day: u64) -> (u64, u64, u64) {
    // The civil calendar from a day count, for days on or after the epoch.
    let shifted = day + 719_468;
    let era = shifted / 146_097;
    let of_era = shifted % 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let day_of_month = of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (
        year_of_era + era * 400 + u64::from(month <= 2),
        month,
        day_of_month,
    )
}

fn day_from_date(year: u64, month: u64, day: u64) -> Option<u64> {
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year % 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year;
    let count = (era * 146_097 + of_era).checked_sub(719_468)?;
    (date_of(count) == (if month <= 2 { year + 1 } else { year }, month, day)).then_some(count)
}

fn file_name(day: u64) -> String {
    let (year, month, day) = date_of(day);
    format!("{year:04}-{month:02}-{day:02}.{EXTENSION}")
}

fn day_of_name(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(EXTENSION)?.strip_suffix('.')?;
    let bytes = stem.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let part = |range: std::ops::Range<usize>| stem.get(range)?.parse::<u64>().ok();
    day_from_date(part(0..4)?, part(5..7)?, part(8..10)?)
}

/// One day kept on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayFile {
    pub day: u64,
    pub bytes: u64,
    pub path: PathBuf,
}

/// The days kept in `folder`, the oldest first. A folder that does not exist keeps none.
pub fn days(folder: &Path) -> io::Result<Vec<DayFile>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut days = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(day) = entry.file_name().to_str().and_then(day_of_name) else {
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_file() {
            days.push(DayFile {
                day,
                bytes: metadata.len(),
                path: entry.path(),
            });
        }
    }
    days.sort_unstable_by_key(|file| file.day);
    Ok(days)
}

/// Adds frames to the file of the day each belongs to.
pub struct Journal {
    folder: PathBuf,
    open: Option<(u64, File)>,
    encoder: Encoder,
    buffer: Vec<u8>,
}

impl Journal {
    /// Write into `folder`, made if it is not there, readable by its owner alone.
    pub fn open(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            folder: folder.to_owned(),
            open: None,
            encoder: Encoder::default(),
            buffer: Vec::new(),
        })
    }

    /// The day whose file is open.
    pub fn day(&self) -> Option<u64> {
        self.open.as_ref().map(|open| open.0)
    }

    /// Add `frame`, whose numbers are those of `names`. Returns the bytes written.
    pub fn append(&mut self, names: &Names, frame: &Frame) -> io::Result<u64> {
        self.append_lent(frame, |encode| encode(names))
    }

    /// Add `frame`, whose names `lend` gives for the time it takes to put the frame into bytes: the file is opened
    /// before and written after, so whoever guards the names never waits for the disk.
    pub fn append_lent(
        &mut self,
        frame: &Frame,
        lend: impl FnOnce(&mut dyn FnMut(&Names)),
    ) -> io::Result<u64> {
        let day = day_of(frame.start_millis);
        self.buffer.clear();
        if self.day() != Some(day) {
            self.close();
            let file = open_day(&self.folder.join(file_name(day)), &mut self.buffer)?;
            self.encoder.start(&mut self.buffer);
            self.open = Some((day, file));
        }
        let (encoder, buffer) = (&mut self.encoder, &mut self.buffer);
        lend(&mut |names| encoder.frame(names, frame, buffer));
        let Some((_, file)) = &mut self.open else {
            return Ok(0);
        };
        // One write for the records of one frame: a reader never sees a frame without what it refers to.
        if let Err(error) = file.write_all(&self.buffer) {
            self.open = None;
            return Err(error);
        }
        Ok(self.buffer.len() as u64)
    }

    /// Hand what was written to the disk and let the file go.
    pub fn close(&mut self) {
        if let Some((_, file)) = self.open.take() {
            let _ = file.sync_data();
        }
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.close();
    }
}

/// Open the file of a day for adding to it: made with its first bytes if new, cut back to its last whole record
/// otherwise. `header` receives what must be written first.
fn open_day(path: &Path, header: &mut Vec<u8>) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    let length = file.metadata()?.len();
    let valid = if length < MAGIC.len() as u64 {
        0
    } else {
        // A file of another format is not ours to add to or to cut.
        read(path, |_, _| {})?.valid
    };
    if valid == 0 {
        file.set_len(0)?;
        header.extend_from_slice(MAGIC);
    } else if valid < length {
        file.set_len(valid)?;
    }
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}

/// Every frame of the file at `path` with the names it refers to, numbered for the whole file.
fn read_whole(path: &Path) -> io::Result<(Names, Vec<Frame>)> {
    let mut all = Names::default();
    let mut frames = Vec::new();
    let mut epoch = 0;
    let mut numbers: Vec<Option<u32>> = Vec::new();
    let mut text: Vec<Option<u32>> = Vec::new();
    let mut next = 0;
    read(path, |scope, mut frame| {
        if scope.epoch != epoch {
            epoch = scope.epoch;
            numbers.clear();
            text.clear();
        }
        frame.values.retain_mut(|value| {
            let at = value.metric as usize;
            if numbers.len() <= at {
                numbers.resize(at + 1, None);
            }
            if numbers[at].is_none() {
                numbers[at] = scope.names.series(value.metric).and_then(|series| {
                    let number = all.metric(&series.id).unwrap_or_else(|| {
                        next += 1;
                        next - 1
                    });
                    all.define_series(number, series.clone()).then_some(number)
                });
            }
            numbers[at].is_some_and(|number| {
                value.metric = number;
                true
            })
        });
        frame.values.sort_unstable_by_key(|value| value.metric);
        for process in &mut frame.processes {
            let at = process.name as usize;
            if text.len() <= at {
                text.resize(at + 1, None);
            }
            process.name =
                *text[at].get_or_insert_with(|| all.intern_name(scope.names.name(process.name)));
        }
        frames.push(frame);
    })?;
    Ok((all, frames))
}

fn write_whole(path: &Path, names: &Names, frames: &[Frame]) -> io::Result<()> {
    let mut encoder = Encoder::default();
    let mut bytes = MAGIC.to_vec();
    encoder.start(&mut bytes);
    for frame in frames {
        encoder.frame(names, frame, &mut bytes);
    }
    let temporary = path.with_extension("tmp");
    let written = (|| {
        let mut file = File::create(&temporary)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(&bytes)?;
        file.sync_data()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// What looking after the folder did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// Days made smaller.
    pub compacted: usize,
    /// Days removed.
    pub removed: usize,
    /// Bytes the folder holds afterwards.
    pub bytes: u64,
}

/// Look after `folder` on the day `today`: days more than `fine_days` old are made of frames of `span_millis`
/// with the `top` processes of each ranking, days more than `keep_days` old are removed, and then the oldest
/// days until the folder holds at most `most_bytes`. Today's file is never touched.
pub fn keep(
    folder: &Path,
    today: u64,
    fine_days: u64,
    span_millis: u64,
    top: usize,
    keep_days: u64,
    most_bytes: u64,
) -> io::Result<Kept> {
    let mut kept = Kept::default();
    let mut left = Vec::new();
    for mut file in days(folder)? {
        if file.day >= today {
            left.push(file);
            continue;
        }
        let age = today - file.day;
        if age > keep_days {
            fs::remove_file(&file.path)?;
            kept.removed += 1;
            continue;
        }
        if age > fine_days {
            let (names, frames) = read_whole(&file.path)?;
            // Already of long frames: nothing to do, and nothing written.
            if frames
                .iter()
                .any(|frame| u64::from(frame.span_millis) < span_millis)
            {
                let mut frames = frames;
                frames.sort_by_key(|frame| frame.start_millis);
                write_whole(&file.path, &names, &coarsen(&frames, span_millis, top))?;
                file.bytes = fs::metadata(&file.path)?.len();
                kept.compacted += 1;
            }
        }
        left.push(file);
    }
    let mut total: u64 = left.iter().map(|file| file.bytes).sum();
    for file in &left {
        if total <= most_bytes || file.day >= today {
            break;
        }
        fs::remove_file(&file.path)?;
        total -= file.bytes;
        kept.removed += 1;
    }
    kept.bytes = total;
    Ok(kept)
}

/// Remove every day kept in `folder`. Returns how many were removed.
pub fn clear(folder: &Path) -> io::Result<usize> {
    let all = days(folder)?;
    for file in &all {
        fs::remove_file(&file.path)?;
    }
    Ok(all.len())
}

#[cfg(test)]
mod tests {
    use super::super::frames::{
        Aggregator, COARSE_MILLIS,
        tests::{catalog, inventory},
    };
    use super::*;

    /// A minute of frames from `from_second`, with two processes, as an aggregator makes them.
    fn record(aggregator: &mut Aggregator, from_second: u64, seconds: u64) -> Vec<Frame> {
        let mut frames = Vec::new();
        for second in (from_second..from_second + seconds).step_by(5) {
            let rows = [
                (1, "a", (second % 50) as f32, 100 + second),
                (2, "b", 1., 5),
            ];
            frames.extend(aggregator.accept(
                &catalog(
                    second * 1000,
                    (second % 30) as f64,
                    (second % 20 < 10).then_some(500.),
                ),
                Some(&inventory(second * 1000, &rows)),
                5000,
            ));
        }
        frames.extend(aggregator.close());
        frames
    }

    /// A frame with names in place of numbers: its start, its measurements and its processes.
    type Told = (u64, Vec<(String, f32, f32)>, Vec<(String, u32, f32, f32)>);

    /// What a reader makes of a file, with names in place of numbers.
    fn told(path: &Path) -> Vec<Told> {
        let mut all = Vec::new();
        read(path, |scope, frame| all.push(tell(scope.names, &frame))).unwrap();
        all
    }

    fn tell(names: &Names, frame: &Frame) -> Told {
        let mut values: Vec<_> = frame
            .values
            .iter()
            .map(|value| {
                (
                    names.series(value.metric).unwrap().id.clone(),
                    value.mean,
                    value.peak,
                )
            })
            .collect();
        values.sort_by(|a, b| a.0.cmp(&b.0));
        (
            frame.start_millis,
            values,
            frame
                .processes
                .iter()
                .map(|process| {
                    (
                        names.name(process.name).to_owned(),
                        process.key.pid,
                        process.cpu,
                        process.memory,
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn what_is_written_is_read_back_and_a_restart_adds_to_the_same_day() {
        let folder = tempfile::tempdir().unwrap();
        let mut expected = Vec::new();
        let mut path = None;
        for from in [600, 700] {
            // Each run numbers its measurements and names anew, as each start of the program does.
            let mut aggregator = Aggregator::new(4, &[]);
            let frames = record(&mut aggregator, from, 60);
            let mut journal = Journal::open(folder.path()).unwrap();
            for frame in &frames {
                assert!(journal.append(aggregator.names(), frame).unwrap() > 0);
                expected.push(tell(aggregator.names(), frame));
            }
            path = Some(folder.path().join(file_name(journal.day().unwrap())));
        }
        let path = path.unwrap();
        assert_eq!(path.file_name().unwrap(), "1970-01-01.hist");
        let read_back = told(&path);
        assert_eq!(read_back.len(), 24);
        assert_eq!(read_back, expected);
        // A measurement that stops being measured is absent, not carried from the frame before.
        assert!(read_back.iter().any(|frame| frame.1.len() == 1));
        assert_eq!(days(folder.path()).unwrap().len(), 1);
    }

    #[test]
    fn a_torn_tail_is_not_read_and_is_cut_before_more_is_added() {
        let folder = tempfile::tempdir().unwrap();
        let mut aggregator = Aggregator::new(4, &[]);
        let frames = record(&mut aggregator, 0, 30);
        let mut journal = Journal::open(folder.path()).unwrap();
        for frame in &frames {
            journal.append(aggregator.names(), frame).unwrap();
        }
        drop(journal);
        let path = folder.path().join(file_name(0));
        let whole = fs::read(&path).unwrap();
        // The process stopped in the middle of its last write: the rest is read, and nothing is called damaged.
        fs::write(&path, &whole[..whole.len() - 7]).unwrap();
        assert_eq!(told(&path).len(), frames.len() - 1);
        assert!(!read(&path, |_, _| {}).unwrap().damaged);
        // A byte that changed on the disk ends the reading there, whatever follows it.
        let mut damaged = whole.clone();
        let middle = damaged.len() / 2;
        damaged[middle] ^= 0x40;
        fs::write(&path, &damaged).unwrap();
        let before = told(&path).len();
        assert!(before < frames.len());
        assert!(read(&path, |_, _| {}).unwrap().damaged);
        let mut journal = Journal::open(folder.path()).unwrap();
        journal.append(aggregator.names(), &frames[0]).unwrap();
        drop(journal);
        assert_eq!(told(&path).len(), before + 1);
        // A file that is not of this format is refused, not overwritten.
        fs::write(&path, b"something else entirely").unwrap();
        assert!(read(&path, |_, _| {}).is_err());
        let mut journal = Journal::open(folder.path()).unwrap();
        assert!(journal.append(aggregator.names(), &frames[0]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"something else entirely");
    }

    #[test]
    fn records_that_no_writer_makes_end_the_reading_without_a_panic() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(file_name(3));
        let mut content = Vec::new();
        // A frame that says it changes a value of a measurement nobody defined.
        put_varint(&mut content, 1000);
        put_varint(&mut content, 5000);
        put_varint(&mut content, 1);
        put_varint(&mut content, 9 << 1);
        content.extend_from_slice(&1f32.to_le_bytes());
        let mut undefined = MAGIC.to_vec();
        Encoder::record(&mut undefined, START, &[]);
        Encoder::record(&mut undefined, FRAME, &content);
        // A frame that counts more processes than it has bytes.
        content.clear();
        put_varint(&mut content, 1000);
        put_varint(&mut content, 5000);
        put_varint(&mut content, 0);
        put_varint(&mut content, 0);
        put_varint(&mut content, u64::MAX);
        let mut counted = MAGIC.to_vec();
        Encoder::record(&mut counted, FRAME, &content);
        // A length that is larger than the file.
        let mut long = MAGIC.to_vec();
        long.extend_from_slice(&u32::MAX.to_le_bytes());
        long.extend_from_slice(&[0; 64]);
        for bytes in [undefined, counted, long, MAGIC[..5].to_vec()] {
            fs::write(&path, &bytes).unwrap();
            assert!(told(&path).is_empty());
        }
    }

    #[test]
    fn old_days_are_made_smaller_then_removed_by_age_and_by_size_and_today_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let second_of = |day: u64| day * 86_400 + 3600;
        for day in [10, 15, 18, 20] {
            let mut aggregator = Aggregator::new(4, &[]);
            let frames = record(&mut aggregator, second_of(day), 600);
            let mut journal = Journal::open(folder.path()).unwrap();
            for frame in &frames {
                journal.append(aggregator.names(), frame).unwrap();
            }
        }
        let fine = days(folder.path()).unwrap();
        assert_eq!(fine.len(), 4);
        let kept = keep(folder.path(), 20, 3, COARSE_MILLIS, 4, 8, u64::MAX).unwrap();
        assert_eq!((kept.compacted, kept.removed), (1, 1));
        let after = days(folder.path()).unwrap();
        assert_eq!(
            after.iter().map(|file| file.day).collect::<Vec<_>>(),
            [15, 18, 20]
        );
        assert!(after[0].bytes < fine[1].bytes / 4);
        assert_eq!(after[1].bytes, fine[2].bytes);
        let minutes = told(&after[0].path);
        assert_eq!(minutes.len(), 10);
        assert_eq!(minutes[1].0, second_of(15) * 1000 + 60_000);
        assert_eq!(minutes[1].2[0].0, "a");
        // Looked after again, nothing changes.
        let again = keep(folder.path(), 20, 3, COARSE_MILLIS, 4, 8, u64::MAX).unwrap();
        assert_eq!(
            (again.compacted, again.removed, again.bytes),
            (0, 0, kept.bytes)
        );
        // A folder that may hold less than today's file loses every other day and keeps today.
        let small = keep(folder.path(), 20, 3, COARSE_MILLIS, 4, 8, 1).unwrap();
        assert_eq!(small.removed, 2);
        assert_eq!(days(folder.path()).unwrap(), [after[2].clone()]);
        assert_eq!(clear(folder.path()).unwrap(), 1);
        assert!(days(folder.path()).unwrap().is_empty());
    }

    #[test]
    fn a_day_is_named_by_its_date_and_only_such_names_are_days() {
        assert_eq!(file_name(0), "1970-01-01.hist");
        assert_eq!(file_name(20_808), "2026-12-21.hist");
        assert_eq!(day_of_name("2026-12-21.hist"), Some(20_808));
        assert_eq!(day_of_name("2024-02-29.hist"), Some(19_782));
        for name in [
            "2026-12-21.tmp",
            "2026-13-01.hist",
            "2026-02-30.hist",
            "writer.lock",
            "2026-12-21.hist.bak",
            "20261221.hist",
        ] {
            assert_eq!(day_of_name(name), None, "{name}");
        }
    }
}
