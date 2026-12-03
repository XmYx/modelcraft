//! The farm on the loopback interface: nodes are threads of the test.

use std::io::Cursor;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use craft_render_core::{Film, RenderSettings, Scene, mse, render_image, scenes};

use crate::wire::{Limits, Message, Prepared, WireError, decode_film, encode_film, same_token};
use crate::{CpuNode, FarmError, FarmJob, FarmOptions, Node, ServeOptions, prepared, render, serve};

const TOKEN: &[u8] = b"a token for the tests";

fn settings() -> RenderSettings {
    RenderSettings { width: 20, height: 16, seed: 5, ..RenderSettings::default() }
}

/// The test's job format: the name of a built-in scene.
fn build(payload: &[u8]) -> Result<(Scene, RenderSettings), String> {
    let name = std::str::from_utf8(payload).map_err(|e| e.to_string())?;
    let scene = scenes::by_name(name).ok_or_else(|| format!("no scene {name:?}"))?.map_err(|e| e.to_string())?;
    Ok((scene, settings()))
}

fn expected(name: &str) -> Prepared {
    let (scene, settings) = build(name.as_bytes()).unwrap();
    prepared(&scene, &settings)
}

fn options() -> FarmOptions {
    FarmOptions { token: TOKEN.to_vec(), connect: Duration::from_secs(5), patience: Duration::from_secs(120) }
}

/// Run `body` with nodes listening on the loopback interface; it gets their addresses.
fn with_nodes<R>(nodes: Vec<Box<dyn Node + Send>>, token: &[u8], body: impl FnOnce(&[String]) -> R) -> R {
    let stop = AtomicBool::new(false);
    let listeners: Vec<TcpListener> = nodes.iter().map(|_| TcpListener::bind("127.0.0.1:0").unwrap()).collect();
    let addresses: Vec<String> = listeners.iter().map(|l| l.local_addr().unwrap().to_string()).collect();
    std::thread::scope(|scope| {
        for (listener, mut node) in listeners.iter().zip(nodes) {
            let stop = &stop;
            scope.spawn(move || serve(listener, token, node.as_mut(), &ServeOptions::default(), stop).unwrap());
        }
        let out = body(&addresses);
        stop.store(true, Ordering::Relaxed);
        out
    })
}

fn cpu() -> Box<dyn Node + Send> {
    Box::new(CpuNode::new(build))
}

fn quiet(_: u32) {}

#[test]
fn messages_survive_the_wire_and_bad_frames_are_refused() {
    let limits = Limits { job_bytes: 64, film_pixels: 6 };
    let mut film = Film::new(3, 2).unwrap();
    film.samples = 4;
    for (i, p) in film.sum.iter_mut().enumerate() {
        *p = [i as f32, 0.5, -1.25];
    }
    film.depth[5] = 7.0;
    film.motion[1] = [1.0, -2.0];
    film.odd[2] = [0.25; 3];
    let messages = [
        Message::Hello { version: crate::wire::VERSION, token: TOKEN.to_vec() },
        Message::Welcome { label: "CPU: 8 threads".into() },
        Message::Job { payload: vec![1, 2, 3] },
        Message::Job { payload: Vec::new() },
        Message::Ready(Prepared { fingerprint: u64::MAX - 3, width: 3, height: 2, bounds: [-1.0, 0.0, 1.0, 2.0, 3.0, 4.5] }),
        Message::Render { first_sample: 16, samples: 8 },
        Message::Film(Box::new(film.clone())),
        Message::Failed("no scene \u{201c}x\u{201d}".into()),
        Message::Bye,
    ];
    let mut bytes = Vec::new();
    for m in &messages {
        m.write(&mut bytes).unwrap();
    }
    let mut cursor = Cursor::new(&bytes);
    for m in &messages {
        assert_eq!(&Message::read(&mut cursor, &limits).unwrap(), m);
    }
    assert!(matches!(Message::read(&mut cursor, &limits), Err(WireError::Io(_))));

    // A job or a film larger than allowed is refused from its header alone.
    let mut big = Vec::new();
    Message::Job { payload: vec![0; 65] }.write(&mut big).unwrap();
    assert!(matches!(Message::read(&mut Cursor::new(&big), &limits), Err(WireError::TooLarge(65, 64))));
    let mut wide = Vec::new();
    Message::Film(Box::new(Film::new(4, 2).unwrap())).write(&mut wide).unwrap();
    assert!(matches!(Message::read(&mut Cursor::new(&wide), &limits), Err(WireError::TooLarge(..))));
    // A header that promises more than follows, an unknown message, other bytes.
    let mut lying = Vec::new();
    Message::Job { payload: vec![9; 10] }.write(&mut lying).unwrap();
    lying.truncate(lying.len() - 4);
    assert!(matches!(Message::read(&mut Cursor::new(&lying), &limits), Err(WireError::Io(_))));
    let mut huge = b"CRFM\x03".to_vec();
    huge.extend_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(Message::read(&mut Cursor::new(&huge), &limits), Err(WireError::TooLarge(..))));
    assert!(matches!(Message::read(&mut Cursor::new(b"CRFM\x63\0\0\0\0\0\0\0\0"), &limits), Err(WireError::BadFrame)));
    assert!(matches!(Message::read(&mut Cursor::new(b"GET / HTTP/1.1\r\n\r\n"), &limits), Err(WireError::BadFrame)));
    // Bodies cut short or with bytes left over.
    for (tag, body) in [(1u8, vec![1, 0, 0, 0, 200, 0, 0, 0, 1]), (5, vec![0; 7]), (4, vec![0; 39]), (8, vec![]), (2, vec![255, 255, 255, 255])] {
        let mut frame = b"CRFM".to_vec();
        frame.push(tag);
        frame.extend_from_slice(&(body.len() as u64).to_le_bytes());
        frame.extend_from_slice(&body);
        let got = Message::read(&mut Cursor::new(&frame), &limits);
        assert!(tag == 8 || got.is_err(), "{tag}: {got:?}");
    }
    // Any bytes at all: an error or a message, never a panic.
    let mut state = 0x1234_5678u32;
    for _ in 0..2000 {
        let mut frame = b"CRFM".to_vec();
        for i in 0..40 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            frame.push(if i == 0 {
                (state >> 24) as u8 % 10
            } else if (2..9).contains(&i) {
                0
            } else {
                (state >> 24) as u8
            });
        }
        let _ = Message::read(&mut Cursor::new(&frame), &limits);
    }
}

