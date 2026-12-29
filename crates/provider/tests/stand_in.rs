#![cfg(debug_assertions)]

use koma_domain::{ConnectionOptions, Gallery, ProxyMode, Site};
use koma_provider::connection;
use std::{
    io::{BufRead, BufReader, Cursor, ErrorKind, Write},
    net::TcpListener,
    sync::{atomic::AtomicBool, mpsc},
    thread,
};

fn picture() -> Vec<u8> {
    let mut png = Cursor::new(Vec::new());
    image::RgbImage::new(4, 6)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[test]
fn every_site_request_goes_to_the_stand_in_and_none_to_the_proxy() {
    let sites = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", sites.local_addr().unwrap());
    let (seen, asked) = mpsc::channel();
    let png = picture();
    let sent = png.clone();
    thread::spawn(move || {
        for stream in sites.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            let path = first.split(' ').nth(1).unwrap().to_owned();
            let body = if path.ends_with(".png?size=300") {
                sent.clone()
            } else {
                br#"{"image_servers":["https://i1.nhentai.net"]}"#.to_vec()
            };
            seen.send(path).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    connection::stand_in(&address);
    connection::apply(&ConnectionOptions {
        proxy: ProxyMode::Http,
        endpoint: proxy.local_addr().unwrap().to_string(),
        connect_seconds: 2,
        receive_seconds: 2,
        retries: 0,
        ..Default::default()
    })
    .unwrap();

    connection::check(&AtomicBool::new(false)).unwrap();
    assert_eq!(asked.recv().unwrap(), "/nhentai.net/api/v2/cdn");

    let book = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/11/abcdef0123/".into(),
        title: "Harbor".into(),
        cover: "https://ehgt.org/t/11.png?size=300".into(),
        pages: 4,
        tags: vec![],
    };
    assert_eq!(koma_provider::page(&book, 0).unwrap(), png);
    assert_eq!(asked.recv().unwrap(), "/ehgt.org/t/11.png?size=300");

    assert!(asked.try_recv().is_err());
    assert_eq!(proxy.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}
