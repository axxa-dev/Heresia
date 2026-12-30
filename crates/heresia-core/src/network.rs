//! Network interfaces of a phone. Android keeps the counters under `/sys/class/net` even from a program with the shell's
//! rights; the kernel's own table it may read.
use crate::NetworkRow;
use std::collections::HashMap;

/// What each interface has received and sent since the phone started, as last read.
#[derive(Default)]
pub(crate) struct Interfaces {
    last: HashMap<String, (u64, u64)>,
}

impl Interfaces {
    /// The interfaces that ever received something, with what passed since the call before. The kernel makes a dozen
    /// tunnels nobody uses (`gre0`, `sit0`, …) and Android a `dummy0` that swallows what it is given: they are left out.
    pub(crate) fn rows(&mut self) -> Vec<NetworkRow> {
        // Without the right to read it there is no interface to show, rather than one that is always still.
        self.since(&std::fs::read_to_string("/proc/net/dev").unwrap_or_default())
    }

    fn since(&mut self, table: &str) -> Vec<NetworkRow> {
        let now: HashMap<_, _> = table.lines().filter_map(counters).collect();
        let mut rows: Vec<_> = now
            .iter()
            .filter(|(_, (received, _))| *received > 0)
            .map(|(name, &(received, sent))| {
                // One seen for the first time has no interval yet; one that starts again counts from zero.
                let before = self.last.get(name).copied().unwrap_or((received, sent));
                NetworkRow {
                    name: name.clone(),
                    received_bytes: received.saturating_sub(before.0),
                    transmitted_bytes: sent.saturating_sub(before.1),
                }
            })
            .collect();
        rows.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        self.last = now;
        rows
    }
}

/// `name: received packets errs drop fifo frame compressed multicast sent …`; the two lines of headings have no number.
fn counters(line: &str) -> Option<(String, (u64, u64))> {
    let (name, numbers) = line.rsplit_once(':')?;
    let mut numbers = numbers.split_ascii_whitespace();
    let received = numbers.next()?.parse().ok()?;
    let sent = numbers.nth(7)?.parse().ok()?;
    Some((name.trim().to_owned(), (received, sent)))
}

#[cfg(test)]
mod tests {
    use super::Interfaces;

    const HEADINGS: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n";

    fn passed(interfaces: &mut Interfaces, lines: &str) -> Vec<(String, u64, u64)> {
        interfaces
            .since(&format!("{HEADINGS}{lines}"))
            .into_iter()
            .map(|row| (row.name, row.received_bytes, row.transmitted_bytes))
            .collect()
    }

    #[test]
    fn what_passed_is_told_between_two_readings_and_never_backwards() {
        let mut interfaces = Interfaces::default();
        let first = " wlan0: 5000 9 0 0 0 0 0 0 700 8 0 0 0 0 0 0\n  gre0:       0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\ndummy0: 0 0 0 0 0 0 0 0 4224 23 0 0 0 0 0 0\n";
        assert_eq!(passed(&mut interfaces, first), [("wlan0".into(), 0, 0)]);
        let second = " wlan0: 5600 9 0 0 0 0 0 0 790 8 0 0 0 0 0 0\n  tun0: 40 1 0 0 0 0 0 0 60 1 0 0 0 0 0 0\n";
        assert_eq!(
            passed(&mut interfaces, second),
            [("tun0".into(), 0, 0), ("wlan0".into(), 600, 90)]
        );
        let restarted = " wlan0:30 1 0 0 0 0 0 0 20 1 0 0 0 0 0 0\n";
        assert_eq!(passed(&mut interfaces, restarted), [("wlan0".into(), 0, 0)]);
        assert_eq!(passed(&mut interfaces, "").len(), 0);
    }
}
