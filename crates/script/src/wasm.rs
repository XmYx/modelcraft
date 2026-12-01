//! Compiled extensions: WebAssembly modules that scripts and plugins load and call, for work a
//! script would do too slowly (mesh deformation, generators, number crunching).
//!
//! A module runs in [wasmi](https://github.com/wasmi-labs/wasmi), a pure-Rust interpreter, with
//! no access to the host at all: a module that imports anything is refused, so it cannot touch
//! files, the network, the clock or the scene except through the values it is handed and returns.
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
use wasmi::{Config, Engine, Instance, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Val, ValType};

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
    store: Store<StoreLimits>,
    instance: Instance,
    /// The exported functions, sorted.
    exports: Vec<String>,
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
        if let Some(i) = module.imports().next() {
            return Err(format!("the module imports {}::{}; modules run without access to the host, so they may import nothing", i.module(), i.name()));
        }
        let limits = StoreLimitsBuilder::new().memory_size(MAX_MEMORY_BYTES).memories(1).tables(4).instances(1).table_elements(100_000).build();
        let mut store = Store::new(&engine, limits);
        store.limiter(|l| l);
        store.set_fuel(FUEL_PER_CALL).map_err(err)?;
        let instance = Linker::<StoreLimits>::new(&engine).instantiate_and_start(&mut store, &module).map_err(err)?;
        let mut exports: Vec<String> =
            module.exports().filter(|e| matches!(e.ty(), wasmi::ExternType::Func(_))).map(|e| e.name().to_string()).take(1024).collect();
        exports.sort();
        Ok(WasmModule { store, instance, exports })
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
