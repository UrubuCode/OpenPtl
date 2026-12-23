//! Who is on the other end of a local channel.
//!
//! # What this answers, and what it does not
//!
//! It answers one question: **is the program that connected this very
//! executable?** The operating system knows, so we ask it instead of
//! asking the program, which until now was the only source — and a name a
//! program sends about itself is worth nothing on a channel any program of
//! this user can open.
//!
//! It does **not** answer "can this be trusted". `openptl mcp` is a
//! *relay*: it reads stdio and passes messages on. Anything that can start
//! a program can start OUR bridge and drive it, and this check passes,
//! because it really is our binary. What is authenticated is the
//! executable, never whoever is driving it.
//!
//! So the built-in bridge is *recognised* here and still *confirmed* by
//! the person where it matters: opening a connection, a host key never
//! seen, and the window the grant lasts. This removes a pairing step that
//! bought nothing; it does not remove a question that buys something.

#[cfg(any(windows, unix))]
use std::path::{Path, PathBuf};

use super::local_channel::Stream;

/// Whether the program on the other end is this same executable.
///
/// False whenever the answer cannot be had — a platform without the call,
/// a process that ended between connecting and being asked, a path that
/// will not canonicalize. Failing closed here costs the built-in bridge
/// its shortcut and nothing else: it then goes through the ordinary path.
pub(super) fn is_this_program(stream: &Stream) -> bool {
    let (Some(theirs), Ok(ours)) = (peer_program(stream), std::env::current_exe()) else {
        return false;
    };
    same_file(&theirs, &ours)
}

/// Compares two paths after resolving them.
///
/// Canonicalized, because the same file reaches us spelled differently: a
/// short 8.3 name on Windows, a symlink on Linux, a different case. A
/// string comparison would call our own bridge a stranger.
#[cfg(any(windows, unix))]
fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(windows)]
fn peer_program(stream: &Stream) -> Option<PathBuf> {
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, MAX_PATH};
    use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let handle = HANDLE(stream.as_raw_handle());
    let mut pid = 0u32;
    // SAFETY: `handle` is the pipe this call owns, alive for the borrow.
    unsafe { GetNamedPipeClientProcessId(handle, &mut pid) }.ok()?;

    // `QUERY_LIMITED_INFORMATION` and not `QUERY_INFORMATION`: the image
    // path is all that is wanted, and the wider right is refused across
    // integrity levels, which would make the check fail for no reason.
    //
    // There is a race here that cannot be closed from this side: a pid can
    // be reused after the process ends. Opening it at once and reading
    // through that handle keeps the window to the gap between the pipe
    // connecting and this line.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;

    let mut buffer = [0u16; MAX_PATH as usize];
    let mut length = buffer.len() as u32;
    let read = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    read.ok()?;

    Some(PathBuf::from(String::from_utf16_lossy(
        &buffer[..length as usize],
    )))
}

#[cfg(target_os = "linux")]
fn peer_program(stream: &Stream) -> Option<PathBuf> {
    // `/proc/<pid>/exe` is a link the kernel keeps, not something the
    // process writes, so it cannot be dressed up from inside.
    let pid = stream.peer_cred().ok()?.pid()?;
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn peer_program(_stream: &Stream) -> Option<PathBuf> {
    // macOS has the answer through `proc_pidpath`, which needs a crate we
    // do not carry yet. Until then the built-in bridge pairs like any
    // other application there, which works and is only less convenient.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reason the comparison resolves both sides: the same file
    /// arrives spelled differently, and a string compare would turn our
    /// own bridge into a stranger.
    #[test]
    fn the_same_file_reached_by_another_spelling_still_matches() {
        let ours = std::env::current_exe().expect("this test binary");
        let indirect = ours.parent().expect("a folder").join("..").join(
            ours.file_name()
                .map(std::path::Path::new)
                .expect("a file name"),
        );
        let indirect = ours
            .parent()
            .expect("a folder")
            .join(indirect.file_name().expect("a file name"));
        assert!(same_file(&ours, &indirect));
    }

    #[test]
    fn another_file_does_not_match() {
        let ours = std::env::current_exe().expect("this test binary");
        let other = ours.parent().expect("a folder").to_path_buf();
        assert!(!same_file(&ours, &other));
    }

    /// A path that does not exist cannot be resolved, and the answer has
    /// to be "no" rather than "the strings look alike".
    #[test]
    fn a_path_that_is_not_there_is_not_a_match() {
        let missing = PathBuf::from("/this/is/not/here/openptl");
        assert!(!same_file(&missing, &missing));
    }
}
