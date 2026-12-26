//! Hyper 1 rejects a 1xx returned by a handler. When opted in, prefix the first write on
//! a fresh HTTP/1.1 connection with the site's font hints, only for a successful HTML response.
//! Never splice into a stream after any response bytes have been written. A split header,
//! 100 Continue, or a reused connection simply relies on the document's own preload link.
use std::{
    fmt::Write as _,
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll, ready},
};

use axum::{body::Bytes, serve::Listener};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};

#[derive(Debug)]
pub struct HintListener {
    listener: TcpListener,
    hints: Bytes,
}

impl HintListener {
    pub(crate) fn new(listener: TcpListener, typography: crate::typography::Typography) -> Self {
        let mut hints = String::from("HTTP/1.1 103 Early Hints\r\n");
        for font in typography.fonts() {
            write!(
                hints,
                "Link: <{}>; rel=preload; as=font; type=\"font/woff2\"; crossorigin\r\n",
                font.path()
            )
            .expect("string");
        }
        hints.push_str("\r\n");
        Self {
            listener,
            hints: hints.into(),
        }
    }
}

impl Listener for HintListener {
    type Io = HintStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (HintStream, SocketAddr) {
        let (tcp, addr) = Listener::accept(&mut self.listener).await;
        (
            HintStream {
                tcp,
                prefix: self.hints.clone(),
                first_write: true,
            },
            addr,
        )
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

#[derive(Debug)]
pub struct HintStream {
    tcp: TcpStream,
    prefix: Bytes,
    first_write: bool,
}

impl AsyncRead for HintStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_read(cx, buf)
    }
}

impl AsyncWrite for HintStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let stream = self.get_mut();
        if stream.first_write {
            stream.first_write = false;
            let html = buf.starts_with(b"HTTP/1.1 200 OK\r\n")
                && buf
                    .split(|&b| b == b'\n')
                    .take_while(|line| *line != b"\r")
                    .any(|line| {
                        line.eq_ignore_ascii_case(b"content-type: text/html; charset=utf-8\r")
                    });
            if !html {
                stream.prefix.clear();
            }
        }
        while !stream.prefix.is_empty() {
            let n = ready!(Pin::new(&mut stream.tcp).poll_write(cx, &stream.prefix))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            let _ = stream.prefix.split_to(n);
        }
        Pin::new(&mut stream.tcp).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}
