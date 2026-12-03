//! Rendering one picture on several machines: `render --nodes` on the machine that wants the
//! picture and `render-node` on every machine that helps (see `craft-render-farm`).
//!
//! A job is the render options and the files the picture is made from. Every machine, the
//! coordinator included, builds its scene from the job with the code a plain `render` uses, so
//! all of them render the same thing; a machine whose scene comes out different (a linked file it
//! does not have, say) is refused by the farm's fingerprint check.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use craft_render_farm::{FarmJob, FarmOptions, Node, Prepared, ServeOptions};
use modelcraft_render::pathtrace::restir::RestirMode;
use modelcraft_render::pathtrace::{DenoiseMode, Film, RenderSettings, Renderer, Scene};
use modelcraft_render::pathtrace_gpu::{GpuContext, GpuOptions, GpuRenderer};

use crate::render_cmd::{self, Device, RenderArgs, Report};

pub const USAGE: &str = "  render <file|builtin:NAME> -o <out> --nodes HOST[:PORT][,HOST[:PORT]…] [render options]
                                    render on other machines as well as this one; each of them
                                    runs render-node. The picture is the one this machine alone
                                    would render with the same seed
      --no-local                    leave this machine out of the work
      --chunk N                     samples per piece of work (default: from the sample count)
  render-node [--listen ADDR:PORT]  help other machines render (default 127.0.0.1:47180; give a
                                    LAN or VPN address to be reachable from them)
      --device auto|cpu|gpu         what to render on
      --once                        serve one render, then exit
                                    Both commands read the token they share from the environment
                                    variable MODELCRAFT_FARM_TOKEN, or from --token-file FILE.
                                    The connection is not encrypted: use a network you trust";

/// Environment variable that holds the token (kept off the command line, where other users of
/// the machine could read it).
pub const TOKEN_VARIABLE: &str = "MODELCRAFT_FARM_TOKEN";

const MAGIC: &[u8; 4] = b"MCJ1";
/// Most options, and the longest option, a job carries.
const MAX_ARGS: usize = 256;
const MAX_ARG_BYTES: usize = 4096;
/// Largest project or panorama file sent to the nodes (the nodes' own limit also applies).
const MAX_FILE_BYTES: u64 = 1 << 30;

/// Options that belong to the machine that wants the picture and are not sent to the nodes, with
/// whether a value follows them.
const LOCAL_OPTIONS: &[(&str, bool)] =
    &[("-o", true), ("--nodes", true), ("--chunk", true), ("--device", true), ("--frames", true), ("--token-file", true), ("--no-local", false)];

/// What every machine needs to build the scene.
#[derive(Clone, Debug, Default, PartialEq)]
struct Job {
    /// The render options as typed, without the ones in [`LOCAL_OPTIONS`].
    args: Vec<String>,
    /// `builtin:NAME`, or the name of the project or model file (its extension says how to read it).
    source: String,
    project: Vec<u8>,
    panorama: Vec<u8>,
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn take<'a>(bytes: &mut &'a [u8], most: usize) -> Result<&'a [u8], String> {
    let bad = || "the job is not one this version of modelcraft-cli wrote".to_string();
    let (head, rest) = bytes.split_at_checked(8).ok_or_else(bad)?;
    let n = u64::from_le_bytes(<[u8; 8]>::try_from(head).map_err(|_| bad())?);
    let n = usize::try_from(n).ok().filter(|n| *n <= most).ok_or_else(bad)?;
    let (body, rest) = rest.split_at_checked(n).ok_or_else(bad)?;
    *bytes = rest;
    Ok(body)
}

impl Job {
    fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(self.args.len() as u32).to_le_bytes());
        for a in &self.args {
            put(&mut out, a.as_bytes());
        }
        put(&mut out, self.source.as_bytes());
        put(&mut out, &self.project);
        put(&mut out, &self.panorama);
        out
    }

    fn decode(payload: &[u8]) -> Result<Job, String> {
        let bad = || "the job is not one this version of modelcraft-cli wrote".to_string();
        let mut bytes = payload.strip_prefix(MAGIC).ok_or_else(bad)?;
        let (count, rest) = bytes.split_at_checked(4).ok_or_else(bad)?;
        bytes = rest;
        let count = u32::from_le_bytes(<[u8; 4]>::try_from(count).map_err(|_| bad())?) as usize;
        if count > MAX_ARGS {
            return Err(bad());
        }
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).map_err(|_| bad());
        let mut args = Vec::with_capacity(count);
        for _ in 0..count {
            args.push(text(take(&mut bytes, MAX_ARG_BYTES)?)?);
        }
        let source = text(take(&mut bytes, MAX_ARG_BYTES)?)?;
        let project = take(&mut bytes, payload.len())?.to_vec();
        let panorama = take(&mut bytes, payload.len())?.to_vec();
        if !bytes.is_empty() {
            return Err(bad());
        }
        Ok(Job { args, source, project, panorama })
    }
}

