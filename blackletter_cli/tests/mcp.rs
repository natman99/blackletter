//! Protocol smoke test: spawn `blackletter_cli mcp` for real and drive
//! a full initialize → tools/list → tools/call handshake over stdio.
//! Proves the rmcp wiring and the tool vocabulary, not just the cores.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn wait_line(rx: &mpsc::Receiver<String>) -> String {
    rx.recv_timeout(Duration::from_secs(30))
        .expect("no response from the mcp server")
}

#[test]
fn mcp_stdio_handshake() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_blackletter_cli"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the mcp server");
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let mut reader = BufReader::new(out);
        let mut line = String::new();
        while let Ok(n) = reader.read_line(&mut line) {
            if n == 0 {
                break;
            }
            if tx.send(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });

    let mut stdin = child.stdin.take().unwrap();
    let mut send = |s: &str| {
        writeln!(stdin, "{s}").expect("write to mcp stdin");
        stdin.flush().unwrap();
    };

    send(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}"#,
    );
    let init = wait_line(&rx);
    assert!(init.contains("serverInfo"), "initialize: {init}");

    send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let list = wait_line(&rx);
    for name in [
        "wiki_query",
        "wiki_show",
        "lookup",
        "spells",
        "skills",
        "slot_status",
        "can_cast",
        "concentration_check",
        "cast_sequence",
        "slot_table",
    ] {
        assert!(list.contains(name), "tools/list missing {name}: {list}");
    }

    send(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"wiki_query","arguments":{"query":"kind:spell class:wizard level:1"}}}"#,
    );
    let call = wait_line(&rx);
    // The tool's JSON is escaped inside the wire envelope — match the
    // bare keys, not quoted JSON.
    assert!(call.contains("total"), "tools/call: {call}");
    assert!(call.contains("mage-armor"), "tools/call rows: {call}");

    // stdin EOF ends the server.
    drop(stdin);
    let status = child.wait().expect("wait for mcp exit");
    assert!(status.success(), "mcp server exited {status}");
}
