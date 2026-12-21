//! Sockets, threads and timeouts around [`Registry::handle`]. Every
//! connection carries one request, so a worker is never parked on an idle
//! keep-alive connection; put a reverse proxy in front for TLS and connection reuse.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::ServerConfig;
use crate::http::{self, Method, RequestHead, Response};
use crate::registry::{OpenError, Registry};

/// Threads that answer requests whose head has arrived in full.
pub const WORKERS: usize = 16;
/// Connections not yet taken by a worker. Each reads its request head on a
/// thread of its own, so a client that sends slowly holds up only itself.
pub const WAITING_CONNECTIONS: usize = 128;
/// Open connections from one address, so that one client cannot take all
/// the places above.
pub const CONNECTIONS_PER_ADDRESS: usize = 32;
const HEAD_READER_STACK: usize = 256 * 1024;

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

/// A connection whose request head has arrived.
struct Request {
    reader: BufReader<Timed<TcpStream>>,
    head: RequestHead,
    ticket: Ticket,
}

/// Starts serving on `listener` and returns at once. Bind to port 0 and ask
/// the handle for the address to run on a free port.
pub fn serve(listener: TcpListener, config: &ServerConfig) -> Result<ServerHandle, ServeError> {
    let registry = Arc::new(Registry::open(config)?);
    let addr = listener.local_addr().map_err(ServeError::Listener)?;
    let stopping = Arc::new(AtomicBool::new(false));
    let (requests, queue) = mpsc::sync_channel::<Request>(0);
    let queue = Arc::new(Mutex::new(queue));
    let admission = Arc::new(Admission::new(WAITING_CONNECTIONS, CONNECTIONS_PER_ADDRESS));
    let head_timeout = config.head_timeout;

    // If a thread fails to start, returning drops `requests`, which ends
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
                    Ok(connection) => admit(connection, &admission, &requests, head_timeout),
                    // Typically the process is out of file descriptors; spinning would not help.
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    });
    threads.push(acceptor.map_err(ServeError::Thread)?);

    Ok(ServerHandle { addr, stopping, threads })
}

fn admit(
    connection: TcpStream,
    admission: &Arc<Admission>,
    requests: &SyncSender<Request>,
    head_timeout: Duration,
) {
    let Ok(peer) = connection.peer_addr() else { return };
    match admission.admit(peer.ip().to_canonical()) {
        Ok(ticket) => {
            let requests = requests.clone();
            // Should the thread not start, the connection is closed with the closure.
            let _ = thread::Builder::new()
                .name("request-head".to_owned())
                .stack_size(HEAD_READER_STACK)
                .spawn(move || read_request(connection, ticket, head_timeout, &requests));
        }
        Err(refusal) => refuse(&connection, &refusal),
    }
}

/// Answers without waiting for the request, which may never come. The
/// answer fits into the socket's buffer, so the acceptor does not wait either.
fn refuse(mut connection: &TcpStream, refusal: &Refusal) {
    let mut answer = Vec::new();
    let response = Response::text(503, refusal.to_string()).with_header("Retry-After", "1");
    if http::write_response(&mut answer, response, true).is_ok()
        && connection.set_nonblocking(true).is_ok()
    {
        let _ = connection.write(&answer);
        let _ = connection.shutdown(Shutdown::Write);
    }
}

fn read_request(
    stream: TcpStream,
    ticket: Ticket,
    head_timeout: Duration,
    requests: &SyncSender<Request>,
) {
    let mut reader = BufReader::new(Timed::new(stream, head_timeout));
    match http::read_head(&mut reader) {
        Ok(head) => {
            let _ = requests.send(Request { reader, head, ticket });
        }
        Err(error) => {
            if let Some(response) = error.response() {
                let stream = &reader.get_ref().stream;
                // A failure means the client went away; there is nobody left to tell.
                if respond(stream, response, true).is_ok() {
                    let _ = linger(stream);
                }
            }
        }
    }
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

fn work(queue: &Mutex<Receiver<Request>>, registry: &Registry) {
    loop {
        let request = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        match request {
            Ok(mut request) => {
                request.ticket.taken();
                // A failure means the client went away; there is nobody left to tell.
                let _ = exchange(request, registry);
            }
            Err(_) => return,
        }
    }
}

fn exchange(request: Request, registry: &Registry) -> io::Result<()> {
    let Request { mut reader, head, ticket: _open } = request;
    reader.get_ref().stream.set_write_timeout(Some(STALL_TIMEOUT))?;
    reader.get_mut().deadline = Instant::now() + UPLOAD_TIMEOUT;
    let mut body = RequestBody {
        source: &mut reader,
        remaining: head.content_length.unwrap_or(0),
        awaiting_continue: head.expects_continue,
    };
    let response = registry.handle(&head, &mut body);
    let unread = body.remaining > 0;
    if let Some(failure) = &response.failure {
        // `eprintln!` would panic, and end this worker, if stderr were closed.
        let _ = writeln!(io::stderr(), "error: {failure}");
    }

    let stream = &reader.get_ref().stream;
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
/// the peer keeps the connection alive: the time left is checked before
/// every read, not granted anew to each.
struct Timed<S> {
    stream: S,
    deadline: Instant,
}

impl<S> Timed<S> {
    fn new(stream: S, limit: Duration) -> Self {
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

impl<S: Borrow<TcpStream>> Read for Timed<S> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut stream = self.stream.borrow();
        stream.set_read_timeout(Some(self.time_left()?))?;
        stream.read(buffer)
    }
}

impl<S: Borrow<TcpStream>> Write for Timed<S> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut stream = self.stream.borrow();
        stream.set_write_timeout(Some(self.time_left()?))?;
        stream.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.borrow().flush()
    }
}