#[test]
fn films_are_checked_when_they_arrive() {
    let mut film = Film::new(5, 3).unwrap();
    film.samples = 9;
    film.sum[4] = [1.0, 2.0, 3.0];
    film.luminance_sq[14] = 0.5;
    film.diffuse[2] = [0.25, 0.5, 0.75];
    film.specular[7] = [1.5; 3];
    film.emission[14] = [4.0, 0.0, 1.0];
    film.alpha[3] = 7.0;
    film.object_id[2] = 42;
    film.object_id[11] = u32::MAX;
    let bytes = encode_film(&film);
    assert_eq!(bytes.len(), 16 + 15 * 116);
    assert_eq!(decode_film(&bytes).unwrap(), film);
    // Per-pixel sample counts (adaptive sampling) travel with the film; counts beyond the film's
    // samples, or more odd samples than samples, are refused.
    let mut adaptive = film.clone();
    adaptive.set_counts((0..15).map(|i| i % 10).collect(), (0..15).map(|i| (i % 10) / 2).collect()).unwrap();
    let back = decode_film(&encode_film(&adaptive)).unwrap();
    assert_eq!(back, adaptive);
    assert_eq!((back.alpha[3], back.object_id[11], back.emission[14]), (7.0, u32::MAX, [4.0, 0.0, 1.0]));
    assert_eq!((back.count(3), back.odd_count(3), back.total_samples()), (3, 1, adaptive.total_samples()));
    // The counts follow the twelve images (25 numbers, the alpha sum and the object ID a pixel).
    let counts_at = 16 + 15 * 108;
    let mut greedy = encode_film(&adaptive);
    greedy[counts_at..counts_at + 4].copy_from_slice(&10u32.to_le_bytes());
    assert!(decode_film(&greedy).is_err());
    let mut odd = encode_film(&adaptive);
    odd[counts_at + 15 * 4..counts_at + 15 * 4 + 4].copy_from_slice(&1u32.to_le_bytes());
    assert!(decode_film(&odd).is_err(), "pixel 0 holds no samples, so no odd ones");
    // Sizes that do not match the bytes, or that no film has.
    assert!(decode_film(&bytes[..bytes.len() - 1]).is_err());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode_film(&longer).is_err());
    let mut lying = bytes.clone();
    lying[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_film(&lying).is_err());
    lying[0..4].copy_from_slice(&0u32.to_le_bytes());
    assert!(decode_film(&lying).is_err());
    assert!(decode_film(&[]).is_err());
    // Numbers that are not numbers do not reach the picture.
    let mut poisoned = film.clone();
    poisoned.sum[0] = [f32::NAN, f32::INFINITY, 1.0];
    poisoned.depth[2] = f32::NEG_INFINITY;
    let back = decode_film(&encode_film(&poisoned)).unwrap();
    assert_eq!((back.sum[0], back.depth[2]), ([0.0, 0.0, 1.0], 0.0));
    // Light groups travel with their names, together with the counts, the light passes, alpha and
    // object IDs; a film that lies about how many groups it has is refused.
    let mut grouped = film.clone();
    grouped.set_light_groups(&["key".to_string(), "rim é".to_string()]);
    grouped.light_groups[1].sum[3] = [0.5, 1.0, 2.0];
    // With per-pixel counts too (adaptive sampling stopped pixel 3 early).
    let mut counts = vec![9; 15];
    let mut odd = vec![4; 15];
    counts[3] = 5;
    odd[3] = 2;
    grouped.set_counts(counts, odd).unwrap();
    let bytes = encode_film(&grouped);
    assert_eq!(bytes.len(), 16 + (4 + 3) + (4 + 6) + 15 * (116 + 2 * 12));
    let back = decode_film(&bytes).unwrap();
    assert_eq!((back.count(3), back.odd_count(3), back.count(0)), (5, 2, 9));
    assert_eq!((back.alpha[3], back.object_id[2], back.diffuse[2], back.light_groups[1].sum[3]), (7.0, 42, [0.25, 0.5, 0.75], [0.5, 1.0, 2.0]));
    assert_eq!(back.light_groups[1].name, "rim é");
    assert_eq!(back, grouped);
    let mut lying = bytes.clone();
    lying[12..16].copy_from_slice(&3u32.to_le_bytes());
    assert!(decode_film(&lying).is_err());
    lying[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_film(&lying).is_err());
    let frame = Message::Film(Box::new(grouped.clone()));
    let mut wire = Vec::new();
    frame.write(&mut wire).unwrap();
    let back = Message::read(&mut std::io::Cursor::new(&wire), &Limits { job_bytes: 0, film_pixels: 15 }).unwrap();
    assert_eq!(back, frame);

    assert!(same_token(b"abc", b"abc") && same_token(b"", b""));
    assert!(!same_token(b"abc", b"abd") && !same_token(b"abc", b"ab") && !same_token(b"", b"a") && !same_token(b"a\0", b"a"));
    let long = vec![7u8; 300];
    assert!(!same_token(&long, &long));
}

