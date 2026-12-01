//! Compiled extensions: WebAssembly modules that scripts and plugins load and call, for work a
//! script would do too slowly (mesh deformation, generators, number crunching).
//!
//! A module runs in [wasmi](https://github.com/wasmi-labs/wasmi), a pure-Rust interpreter. The
//! only imports it may have are the host functions of the `modelcraft` module ([`Host`]): read a
//! JSON snapshot of the scene, queue commands, write log lines. Anything else it imports refuses
//! the module, so it cannot touch files, the network or the clock. Queued commands are not run by
//! the module: the caller runs them afterwards through the script host, under the plugin's granted
//! permissions, as one undo step; a module with no right to change the scene cannot even queue.
//! Every call has an instruction budget ([`FUEL_PER_CALL`], counted by the interpreter) and the
//! module's memory is capped ([`MAX_MEMORY_BYTES`]); running out of either is an error, never a
//! hang or a crash. Module files are capped at [`MAX_MODULE_BYTES`] before they are compiled.
//!
//! Two kinds of call:
//!
//! - [`WasmModule::call`]: an exported function of numbers (`i32`, `i64`, `f32`, `f64`) to
//!   numbers.
//! - [`WasmModule::deform`]: the mesh-deformer convention. The module exports `memory` and
//!   `alloc(bytes: i32) -> i32`, and the named function `(ptr: i32, count: i32) -> i32`. The host
//!   asks `alloc` for room for `count` positions (`3 × f32` each, little-endian), writes them,
//!   calls the function, which moves them in place and returns 0 (any other value is an error
//!   code), and reads them back.

use glam::Vec3;
use wasmi::{Caller, Config, Engine, Extern, Instance, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Val, ValType};

/// The host module a WebAssembly module may import from.
pub const HOST_MODULE: &str = "modelcraft";
/// The functions it offers: `scene_len() -> i32`, `scene_read(ptr, cap) -> i32` (bytes copied),
/// `command(ptr, len) -> i32` (0 queued, -1 not allowed, -2 over a cap, -3 bad text or memory)
/// and `log(ptr, len)`.
pub const HOST_FUNCTIONS: &[&str] = &["scene_len", "scene_read", "command", "log"];
/// Most commands one call may queue.
pub const MAX_QUEUED_COMMANDS: usize = 10_000;
/// Most bytes of one queued command, and of all of them together.
pub const MAX_COMMAND_BYTES: usize = 1 << 20;
pub const MAX_QUEUED_BYTES: usize = 16 << 20;
/// Most log lines one call keeps, and the longest.
pub const MAX_LOG_LINES: usize = 1_000;
const MAX_LOG_BYTES: usize = 4 << 10;

/// What one call may see and what it asked for.
#[derive(Default)]
pub struct Host {
    limits: StoreLimits,
    /// The scene snapshot (JSON) `scene_read` copies out.
    pub scene: String,
    /// Whether `command` may queue (the caller's permission to change the scene).
    pub may_edit: bool,
    /// Commands queued by the call, as JSON text.
    pub commands: Vec<String>,
    queued_bytes: usize,
    pub log: Vec<String>,
}

/// Reads `len` bytes at `ptr` from the calling module's memory.
fn read_mem(caller: &Caller<'_, Host>, ptr: i32, len: i32, max: usize) -> Option<Vec<u8>> {
    let (ptr, len) = (usize::try_from(ptr).ok()?, usize::try_from(len).ok()?);
    if len > max {
        return None;
    }
    let Some(Extern::Memory(mem)) = caller.get_export("memory") else { return None };
    let mut buf = vec![0u8; len];
    mem.read(caller, ptr, &mut buf).ok()?;
    Some(buf)
}

