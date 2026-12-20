//! What a server is doing right now: CPU, memory, swap, load, uptime, disk.
//!
//! One sample is one command on its OWN exec channel. It never touches the
//! person's shell: a command typed there would land in their history and in
//! the middle of whatever they were typing.
//!
//! Everything degrades. Each figure is `Option`, and a figure that could not
//! be read is absent -- never zero, because a zero is a claim. A server with
//! no `/proc` (BSD, macOS, a router) simply yields a reading with nothing in
//! it. Nothing here logs, and nothing keeps the machine's hostname, addresses
//! or paths: only numbers leave this module.
//!
//! Parsing is a few `split_whitespace` calls over fixed formats. No regex, and
//! nothing indexes into a line without checking that it is there.

use std::time::Duration;

use super::exec::Ended;
use super::SshSession;
use crate::libs::cancel::CancelToken;

/// One round trip. The markers separate the files, so a file that is missing
/// (and prints nothing on stdout) cannot shift the meaning of the next one.
///
/// Plain `;` and `echo` only: the login shell may be fish or csh, and nothing
/// here redirects, because stderr already arrives apart from stdout.
const COMMAND: &str = "echo @@stat;cat /proc/stat;echo @@mem;cat /proc/meminfo;\
echo @@load;cat /proc/loadavg;echo @@up;cat /proc/uptime;echo @@df;df -P /";

/// A sample that takes longer than this is abandoned.
const SAMPLE_LIMIT: Duration = Duration::from_secs(10);

/// The cumulative CPU counters of `/proc/stat`, in clock ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTicks {
    pub busy: u64,
    pub total: u64,
}

/// What one sample could read. Every field may be absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub cpu: Option<CpuTicks>,
    /// Percent of memory in use, not counting what the kernel can give back.
    pub memory_percent: Option<f32>,
    pub swap_percent: Option<f32>,
    pub load: Option<f32>,
    pub uptime_seconds: Option<u64>,
    pub disk_percent: Option<f32>,
}

impl Reading {
    /// Whether anything from `/proc` came back. A machine without it will
    /// never have any, so sampling it again is only cost.
    pub fn has_proc(&self) -> bool {
        self.cpu.is_some()
            || self.memory_percent.is_some()
            || self.load.is_some()
            || self.uptime_seconds.is_some()
    }

    pub fn is_empty(&self) -> bool {
        !self.has_proc() && self.disk_percent.is_none()
    }
}

/// How a sample ended.
#[derive(Debug)]
pub enum Sampled {
    Read(Reading),
    /// The command did not finish: timeout, lost connection, cancelled, or a
    /// server that does not run commands on a new channel at all.
    Missed,
}

impl SshSession {
    /// Takes one sample on a channel of its own.
    pub async fn sample(&self, cancel: &CancelToken) -> Sampled {
        let done = self.exec(COMMAND, SAMPLE_LIMIT, cancel, |_, _| {}).await;
        match done {
            Err(_) => Sampled::Missed,
            Ok(output) if output.ended != Ended::Finished => Sampled::Missed,
            // The exit code is ignored on purpose: the last command (`df`)
            // decides it, and a failed `df` must not discard what `/proc` said.
            Ok(output) => Sampled::Read(parse(&output.stdout.text())),
        }
    }
}

/// CPU use between two readings of the counters, in percent.
///
/// `None` when nothing elapsed or the counters went backwards (a reboot, or a
/// wrapped counter): the figure would be noise, and a blank is honest.
pub fn cpu_between(before: CpuTicks, now: CpuTicks) -> Option<f32> {
    let total = now.total.checked_sub(before.total)?;
    let busy = now.busy.checked_sub(before.busy)?;
    if total == 0 || busy > total {
        return None;
    }
    Some(busy as f32 * 100.0 / total as f32)
}

/// Reads the output of [`COMMAND`], whatever of it exists.
pub fn parse(text: &str) -> Reading {
    let mut reading = Reading::default();
    for (marker, body) in sections(text) {
        match marker {
            "stat" => reading.cpu = parse_stat(body),
            "mem" => {
                let (memory, swap) = parse_meminfo(body);
                reading.memory_percent = memory;
                reading.swap_percent = swap;
            }
            "load" => reading.load = parse_load(body),
            "up" => reading.uptime_seconds = parse_uptime(body),
            "df" => reading.disk_percent = parse_df(body),
            _ => {}
        }
    }
    reading
}