#[test]
fn several_nodes_render_the_picture_one_machine_would() {
    let single = render_image(Arc::new(build(b"cornell").unwrap().0), settings(), 24).unwrap();
    let job = FarmJob { payload: b"cornell", expected: expected("cornell"), samples: 24, chunk: 5 };
    let heard = AtomicU32::new(0);
    let hear = |done: u32| {
        heard.fetch_max(done, Ordering::Relaxed);
    };
    // Two remote nodes and this machine.
    let mut own = CpuNode::new(build);
    assert_eq!(own.prepare(b"cornell").unwrap(), job.expected);
    let (film, report) =
        with_nodes(vec![cpu(), cpu()], TOKEN, |nodes| render(&job, nodes, Some(&mut own), &options(), &AtomicBool::new(false), &hear).unwrap());
    assert_eq!((film.samples, film.width, film.height), (24, 20, 16));
    assert!(mse(&film.mean(), &single.mean()) < 1e-10);
    // The halves a denoiser reads, and the feature images, add up too.
    assert!(mse(&film.halves().unwrap().1, &single.halves().unwrap().1) < 1e-10);
    assert!(mse(&film.mean_of(&film.albedo), &single.mean_of(&single.albedo)) < 1e-10);
    assert_eq!(heard.load(Ordering::Relaxed), 24);
    assert_eq!(report.nodes.len(), 3);
    assert_eq!(report.nodes.iter().map(|n| n.samples).sum::<u32>(), 24);
    assert_eq!(report.nodes.iter().map(|n| n.chunks).sum::<u32>(), 5);
    assert!(report.nodes.iter().all(|n| n.error.is_none() && n.label.starts_with("CPU")));
    assert_eq!(report.nodes[2].address, "local");

    // Remote nodes alone, with the chunk size left to the coordinator; twice gives the same film.
    let auto = FarmJob { chunk: 0, ..job };
    let run = || with_nodes(vec![cpu(), cpu(), cpu()], TOKEN, |nodes| render(&auto, nodes, None, &options(), &AtomicBool::new(false), &quiet).unwrap().0);
    let (a, b) = (run(), run());
    assert_eq!(a, b);
    assert!(mse(&a.mean(), &single.mean()) < 1e-10);
    // This machine alone is a farm of one.
    let (alone, _) = render(&job, &[], Some(&mut own), &options(), &AtomicBool::new(false), &quiet).unwrap();
    assert!(mse(&alone.mean(), &single.mean()) < 1e-10);
}