fn link(engine: &Engine) -> Result<Linker<Host>, String> {
    let mut l = Linker::<Host>::new(engine);
    let e = |e: wasmi::errors::LinkerError| e.to_string();
    l.func_wrap(HOST_MODULE, "scene_len", |caller: Caller<'_, Host>| -> i32 { i32::try_from(caller.data().scene.len()).unwrap_or(i32::MAX) }).map_err(e)?;
    l.func_wrap(HOST_MODULE, "scene_read", |mut caller: Caller<'_, Host>, ptr: i32, cap: i32| -> i32 {
        let (Ok(ptr), Ok(cap)) = (usize::try_from(ptr), usize::try_from(cap)) else { return -3 };
        let bytes = caller.data().scene.as_bytes();
        let n = bytes.len().min(cap);
        let chunk = bytes.get(..n).unwrap_or_default().to_vec();
        let Some(Extern::Memory(mem)) = caller.get_export("memory") else { return -3 };
        match mem.write(&mut caller, ptr, &chunk) {
            Ok(()) => i32::try_from(n).unwrap_or(-3),
            Err(_) => -3,
        }
    })
    .map_err(e)?;
    l.func_wrap(HOST_MODULE, "command", |mut caller: Caller<'_, Host>, ptr: i32, len: i32| -> i32 {
        if !caller.data().may_edit {
            return -1;
        }
        let Some(bytes) = read_mem(&caller, ptr, len, MAX_COMMAND_BYTES) else { return -3 };
        let Ok(text) = String::from_utf8(bytes) else { return -3 };
        let h = caller.data_mut();
        if h.commands.len() >= MAX_QUEUED_COMMANDS || h.queued_bytes + text.len() > MAX_QUEUED_BYTES {
            return -2;
        }
        h.queued_bytes += text.len();
        h.commands.push(text);
        0
    })
    .map_err(e)?;
    l.func_wrap(HOST_MODULE, "log", |mut caller: Caller<'_, Host>, ptr: i32, len: i32| {
        let Some(bytes) = read_mem(&caller, ptr, len.min(MAX_LOG_BYTES as i32), MAX_LOG_BYTES) else { return };
        let h = caller.data_mut();
        if h.log.len() < MAX_LOG_LINES {
            h.log.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    })
    .map_err(e)?;
    Ok(l)
}

/// Largest module file.
pub const MAX_MODULE_BYTES: usize = 4 << 20;
/// Most linear memory a module may have.
pub const MAX_MEMORY_BYTES: usize = 256 << 20;
/// Instructions one call (and a module's start function) may run.
pub const FUEL_PER_CALL: u64 = 2_000_000_000;
/// Most positions one deform call hands over.
pub const MAX_DEFORM_POSITIONS: usize = 4_000_000;

/// A loaded, instantiated module.
pub struct WasmModule {
    store: Store<Host>,
    instance: Instance,
    /// The exported functions, sorted.
    exports: Vec<String>,
    /// Whether the module reads the scene (imports `scene_len` or `scene_read`).
    wants_scene: bool,
}

fn err(e: wasmi::Error) -> String {
    if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
        return format!("the module ran more than {FUEL_PER_CALL} instructions and was stopped");
    }
    e.to_string()
}

impl WasmModule {
    /// Compiles and instantiates a module (its start function runs under the same budget).
    pub fn load(bytes: &[u8]) -> Result<WasmModule, String> {
        if bytes.len() > MAX_MODULE_BYTES {
            return Err(format!("a WebAssembly module may be at most {MAX_MODULE_BYTES} bytes"));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, bytes).map_err(|e| format!("not a valid WebAssembly module: {e}"))?;
        if let Some(i) = module.imports().find(|i| i.module() != HOST_MODULE || !HOST_FUNCTIONS.contains(&i.name())) {
            return Err(format!(
                "the module imports {}::{}; modules may import only the {HOST_MODULE} functions ({})",
                i.module(),
                i.name(),
                HOST_FUNCTIONS.join(", ")
            ));
        }
        let limits = StoreLimitsBuilder::new().memory_size(MAX_MEMORY_BYTES).memories(1).tables(4).instances(1).table_elements(100_000).build();
        let mut store = Store::new(&engine, Host { limits, ..Host::default() });
        store.limiter(|h| &mut h.limits);
        store.set_fuel(FUEL_PER_CALL).map_err(err)?;
        let wants_scene = module.imports().any(|i| matches!(i.name(), "scene_len" | "scene_read"));
        let instance = link(&engine)?.instantiate_and_start(&mut store, &module).map_err(err)?;
        let mut exports: Vec<String> =
            module.exports().filter(|e| matches!(e.ty(), wasmi::ExternType::Func(_))).map(|e| e.name().to_string()).take(1024).collect();
        exports.sort();
        Ok(WasmModule { store, instance, exports, wants_scene })
    }

