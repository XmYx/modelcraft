//! A node: a machine that builds a job's scene and renders ranges of its samples on request.

use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use craft_render_core::{Film, RenderSettings, Renderer, Scene};

pub use crate::wire::Prepared;
use crate::wire::{DEFAULT_MAX_JOB_BYTES, Limits, Message, VERSION, WireError, same_token};

/// What renders on a node. `modelcraft-cli` supplies one for the processor and one for the
/// graphics card; [`CpuNode`] is the processor one for any application.
pub trait Node {
    /// A name for reports ("CPU: 24 threads").
    fn label(&self) -> String;
    /// Build the scene of a job from the coordinator's bytes.
    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String>;
    /// Render `samples` samples of every pixel of the prepared scene, starting at sample number
    /// `first_sample`. `cancel` asks for an early end, which is an error here: a film with fewer
    /// samples than asked for is of no use to the coordinator.
    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String>;
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn number(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
}

/// A number that is the same wherever the same scene was built for the same render: it mixes
/// what a scene is made of (how many triangles, fibres, lights and media; every material with the
/// maps it uses; the size of every image) with the render settings (FNV-1a hashing; Fowler, Noll
/// and Vo). Vertex positions are left out on purpose: machines may round a rotation differently
/// in the last digit, which changes no picture visibly but would change the number. The bounding
/// box in [`Prepared`] is compared with a tolerance instead.
pub fn fingerprint(scene: &Scene, settings: &RenderSettings) -> u64 {
    let mut h = Fnv::new();
    for count in [
        scene.triangle_count(),
        scene.materials.len(),
        scene.textures.len(),
        scene.lights.analytic.len(),
        scene.lights.emissive.len(),
        scene.curves.len(),
        scene.curve_segment_count(),
        scene.media.len(),
        usize::from(scene.lights.env_map.is_some()),
    ] {
        h.number(count as u64);
    }
    for t in &scene.textures {
        h.number(u64::from(t.width()));
        h.number(u64::from(t.height()));
    }
    if let Some(env) = &scene.lights.env_map {
        h.number(u64::from(env.image.width()));
        h.number(u64::from(env.image.height()));
    }
    for m in &scene.tri_material {
        h.number(u64::from(*m));
    }
    // Instanced scenes add their instances' materials (nothing for a scene without instances).
    for m in &scene.inst_material {
        h.number(u64::from(*m));
    }
    // Materials and settings are small and hold only values read from the job; their debug text
    // is exact and the same on every machine.
    h.bytes(format!("{:?}", scene.materials).as_bytes());
    h.bytes(format!("{settings:?}").as_bytes());
    h.0
}

/// What a node reports about a scene it built.
pub fn prepared(scene: &Scene, settings: &RenderSettings) -> Prepared {
    let (lo, hi) = if scene.bounds.is_empty() { ([0.0; 3], [0.0; 3]) } else { (scene.bounds.min.to_array(), scene.bounds.max.to_array()) };
    Prepared { fingerprint: fingerprint(scene, settings), width: settings.width, height: settings.height, bounds: [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]] }
}

/// A node that renders on the processor with the reference renderer. `build` turns a job's bytes
/// into a scene and its settings.
pub struct CpuNode<F> {
    build: F,
    job: Option<(Arc<Scene>, RenderSettings)>,
}

impl<F: FnMut(&[u8]) -> Result<(Scene, RenderSettings), String>> CpuNode<F> {
    pub fn new(build: F) -> CpuNode<F> {
        CpuNode { build, job: None }
    }
}

impl<F: FnMut(&[u8]) -> Result<(Scene, RenderSettings), String>> Node for CpuNode<F> {
    fn label(&self) -> String {
        format!("CPU: {} threads", std::thread::available_parallelism().map_or(1, usize::from))
    }

    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String> {
        self.job = None;
        let (scene, settings) = (self.build)(payload)?;
        let report = prepared(&scene, &settings);
        self.job = Some((Arc::new(scene), settings));
        Ok(report)
    }

    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String> {
        let Some((scene, settings)) = &self.job else { return Err("no scene has been prepared".into()) };
        let mut renderer = Renderer::new(scene.clone(), *settings).map_err(|e| e.to_string())?;
        renderer.set_first_sample(first_sample);
        if !renderer.render(samples, cancel) {
            return Err("cancelled".into());
        }
        if renderer.film().samples != samples {
            return Err(format!("only {} of {samples} samples fit this render", renderer.film().samples));
        }
        Ok(renderer.film().clone())
    }
}

/// How a node serves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServeOptions {
    /// Largest job the node accepts, in bytes.
    pub max_job_bytes: u64,
    /// How long the node waits for a coordinator's next message before it gives the connection up.
    pub idle: Duration,
    /// Serve one coordinator, then return.
    pub once: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions { max_job_bytes: DEFAULT_MAX_JOB_BYTES, idle: Duration::from_secs(600), once: false }
    }
}

/// Serve coordinators that connect to `listener` and present `token`, one at a time, until
/// `stop` is set. A coordinator that misbehaves loses its connection; the node keeps serving.
pub fn serve(listener: &TcpListener, token: &[u8], node: &mut dyn Node, options: &ServeOptions, stop: &AtomicBool) -> io::Result<()> {
    // Accepting must not block, or the node could not be stopped while nobody connects.
    listener.set_nonblocking(true)?;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if let Err(e) = serve_one(stream, token, node, options, stop) {
                    log::warn!("render node: the connection from {peer} ended: {e}");
                }
                if options.once {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted || e.kind() == io::ErrorKind::ConnectionAborted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn serve_one(mut stream: TcpStream, token: &[u8], node: &mut dyn Node, options: &ServeOptions, stop: &AtomicBool) -> Result<(), WireError> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(options.idle))?;
    stream.set_write_timeout(Some(options.idle))?;
    stream.set_nodelay(true)?;
    let limits = Limits { job_bytes: options.max_job_bytes, film_pixels: 0 };
    let hello = Message::read(&mut stream, &limits)?;
    let welcome = matches!(&hello, Message::Hello { version, token: theirs } if *version == VERSION && same_token(theirs, token));
    if !welcome {
        // One answer for a wrong token and a wrong version: a stranger learns nothing from it.
        Message::Failed("this node did not accept the connection".into()).write(&mut stream)?;
        return Ok(());
    }
    Message::Welcome { label: node.label() }.write(&mut stream)?;
    let mut ready = false;
    loop {
        let reply = match Message::read(&mut stream, &limits)? {
            Message::Job { payload } => match node.prepare(&payload) {
                Ok(p) => {
                    ready = true;
                    Message::Ready(p)
                }
                Err(e) => {
                    ready = false;
                    Message::Failed(e)
                }
            },
            Message::Render { .. } if !ready => Message::Failed("no scene has been prepared".into()),
            Message::Render { first_sample, samples } => match node.render(first_sample, samples, stop) {
                Ok(film) => Message::Film(Box::new(film)),
                Err(e) => Message::Failed(e),
            },
            Message::Bye => return Ok(()),
            _ => {
                Message::Failed("unexpected message".into()).write(&mut stream)?;
                return Err(WireError::BadFrame);
            }
        };
        reply.write(&mut stream)?;
    }
}