/// The options to send to the nodes: everything typed except what only concerns this machine.
/// Filtering is done on the nodes' side as well, so a job cannot make a node do more than render.
fn shared_options(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(a) = raw.get(i) {
        i += 1;
        if let Some((_, has_value)) = LOCAL_OPTIONS.iter().find(|(name, _)| name == a) {
            i += usize::from(*has_value);
        } else if a == "--denoise" {
            // The filter runs once, on the finished picture; its value is optional.
            i += usize::from(raw.get(i).is_some_and(|v| matches!(v.as_str(), "off" | "svgf" | "nfor")));
        } else if a != "--guiding" && a != "--splitting" {
            out.push(a.clone());
        }
    }
    out
}

fn read_capped(path: &str) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?.len();
    if size > MAX_FILE_BYTES {
        return Err(format!("{path}: {size} bytes is more than the {MAX_FILE_BYTES} a render job carries"));
    }
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// A folder of our own for a job's files, removed when the value is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("modelcraft-node-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        let builder = std::fs::DirBuilder::new();
        // Only the owner may enter it on Unix; elsewhere the builder needs no change (and no `mut`).
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        // Not `create_dir_all`: a folder somebody else put there first is not ours to trust.
        builder.create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Scratch(path))
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        path.to_str().map(str::to_string).ok_or_else(|| "the temporary folder's name is not text".to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Best effort: the folder is in the system's temporary space either way.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The file's extension when it is plain letters and digits (it decides how the file is read).
fn extension(source: &str) -> String {
    let ext = Path::new(source).extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.is_empty() && ext.len() <= 16 && ext.chars().all(|c| c.is_ascii_alphanumeric()) { ext.to_ascii_lowercase() } else { "bin".into() }
}

/// The scene and settings of a job, built as `render` builds them.
fn build(payload: &[u8]) -> Result<(Scene, RenderSettings), String> {
    let job = Job::decode(payload)?;
    let mut args = render_cmd::parse(&shared_options(&job.args))?;
    // Learned sampling keeps what it learned between passes, which separate machines cannot
    // share; every machine uses the plain estimator so their films add up to one render.
    args.guiding = false;
    args.splitting = false;
    // Each machine sees only its own range of samples: adaptive sampling would stop pixels on
    // part of the evidence, so the nodes sample every pixel.
    args.adaptive = false;
    args.time_limit = None;
    args.buckets = None;
    args.frames = None;
    args.denoise = DenoiseMode::Off;
    if args.restir.mode == RestirMode::Viewport {
        return Err("--restir viewport keeps a history between samples and cannot be split across machines; use --restir unbiased".into());
    }
    let scratch = Scratch::new()?;
    args.env = if job.panorama.is_empty() { None } else { Some(scratch.write("panorama.hdr", &job.panorama)?) };
    let mut scene = match job.source.strip_prefix("builtin:") {
        Some(name) => render_cmd::builtin(name)?,
        None => {
            let path = scratch.write(&format!("project.{}", extension(&job.source)), &job.project)?;
            render_cmd::document_scene(&mut crate::load(&path)?, &args)?
        }
    };
    if args.wide_bvh {
        scene.enable_wide_bvh();
    }
    Ok((scene, render_cmd::render_settings(&args)))
}

/// A machine that renders jobs on its graphics card or its processor.
pub struct CliNode {
    device: Device,
    hardware_rays: bool,
    gpu: Option<GpuContext>,
    job: Option<(Arc<Scene>, RenderSettings)>,
    /// The graphics card's renderer for the job, kept between pieces of work: setting one up
    /// (compiling the kernels, uploading the scene) takes longer than many a piece.
    on_card: Option<GpuRenderer>,
}

impl CliNode {
    pub fn new(device: Device, hardware_rays: bool) -> Result<CliNode, String> {
        let gpu = match device {
            Device::Cpu => None,
            Device::Gpu => Some(render_cmd::open_gpu(hardware_rays).ok_or("no GPU adapter is available; use --device cpu")?),
            Device::Auto => render_cmd::open_gpu(hardware_rays).filter(|c| !c.caps.software),
        };
        Ok(CliNode { device, hardware_rays, gpu, job: None, on_card: None })
    }

    fn triangles(&self) -> usize {
        self.job.as_ref().map_or(0, |(scene, _)| scene.triangle_count())
    }

    fn on_gpu(&mut self, first_sample: u32, samples: u32) -> Result<Film, String> {
        let (Some(ctx), Some((scene, settings))) = (&self.gpu, &self.job) else { return Err("no scene has been prepared".into()) };
        let mut r = match self.on_card.take() {
            Some(mut r) => {
                r.restart(ctx, first_sample).map_err(|e| e.to_string())?;
                r
            }
            None => {
                let mut r = GpuRenderer::with_options(ctx, scene, *settings, GpuOptions { hardware_rays: self.hardware_rays }).map_err(|e| e.to_string())?;
                r.set_first_sample(first_sample);
                r
            }
        };
        r.render(ctx, samples).map_err(|e| e.to_string())?;
        if r.samples() != samples {
            return Err(format!("only {} of {samples} samples fit this render", r.samples()));
        }
        let film = r.film(ctx).map_err(|e| e.to_string())?;
        self.on_card = Some(r);
        Ok(film)
    }
}

impl Node for CliNode {
    fn label(&self) -> String {
        match &self.gpu {
            Some(ctx) => format!("gpu: {} ({})", ctx.caps.adapter, ctx.caps.backend),
            None => format!("cpu: {} threads", std::thread::available_parallelism().map_or(1, usize::from)),
        }
    }

    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String> {
        self.job = None;
        self.on_card = None;
        let (scene, settings) = build(payload)?;
        let report = craft_render_farm::prepared(&scene, &settings);
        self.job = Some((Arc::new(scene), settings));
        Ok(report)
    }

    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String> {
        if self.gpu.is_some() {
            match self.on_gpu(first_sample, samples) {
                Ok(film) => return Ok(film),
                // An explicit request for the GPU fails loudly; `auto` falls back to the CPU for good.
                Err(e) if self.device == Device::Gpu => return Err(e),
                Err(e) => {
                    eprintln!("note: the GPU could not render this ({e}); using the CPU");
                    self.gpu = None;
                }
            }
        }
        let Some((scene, settings)) = &self.job else { return Err("no scene has been prepared".into()) };
        let mut r = Renderer::new(scene.clone(), *settings).map_err(|e| e.to_string())?;
        r.set_first_sample(first_sample);
        if !r.render(samples, cancel) {
            return Err("cancelled".into());
        }
        if r.film().samples != samples {
            return Err(format!("only {} of {samples} samples fit this render", r.film().samples));
        }
        Ok(r.film().clone())
    }
}

fn value<'a>(a: &'a [String], name: &str) -> Option<&'a str> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).map(String::as_str)
}

