use std::fs::{self, OpenOptions};
use std::io::Write;

use yggdrasil_tui::{LogChunk, LogFollower, tail_lines};

fn lines(chunk: LogChunk) -> (Vec<String>, bool) {
    match chunk {
        LogChunk::Lines { lines, reset } => (lines, reset),
        LogChunk::Missing => panic!("atteso Lines, trovato Missing"),
    }
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn tail_missing_file() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(tail_lines(&d.path().join("no.log"), 5).unwrap(), None);
}

#[test]
fn tail_empty_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "").unwrap();
    assert_eq!(tail_lines(&p, 5).unwrap(), Some(vec![]));
}

#[test]
fn tail_last_n_lines() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "a\nb\nc\nd\n").unwrap();
    assert_eq!(tail_lines(&p, 2).unwrap(), Some(s(&["c", "d"])));
    assert_eq!(tail_lines(&p, 10).unwrap(), Some(s(&["a", "b", "c", "d"])));
    assert_eq!(tail_lines(&p, 0).unwrap(), Some(vec![]));
}

#[test]
fn tail_without_final_newline() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "a\nb\nc").unwrap();
    assert_eq!(tail_lines(&p, 2).unwrap(), Some(s(&["b", "c"])));
}

#[test]
fn tail_crlf_and_blank_lines() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "a\r\n\nb\r\n").unwrap();
    assert_eq!(tail_lines(&p, 5).unwrap(), Some(s(&["a", "", "b"])));
}

#[test]
fn tail_non_utf8_is_replaced() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, b"ok\nab\xffcd\n").unwrap();
    assert_eq!(tail_lines(&p, 5).unwrap(), Some(s(&["ok", "ab\u{fffd}cd"])));
}

#[test]
fn tail_long_line_is_cut() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    let long = "x".repeat(10_000);
    fs::write(&p, format!("{long}\nfine\n")).unwrap();
    let got = tail_lines(&p, 5).unwrap().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].len(), 4096);
    assert_eq!(got[1], "fine");
}

#[test]
fn tail_large_file_reads_only_end() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    let mut body = String::new();
    for i in 0..20_000 {
        body.push_str(&format!("riga {i}\n"));
    }
    fs::write(&p, body).unwrap();
    let got = tail_lines(&p, 3).unwrap().unwrap();
    assert_eq!(got, s(&["riga 19997", "riga 19998", "riga 19999"]));
}

#[test]
fn follower_initial_then_append() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "a\nb\nc\n").unwrap();
    let mut f = LogFollower::open(p.clone(), 2);
    assert_eq!(lines(f.poll().unwrap()), (s(&["b", "c"]), true));
    assert_eq!(lines(f.poll().unwrap()), (vec![], false));
    let mut h = OpenOptions::new().append(true).open(&p).unwrap();
    h.write_all(b"d\ne\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["d", "e"]), false));
}

#[test]
fn follower_partial_line_waits_for_newline() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "a\n").unwrap();
    let mut f = LogFollower::open(p.clone(), 10);
    assert_eq!(lines(f.poll().unwrap()), (s(&["a"]), true));
    let mut h = OpenOptions::new().append(true).open(&p).unwrap();
    h.write_all(b"par").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (vec![], false));
    h.write_all(b"ziale\nnext\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["parziale", "next"]), false));
}

#[test]
fn follower_rotation_rename_and_new_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "old1\nold2\nold3\n").unwrap();
    let mut f = LogFollower::open(p.clone(), 10);
    let _ = f.poll().unwrap();
    fs::rename(&p, d.path().join("a.log.1")).unwrap();
    // file sparito: Missing
    assert_eq!(f.poll().unwrap(), LogChunk::Missing);
    fs::write(&p, "new1\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["new1"]), true));
    assert_eq!(lines(f.poll().unwrap()), (vec![], false));
}

#[test]
fn follower_rotation_without_missing_poll_in_between() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "old1\nold2\nold3\n").unwrap();
    let mut f = LogFollower::open(p.clone(), 10);
    let _ = f.poll().unwrap();
    fs::rename(&p, d.path().join("a.log.1")).unwrap();
    // il nuovo file è più lungo del vecchio: solo l'inode lo tradisce
    fs::write(&p, "n1\nn2\nn3\nn4\nn5\nn6\nn7\n").unwrap();
    let (l, reset) = lines(f.poll().unwrap());
    assert!(reset);
    assert_eq!(l, s(&["n1", "n2", "n3", "n4", "n5", "n6", "n7"]));
}

#[test]
fn follower_truncation() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "aaaa\nbbbb\ncccc\n").unwrap();
    let mut f = LogFollower::open(p.clone(), 10);
    let _ = f.poll().unwrap();
    fs::write(&p, "z\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["z"]), true));
    let mut h = OpenOptions::new().append(true).open(&p).unwrap();
    h.write_all(b"y\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["y"]), false));
}

#[test]
fn follower_file_appears_later() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    let mut f = LogFollower::open(p.clone(), 10);
    assert_eq!(f.poll().unwrap(), LogChunk::Missing);
    assert_eq!(f.poll().unwrap(), LogChunk::Missing);
    fs::write(&p, "a\nb\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["a", "b"]), true));
    assert_eq!(lines(f.poll().unwrap()), (vec![], false));
}

#[test]
fn follower_empty_file_then_content() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    fs::write(&p, "").unwrap();
    let mut f = LogFollower::open(p.clone(), 10);
    assert_eq!(lines(f.poll().unwrap()), (vec![], true));
    fs::write(&p, "a\n").unwrap();
    assert_eq!(lines(f.poll().unwrap()), (s(&["a"]), false));
}