/// A node that renders its first chunks and then fails.
struct Flaky {
    inner: Box<dyn Node + Send>,
    good_chunks: u32,
    /// Set once it has failed.
    failed: Arc<AtomicBool>,
}

impl Node for Flaky {
    fn label(&self) -> String {
        "flaky".into()
    }
    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String> {
        self.inner.prepare(payload)
    }
    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String> {
        if self.good_chunks == 0 {
            self.failed.store(true, Ordering::SeqCst);
            return Err("out of memory".into());
        }
        self.good_chunks -= 1;
        self.inner.render(first_sample, samples, cancel)
    }
}

/// A node that returns films of the wrong sample count.
struct Short(Box<dyn Node + Send>, Arc<AtomicBool>);

impl Node for Short {
    fn label(&self) -> String {
        "short".into()
    }
    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String> {
        self.0.prepare(payload)
    }
    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String> {
        self.1.store(true, Ordering::SeqCst);
        self.0.render(first_sample, samples.saturating_sub(1).max(1), cancel)
    }
}

/// A healthy node that starts only once the faulty nodes have had their turn, so the test does
/// not depend on which thread the machine runs first (under load the healthy node could
/// otherwise take every chunk before the others ask for one). It gives up waiting after a
/// minute, and the test's own checks then say what went wrong.
struct Patient {
    inner: Box<dyn Node + Send>,
    wait_for: Vec<Arc<AtomicBool>>,
}

impl Node for Patient {
    fn label(&self) -> String {
        self.inner.label()
    }
    fn prepare(&mut self, payload: &[u8]) -> Result<Prepared, String> {
        self.inner.prepare(payload)
    }
    fn render(&mut self, first_sample: u32, samples: u32, cancel: &AtomicBool) -> Result<Film, String> {
        let start = std::time::Instant::now();
        while !self.wait_for.iter().all(|f| f.load(Ordering::SeqCst)) && start.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.inner.render(first_sample, samples, cancel)
    }
}