/// The shared token, from `--token-file` or the environment. An empty token is refused: a node
/// with no token would render for anybody who can reach it.
fn token(a: &[String]) -> Result<Vec<u8>, String> {
    let text = match value(a, "--token-file") {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
        None => std::env::var(TOKEN_VARIABLE)
            .map_err(|_| format!("no token: set {TOKEN_VARIABLE} or pass --token-file FILE (the nodes and this machine must share one)"))?,
    };
    let token = text.trim().as_bytes().to_vec();
    if token.is_empty() || token.len() > craft_render_farm::wire::MAX_TOKEN {
        return Err(format!("the token must be 1 to {} bytes long", craft_render_farm::wire::MAX_TOKEN));
    }
    Ok(token)
}

fn device(a: &[String]) -> Result<Device, String> {
    match value(a, "--device") {
        None | Some("auto") => Ok(Device::Auto),
        Some("cpu") => Ok(Device::Cpu),
        Some("gpu") => Ok(Device::Gpu),
        Some(other) => Err(format!("--device: expected auto, cpu or gpu, found {other:?}")),
    }
}

/// `render-node`: serve renders until the process is stopped.
pub fn node(a: &[String]) -> Result<(), String> {
    let token = token(a)?;
    let listen = value(a, "--listen").map_or_else(|| format!("127.0.0.1:{}", craft_render_farm::DEFAULT_PORT), str::to_string);
    let mut node = CliNode::new(device(a)?, a.iter().any(|x| x == "--hardware-rays"))?;
    let listener = TcpListener::bind(&listen).map_err(|e| format!("{listen}: {e}"))?;
    let address = listener.local_addr().map_or(listen, |a| a.to_string());
    eprintln!("render node: listening on {address} ({})", node.label());
    let options = ServeOptions { once: a.iter().any(|x| x == "--once"), ..ServeOptions::default() };
    craft_render_farm::serve(&listener, &token, &mut node, &options, &AtomicBool::new(false)).map_err(|e| e.to_string())
}

