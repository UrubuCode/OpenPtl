//! The mounted disks of a server, for the session strip.
//!
//! Read with `df -P -k -l` on a channel of its own, and only every so often:
//! how full a disk is changes in minutes, not seconds, so asking as often as
//! the CPU would be cost with nothing to show for it.
//!
//! `df` and not `/proc/mounts` plus `statvfs`: there is no `statvfs` over an
//! exec channel (that would need a helper on the server), `-P` is the same
//! format on GNU, busybox and BSD, and `-l` keeps a dead network mount from
//! hanging the command. The price is that network mounts are not listed, and
//! that a `df` without `-l` (very old busybox) shows nothing.
//!
//! The output is untrusted text. It is parsed, never run, and what reaches the
//! screen -- the mount path -- is stripped of anything that is not a plain
//! printable character and cut short, so a crafted name can neither carry an
//! escape sequence, reorder the line with a bidi mark, nor stretch the strip.

use std::time::Duration;

use super::exec::Ended;
use super::SshSession;
use crate::libs::cancel::CancelToken;

const COMMAND: &str = "df -P -k -l";
const SAMPLE_LIMIT: Duration = Duration::from_secs(10);

/// Disks kept per server. Past this the list is a wall, not a strip.
pub const MAX_DISKS: usize = 6;
/// Characters of a mount path that are kept.
const MAX_MOUNT_CHARS: usize = 32;

/// One mounted disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    /// Cleaned: printable characters only, at most [`MAX_MOUNT_CHARS`].
    pub mount: String,
    pub percent: f32,
}

impl SshSession {
    /// `None` when the command failed or listed nothing worth showing: the
    /// caller keeps what it had.
    pub async fn sample_disks(&self, cancel: &CancelToken) -> Option<Vec<Disk>> {
        let output = self
            .exec(COMMAND, SAMPLE_LIMIT, cancel, |_, _| {})
            .await
            .ok()?;
        if output.ended != Ended::Finished {
            return None;
        }
        let disks = parse_disks(&output.stdout.text());
        (!disks.is_empty()).then_some(disks)
    }
}

/// Reads `df -P -k` output into the disks worth showing: the root first, then
/// the rest by mount path, at most [`MAX_DISKS`].
pub fn parse_disks(text: &str) -> Vec<Disk> {
    let mut found: Vec<(String, Disk)> = Vec::new();
    for line in text.lines() {
        let Some((device, mount, percent)) = split_line(line) else {
            continue;
        };
        if !is_real(device, mount) {
            continue;
        }
        let mount = clean_mount(mount);
        if mount.is_empty() {
            continue;
        }
        // The same device mounted twice (bind mounts, btrfs subvolumes) is one
        // disk: keep the shortest path, which is the root where there is one.
        match found.iter_mut().find(|(known, _)| known == device) {
            Some((_, disk)) if mount.len() < disk.mount.len() => *disk = Disk { mount, percent },
            Some(_) => {}
            None => found.push((device.to_string(), Disk { mount, percent })),
        }
    }
    let mut disks: Vec<Disk> = found.into_iter().map(|(_, disk)| disk).collect();
    disks.sort_by(|a, b| (a.mount != "/", &a.mount).cmp(&(b.mount != "/", &b.mount)));
    disks.truncate(MAX_DISKS);
    disks
}

/// `(device, mount, capacity)` of one line. The name of the device and the
/// mount path may both hold spaces, so the line is anchored on what cannot:
/// three numbers followed by `NN%`.
fn split_line(line: &str) -> Option<(&str, &str, f32)> {
    let words: Vec<(usize, &str)> = word_offsets(line);
    for at in 1..words.len().saturating_sub(4) {
        let numeric = |i: usize| words[i].1.bytes().all(|b| b.is_ascii_digit());
        if !(numeric(at) && numeric(at + 1) && numeric(at + 2)) {
            continue;
        }
        let Some(capacity) = words[at + 3].1.strip_suffix('%') else {
            continue;
        };
        let Ok(percent) = capacity.parse::<f32>() else {
            continue;
        };
        if !(0.0..=100.0).contains(&percent) {
            continue;
        }
        let device = line[words[0].0..words[at].0].trim_end();
        let mount = line[words[at + 4].0..].trim();
        return Some((device, mount, percent));
    }
    None
}