    /// Whether the module reads the scene, so a caller builds the snapshot only when needed.
    pub fn wants_scene(&self) -> bool {
        self.wants_scene
    }

    /// The names of the functions the module exports.
    pub fn exports(&self) -> &[String] {
        &self.exports
    }

    fn func(&self, name: &str) -> Result<wasmi::Func, String> {
        self.instance.get_func(&self.store, name).ok_or_else(|| format!("the module exports no function {name:?}"))
    }

    /// Calls an exported function of numbers; integers come back as whole numbers.
    pub fn call(&mut self, name: &str, args: &[f64]) -> Result<Vec<f64>, String> {
        self.call_with(name, args, String::new(), false).map(|(v, _, _)| v)
    }

    /// [`WasmModule::call`] with a scene snapshot to read and whether commands may be queued;
    /// also returns the queued commands and the log lines.
    pub fn call_with(&mut self, name: &str, args: &[f64], scene: String, may_edit: bool) -> Result<(Vec<f64>, Vec<String>, Vec<String>), String> {
        {
            let h = self.store.data_mut();
            h.scene = scene;
            h.may_edit = may_edit;
            h.commands.clear();
            h.queued_bytes = 0;
            h.log.clear();
        }
        let out = self.call_inner(name, args);
        let h = self.store.data_mut();
        h.scene = String::new();
        let (commands, log) = (std::mem::take(&mut h.commands), std::mem::take(&mut h.log));
        out.map(|v| (v, commands, log))
    }

    fn call_inner(&mut self, name: &str, args: &[f64]) -> Result<Vec<f64>, String> {
        let f = self.func(name)?;
        let ty = f.ty(&self.store);
        if ty.params().len() != args.len() {
            return Err(format!("{name} takes {} arguments, not {}", ty.params().len(), args.len()));
        }
        let mut params = Vec::with_capacity(args.len());
        for (t, a) in ty.params().iter().zip(args) {
            params.push(match t {
                ValType::I32 if a.is_finite() => Val::I32(*a as i32),
                ValType::I64 if a.is_finite() => Val::I64(*a as i64),
                ValType::F32 => Val::F32((*a as f32).into()),
                ValType::F64 => Val::F64((*a).into()),
                ValType::I32 | ValType::I64 => return Err(format!("{name}: an integer argument cannot be {a}")),
                other => return Err(format!("{name} takes a {other:?}, which scripts cannot pass")),
            });
        }
        let mut results: Vec<Val> = Vec::with_capacity(ty.results().len());
        for t in ty.results() {
            results.push(match t {
                ValType::I32 => Val::I32(0),
                ValType::I64 => Val::I64(0),
                ValType::F32 => Val::F32(0.0f32.into()),
                ValType::F64 => Val::F64(0.0f64.into()),
                other => return Err(format!("{name} returns a {other:?}, which scripts cannot take")),
            });
        }
        self.store.set_fuel(FUEL_PER_CALL).map_err(err)?;
        f.call(&mut self.store, &params, &mut results).map_err(err)?;
        Ok(results
            .iter()
            .map(|v| match v {
                Val::I32(i) => f64::from(*i),
                Val::I64(i) => *i as f64,
                Val::F32(x) => f64::from(x.to_float()),
                Val::F64(x) => x.to_float(),
                _ => f64::NAN,
            })
            .collect())
    }