/// The text between one `@@name` line and the next.
fn sections(text: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut current: Option<(&str, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if let Some(name) = line.trim().strip_prefix("@@") {
            if let Some((marker, start)) = current.take() {
                found.push((marker, &text[start..offset]));
            }
            current = Some((name, offset + line.len()));
        }
        offset += line.len();
    }
    if let Some((marker, start)) = current {
        found.push((marker, &text[start..]));
    }
    found
}

fn parse_stat(body: &str) -> Option<CpuTicks> {
    let line = body.lines().find(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("cpu")
    })?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map_while(|word| word.parse().ok())
        .collect();
    // user nice system idle iowait irq softirq steal: the first eight. Guest
    // time is already inside user, so adding it would count it twice.
    if fields.len() < 4 {
        return None;
    }
    let counted = &fields[..fields.len().min(8)];
    let total: u64 = counted.iter().sum();
    let idle = fields[3] + fields.get(4).copied().unwrap_or(0);
    Some(CpuTicks {
        busy: total.saturating_sub(idle),
        total,
    })
}

fn kilobytes(body: &str, key: &str) -> Option<u64> {
    body.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()? == key).then(|| words.next()?.parse().ok())?
    })
}

fn parse_meminfo(body: &str) -> (Option<f32>, Option<f32>) {
    let total = kilobytes(body, "MemTotal:").filter(|total| *total > 0);
    let available = kilobytes(body, "MemAvailable:").or_else(|| {
        // Kernels before 3.14 have no MemAvailable.
        let free = kilobytes(body, "MemFree:")?;
        let cached = kilobytes(body, "Cached:").unwrap_or(0);
        let buffers = kilobytes(body, "Buffers:").unwrap_or(0);
        Some(free + cached + buffers)
    });
    let memory = total
        .zip(available)
        .map(|(total, available)| percent(total.saturating_sub(available.min(total)), total));
    let swap_total = kilobytes(body, "SwapTotal:").filter(|total| *total > 0);
    let swap_free = kilobytes(body, "SwapFree:");
    let swap = swap_total
        .zip(swap_free)
        .map(|(total, free)| percent(total.saturating_sub(free.min(total)), total));
    (memory, swap)
}

fn percent(part: u64, whole: u64) -> f32 {
    part as f32 * 100.0 / whole as f32
}

fn parse_load(body: &str) -> Option<f32> {
    let load: f32 = body.split_whitespace().next()?.parse().ok()?;
    (load.is_finite() && load >= 0.0).then_some(load)
}

fn parse_uptime(body: &str) -> Option<u64> {
    let seconds: f64 = body.split_whitespace().next()?.parse().ok()?;
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds as u64)
}

