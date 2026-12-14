//! Hyper 1 rejects a 1xx returned by a handler. When opted in, prefix the first write on
//! a fresh HTTP/1.1 connection with a fixed font hint, only for a successful HTML response.
//! Never splice into a stream after any response bytes have been written. A split header,
//! 100 Continue, or a reused connection simply relies on the document's own preload link.
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    sync::LazyLock,
    task::{Context, Poll, ready},
};

use axum::serve::Listener;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};

use crate::pages::FONT_PATH;

static HINT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "HTTP/1.1 103 Early Hints\r\nLink: <{}>; rel=preload; as=font; type=\"font/woff2\"; crossorigin\r\n\r\n",
        FONT_PATH.as_str()
    )
});

#[derive(Debug)]
pub struct HintListener(pub TcpListener);

impl Listener for HintListener {
    type Io = HintStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (HintStream, SocketAddr) {
        let (tcp, addr) = Listener::accept(&mut self.0).await;
        (HintStream { tcp, prefix: None }, addr)
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

#[derive(Debug)]
pub struct HintStream {
    tcp: TcpStream,
    prefix: Option<&'static [u8]>,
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
        let prefix = stream.prefix.get_or_insert_with(|| {
            if buf.starts_with(b"HTTP/1.1 200 OK\r\n")
                && buf
                    .split(|&b| b == b'\n')
                    .take_while(|line| *line != b"\r")
                    .any(|line| {
                        line.eq_ignore_ascii_case(b"content-type: text/html; charset=utf-8\r")
                    })
            {
                HINT.as_bytes()
            } else {
                &[]
            }
        });
        while !prefix.is_empty() {
            let n = ready!(Pin::new(&mut stream.tcp).poll_write(cx, prefix))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            *prefix = &prefix[n..];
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