    /// Moves `positions` with the module's deformer `name` (see the module documentation).
    /// Positions it leaves non-finite are an error.
    pub fn deform(&mut self, name: &str, positions: &[Vec3]) -> Result<Vec<Vec3>, String> {
        if positions.len() > MAX_DEFORM_POSITIONS {
            return Err(format!("at most {MAX_DEFORM_POSITIONS} positions at once"));
        }
        let memory = self.instance.get_memory(&self.store, "memory").ok_or("a deformer module must export its memory as \"memory\"")?;
        let alloc = self.instance.get_typed_func::<i32, i32>(&self.store, "alloc").map_err(|_| "a deformer module must export alloc(bytes: i32) -> i32")?;
        let run = self.instance.get_typed_func::<(i32, i32), i32>(&self.store, name).map_err(|_| format!("{name} must be (ptr: i32, count: i32) -> i32"))?;
        let bytes = positions.len() * 12;
        let len = i32::try_from(bytes).map_err(|_| "too many positions")?;
        let count = i32::try_from(positions.len()).map_err(|_| "too many positions")?;
        self.store.set_fuel(FUEL_PER_CALL).map_err(err)?;
        let ptr = alloc.call(&mut self.store, len).map_err(err)?;
        let start = usize::try_from(ptr).map_err(|_| "alloc returned a negative address")?;
        if start.checked_add(bytes).is_none_or(|end| end > memory.data_size(&self.store)) {
            return Err("alloc returned room outside the module's memory".into());
        }
        let mut buf = Vec::with_capacity(bytes);
        for p in positions {
            for c in p.to_array() {
                buf.extend_from_slice(&c.to_le_bytes());
            }
        }
        memory.write(&mut self.store, start, &buf).map_err(|e| e.to_string())?;
        let status = run.call(&mut self.store, (ptr, count)).map_err(err)?;
        if status != 0 {
            return Err(format!("{name} failed with code {status}"));
        }
        memory.read(&self.store, start, &mut buf).map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(positions.len());
        for c in buf.as_chunks::<12>().0 {
            let f = |i: usize| c.get(i..i + 4).and_then(|b| b.try_into().ok()).map_or(f32::NAN, f32::from_le_bytes);
            let p = Vec3::new(f(0), f(4), f(8));
            if !p.is_finite() {
                return Err(format!("{name} left a position that is not a finite number"));
            }
            out.push(p);
        }
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn module(wat: &str) -> Result<WasmModule, String> {
        WasmModule::load(&wat::parse_str(wat).unwrap())
    }

    pub(crate) const DEFORMER: &str = r#"(module
        (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 16)
        ;; moves every point up by 1
        (func (export "lift") (param $ptr i32) (param $n i32) (result i32)
          (local $i i32) (local $a i32)
          (block $done (loop $next
            (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
            (local.set $a (i32.add (local.get $ptr) (i32.add (i32.mul (local.get $i) (i32.const 12)) (i32.const 4))))
            (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (f32.const 1)))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $next)))
          i32.const 0)
        (func (export "add") (param f64 i32) (result f64) (f64.add (local.get 0) (f64.convert_i32_s (local.get 1))))
        (func (export "spin") (loop $l (br $l)))
        (func (export "nan") (param i32 i32) (result i32) (f32.store (i32.const 16) (f32.const nan)) i32.const 0))"#;

    /// A module that logs, reads the scene's size and queues one command.
    pub(crate) fn host_module() -> String {
        let cmd = r#"{"cmd":"add_primitive","kind":"cube","name":"From module"}"#;
        format!(
            r#"(module
            (import "modelcraft" "scene_len" (func $len (result i32)))
            (import "modelcraft" "command" (func $cmd (param i32 i32) (result i32)))
            (import "modelcraft" "log" (func $log (param i32 i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{}")
            (data (i32.const 400) "hello")
            (func (export "make") (result i32) (call $log (i32.const 400) (i32.const 5)) (call $cmd (i32.const 0) (i32.const {})))
            (func (export "count") (result i32) (call $len)))"#,
            cmd.replace('"', "\\\""),
            cmd.len()
        )
    }

    #[test]
    fn host_functions_read_the_scene_and_queue_commands_only_when_allowed() {
        let mut m = module(&host_module()).unwrap();
        assert!(m.wants_scene());
        let (v, cmds, log) = m.call_with("make", &[], String::new(), true).unwrap();
        assert_eq!(v, vec![0.0]);
        assert_eq!(cmds.len(), 1);
        assert!(cmds[0].contains("add_primitive"));
        assert_eq!(log, vec!["hello".to_string()]);
        // Without the right to change the scene, nothing is queued and the module is told so.
        let (v, cmds, _) = m.call_with("make", &[], String::new(), false).unwrap();
        assert_eq!((v, cmds.len()), (vec![-1.0], 0));
        // The scene snapshot is what it reads, and only for that call.
        assert_eq!(m.call_with("count", &[], "{\"objects\":[]}".into(), false).unwrap().0, vec![14.0]);
        assert_eq!(m.call("count", &[]).unwrap(), vec![0.0]);
        // Anything else from the host module, or another module, is refused at load.
        assert!(module(r#"(module (import "modelcraft" "spawn" (func)))"#).err().unwrap().contains("modelcraft::spawn"));
    }

    #[test]
    fn functions_of_numbers_and_deformers_run() {
        let mut m = module(DEFORMER).unwrap();
        assert!(m.exports().contains(&"lift".to_string()));
        assert_eq!(m.call("add", &[1.5, 2.0]).unwrap(), vec![3.5]);
        let moved = m.deform("lift", &[Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)]).unwrap();
        assert_eq!(moved, vec![Vec3::Y, Vec3::new(1.0, 3.0, 3.0)]);
    }

    #[test]
    fn runaway_bad_and_greedy_modules_are_errors() {
        let mut m = module(DEFORMER).unwrap();
        // An endless loop runs out of its instruction budget.
        assert!(m.call("spin", &[]).unwrap_err().contains("instructions"));
        // The module still works afterwards.
        assert_eq!(m.call("add", &[0.0, 1.0]).unwrap(), vec![1.0]);
        assert!(m.call("add", &[1.0]).is_err());
        assert!(m.call("missing", &[]).is_err());
        assert!(m.call("add", &[1.0, f64::NAN]).is_err());
        assert!(m.deform("nan", &[Vec3::ZERO]).unwrap_err().contains("finite"));
        // Imports are refused: a module gets nothing from the host.
        let e = module(r#"(module (import "env" "open" (func)))"#).err().unwrap();
        assert!(e.contains("env::open"), "{e}");
        // Memory beyond the cap is refused at instantiation and when grown.
        assert!(module(r#"(module (memory 8192))"#).is_err());
        let mut g = module(r#"(module (memory 1) (func (export "grow") (result i32) (memory.grow (i32.const 8192))))"#).unwrap();
        assert_eq!(g.call("grow", &[]).unwrap(), vec![-1.0]);
        // Not WebAssembly, truncated, too large.
        assert!(WasmModule::load(b"hello").is_err());
        let bytes = wat::parse_str(DEFORMER).unwrap();
        for cut in (0..bytes.len()).step_by(5) {
            let _ = WasmModule::load(&bytes[..cut]);
        }
        assert!(WasmModule::load(&vec![0u8; MAX_MODULE_BYTES + 1]).is_err());
        // An alloc that points outside memory.
        let mut bad = module(
            r#"(module (memory (export "memory") 1) (func (export "alloc") (param i32) (result i32) i32.const 65530)
            (func (export "f") (param i32 i32) (result i32) i32.const 0))"#,
        )
        .unwrap();
        assert!(bad.deform("f", &[Vec3::ZERO]).unwrap_err().contains("outside"));
    }
}
