//! What a minidump keeps: where the program was, not what it worked with, nor whose it is.
//!
//! Of the stacks only addresses and small numbers stay (`crate::linux` asks the writer for that), and [`finish`] sees to
//! the rest. The same code serves the owner's other programs, where it was written.
use std::ops::Range;

/// Stands where something was that may be the person's.
pub const REDACTED: &str = "[redacted]";
/// The same in the eight bytes of a register: what the writer puts in those of a stack.
const DEFACED: u64 = 0x0def_aced_0def_aced;
/// The largest number that says nothing of what a program worked with, as the writer has it for a stack.
const SMALL: u64 = 4096;

/// The streams of a minidump that [`finish`] looks into, by their type.
const THREADS: usize = 3;
const MODULES: usize = 4;
const EXCEPTION: usize = 6;
const OPEN_FILES: usize = 12;
const ARGUMENTS: usize = 0x4767_0006;
const ENVIRONMENT: usize = 0x4767_0007;
const MAPS: usize = 0x4767_0009;
const LIBRARIES: usize = 0x4767_000a;
const ERRORS: usize = 0x4d7a_0004;

/// Where the registers of a thread are, as the writer lays them out: the general ones, but not the place in the code (nor, on
/// aarch64, the place it goes back to and the top of the stack), and the wide ones.
#[cfg(target_arch = "x86_64")]
const GENERAL: Range<usize> = 0x78..0xf8;
#[cfg(target_arch = "x86_64")]
const WIDE: Range<usize> = 0x100..0x4a0;
#[cfg(target_arch = "aarch64")]
const GENERAL: Range<usize> = 0x8..0xf8;
#[cfg(target_arch = "aarch64")]
const WIDE: Range<usize> = 0x11c..0x31c;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("say where the registers are, or a crash capture keeps what is in them");

/// The number at `at`: every one in a minidump that matters here is a little-endian `u32`.
fn number(dump: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(*dump.get(at..)?.first_chunk()?) as usize)
}

fn put(dump: &mut [u8], at: usize, number: usize) -> Option<()> {
    *dump.get_mut(at..)?.first_chunk_mut()? = u32::try_from(number).ok()?.to_le_bytes();
    Some(())
}

/// Adds a part to the end of the dump, and says where it begins.
fn add(dump: &mut Vec<u8>, part: &[u8]) -> usize {
    dump.resize(dump.len().next_multiple_of(8), 0);
    let at = dump.len();
    dump.extend(part);
    at
}

/// A text as a minidump has the names of files: its length in bytes, then UTF-16 with a NUL after it.
fn string(text: &str) -> Vec<u8> {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let length = u32::try_from(units.len()).unwrap_or(0).to_le_bytes();
    [&length[..], &units, &[0, 0]].concat()
}

/// Whether the name of an open or loaded file says nothing of a person: it is the system's, or of no file at all.
fn of_the_system(name: &[u8]) -> bool {
    let folders: [&[u8]; 5] = [b"/dev/", b"/lib/", b"/lib64/", b"/memfd:", b"/usr/"];
    !name.contains(&b'/') || folders.iter().any(|folder| name.starts_with(folder))
}

/// Puts what `clean` makes of a text at the end of the dump, where it may be longer, and nothing where it was. `place` says
/// where its size and its offset are.
fn rewrite(dump: &mut Vec<u8>, place: usize, clean: impl FnOnce(&[u8]) -> Vec<u8>) -> Option<()> {
    let (size, at) = (number(dump, place)?, number(dump, place + 4)?);
    let text = dump.get_mut(at..at + size)?;
    let clean = clean(text);
    text.fill(0);
    let at = add(dump, &clean);
    put(dump, place, clean.len())?;
    put(dump, place + 4, at)
}

/// The same with the name of a file, if it is not the system's. `place` says where its offset is. Of `code` the file keeps
/// its own name, by which a reader finds the functions in it.
fn rename(dump: &mut Vec<u8>, place: usize, code: bool) -> Option<()> {
    let at = number(dump, place)?;
    let size = number(dump, at)?;
    let units = dump.get_mut(at + 4..at + 4 + size)?;
    let name = units
        .as_chunks()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit));
    let name = String::from_utf16_lossy(&name.collect::<Vec<_>>());
    if of_the_system(name.as_bytes()) {
        return Some(());
    }
    units.fill(0);
    let own = name.rsplit('/').next().filter(|_| code);
    let new = own.map_or(REDACTED.into(), |own| format!("{REDACTED}/{own}"));
    let at = add(dump, &string(&new));
    put(dump, place, at)
}