/// The capacity column of `df -P`, read from the right: the filesystem name
/// on the left may hold spaces, the last two columns never do.
fn parse_df(body: &str) -> Option<f32> {
    let line = body.lines().rfind(|line| !line.trim().is_empty())?;
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.len() < 6 {
        return None;
    }
    let capacity = words[words.len() - 2].strip_suffix('%')?;
    let value: f32 = capacity.parse().ok()?;
    (0.0..=100.0).contains(&value).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from a Debian 12 virtual machine.
    const FULL: &str = "@@stat
cpu  4705 150 1120 16250 520 0 85 0 0 0
cpu0 2400 70 560 8100 250 0 60 0 0 0
cpu1 2305 80 560 8150 270 0 25 0 0 0
intr 123456 0 0
ctxt 987654
@@mem
MemTotal:        2035456 kB
MemFree:          401200 kB
MemAvailable:    1200000 kB
Buffers:          102400 kB
Cached:           650000 kB
SwapTotal:       1048572 kB
SwapFree:         786429 kB
@@load
0.52 0.48 0.40 2/310 18734
@@up
351735.47 1398128.46
@@df
Filesystem     1024-blocks     Used Available Capacity Mounted on
/dev/sda1         20511312  8204524  11241828      43% /
";

    #[test]
    fn a_full_reading_is_understood() {
        let reading = parse(FULL);
        let cpu = reading.cpu.expect("cpu");
        // 4705 + 150 + 1120 + 16250 + 520 + 0 + 85 + 0
        assert_eq!(cpu.total, 22_830);
        assert_eq!(cpu.busy, 22_830 - 16_250 - 520);
        let memory = reading.memory_percent.expect("memory");
        assert!((memory - 41.04).abs() < 0.05, "{memory}");
        let swap = reading.swap_percent.expect("swap");
        assert!((swap - 25.0).abs() < 0.01, "{swap}");
        assert_eq!(reading.load, Some(0.52));
        assert_eq!(reading.uptime_seconds, Some(351_735));
        assert_eq!(reading.disk_percent, Some(43.0));
    }

    #[test]
    fn cpu_is_the_difference_between_two_readings() {
        let before = parse_stat("cpu  100 0 100 800 0 0 0 0\n").expect("before");
        // 100 more ticks, 50 of them busy.
        let now = parse_stat("cpu  130 0 120 850 0 0 0 0\n").expect("now");
        assert_eq!(cpu_between(before, now), Some(50.0));
    }

    /// One reading alone is the average since boot, which barely moves and
    /// looks broken. Without a second reading there is no figure.
    #[test]
    fn identical_or_reversed_counters_give_no_figure() {
        let a = CpuTicks {
            busy: 10,
            total: 100,
        };
        assert_eq!(cpu_between(a, a), None);
        let earlier = CpuTicks { busy: 5, total: 50 };
        assert_eq!(cpu_between(a, earlier), None);
    }

    #[test]
    fn a_truncated_output_keeps_what_was_complete() {
        let cut = &FULL[..FULL.find("@@load").expect("marker") + 6];
        let reading = parse(cut);
        assert!(reading.cpu.is_some() && reading.memory_percent.is_some());
        assert_eq!(reading.load, None);
        assert_eq!(reading.uptime_seconds, None);
        assert_eq!(reading.disk_percent, None);
    }

    #[test]
    fn a_cut_in_the_middle_of_a_line_does_not_invent_numbers() {
        assert_eq!(parse_stat("cpu  12 3"), None);
        assert_eq!(parse_load("0.5"), Some(0.5));
        assert_eq!(parse_uptime("12."), Some(12));
        assert_eq!(parse_df("Filesystem 1024-blocks\n/dev/sda1 100 5"), None);
    }

    #[test]
    fn nothing_at_all_is_an_empty_reading_not_an_error() {
        assert!(parse("").is_empty());
        assert!(parse("garbage\nwithout markers\n").is_empty());
        assert!(parse("@@stat\n@@mem\n@@load\n@@up\n@@df\n").is_empty());
    }

    /// A machine where `/proc` answered and `df` did not.
    #[test]
    fn a_failed_df_does_not_discard_proc() {
        let without_df = &FULL[..FULL.find("@@df").expect("marker")];
        let reading = parse(without_df);
        assert!(reading.has_proc());
        assert_eq!(reading.disk_percent, None);
    }

    /// macOS and the BSDs: `cat` fails on every `/proc` file (stderr only),
    /// `df -P` works.
    #[test]
    fn a_machine_without_proc_still_reports_its_disk() {
        let text = "@@stat\n@@mem\n@@load\n@@up\n@@df\nFilesystem 1024-blocks Used Available \
Capacity Mounted on\n/dev/disk3s1s1 488245288 15032340 300000000 5% /\n";
        let reading = parse(text);
        assert!(!reading.has_proc());
        assert_eq!(reading.disk_percent, Some(5.0));
    }

    #[test]
    fn a_filesystem_name_with_spaces_does_not_shift_the_capacity() {
        let body = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
my volume 1 100 40 60 40% /\n";
        assert_eq!(parse_df(body), Some(40.0));
    }

    #[test]
    fn an_old_kernel_without_memavailable_is_estimated() {
        let body = "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 100 kB\nCached: 300 kB\n";
        let (memory, swap) = parse_meminfo(body);
        assert_eq!(memory, Some(50.0));
        // No swap configured is not "0% swap used": it is not shown.
        assert_eq!(swap, None);
    }

    #[test]
    fn a_zero_total_is_not_divided_by() {
        let (memory, swap) = parse_meminfo("MemTotal: 0 kB\nMemAvailable: 0 kB\nSwapTotal: 0 kB\n");
        assert_eq!((memory, swap), (None, None));
    }

    #[test]
    fn nonsense_numbers_are_refused() {
        assert_eq!(parse_load("NaN 1 1"), None);
        assert_eq!(parse_load("-3 1 1"), None);
        assert_eq!(parse_uptime("inf 0"), None);
        assert_eq!(parse_df("a 1 1 1 250% /"), None);
    }

    #[test]
    fn windows_line_endings_do_not_break_the_markers() {
        let reading = parse(&FULL.replace('\n', "\r\n"));
        assert!(reading.has_proc());
        assert_eq!(reading.disk_percent, Some(43.0));
    }
}
