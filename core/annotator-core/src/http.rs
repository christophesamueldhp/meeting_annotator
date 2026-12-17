use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::{Builder, Runtime};

use crate::pipeline::CancelToken;
use crate::{Error, Result};

pub(crate) fn run<T>(future: impl Future<Output = T>) -> T {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("annotator-http")
                .enable_all()
                .build()
                .expect("could not start the HTTP runtime")
        })
        .block_on(future)
}

pub(crate) async fn cancellable<T>(
    cancel: &CancelToken,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::Cancelled),
        result = future => {
            cancel.check()?;
            result
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{ErrorKind, Read};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    pub(crate) fn accept_request(listener: TcpListener) -> TcpStream {
        let (mut connection, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(3));
        connection.set_read_timeout(timeout).unwrap();
        connection.set_write_timeout(timeout).unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            connection.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        connection
    }

    pub(crate) fn assert_disconnected(mut connection: TcpStream) {
        match connection.read(&mut [0]) {
            Ok(0) => {}
            Err(error) if error.kind() == ErrorKind::ConnectionReset => {}
            result => panic!("client left the request connected: {result:?}"),
        }
    }
}