/// The `Content-Length` bytes that follow the request head.
struct RequestBody<'a> {
    source: &'a mut BufReader<Timed<TcpStream>>,
    remaining: u64,
    /// The client holds the body back until it is told to go ahead, which
    /// happens only once the registry wants the body.
    awaiting_continue: bool,
}

impl Read for RequestBody<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buffer.is_empty() {
            return Ok(0);
        }
        if self.awaiting_continue {
            self.awaiting_continue = false;
            (&self.source.get_ref().stream).write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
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

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum Refusal {
    #[error("the registry is busy with {0} other connections; try again in a moment")]
    Busy(usize),
    #[error(
        "this address already has {0} connections open to the registry; close some and try again"
    )]
    AddressBusy(usize),
}

/// Counts open connections, so that new ones can be refused before they
/// take a thread.
struct Admission {
    max_waiting: usize,
    max_per_address: usize,
    counts: Mutex<Counts>,
}

#[derive(Default)]
struct Counts {
    waiting: usize,
    open: HashMap<IpAddr, usize>,
}

/// One admitted connection; dropping it gives its places back.
struct Ticket {
    admission: Arc<Admission>,
    peer: IpAddr,
    waiting: bool,
}

impl Admission {
    fn new(max_waiting: usize, max_per_address: usize) -> Self {
        Self { max_waiting, max_per_address, counts: Mutex::default() }
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn admit(self: &Arc<Self>, peer: IpAddr) -> Result<Ticket, Refusal> {
        let mut counts = self.counts();
        if counts.waiting >= self.max_waiting {
            return Err(Refusal::Busy(self.max_waiting));
        }
        let open = counts.open.entry(peer).or_default();
        if *open >= self.max_per_address {
            return Err(Refusal::AddressBusy(self.max_per_address));
        }
        *open += 1;
        counts.waiting += 1;
        Ok(Ticket { admission: Arc::clone(self), peer, waiting: true })
    }
}

impl Ticket {
    /// A worker has the connection now.
    fn taken(&mut self) {
        if std::mem::replace(&mut self.waiting, false) {
            self.admission.counts().waiting -= 1;
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut counts = self.admission.counts();
        if self.waiting {
            counts.waiting -= 1;
        }
        if let Some(open) = counts.open.get_mut(&self.peer) {
            *open -= 1;
            if *open == 0 {
                counts.open.remove(&self.peer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(last: u8) -> IpAddr {
        Ipv4Addr::new(192, 0, 2, last).into()
    }

    #[test]
    fn one_address_gets_only_its_share_of_connections() {
        let admission = Arc::new(Admission::new(10, 2));
        let first = admission.admit(peer(1)).unwrap();
        let _second = admission.admit(peer(1)).unwrap();
        assert_eq!(admission.admit(peer(1)).err(), Some(Refusal::AddressBusy(2)));
        let other = admission.admit(peer(2)).unwrap();

        drop(first);
        assert!(admission.admit(peer(1)).is_ok());
        drop(other);
        assert!(!admission.counts().open.contains_key(&peer(2)));
    }

    #[test]
    fn connections_a_worker_took_no_longer_count_as_waiting() {
        let admission = Arc::new(Admission::new(2, 10));
        let mut first = admission.admit(peer(1)).unwrap();
        let _second = admission.admit(peer(2)).unwrap();
        assert_eq!(admission.admit(peer(3)).err(), Some(Refusal::Busy(2)));

        first.taken();
        first.taken();
        let third = admission.admit(peer(3)).unwrap();
        drop(first);
        drop(third);
        let counts = admission.counts();
        assert_eq!((counts.waiting, counts.open.len()), (1, 1));
    }
}
