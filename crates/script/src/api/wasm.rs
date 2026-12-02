//! Compiled WebAssembly modules from scripts ([`crate::wasm`]): `wasm_load` reads a module from
//! a file the run may read (a plugin's own folder, or what the user granted), `invoke` runs a
//! function of numbers and `deform` moves a mesh's vertices with a deformer function. Loading
//! and deforming are charged to the run's geometry budget; every call has the module's own
//! instruction budget.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rhai::{Array, Dynamic, Engine, FLOAT};

use super::mesh::{MeshHandle, PositionEdit};
use crate::error::{R, rt};
use crate::host::{LineKind, Shared};
use crate::perm::Access;
use crate::wasm::{MAX_MODULE_BYTES, WasmModule};
use modelcraft_engine::Command;

/// The scene as a module reads it: `{"objects": [{"id", "name", "type", "parent", "visible"}]}`,
/// in tree order.
fn scene_json(d: &mut modelcraft_engine::Document) -> String {
    let objects: Vec<serde_json::Value> = d
        .scene
        .objects()
        .iter()
        .map(|o| serde_json::json!({"id": o.id.0, "name": o.name, "type": o.kind.type_name(), "parent": o.parent.map(|p| p.0), "visible": o.visible}))
        .collect();
    serde_json::json!({ "objects": objects }).to_string()
}

/// A loaded module (cheap to copy: copies share the instance).
#[derive(Clone)]
pub struct WasmHandle(Rc<RefCell<WasmModule>>);

fn number(v: &Dynamic) -> R<f64> {
    v.as_float().ok().or_else(|| v.as_int().ok().map(|i| i as f64)).ok_or_else(|| rt("arguments of a WebAssembly function are numbers"))
}

pub(crate) fn register(engine: &mut Engine, s: &Rc<Shared>) {
    engine.register_type_with_name::<WasmHandle>("Wasm");
    let sh = s.clone();
    engine.register_fn("wasm_load", move |path: &str| -> R<WasmHandle> {
        sh.check_time()?;
        let p = sh.path(path, Access::Read)?;
        let meta = std::fs::metadata(&p).map_err(|e| rt(format!("{path}: {e}")))?;
        if meta.len() > MAX_MODULE_BYTES as u64 {
            return Err(rt(format!("{path} is larger than the {MAX_MODULE_BYTES} bytes a module may have")));
        }
        sh.charge(meta.len() as usize / 64)?;
        let bytes = std::fs::read(&p).map_err(|e| rt(format!("{path}: {e}")))?;
        let m = WasmModule::load(&bytes).map_err(|e| rt(format!("{path}: {e}")))?;
        Ok(WasmHandle(Rc::new(RefCell::new(m))))
    });
    engine.register_fn("exports", |w: &mut WasmHandle| -> R<Array> {
        let m = w.0.try_borrow().map_err(|_| rt("the module is busy"))?;
        Ok(m.exports().iter().cloned().map(Dynamic::from).collect())
    });
    let sh = s.clone();
    engine.register_fn("invoke", move |w: &mut WasmHandle, name: &str, args: Array| -> R<Dynamic> {
        sh.check_time()?;
        let args: Vec<f64> = args.iter().map(number).collect::<R<_>>()?;
        let mut m = w.0.try_borrow_mut().map_err(|_| rt("the module is busy"))?;
        let scene = if m.wants_scene() { sh.with_doc(scene_json)? } else { String::new() };
        let may_edit = sh.policy.get().edit_scene;
        let (out, commands, log) = m.call_with(name, &args, scene, may_edit).map_err(rt)?;
        drop(m);
        for line in &log {
            sh.emit(LineKind::Print, line, None);
        }
        // What the module queued runs here, under the run's permissions, as one undo step.
        if !commands.is_empty() {
            let cmds: Vec<Command> = commands
                .iter()
                .enumerate()
                .map(|(i, c)| serde_json::from_str::<Command>(c).map_err(|e| rt(format!("{name}: queued command {} is not a command: {e}", i + 1))))
                .collect::<R<_>>()?;
            sh.exec(Command::Batch { commands: cmds, label: Some(format!("Module {name}")) })?;
        }
        Ok(match out.as_slice() {
            [] => Dynamic::UNIT,
            [one] => Dynamic::from_float(*one as FLOAT),
            many => Dynamic::from_array(many.iter().map(|v| Dynamic::from_float(*v as FLOAT)).collect()),
        })
    });
    let sh = s.clone();
    engine.register_fn("deform", move |w: &mut WasmHandle, name: &str, mesh: MeshHandle| -> R<MeshHandle> {
        sh.check_time()?;
        sh.charge(mesh.0.vertex_count())?;
        let moved = w.0.try_borrow_mut().map_err(|_| rt("the module is busy"))?.deform(name, mesh.0.positions()).map_err(rt)?;
        let mut out = (*mesh.0).clone();
        out.set_positions(&moved).map_err(|e| rt(e.to_string()))?;
        Ok(MeshHandle(Arc::new(out)))
    });
    let sh = s.clone();
    engine.register_fn("deform_with", move |e: &mut PositionEdit, w: WasmHandle, name: &str| -> R<()> {
        sh.check_time()?;
        sh.charge(e.pos.len())?;
        e.pos = w.0.try_borrow_mut().map_err(|_| rt("the module is busy"))?.deform(name, &e.pos).map_err(rt)?;
        Ok(())
    });
}