fn word_offsets(line: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let mut start = None;
    for (index, ch) in line.char_indices() {
        match (ch.is_whitespace(), start) {
            (false, None) => start = Some(index),
            (true, Some(from)) => {
                words.push((from, &line[from..index]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        words.push((from, &line[from..]));
    }
    words
}

/// Whether a line is a disk a person thinks of as one. The root always is.
fn is_real(device: &str, mount: &str) -> bool {
    if mount == "/" {
        return true;
    }
    const NOT_DISKS: [&str; 6] = [
        "/dev/loop",
        "/dev/ram",
        "/dev/zram",
        "/dev/sr",
        "/dev/fd",
        "/dev/shm",
    ];
    const NOT_MOUNTS: [&str; 7] = [
        "/snap/",
        "/run",
        "/sys",
        "/proc",
        "/dev",
        "/var/lib/docker",
        "/System/Volumes/",
    ];
    device.starts_with("/dev/")
        && !NOT_DISKS.iter().any(|prefix| device.starts_with(prefix))
        && !NOT_MOUNTS.iter().any(|prefix| mount.starts_with(prefix))
        && mount != "/boot/efi"
}

/// Keeps plain printable characters. Control characters (escape sequences,
/// newlines) and the invisible ones that reorder text are not letters, digits
/// or the few marks a path uses, so they do not survive.
fn clean_mount(mount: &str) -> String {
    mount
        .chars()
        .filter(|c| c.is_alphanumeric() || " /._-+@:~()[]".contains(*c))
        .take(MAX_MOUNT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `df -P -k -l` on a Debian 12 host with Docker and snap.
    const DEBIAN: &str = "Filesystem     1024-blocks      Used Available Capacity Mounted on
udev               1008116         0   1008116       0% /dev
tmpfs               203548       980    202568       1% /run
/dev/sda1         20511312   8204524  11241828      43% /
tmpfs              1017728         0   1017728       0% /dev/shm
/dev/loop0           64896     64896         0     100% /snap/core20/1974
/dev/loop1           93568     93568         0     100% /snap/lxd/24061
/dev/sdb1        103081248  10308124  87530000      11% /data
/dev/sda15          106858      6186    100673       6% /boot/efi
/dev/sdb1        103081248  10308124  87530000      11% /var/lib/docker/vol
overlay           20511312   8204524  11241828      43% /var/lib/docker/overlay2/abc/merged
";

    #[test]
    fn real_disks_are_kept_and_the_noise_is_not() {
        let disks = parse_disks(DEBIAN);
        assert_eq!(
            disks,
            vec![
                Disk {
                    mount: "/".into(),
                    percent: 43.0
                },
                Disk {
                    mount: "/data".into(),
                    percent: 11.0
                },
            ]
        );
    }

    #[test]
    fn macos_lists_the_root_and_hides_the_system_volumes() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/disk3s1s1 488245288 15032340 300000000 5% /
devfs 215 215 0 100% /dev
/dev/disk3s6 488245288 5242880 300000000 2% /System/Volumes/VM
/dev/disk3s5 488245288 170000000 300000000 37% /System/Volumes/Data
";
        let disks = parse_disks(text);
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].mount, "/");
    }

    #[test]
    fn a_mount_with_spaces_keeps_its_name() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/sdc1 1000 400 600 40% /mnt/my backup
";
        assert_eq!(parse_disks(text)[0].mount, "/mnt/my backup");
    }

    #[test]
    fn a_hostile_mount_name_cannot_carry_escapes_or_reorder_text() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/sdc1 1000 400 600 40% /mnt/\u{1b}[2J\u{202e}evil\u{200b}\u{7}
/dev/sdd1 1000 400 600 40% /mnt/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
/dev/sde1 1000 400 600 40% \u{202e}\u{1b}
";
        let disks = parse_disks(text);
        assert_eq!(disks.len(), 2, "{disks:?}");
        for disk in &disks {
            assert!(disk
                .mount
                .chars()
                .all(|c| !c.is_control() && c != '\u{202e}' && c != '\u{200b}'));
            assert!(disk.mount.chars().count() <= MAX_MOUNT_CHARS);
        }
        assert!(disks.iter().any(|d| d.mount == "/mnt/[2Jevil"));
    }

    #[test]
    fn a_name_that_imitates_a_row_cannot_invent_a_disk_out_of_nothing() {
        // The numbers sit inside the device name; the real columns still win
        // because the line is anchored on the first complete group.
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/sdc1 1000 400 600 40% /x 1 2 3 99% /y
";
        let disks = parse_disks(text);
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].percent, 40.0);
    }

    #[test]
    fn two_mounts_of_one_device_are_one_disk() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/sdb1 1000 400 600 40% /srv/data/long
/dev/sdb1 1000 400 600 40% /srv
";
        let disks = parse_disks(text);
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].mount, "/srv");
    }

    #[test]
    fn the_list_is_capped_and_ordered_root_first() {
        let mut text = String::from("Filesystem 1024-blocks Used Available Capacity Mounted on\n");
        for n in (0..10).rev() {
            text.push_str(&format!("/dev/sd{n}1 1000 400 600 40% /m{n}\n"));
        }
        text.push_str("/dev/sda1 1000 500 500 50% /\n");
        let disks = parse_disks(&text);
        assert_eq!(disks.len(), MAX_DISKS);
        assert_eq!(disks[0].mount, "/");
        assert_eq!(disks[1].mount, "/m0");
    }

    #[test]
    fn garbage_gives_no_disks() {
        assert!(parse_disks("").is_empty());
        assert!(parse_disks("df: command not found\n").is_empty());
        assert!(parse_disks("/dev/sda1 1 2 3 250% /\n").is_empty());
    }
}