/// The node addresses of `--nodes`: a comma-separated list; a name without a port gets the default one.
fn addresses(list: &str) -> Result<Vec<String>, String> {
    let nodes: Vec<String> = list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) {
                s.to_string()
            } else {
                format!("{s}:{}", craft_render_farm::DEFAULT_PORT)
            }
        })
        .collect();
    if nodes.is_empty() { Err("--nodes: expected HOST[:PORT], several separated by commas".into()) } else { Ok(nodes) }
}

/// `render … --nodes`: read the token and render.
pub fn run(source: &str, out: &str, raw: &[String], args: &RenderArgs) -> Result<serde_json::Value, String> {
    let nodes = addresses(value(raw, "--nodes").unwrap_or_default())?;
    let chunk = match value(raw, "--chunk") {
        Some(v) => v.parse::<u32>().map_err(|_| format!("--chunk: expected a whole number of samples, found {v:?}"))?,
        None => 0,
    };
    run_with(source, out, raw, args, &nodes, token(raw)?, !raw.iter().any(|x| x == "--no-local"), chunk)
}

/// What a farm rendered: the film, what each machine did, the scene's triangle count, and the
/// seconds spent building the scene here and rendering.
struct Rendered {
    film: Film,
    farm: craft_render_farm::FarmReport,
    triangles: usize,
    build_seconds: f64,
    seconds: f64,
}

/// Render `source` on `nodes`, and on this machine too when `local`.
fn farm_film(source: &str, raw: &[String], args: &RenderArgs, nodes: &[String], token: Vec<u8>, local: bool, chunk: u32) -> Result<Rendered, String> {
    if args.frames.is_some() {
        return Err("--nodes renders one picture; render a range of frames one picture at a time".into());
    }
    if args.guiding || args.splitting {
        eprintln!("note: --guiding and --splitting learn while they render, which separate machines cannot share; rendering without them");
    }
    if args.adaptive || args.time_limit.is_some() || args.buckets.is_some() {
        return Err("--adaptive, --time-limit and --buckets decide as one render runs, which a farm splits across machines; render without them".into());
    }
    let builtin = source.starts_with("builtin:");
    let job = Job {
        args: shared_options(raw),
        source: if builtin { source.to_string() } else { Path::new(source).file_name().and_then(|n| n.to_str()).unwrap_or("project").to_string() },
        project: if builtin { Vec::new() } else { read_capped(source)? },
        panorama: args.env.as_deref().map(read_capped).transpose()?.unwrap_or_default(),
    };
    if job.args.len() > MAX_ARGS || job.args.iter().any(|a| a.len() > MAX_ARG_BYTES) || job.source.len() > MAX_ARG_BYTES {
        return Err("too many or too long options for a render job".into());
    }
    let payload = job.encode();
    // This machine builds the scene the same way the nodes will; what it gets is what they must get.
    let t = Instant::now();
    let mut own = CliNode::new(if local { args.device } else { Device::Cpu }, args.hardware_rays)?;
    let expected = own.prepare(&payload)?;
    let build_seconds = t.elapsed().as_secs_f64();
    let triangles = own.triangles();
    let farm_job = FarmJob { payload: &payload, expected, samples: args.samples, chunk };
    let options = FarmOptions { token, ..FarmOptions::default() };
    let t = Instant::now();
    let own_node: Option<&mut (dyn Node + Send)> = if local { Some(&mut own) } else { None };
    let (film, farm) = craft_render_farm::render(&farm_job, nodes, own_node, &options, &AtomicBool::new(false), &|_| {}).map_err(|e| e.to_string())?;
    Ok(Rendered { film, farm, triangles, build_seconds, seconds: t.elapsed().as_secs_f64() })
}

