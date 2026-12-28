use anyhow::Result;
use koma_domain::{ConnectionOptions, ProxyMode};
use koma_provider::connection::{self, ReadControl};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn cancel_breaks_a_stalled_proxy_read_without_retries_or_poisoning_the_next_job() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let options = ConnectionOptions {
        proxy: ProxyMode::Http,
        endpoint: listener.local_addr()?.to_string(),
        connect_seconds: 8,
        receive_seconds: 15,
        retries: 2,
        ..Default::default()
    };
    connection::apply(&options)?;
    let canceled = ReadControl::default();
    canceled.cancel();
    assert!(
        canceled
            .run(|| -> Result<()> { panic!("queued operation ran") })
            .is_err()
    );
    let (mut first, control, answer, worker) = stalled(&listener)?;
    let (mut second, _other, unaffected, peer) = stalled(&listener)?;
    control.cancel();
    control.cancel();
    expect_canceled(&mut first, answer)?;
    worker.join().unwrap();
    second.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")?;
    let err = unaffected
        .recv_timeout(Duration::from_secs(3))?
        .unwrap_err()
        .to_string();
    assert!(err.to_lowercase().contains("proxy"));
    peer.join().unwrap();
    listener.set_nonblocking(true)?;
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    listener.set_nonblocking(false)?;
    let stale = ReadControl::default();
    let (mut in_flight, _route, rx, worker) = stalled(&listener)?;
    connection::apply(&options)?;
    expect_canceled(&mut in_flight, rx)?;
    worker.join().unwrap();
    assert!(
        stale
            .run(|| -> Result<()> { panic!("old route replayed") })
            .is_err()
    );
    let (mut recovered, _fresh, answer, worker) = stalled(&listener)?;
    recovered
        .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")?;
    let error = answer
        .recv_timeout(Duration::from_secs(3))?
        .unwrap_err()
        .to_string();
    assert!(error.to_lowercase().contains("proxy"));
    worker.join().unwrap();
    connection::apply(&ConnectionOptions::default())?;
    Ok(())
}

type Pending = (
    TcpStream,
    ReadControl,
    mpsc::Receiver<Result<()>>,
    thread::JoinHandle<()>,
);

fn stalled(listener: &TcpListener) -> Result<Pending> {
    let listener = listener.try_clone()?;
    let (ready, connected) = mpsc::channel();
    let server = thread::spawn(move || {
        let _ = ready.send(listener.accept());
    });
    let control = ReadControl::default();
    let running = control.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = tx.send(running.probe());
    });
    let (socket, _) = connected.recv_timeout(Duration::from_secs(4))??;
    server.join().unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(&socket);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head)? > 0 {}
    assert!(head.starts_with("CONNECT nhentai.net:443 HTTP/1.1"));
    assert!(!head.to_lowercase().contains("cookie"));
    Ok((socket, control, rx, worker))
}

fn expect_canceled(socket: &mut TcpStream, answer: mpsc::Receiver<Result<()>>) -> Result<()> {
    assert!(
        answer
            .recv_timeout(Duration::from_secs(2))?
            .unwrap_err()
            .to_string()
            .contains("canceled")
    );
    match socket.read(&mut [0; 1]) {
        Ok(0) => Ok(()),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ) =>
        {
            Ok(())
        }
        _ => anyhow::bail!("The canceled request did not close its connection."),
    }
}
