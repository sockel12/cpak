//! Sockets, threads and timeouts around [`Registry::handle`]. Every
//! connection carries one request, so a worker is never parked on an idle
//! keep-alive connection; put a reverse proxy in front for TLS and connection reuse.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::ServerConfig;
use crate::http::{self, Method, Response};
use crate::registry::{OpenError, Registry};

const WORKERS: usize = 16;
/// Connections waiting for a worker; beyond this the kernel's backlog fills up.
const QUEUED_CONNECTIONS: usize = 64;

/// For the whole request line and headers, so a client that trickles bytes
/// cannot hold a worker for long before it has authenticated.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(600);
/// For a single read or write within the limits above.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const LINGER_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error("cannot use the listening socket: {0}")]
    Listener(#[source] io::Error),
    #[error("cannot start a server thread: {0}")]
    Thread(#[source] io::Error),
}

/// A running server. Dropping it stops the server.
#[derive(Debug)]
pub struct ServerHandle {
    addr: SocketAddr,
    stopping: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

/// Starts serving on `listener` and returns at once. Bind to port 0 and ask
/// the handle for the address to run on a free port.
pub fn serve(listener: TcpListener, config: &ServerConfig) -> Result<ServerHandle, ServeError> {
    let registry = Arc::new(Registry::open(config)?);
    let addr = listener.local_addr().map_err(ServeError::Listener)?;
    let stopping = Arc::new(AtomicBool::new(false));
    let (connections, queue) = mpsc::sync_channel::<TcpStream>(QUEUED_CONNECTIONS);
    let queue = Arc::new(Mutex::new(queue));

    // If a thread fails to start, returning drops `connections`, which ends
    // the workers started so far.
    let mut threads = Vec::with_capacity(WORKERS + 1);
    for number in 0..WORKERS {
        let queue = Arc::clone(&queue);
        let registry = Arc::clone(&registry);
        let worker = thread::Builder::new()
            .name(format!("worker-{number}"))
            .spawn(move || work(&queue, &registry));
        threads.push(worker.map_err(ServeError::Thread)?);
    }
    let acceptor = thread::Builder::new().name("acceptor".to_owned()).spawn({
        let stopping = Arc::clone(&stopping);
        move || {
            for connection in listener.incoming() {
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                match connection {
                    Ok(connection) => {
                        if connections.send(connection).is_err() {
                            break;
                        }
                    }
                    // Typically the process is out of file descriptors; spinning would not help.
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    });
    threads.push(acceptor.map_err(ServeError::Thread)?);

    Ok(ServerHandle { addr, stopping, threads })
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops accepting, finishes the requests in progress and returns.
    pub fn stop(self) {}

    /// Blocks for as long as the server runs.
    pub fn wait(mut self) {
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        if self.threads.is_empty() {
            return;
        }
        self.stopping.store(true, Ordering::Relaxed);

        // The acceptor only notices the flag when a connection arrives. A
        // wildcard address cannot be connected to everywhere, loopback can.
        let mut wake_up = self.addr;
        if wake_up.ip().is_unspecified() {
            wake_up.set_ip(match wake_up {
                SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        if TcpStream::connect_timeout(&wake_up, Duration::from_secs(1)).is_ok() {
            for thread in self.threads.drain(..) {
                let _ = thread.join();
            }
        }
    }
}

fn work(queue: &Mutex<Receiver<TcpStream>>, registry: &Registry) {
    loop {
        let connection = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        match connection {
            Ok(connection) => {
                // A failure means the client went away; there is nobody left to tell.
                let _ = exchange(&connection, registry);
            }
            Err(_) => return,
        }
    }
}

fn exchange(stream: &TcpStream, registry: &Registry) -> io::Result<()> {
    stream.set_write_timeout(Some(STALL_TIMEOUT))?;
    let mut reader = BufReader::new(Timed::new(stream, HEAD_TIMEOUT));

    let head = match http::read_head(&mut reader) {
        Ok(head) => head,
        Err(error) => {
            return match error.response() {
                Some(response) => {
                    respond(stream, response, true)?;
                    linger(stream)
                }
                None => Ok(()),
            };
        }
    };

    reader.get_mut().deadline = Instant::now() + UPLOAD_TIMEOUT;
    let mut body = RequestBody {
        source: &mut reader,
        stream,
        remaining: head.content_length.unwrap_or(0),
        awaiting_continue: head.expects_continue,
    };
    let response = registry.handle(&head, &mut body);
    let unread = body.remaining > 0;
    if let Some(failure) = &response.failure {
        // `eprintln!` would panic, and end this worker, if stderr were closed.
        let _ = writeln!(io::stderr(), "error: {failure}");
    }

    respond(stream, response, head.method != Method::Head)?;
    if unread { linger(stream) } else { Ok(()) }
}

fn respond(stream: &TcpStream, response: Response, include_body: bool) -> io::Result<()> {
    let mut writer = BufWriter::new(Timed::new(stream, RESPONSE_TIMEOUT));
    http::write_response(&mut writer, response, include_body)
}

/// Closing a socket that still has unread input resets the connection, and
/// the client may then lose the response it was just sent. So the rest of
/// the request is read and thrown away for a moment, until the client has
/// seen the response and closes.
fn linger(stream: &TcpStream) -> io::Result<()> {
    stream.shutdown(Shutdown::Write)?;
    let mut rest = Timed::new(stream, LINGER_TIMEOUT);
    let mut discarded = [0; 16 * 1024];
    while rest.read(&mut discarded)? > 0 {}
    Ok(())
}

/// Reads and writes that fail once a deadline has passed, however slowly
/// the peer keeps the connection alive.
struct Timed<'a> {
    stream: &'a TcpStream,
    deadline: Instant,
}

impl<'a> Timed<'a> {
    fn new(stream: &'a TcpStream, limit: Duration) -> Self {
        Self { stream, deadline: Instant::now() + limit }
    }

    fn time_left(&self) -> io::Result<Duration> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(left.min(STALL_TIMEOUT))
        }
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.time_left()?))?;
        self.stream.read(buffer)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.time_left()?))?;
        self.stream.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// The `Content-Length` bytes that follow the request head.
struct RequestBody<'a, R> {
    source: &'a mut R,
    stream: &'a TcpStream,
    remaining: u64,
    /// The client holds the body back until it is told to go ahead, which
    /// happens only once the registry wants the body.
    awaiting_continue: bool,
}

impl<R: Read> Read for RequestBody<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buffer.is_empty() {
            return Ok(0);
        }
        if self.awaiting_continue {
            self.awaiting_continue = false;
            self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        let wanted = usize::try_from(self.remaining).map_or(buffer.len(), |n| n.min(buffer.len()));
        let read = self.source.read(&mut buffer[..wanted])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.remaining -= read as u64;
        Ok(read)
    }
}