/// Render on a farm, write the picture and describe the run.
#[allow(clippy::too_many_arguments)]
fn run_with(
    source: &str,
    out: &str,
    raw: &[String],
    args: &RenderArgs,
    nodes: &[String],
    token: Vec<u8>,
    local: bool,
    chunk: u32,
) -> Result<serde_json::Value, String> {
    render_cmd::check_output(out)?;
    let Rendered { film, farm, triangles, build_seconds, seconds } = farm_film(source, raw, args, nodes, token, local, chunk)?;
    for n in farm.nodes.iter().filter(|n| n.error.is_some()) {
        eprintln!("note: {} stopped early: {}", n.address, n.error.as_deref().unwrap_or_default());
    }
    let working = farm.nodes.iter().filter(|n| n.samples > 0).count();
    let report = Report {
        film,
        device: format!("farm: {working} of {} machines", farm.nodes.len()),
        seconds,
        denoised: None,
        time_limit_hit: false,
        converged: false,
        buckets: None,
    };
    let mut json = render_cmd::finish(out, args, report, triangles, build_seconds)?;
    let list: Vec<serde_json::Value> = farm
        .nodes
        .iter()
        .map(|n| serde_json::json!({ "address": n.address, "device": n.label, "chunks": n.chunks, "samples": n.samples, "error": n.error }))
        .collect();
    if let Some(map) = json.as_object_mut() {
        map.insert("nodes".into(), serde_json::Value::Array(list));
    }
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_engine::{Command, Document};
    use modelcraft_render::pathtrace::mse;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Run `body` with CPU nodes of this program listening on the loopback interface.
    fn with_nodes<R>(count: usize, token: &[u8], body: impl FnOnce(&[String]) -> R) -> R {
        let stop = AtomicBool::new(false);
        let listeners: Vec<TcpListener> = (0..count).map(|_| TcpListener::bind("127.0.0.1:0").unwrap()).collect();
        let nodes: Vec<String> = listeners.iter().map(|l| l.local_addr().unwrap().to_string()).collect();
        std::thread::scope(|scope| {
            for listener in &listeners {
                let stop = &stop;
                scope.spawn(move || {
                    let mut node = CliNode::new(Device::Cpu, false).unwrap();
                    craft_render_farm::serve(listener, token, &mut node, &ServeOptions::default(), stop).unwrap();
                });
            }
            let out = body(&nodes);
            stop.store(true, Ordering::Relaxed);
            out
        })
    }

    #[test]
    fn jobs_survive_the_trip_and_bad_ones_are_refused() {
        let job = Job { args: args(&["--width", "64", "--sky", "0.5"]), source: "builtin:cornell".into(), project: vec![1, 2, 3], panorama: vec![] };
        let bytes = job.encode();
        assert_eq!(Job::decode(&bytes).unwrap(), job);
        assert_eq!(Job::decode(&Job::default().encode()).unwrap(), Job::default());
        // Cut short, with bytes left over, another format, counts and lengths that lie.
        for cut in 0..bytes.len() {
            assert!(Job::decode(&bytes[..cut]).is_err(), "{cut}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(Job::decode(&longer).is_err());
        assert!(Job::decode(b"PK\x03\x04 not a job").is_err());
        let mut many = MAGIC.to_vec();
        many.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Job::decode(&many).is_err());
        let mut long = MAGIC.to_vec();
        long.extend_from_slice(&1u32.to_le_bytes());
        long.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(Job::decode(&long).is_err());
        assert!(build(b"nonsense").is_err());

        // Options that concern only the machine that asked stay there.
        let raw = args(&[
            "scene.modelcraft",
            "-o",
            "x.png",
            "--nodes",
            "a,b",
            "--samples",
            "8",
            "--denoise",
            "nfor",
            "--guiding",
            "--no-local",
            "--denoise",
            "--seed",
            "3",
            "--device",
            "gpu",
            "--chunk",
            "2",
        ]);
        assert_eq!(shared_options(&raw), args(&["scene.modelcraft", "--samples", "8", "--seed", "3"]));
        assert_eq!(addresses("alpha, beta:5000,,[::1]:7 ,10.0.0.2").unwrap(), args(&["alpha:47180", "beta:5000", "[::1]:7", "10.0.0.2:47180"]));
        assert!(addresses(" , ").is_err());
        assert_eq!(
            (extension("a/b/scene.ModelCraft"), extension("x.gl b"), extension("noext"), extension("../../etc/passwd")),
            ("modelcraft".into(), "bin".into(), "bin".into(), "bin".into())
        );
        // A job cannot switch on what the nodes do not share, and the viewport's history is refused.
        let viewport = Job { args: args(&["--restir", "viewport"]), source: "builtin:cornell".into(), ..Job::default() };
        assert!(build(&viewport.encode()).unwrap_err().contains("--restir"));
        let guided = Job { args: args(&["--guiding", "--width", "32", "--height", "32"]), source: "builtin:cornell".into(), ..Job::default() };
        assert!(!build(&guided.encode()).unwrap().1.integrator.guiding);
    }

    #[test]
    fn a_built_in_scene_renders_the_same_on_a_farm() {
        let dir = std::env::temp_dir().join(format!("modelcraft-farm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = args(&["builtin:cornell", "--width", "32", "--height", "24", "--samples", "12", "--seed", "4", "--device", "cpu"]);
        let small = render_cmd::parse(&raw).unwrap();
        let single = render_cmd::render(render_cmd::builtin("cornell").unwrap(), &small).unwrap().film;
        // Two nodes and this machine: the film is the one this machine renders alone.
        let rendered = with_nodes(2, b"secret", |nodes| farm_film("builtin:cornell", &raw, &small, nodes, b"secret".to_vec(), true, 2).unwrap());
        assert_eq!(rendered.film.samples, 12);
        assert!(mse(&rendered.film.mean(), &single.mean()) < 1e-10);
        assert_eq!(rendered.farm.nodes.len(), 3);
        assert_eq!(rendered.farm.nodes.iter().map(|n| n.samples).sum::<u32>(), 12);
        // The whole command writes the picture and lists the machines.
        let out = dir.join("farm.exr");
        let report =
            with_nodes(1, b"secret", |nodes| run_with("builtin:cornell", out.to_str().unwrap(), &raw, &small, nodes, b"secret".to_vec(), false, 0).unwrap());
        assert_eq!((report["samples"].as_u64(), report["width"].as_u64()), (Some(12), Some(32)));
        assert_eq!(report["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(report["nodes"][0]["samples"], 12);
        assert!(report["device"].as_str().unwrap().starts_with("farm: 1 of 1"));
        assert!(std::fs::metadata(&out).unwrap().len() > 1000);
        // A wrong token: nobody renders, and the error says so. A picture format we do not write.
        let refused = with_nodes(1, b"secret", |nodes| run_with("builtin:cornell", out.to_str().unwrap(), &raw, &small, nodes, b"guess".to_vec(), false, 0));
        assert!(refused.unwrap_err().contains("did not accept"));
        assert!(run_with("builtin:cornell", "out.jpg", &raw, &small, &[], b"t".to_vec(), true, 0).is_err());
        let frames = RenderArgs { frames: Some((1, 2, 1)), ..small.clone() };
        assert!(farm_film("builtin:cornell", &raw, &frames, &[], b"t".to_vec(), true, 0).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_project_file_travels_to_the_nodes() {
        let dir = std::env::temp_dir().join(format!("modelcraft-farm-project-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join(format!("cube.{}", modelcraft_engine::formats::project::EXTENSION));
        let mut d = Document::new();
        d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
        d.save_as(&project).unwrap();
        drop(d);
        let source = project.to_str().unwrap();
        let raw = args(&[source, "--width", "28", "--height", "20", "--samples", "6", "--device", "cpu", "--sky", "0.7"]);
        let small = render_cmd::parse(&raw).unwrap();
        let single = render_cmd::render(render_cmd::document_scene(&mut crate::load(source).unwrap(), &small).unwrap(), &small).unwrap().film;
        // The node alone renders the cube from the bytes it was sent.
        let rendered = with_nodes(1, b"secret", |nodes| farm_film(source, &raw, &small, nodes, b"secret".to_vec(), false, 3).unwrap());
        assert!(rendered.triangles >= 12);
        assert_eq!(rendered.farm.nodes[0].samples, 6);
        assert!(mse(&rendered.film.mean(), &single.mean()) < 1e-10);
        assert!(single.mean().iter().any(|p| p[0] > 0.05));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_scratch_folder_is_private_and_goes_away() {
        let scratch = Scratch::new().unwrap();
        let file = scratch.write("project.bin", b"abc").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        let folder = scratch.0.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
        drop(scratch);
        assert!(!folder.exists());
    }
}
