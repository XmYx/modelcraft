//! The coordinator: cuts a render into chunks of samples, hands them to nodes and adds the films up.

use std::collections::{BTreeMap, VecDeque};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use craft_render_core::Film;
use craft_render_core::render::MAX_SAMPLES;

use crate::node::{Node, Prepared};
use crate::wire::{Limits, Message, VERSION, WireError};

/// Most nodes one render uses.
pub const MAX_NODES: usize = 256;
/// Largest chunk the coordinator hands out when it chooses the size itself.
const AUTO_CHUNK_MAX: u32 = 64;

#[derive(Debug, thiserror::Error)]
pub enum FarmError {
    #[error("there is nothing to render on: no node was given and the local machine was left out")]
    NoNodes,
    #[error("more than {MAX_NODES} nodes were given")]
    TooManyNodes,
    #[error("the job asks for no samples, or for more than {MAX_SAMPLES}")]
    BadSampleCount,
    #[error("the image size {0}×{1} is not renderable")]
    BadImageSize(u32, u32),
    #[error("the render was cancelled")]
    Cancelled,
    #[error("only {done} of {wanted} samples were rendered: {reason}")]
    Incomplete {
        done: u32,
        wanted: u32,
        /// Why the nodes stopped, one clause per node.
        reason: String,
        /// The samples that did arrive, in order from sample zero.
        film: Box<Film>,
        report: FarmReport,
    },
}

/// One picture to render.
#[derive(Clone, Copy, Debug)]
pub struct FarmJob<'a> {
    /// The scene as the application encodes it; every node builds its scene from these bytes.
    pub payload: &'a [u8],
    /// What the coordinator's own build of the scene looks like; a node whose build differs is
    /// not used.
    pub expected: Prepared,
    /// Samples per pixel.
    pub samples: u32,
    /// Samples per chunk; zero lets the coordinator choose.
    pub chunk: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FarmOptions {
    /// The token the nodes were started with.
    pub token: Vec<u8>,
    /// How long to wait for a node to answer the first call.
    pub connect: Duration,
    /// How long a node may take over one chunk (and over building the scene).
    pub patience: Duration,
}

impl Default for FarmOptions {
    fn default() -> Self {
        FarmOptions { token: Vec::new(), connect: Duration::from_secs(10), patience: Duration::from_secs(3600) }
    }
}

/// What one node did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeReport {
    /// Its address, or "local" for the coordinator's own machine.
    pub address: String,
    /// What it rendered on, as it says itself.
    pub label: String,
    pub chunks: u32,
    pub samples: u32,
    /// Why it stopped early, if it did.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FarmReport {
    pub nodes: Vec<NodeReport>,
}

#[derive(Clone, Copy)]
struct Chunk {
    index: usize,
    first: u32,
    samples: u32,
}

struct State {
    queue: VecDeque<Chunk>,
    /// Chunks handed out and not yet returned.
    in_flight: usize,
    /// Films that arrived before an earlier chunk did.
    waiting: BTreeMap<usize, Film>,
    /// The chunk to add next.
    next: usize,
    film: Film,
}

struct Shared<'a> {
    state: Mutex<State>,
    wake: Condvar,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(u32) + Sync),
}