/// Texts that each end with a NUL. Of each stays as much of its beginning as `name` says.
fn values(text: &[u8], name: fn(&[u8]) -> usize) -> Vec<u8> {
    let mut clean = Vec::new();
    for entry in text.split_inclusive(|byte| *byte == 0) {
        let entry = entry.strip_suffix(&[0]).unwrap_or(entry);
        let (name, value) = entry.split_at(name(entry));
        clean.extend(name);
        if !value.is_empty() {
            clean.extend(REDACTED.as_bytes());
        }
        clean.push(0);
    }
    clean
}

/// How long `NAME=` is.
fn variable(entry: &[u8]) -> usize {
    let name = entry.iter().position(|byte| *byte == b'=');
    name.map_or(0, |name| name + 1)
}

/// How long `--name` or `--name=` is.
fn option(argument: &[u8]) -> usize {
    let of_a_name = |byte: &&u8| byte.is_ascii_lowercase() || **byte == b'-';
    let name = argument.iter().take_while(of_a_name).count();
    match argument.get(name) {
        _ if !argument.starts_with(b"--") => 0,
        None => name,
        Some(b'=') => name + 1,
        Some(_) => 0,
    }
}

/// The addresses in a line of the map of the program's memory: `start-end`, in hexadecimal, then what is there.
fn addresses(line: &[u8]) -> Option<Range<u64>> {
    let first = line.split(|byte| *byte == b' ').next()?;
    let (start, end) = str::from_utf8(first).ok()?.split_once('-')?;
    let address = |text| u64::from_str_radix(text, 16).ok();
    Some(address(start)?..address(end)?)
}

