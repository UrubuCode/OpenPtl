use super::*;

// Lines shaped like the community's reference sessions (26.3 layout).
const SSH_TAIL: &str = "%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,192%0%-1%0%%xterm%-1%0%_Std_Colors_0_%80%24%0%1%-1%<none>%%0%0%-1#0# #-1";

fn ssh(name: &str, host: &str, port: &str, user: &str) -> String {
    format!("{name}=#109#0%{host}%{port}%{user}{SSH_TAIL}")
}

fn file(lines: &[String]) -> String {
    lines.join("\r\n")
}

#[test]
fn a_plain_ssh_session() {
    let text = file(&[
        "[Bookmarks]".into(),
        "SubRep=".into(),
        "ImgNum=42".into(),
        ssh("bastion", "bastion.example.test", "22", "ops"),
    ]);
    let found = parse(&text);
    assert!(found.skipped.is_empty());
    assert_eq!(
        found.sessions,
        vec![Session {
            name: "bastion".into(),
            folder: vec![],
            kind: Kind::Ssh,
            host: "bastion.example.test".into(),
            port: 22,
            user: Some("ops".into()),
            routed: false,
        }]
    );
}

#[test]
fn a_session_in_a_nested_folder() {
    let text = file(&[
        "[Bookmarks]".into(),
        "SubRep=".into(),
        "ImgNum=42".into(),
        "[Bookmarks_1]".into(),
        "SubRep=Production\\Web".into(),
        "ImgNum=41".into(),
        ssh("web 01", "web01.example.test", "22", "deploy"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions[0].folder, vec!["Production", "Web"]);
    assert_eq!(found.sessions[0].name, "web 01");
    assert_eq!(found.folders, vec![vec!["Production", "Web"]]);
}

#[test]
fn the_folder_does_not_leak_into_the_next_section() {
    let text = file(&[
        "[Bookmarks_1]".into(),
        "SubRep=A".into(),
        ssh("in a", "a.test", "22", "u"),
        "[Bookmarks_2]".into(),
        ssh("no subrep", "b.test", "22", "u"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions[0].folder, vec!["A"]);
    assert!(found.sessions[1].folder.is_empty());
}

#[test]
fn a_non_default_port() {
    let found = parse(&file(&[
        "[Bookmarks]".into(),
        ssh("x", "h.test", "2222", "u"),
    ]));
    assert_eq!(found.sessions[0].port, 2222);
}

#[test]
fn an_empty_port_is_22_and_a_bad_one_is_skipped() {
    let text = file(&[
        "[Bookmarks]".into(),
        ssh("empty", "h.test", "", "u"),
        ssh("big", "h.test", "99999", "u"),
        ssh("zero", "h.test", "0", "u"),
        ssh("word", "h.test", "ssh", "u"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 1);
    assert_eq!(found.sessions[0].port, 22);
    assert!(found.skipped.iter().all(|s| s.reason == Skip::InvalidPort));
    assert_eq!(found.skipped.len(), 3);
}

#[test]
fn no_user_and_the_default_login_both_mean_none() {
    let text = file(&[
        "[Bookmarks]".into(),
        ssh("empty", "h.test", "22", ""),
        ssh("default", "h.test", "22", "<default>"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 2);
    assert!(found.sessions.iter().all(|s| s.user.is_none()));
}

#[test]
fn a_non_ssh_session_is_skipped_and_counted() {
    let rdp = "windows box=#91#4%win.example.test%3389%admin%-1%0%0%0%-1%0%0%-1#MobaFont%10#0# #-1";
    let text = file(&[
        "[Bookmarks]".into(),
        rdp.into(),
        ssh("ok", "h.test", "22", "u"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 1);
    assert_eq!(found.total(), 2);
    assert_eq!(found.skipped[0].name, "windows box");
    assert_eq!(found.skipped[0].reason, Skip::UnsupportedType("4".into()));
}

#[test]
fn a_malformed_line_is_skipped() {
    let text = file(&[
        "[Bookmarks]".into(),
        "no equals sign here".into(),
        "short=#109".into(),
        "icon=#abc#0%h.test%22%u".into(),
        "=#109#0%h.test%22%u".into(),
        "nohost=#109#0%%22%u#x#0".into(),
        ssh("ok", "h.test", "22", "u"),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 1);
    assert_eq!(found.skipped.len(), 5);
    assert_eq!(found.skipped[4].reason, Skip::MissingHost);
}

#[test]
fn gateway_and_proxy_sessions_are_marked_as_routed() {
    let gateway = "g=#109#0%in.test%22%u%%-1%-1%%jump.test%22%ops%0%0%0#x#0# #-1";
    let proxy = "p=#109#0%in.test%22%u%%-1%-1%%%%%0%0%0%%%-1%0%0%2%px.test%1080#x#0# #-1";
    let found = parse(&file(&["[Bookmarks]".into(), gateway.into(), proxy.into()]));
    assert_eq!(found.sessions.len(), 2, "{:?}", found.skipped);
    assert!(found.sessions.iter().all(|s| s.routed));
}

#[test]
fn sftp_reads_the_same_first_fields() {
    let line = "files=#140#7%sftp.test%2200%bob%-1%0%%0%0%%0%%1080%%#MobaFont%10#0# #-1";
    let found = parse(&file(&["[Bookmarks]".into(), line.into()]));
    let s = &found.sessions[0];
    assert_eq!(
        (s.kind, s.host.as_str(), s.port),
        (Kind::Sftp, "sftp.test", 2200)
    );
    assert!(!s.routed);
}

#[test]
fn credential_sections_are_never_read() {
    let text = file(&[
        "[Bookmarks]".into(),
        ssh("ok", "h.test", "22", "u"),
        "[Passwords]".into(),
        "ssh22:ops@h.test=SECRET-SHOULD-NOT-LEAK".into(),
        "[Credentials]".into(),
        "dev=root:SECRET-TOO".into(),
        "x=#109#0%evil.test%22%u".into(),
    ]);
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 1);
    assert!(found.skipped.is_empty());
    assert!(!format!("{found:?}").contains("SECRET"));
}

#[test]
fn decoding_handles_the_three_windows_encodings() {
    assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a']), "a");
    assert_eq!(decode(&[0xFF, 0xFE, b'a', 0, b'b', 0]), "ab");
    assert_eq!(decode(&[b'a', 0x80, 0xE9]), "a€é");
}

#[test]
fn reading_a_file_needs_bookmarks_and_never_writes() {
    let dir = std::env::temp_dir().join(format!("openptl-moba-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("MobaXterm.ini");
    std::fs::write(
        &good,
        file(&["[Bookmarks]".into(), ssh("a", "h.test", "22", "u")]),
    )
    .unwrap();
    let before = std::fs::read(&good).unwrap();
    assert_eq!(read(&good).unwrap().sessions.len(), 1);
    assert_eq!(std::fs::read(&good).unwrap(), before);
    let other = dir.join("other.ini");
    std::fs::write(&other, "[Misc]\nSessionP=1\n").unwrap();
    assert!(read(&other).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The shapes below were seen in real `MobaXterm.ini` files published on
/// GitHub (several installations, 2018-2025 era). The values are invented.
#[test]
fn shapes_seen_in_real_files() {
    let tail = "%-1%-1%%%22%%0%0%0%%%-1%0%0%0%%1%%0%0%1#Monospace%10%0%0%-1%15%236,236,236%0,0,0%180,180,192%0%-1%0%%xterm%-1%0%0,0,0%54,54,54";
    let text = format!(
        "[Bookmarks]\nSubRep=\nImgNum=42\n\
         box (root)=#109#0%10.0.0.5%22%root{tail}\n\
         spaced= #109#0%10.0.0.6%2222%{tail}\n\
         ssh -p 22 root@example.test (root)=#109#0%ssh -p 22 root@example.test%22%root{tail}\n\
         Default Settings=#109#0%%22%% {tail}\n\
         COM4 (serial)=#131#8%COM4%9600%{tail}\n\
         WSL Ubuntu=#105#14%Ubuntu%{tail}\n"
    );
    let found = parse(&text);
    assert_eq!(found.sessions.len(), 2);
    assert_eq!(found.sessions[0].user.as_deref(), Some("root"));
    assert_eq!(found.sessions[1].port, 2222);
    assert_eq!(found.sessions[1].user, None);
    assert_eq!(found.skipped.len(), 4);
}