impl Shared<'_> {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A node thread that panicked cannot have left the state half written: every change is
        // made in one piece under the lock.
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The next chunk to render; `None` when nothing is left for this node to do.
    fn take(&self) -> Option<Chunk> {
        let mut s = self.lock();
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(chunk) = s.queue.pop_front() {
                s.in_flight += 1;
                return Some(chunk);
            }
            if s.in_flight == 0 {
                return None;
            }
            // Another node still holds a chunk; should it fail, the chunk comes back here.
            s = self.wake.wait_timeout(s, Duration::from_millis(200)).map_or_else(|e| e.into_inner().0, |(guard, _)| guard);
        }
    }

    /// A chunk that was not rendered goes back to the front of the queue.
    fn give_back(&self, chunk: Chunk) {
        let mut s = self.lock();
        s.in_flight = s.in_flight.saturating_sub(1);
        s.queue.push_front(chunk);
        drop(s);
        self.wake.notify_all();
    }

    /// A rendered chunk: films are added in chunk order, so the sum does not depend on which
    /// node was faster. `false` when the film does not fit the picture.
    fn deliver(&self, chunk: Chunk, film: Film) -> bool {
        let mut s = self.lock();
        if film.samples != chunk.samples || film.width != s.film.width || film.height != s.film.height {
            return false;
        }
        s.in_flight = s.in_flight.saturating_sub(1);
        s.waiting.insert(chunk.index, film);
        loop {
            let next = s.next;
            let Some(ready) = s.waiting.remove(&next) else { break };
            if s.film.merge(&ready).is_err() {
                break;
            }
            s.next += 1;
        }
        let done = s.film.samples;
        drop(s);
        self.wake.notify_all();
        (self.progress)(done);
        true
    }
}

/// Two builds of a scene agree: same fingerprint, same image size, and bounding boxes equal up
/// to the rounding that differs between machines.
fn agrees(expected: &Prepared, got: &Prepared) -> bool {
    let size = expected.bounds.iter().fold(1.0f32, |m, v| m.max(v.abs()));
    let near = expected.bounds.iter().zip(&got.bounds).all(|(a, b)| (a - b).abs() <= 1e-3 * size);
    expected.fingerprint == got.fingerprint && expected.width == got.width && expected.height == got.height && near
}

fn expect(stream: &mut TcpStream, limits: &Limits) -> Result<Message, String> {
    match Message::read(stream, limits) {
        Ok(Message::Failed(why)) => Err(format!("the node said: {why}")),
        Ok(m) => Ok(m),
        Err(e) => Err(e.to_string()),
    }
}

fn send(stream: &mut TcpStream, message: &Message) -> Result<(), String> {
    message.write(stream).map_err(|e: WireError| e.to_string())
}

/// Drive one remote node until the chunks run out or it fails.
fn remote(address: &str, job: &FarmJob<'_>, options: &FarmOptions, shared: &Shared<'_>, report: &mut NodeReport) -> Result<(), String> {
    let target = address.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("the address names no machine")?;
    let mut stream = TcpStream::connect_timeout(&target, options.connect).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(options.patience)).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(options.patience)).map_err(|e| e.to_string())?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    let limits = Limits { job_bytes: 0, film_pixels: u64::from(job.expected.width) * u64::from(job.expected.height) };
    send(&mut stream, &Message::Hello { version: VERSION, token: options.token.clone() })?;
    match expect(&mut stream, &limits)? {
        Message::Welcome { label } => report.label = label,
        _ => return Err("the node did not welcome the connection".into()),
    }
    // The payload is written from the job's own bytes; a frame owns its body, hence the copy.
    send(&mut stream, &Message::Job { payload: job.payload.to_vec() })?;
    match expect(&mut stream, &limits)? {
        Message::Ready(p) if agrees(&job.expected, &p) => {}
        Message::Ready(_) => return Err("the node built a different scene (a file it cannot find, or another version of the program?)".into()),
        _ => return Err("the node did not say the scene is ready".into()),
    }
    while let Some(chunk) = shared.take() {
        let outcome = send(&mut stream, &Message::Render { first_sample: chunk.first, samples: chunk.samples }).and_then(|()| expect(&mut stream, &limits));
        let delivered = match outcome {
            Ok(Message::Film(film)) => {
                shared.deliver(chunk, *film).then_some(()).ok_or_else(|| "the node sent a film that is not the one asked for".to_string())
            }
            Ok(_) => Err("the node answered a render request with something else than a film".to_string()),
            Err(e) => Err(e),
        };
        if let Err(e) = delivered {
            shared.give_back(chunk);
            return Err(e);
        }
        report.chunks += 1;
        report.samples += chunk.samples;
    }
    // The node may already be gone; nothing depends on the farewell.
    let _ = Message::Bye.write(&mut stream);
    Ok(())
}