/// Makes a minidump fit to be kept. One written from outside the process says "dump requested", as no signal crossed over:
/// its exception record gets the `signal` and its code, so that a reader names the crash for what it was. A dump the
/// application asked for while it runs has none.
///
/// What may be the person's is written over with [`REDACTED`]: the values of the arguments and of the environment, whose
/// names stay, and the files that are not the system's. Of the registers only addresses in the program and small numbers
/// stay, as of the stacks, and nothing of the wide ones, through which copies and ciphers go.
///
/// `None`: this could not be done to all of it, and the dump must not be kept.
pub fn finish(dump: &mut Vec<u8>, signal: Option<(u32, i32)>) -> Option<()> {
    if dump.get(..4)? != b"MDMP" {
        return None;
    }
    let (streams, directory) = (number(dump, 8)?, number(dump, 12)?);
    // Far more streams than any writer makes is a damaged file.
    if streams > 64 {
        return None;
    }
    let (mut registers, mut memory) = (Vec::new(), Vec::new());
    // An entry of the directory is (stream type, size, offset).
    for entry in (0..streams).map(|index| directory + index * 12) {
        let at = number(dump, entry + 8)?;
        match number(dump, entry)? {
            ARGUMENTS => rewrite(dump, entry + 4, |text| values(text, option))?,
            ENVIRONMENT => rewrite(dump, entry + 4, |text| values(text, variable))?,
            // One line for each part of the memory, which ends with the file that is there.
            MAPS => rewrite(dump, entry + 4, |text| {
                let mut clean = Vec::new();
                for line in text.split_inclusive(|byte| *byte == b'\n') {
                    memory.extend(addresses(line));
                    let file = line.iter().position(|byte| *byte == b'/');
                    match file.filter(|file| !of_the_system(&line[*file..])) {
                        Some(file) => {
                            clean.extend(&line[..file]);
                            clean.extend(REDACTED.as_bytes());
                            clean.push(b'\n');
                        }
                        None => clean.extend(line),
                    }
                }
                clean
            })?,
            // What the writer could not do, as JSON: the name of a file is a text of its own in it.
            ERRORS => rewrite(dump, entry + 4, |text| {
                let texts = text.split(|byte| *byte == b'"');
                let clean = |text| {
                    if of_the_system(text) {
                        text
                    } else {
                        REDACTED.as_bytes()
                    }
                };
                texts.map(clean).collect::<Vec<_>>().join(&b'"')
            })?,
            // How many modules there are, then 108 bytes for each, with the offset of its name after the first 20.
            MODULES => {
                for index in 0..number(dump, at)? {
                    rename(dump, at + 4 + index * 108 + 20, true)?;
                }
            }
            // The version, the offset of the list, how many there are. In it 20 bytes for each, with the name after 8.
            LIBRARIES => {
                let list = number(dump, at + 4)?;
                for index in 0..number(dump, at + 8)? {
                    rename(dump, list + index * 20 + 8, true)?;
                }
            }
            // The size of this header and of what is said of each file, how many there are. The name after the first 12.
            OPEN_FILES => {
                let (header, each) = (number(dump, at)?, number(dump, at + 4)?);
                for index in 0..number(dump, at + 8)? {
                    rename(dump, at + header + index * each + 12, false)?;
                }
            }
            // How many threads there are, then 48 bytes for each, which end with the size and the offset of its registers.
            THREADS => {
                for thread in (0..number(dump, at)?).map(|index| at + 4 + index * 48) {
                    registers.push((number(dump, thread + 40)?, number(dump, thread + 44)?));
                }
            }
            // The thread id and a gap (8), the record (152), which begins with code and flags, then the same two for the
            // registers.
            EXCEPTION => {
                if let Some((signal, code)) = signal {
                    let (first, second) = dump.get_mut(at + 8..at + 16)?.split_at_mut(4);
                    first.copy_from_slice(&signal.to_le_bytes());
                    second.copy_from_slice(&code.to_le_bytes());
                }
                registers.push((number(dump, at + 160)?, number(dump, at + 164)?));
            }
            _ => {}
        }
    }
    // A thread the writer could not read has none.
    for (size, at) in registers.into_iter().filter(|(size, _)| *size > 0) {
        let all = dump.get_mut(at..at + size)?;
        all.get_mut(WIDE)?.fill(0);
        for register in all.get_mut(GENERAL)?.as_chunks_mut().0 {
            let value = u64::from_le_bytes(*register);
            let small = value.wrapping_add(SMALL) <= 2 * SMALL;
            if !small && !memory.iter().any(|part| part.contains(&value)) {
                *register = DEFACED.to_le_bytes();
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registers of a thread: small numbers and an address, which stay, then what is neither. All else is 0xAA.
    fn registers() -> Vec<u8> {
        let mut bytes = vec![0xAA; WIDE.end + 16];
        for (index, number) in [7, -3, 0x3008, 0x2000].into_iter().enumerate() {
            bytes[GENERAL.start + index * 8..][..8].copy_from_slice(&i64::to_le_bytes(number));
        }
        bytes
    }

    fn numbers(numbers: &[usize]) -> Vec<u8> {
        let bytes = |number: &usize| u32::try_from(*number).unwrap().to_le_bytes();
        numbers.iter().flat_map(bytes).collect()
    }

    /// A minidump with one of each stream that [`finish`] looks into and one that it does not, laid out as the writer does
    /// it. Whatever is a person's says `mine`.
    fn dump() -> Vec<u8> {
        let mut dump = vec![0; 32 + 10 * 12];
        dump[..4].copy_from_slice(b"MDMP");
        put(&mut dump, 8, 10).unwrap();
        put(&mut dump, 12, 32).unwrap();
        let mut names = ["/usr/lib64/libc.so.6", "/home/mine/heresia", "socket:[7]"]
            .map(|name| add(&mut dump, &string(name)))
            .to_vec();
        for name in ["/home/mine/letter", "/home/mine/driver.so"] {
            names.push(add(&mut dump, &string(name)));
        }
        let context = [0, 1].map(|_| add(&mut dump, &registers()));
        let size = registers().len();
        let list = [0, 0, names[0], 0, 0, 0, 0, names[4], 0, 0];
        let list = add(&mut dump, &numbers(&list));
        let module = |name: usize| [numbers(&[0, 0, 0, 0, 0, name]), vec![0; 84]].concat();
        let modules = [numbers(&[2]), module(names[0]), module(names[1])].concat();
        let mut files = numbers(&[16, 32, 2, 0]);
        for name in [names[2], names[3]] {
            files.extend(numbers(&[3, 0, 0, name, 0, 0, 0, 0]));
        }
        let thread = [numbers(&[1]), vec![0xAA; 40], numbers(&[size, context[0]])].concat();
        let exception = [vec![0xAA; 160], numbers(&[size, context[1]])].concat();
        let streams: [(usize, &[u8]); 10] = [
            (ARGUMENTS, b"/home/mine/heresia\0--allow-relay=mine\0--bind\0mine\0--Mine\0\0"),
            (ENVIRONMENT, b"HOME=/home/mine\0EMPTY=\0mine\0"),
            (
                MAPS,
                b"1000-2000 r-xp 0 00:25 7   /usr/lib64/libc.so.6\n3000-4000 rw-p 0 00:25 8   /home/mine/a letter\n5000-6000 rw-p 0 00:00 0   [heap]\n",
            ),
            (MODULES, &modules),
            (OPEN_FILES, &files),
            (LIBRARIES, &numbers(&[1, list, 2])),
            (ERRORS, br#"[{"ModuleErrors":{"name":"/home/mine/font","errors":["NoNote"]}}]"#),
            (THREADS, &thread),
            (EXCEPTION, &exception),
            (15, &[0xAA; 16]),
        ];
        for (index, (kind, bytes)) in streams.into_iter().enumerate() {
            let at = add(&mut dump, bytes);
            dump[32 + index * 12..][..12].copy_from_slice(&numbers(&[kind, bytes.len(), at]));
        }
        dump
    }

    fn part(dump: &[u8], kind: usize) -> &[u8] {
        let mut entries = (0..10).map(|index| 32 + index * 12);
        let entry = entries.find(|entry| number(dump, *entry) == Some(kind));
        let entry = entry.unwrap();
        &dump[number(dump, entry + 8).unwrap()..][..number(dump, entry + 4).unwrap()]
    }

    #[test]
    fn what_is_a_persons_is_said_to_be_left_out_and_the_rest_is_as_it_was() {
        let before = dump();
        let mut dump = before.clone();
        finish(&mut dump, Some((11, 1))).unwrap();

        assert_eq!(
            part(&dump, ARGUMENTS),
            b"[redacted]\0--allow-relay=[redacted]\0--bind\0[redacted]\0[redacted]\0\0"
        );
        assert_eq!(
            part(&dump, ENVIRONMENT),
            b"HOME=[redacted]\0EMPTY=\0[redacted]\0"
        );
        assert_eq!(
            part(&dump, MAPS),
            b"1000-2000 r-xp 0 00:25 7   /usr/lib64/libc.so.6\n3000-4000 rw-p 0 00:25 8   [redacted]\n5000-6000 rw-p 0 00:00 0   [heap]\n"
        );
        assert_eq!(
            part(&dump, ERRORS),
            br#"[{"ModuleErrors":{"name":"[redacted]","errors":["NoNote"]}}]"#
        );
        let name = |place: &[u8]| {
            let at = number(place, 0).unwrap();
            let units = dump[at + 4..][..number(&dump, at).unwrap()].as_chunks().0;
            String::from_utf16(
                &units
                    .iter()
                    .map(|unit| u16::from_le_bytes(*unit))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        let modules = part(&dump, MODULES);
        let files = part(&dump, OPEN_FILES);
        let libraries = &dump[number(part(&dump, LIBRARIES), 4).unwrap()..];
        let system = "/usr/lib64/libc.so.6";
        assert_eq!(
            [4 + 20, 4 + 108 + 20].map(|at| name(&modules[at..])),
            [system, "[redacted]/heresia"]
        );
        assert_eq!(
            [16 + 12, 16 + 32 + 12].map(|at| name(&files[at..])),
            ["socket:[7]", "[redacted]"]
        );
        assert_eq!(
            [8, 20 + 8].map(|at| name(&libraries[at..])),
            [system, "[redacted]/driver.so"]
        );
        for mine in [b"mine".to_vec(), string("mine")[4..12].to_vec()] {
            assert!(before.windows(mine.len()).any(|part| part == mine));
            assert!(!dump.windows(mine.len()).any(|part| part == mine));
        }

        let mut clean = registers();
        clean[WIDE].fill(0);
        for register in clean[GENERAL.start + 3 * 8..GENERAL.end].as_chunks_mut().0 {
            *register = DEFACED.to_le_bytes();
        }
        let threads = part(&dump, THREADS);
        let exception = part(&dump, EXCEPTION);
        for place in [&threads[4 + 40..], &exception[160..]] {
            let at = number(place, 4).unwrap();
            assert!(dump[at..][..clean.len()] == clean);
        }
        // The signal and its code, then the rest of the record.
        assert_eq!(exception[8..16], numbers(&[11, 1]));
        assert_eq!(exception[16..160], [0xAA; 144]);
        assert_eq!(part(&dump, 15), [0xAA; 16]);
    }

    #[test]
    fn what_cannot_be_cleaned_is_refused() {
        let whole = dump();
        let mut no_minidump = whole.clone();
        no_minidump[0] = b'X';
        // Registers laid out in a way this does not know.
        let mut unknown = whole.clone();
        let threads = number(&whole, 32 + 7 * 12 + 8).unwrap();
        put(&mut unknown, threads + 4 + 40, 64).unwrap();
        let (early, late) = (whole[..20].to_vec(), whole[..whole.len() - 40].to_vec());
        for mut bytes in [vec![], no_minidump, unknown, early, late] {
            assert!(finish(&mut bytes, Some((11, 1))).is_none());
        }
    }
}
