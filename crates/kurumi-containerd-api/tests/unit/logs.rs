use std::io::Write as _;

use super::*;

#[test]
fn exact_prefix_partial_record_and_resume() {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"[app] old\n[app2] hidden\n[other] [app] hidden\n[app] ok\r\n[app] partial")
        .unwrap();
    let history = read(file.try_clone().unwrap(), "app", 1, None).unwrap();
    assert_eq!(history.lines.len(), 1);
    assert_eq!(history.lines[0].message, "ok");
    let cursor = Cursor::parse(&history.lines[0].id).unwrap();
    file.write_all(b" line\n").unwrap();
    let next = read(file.try_clone().unwrap(), "app", 0, Some(cursor)).unwrap();
    assert_eq!(next.lines[0].message, "partial line");
    assert!(!next.reset);
    let invalid = Cursor {
        offset: 2,
        ..cursor
    };
    assert!(
        read(file.try_clone().unwrap(), "app", 0, Some(invalid))
            .unwrap()
            .reset
    );
    file.set_len(0).unwrap();
    assert!(read(file, "app", 10, Some(cursor)).unwrap().reset);
}

#[test]
fn rotated_file_invalidates_last_event_id() {
    let file = tempfile::tempfile().unwrap();
    let old = read(file.try_clone().unwrap(), "test", 5, None).unwrap();
    let rotated = read(tempfile::tempfile().unwrap(), "test", 5, old.cursor).unwrap();
    assert!(rotated.reset);
    assert!(Cursor::parse("bad").is_err());
}