/// Render chunks on the coordinator's own machine.
fn local(node: &mut dyn Node, shared: &Shared<'_>, report: &mut NodeReport) -> Result<(), String> {
    report.label = node.label();
    while let Some(chunk) = shared.take() {
        let delivered = node
            .render(chunk.first, chunk.samples, shared.cancel)
            .and_then(|film| shared.deliver(chunk, film).then_some(()).ok_or_else(|| "the local renderer returned a film of the wrong size".to_string()));
        if let Err(e) = delivered {
            shared.give_back(chunk);
            return Err(e);
        }
        report.chunks += 1;
        report.samples += chunk.samples;
    }
    Ok(())
}

/// Render `job` on the nodes at `addresses` (`host:port`) and, when `own` is given, on this
/// machine too. `own` must already hold the job's scene: its [`Node::prepare`] is where
/// `job.expected` comes from. `progress` hears the number of samples added to the picture so far. The film is
/// the same whatever the number of nodes and their speeds.
pub fn render(
    job: &FarmJob<'_>,
    addresses: &[String],
    own: Option<&mut (dyn Node + Send)>,
    options: &FarmOptions,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u32) + Sync),
) -> Result<(Film, FarmReport), FarmError> {
    let workers = addresses.len() + usize::from(own.is_some());
    if workers == 0 {
        return Err(FarmError::NoNodes);
    }
    if addresses.len() > MAX_NODES {
        return Err(FarmError::TooManyNodes);
    }
    if job.samples == 0 || job.samples > MAX_SAMPLES {
        return Err(FarmError::BadSampleCount);
    }
    let film = Film::new(job.expected.width, job.expected.height).map_err(|_| FarmError::BadImageSize(job.expected.width, job.expected.height))?;
    let size = if job.chunk > 0 { job.chunk } else { (job.samples / (4 * workers as u32).max(1)).clamp(1, AUTO_CHUNK_MAX) };
    let mut queue = VecDeque::new();
    let mut first = 0u32;
    while first < job.samples {
        let samples = size.min(job.samples - first);
        queue.push_back(Chunk { index: queue.len(), first, samples });
        first += samples;
    }
    let shared = Shared { state: Mutex::new(State { queue, in_flight: 0, waiting: BTreeMap::new(), next: 0, film }), wake: Condvar::new(), cancel, progress };
    let mut reports: Vec<NodeReport> = addresses.iter().map(|a| NodeReport { address: a.clone(), ..NodeReport::default() }).collect();
    let mut own_report = own.is_some().then(|| NodeReport { address: "local".into(), ..NodeReport::default() });
    std::thread::scope(|scope| {
        for (address, report) in addresses.iter().zip(reports.iter_mut()) {
            let shared = &shared;
            scope.spawn(move || {
                if let Err(e) = remote(address, job, options, shared, report) {
                    log::warn!("render node {address}: {e}");
                    report.error = Some(e);
                }
                shared.wake.notify_all();
            });
        }
        if let (Some(node), Some(report)) = (own, own_report.as_mut()) {
            let shared = &shared;
            scope.spawn(move || {
                if let Err(e) = local(node, shared, report) {
                    report.error = Some(e);
                }
                shared.wake.notify_all();
            });
        }
    });
    reports.extend(own_report);
    let report = FarmReport { nodes: reports };
    let state = shared.state.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.film.samples == job.samples {
        return Ok((state.film, report));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(FarmError::Cancelled);
    }
    let reason = report.nodes.iter().filter_map(|n| n.error.as_ref().map(|e| format!("{}: {e}", n.address))).collect::<Vec<_>>().join("; ");
    Err(FarmError::Incomplete { done: state.film.samples, wanted: job.samples, reason, film: Box::new(state.film), report })
}
