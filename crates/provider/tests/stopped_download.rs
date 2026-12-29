use anyhow::Result;
use koma_domain::{
    ConnectionOptions, Gallery, Library, ProxyMode, Site, TransferAction, TransferQueue,
};
use koma_provider::connection::{self, ReadControl};
use std::{
    io::{BufRead, BufReader, ErrorKind, Read},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn pausing_a_download_ends_a_stalled_request_at_once() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    connection::apply(&ConnectionOptions {
        proxy: ProxyMode::Http,
        endpoint: listener.local_addr()?.to_string(),
        connect_seconds: 30,
        receive_seconds: 30,
        ..Default::default()
    })?;
    let book = Gallery {
        site: Site::Nh,
        url: "https://nhentai.net/g/7/".into(),
        title: "Rain".into(),
        cover: String::new(),
        pages: 1,
        tags: vec![],
    };
    let mut lib = Library::default();
    assert!(lib.queue_transfer(&book, &std::env::temp_dir()));
    let mut queue = TransferQueue::default();
    let (_, control) = queue.next(&mut lib).unwrap();
    let (answer, ended) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = connection::until(control.stopped(), || ReadControl::default().probe());
        answer.send(result).unwrap();
    });
    let (mut socket, _) = listener.accept()?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut head = String::new();
    let mut reader = BufReader::new(&socket);
    while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head)? > 0 {}
    assert!(queue.act(&mut lib, &book.url, TransferAction::Pause));
    let error = ended.recv_timeout(Duration::from_secs(2))?.unwrap_err();
    assert!(error.to_string().contains("canceled"));
    worker.join().unwrap();
    match socket.read(&mut [0; 1]) {
        Ok(read) => assert_eq!(read, 0),
        Err(error) => assert!(matches!(
            error.kind(),
            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
        )),
    }
    connection::apply(&ConnectionOptions::default())
}