#[test]
fn a_node_that_fails_costs_only_its_chunk() {
    let single = render_image(Arc::new(build(b"cornell").unwrap().0), settings(), 16).unwrap();
    let job = FarmJob { payload: b"cornell", expected: expected("cornell"), samples: 16, chunk: 2 };
    let (flaky_failed, short_tried) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let nodes: Vec<Box<dyn Node + Send>> = vec![
        Box::new(Flaky { inner: cpu(), good_chunks: 1, failed: flaky_failed.clone() }),
        Box::new(Short(cpu(), short_tried.clone())),
        Box::new(Patient { inner: cpu(), wait_for: vec![flaky_failed, short_tried] }),
    ];
    let (film, report) = with_nodes(nodes, TOKEN, |nodes| render(&job, nodes, None, &options(), &AtomicBool::new(false), &quiet).unwrap());
    assert!(mse(&film.mean(), &single.mean()) < 1e-10);
    assert_eq!(report.nodes[0].samples, 2);
    assert!(report.nodes[0].error.as_deref().is_some_and(|e| e.contains("out of memory")), "{:?}", report.nodes[0]);
    assert!(report.nodes[1].error.is_some() && report.nodes[1].samples == 0);
    assert_eq!((report.nodes[2].samples, report.nodes[2].error.clone()), (14, None));

    // When every node fails, what arrived in order is handed back with the reasons.
    let nodes: Vec<Box<dyn Node + Send>> = vec![Box::new(Flaky { inner: cpu(), good_chunks: 3, failed: Arc::default() })];
    let failed = with_nodes(nodes, TOKEN, |nodes| render(&job, nodes, None, &options(), &AtomicBool::new(false), &quiet));
    match failed {
        Err(FarmError::Incomplete { done, wanted, reason, film, report }) => {
            assert_eq!((done, wanted, film.samples), (6, 16, 6));
            assert!(reason.contains("out of memory"), "{reason}");
            assert_eq!(report.nodes[0].chunks, 3);
            let first_six = render_image(Arc::new(build(b"cornell").unwrap().0), settings(), 6).unwrap();
            assert!(mse(&film.mean(), &first_six.mean()) < 1e-10);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn strangers_and_other_scenes_are_turned_away() {
    let job = FarmJob { payload: b"cornell", expected: expected("cornell"), samples: 4, chunk: 2 };
    // A wrong token: the node says nothing about why.
    let failed = with_nodes(vec![cpu()], b"another token", |nodes| render(&job, nodes, None, &options(), &AtomicBool::new(false), &quiet));
    match failed {
        Err(FarmError::Incomplete { done: 0, reason, .. }) => assert!(reason.contains("did not accept"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // A node that builds another scene from the same job is not used; the others finish the work.
    let other_scene = CpuNode::new(|_: &[u8]| build(b"materials"));
    let other_size = CpuNode::new(|p: &[u8]| build(p).map(|(scene, s)| (scene, RenderSettings { width: 21, ..s })));
    let other_seed = CpuNode::new(|p: &[u8]| build(p).map(|(scene, s)| (scene, RenderSettings { seed: 6, ..s })));
    let nodes: Vec<Box<dyn Node + Send>> = vec![Box::new(other_scene), Box::new(other_size), Box::new(other_seed), cpu()];
    let (film, report) = with_nodes(nodes, TOKEN, |nodes| render(&job, nodes, None, &options(), &AtomicBool::new(false), &quiet).unwrap());
    assert_eq!(film.samples, 4);
    for n in &report.nodes[..3] {
        assert!(n.samples == 0 && n.error.as_deref().is_some_and(|e| e.contains("different scene")), "{n:?}");
    }
    assert_eq!(report.nodes[3].samples, 4);
    // A job the node cannot build, a machine that is not there, and no machine at all.
    let unknown = FarmJob { payload: b"teapot", ..job };
    let failed = with_nodes(vec![cpu()], TOKEN, |nodes| render(&unknown, nodes, None, &options(), &AtomicBool::new(false), &quiet));
    assert!(matches!(&failed, Err(FarmError::Incomplete { reason, .. }) if reason.contains("teapot")), "{failed:?}");
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let quick = FarmOptions { connect: Duration::from_millis(500), ..options() };
    assert!(matches!(
        render(&job, &[closed, "not an address".into()], None, &quick, &AtomicBool::new(false), &quiet),
        Err(FarmError::Incomplete { done: 0, .. })
    ));
    assert!(matches!(render(&job, &[], None, &options(), &AtomicBool::new(false), &quiet), Err(FarmError::NoNodes)));
    let mut own = CpuNode::new(build);
    // A local node that was never given the scene cannot render it.
    assert!(matches!(render(&job, &[], Some(&mut own), &options(), &AtomicBool::new(false), &quiet), Err(FarmError::Incomplete { done: 0, .. })));
    own.prepare(b"cornell").unwrap();
    assert!(matches!(render(&FarmJob { samples: 0, ..job }, &[], Some(&mut own), &options(), &AtomicBool::new(false), &quiet), Err(FarmError::BadSampleCount)));
    assert!(matches!(render(&job, &[], Some(&mut own), &options(), &AtomicBool::new(true), &quiet), Err(FarmError::Cancelled)));
}

#[test]
fn a_node_survives_a_rude_visitor() {
    use std::io::Write;
    let job = FarmJob { payload: b"cornell", expected: expected("cornell"), samples: 2, chunk: 1 };
    let film = with_nodes(vec![cpu()], TOKEN, |nodes| {
        // Somebody connects and sends something else, then somebody asks to render before
        // sending a scene; the node drops them and serves the coordinator that comes next.
        // Bounded: a protocol mismatch fails the test instead of hanging it.
        let bounded = |s: &std::net::TcpStream| {
            s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            s.set_write_timeout(Some(Duration::from_secs(30))).unwrap();
        };
        let mut visitor = std::net::TcpStream::connect(&nodes[0]).unwrap();
        bounded(&visitor);
        visitor.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        drop(visitor);
        let mut early = std::net::TcpStream::connect(&nodes[0]).unwrap();
        bounded(&early);
        Message::Hello { version: crate::wire::VERSION, token: TOKEN.to_vec() }.write(&mut early).unwrap();
        let limits = Limits { job_bytes: 0, film_pixels: 0 };
        assert!(matches!(Message::read(&mut early, &limits).unwrap(), Message::Welcome { .. }));
        Message::Render { first_sample: 0, samples: 1 }.write(&mut early).unwrap();
        assert!(matches!(Message::read(&mut early, &limits).unwrap(), Message::Failed(_)));
        drop(early);
        render(&job, nodes, None, &options(), &AtomicBool::new(false), &quiet).unwrap().0
    });
    assert_eq!(film.samples, 2);
}
