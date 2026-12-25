use std::os::unix::net::UnixDatagram;

use super::ConsoleLog;

fn receive(socket: &UnixDatagram) -> Vec<u8> {
    let mut buf = [0; 1024];
    let len = socket.recv(&mut buf).unwrap();
    buf[..len].to_vec()
}

#[test]
fn shared_log_labels_complete_lines_across_reads_and_partial_output() {
    let (writer, reader) = UnixDatagram::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let mut first = ConsoleLog::new(&writer, "first");
    let mut second = ConsoleLog::new(&writer, "second");
    first.append(b"part").unwrap();
    second.append(b"other\r\n").unwrap();
    first.append(b"ial\n\xff\0").unwrap();
    first.flush().unwrap();
    first.flush().unwrap();
    assert_eq!(receive(&reader), b"[second] other\r\n");
    assert_eq!(receive(&reader), b"[first] partial\n");
    assert_eq!(receive(&reader), b"[first] \xff\0\n");
    assert!(reader.recv(&mut [0]).is_err());
}

#[test]
fn background_log_strips_split_terminal_colors_from_module_errors() {
    let (writer, reader) = UnixDatagram::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let mut log = ConsoleLog::new(&writer, "arch");
    log.append(b"\x1b[0;1;").unwrap();
    log.flush().unwrap();
    log.append(b"31mFailed to find module 'autofs4'\x1b")
        .unwrap();
    log.append(b"[0m\r\n").unwrap();
    assert_eq!(
        String::from_utf8(receive(&reader)).unwrap(),
        "[arch] Failed to find module 'autofs4'\r\n"
    );
}

#[test]
fn background_log_preserves_unicode_and_literal_brackets_in_terminal_links() {
    let (writer, reader) = UnixDatagram::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let mut log = ConsoleLog::new(&writer, "arch");
    let linked = "\x1b]8;;file:///log\x1b\\日志📋 [0m\x1b]8;;\x07\n";
    for byte in linked.as_bytes().chunks(1) {
        log.append(byte).unwrap();
    }
    assert_eq!(
        String::from_utf8(receive(&reader)).unwrap(),
        "[arch] 日志📋 [0m\n"
    );
}
