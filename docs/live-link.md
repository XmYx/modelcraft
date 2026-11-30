# Live link

The live link moves meshes between running applications (two ModelCraft windows, or ModelCraft and
another Craft app) while both stay open. It is plain files in one shared folder, so any application
can take part without a server or a socket.

## In ModelCraft

- **File ▸ Live Link ▸ Send to Live Link** (Ctrl+Alt+L, Cmd+Alt+L on macOS) sends the selected
  objects (the whole scene when nothing is selected) under the first selected object's name.
  Sending again under the same name replaces the model.
- **File ▸ Live Link** lists what has been sent (newest first); choosing one brings it in as a file
  reference ([target-app-parity.md](target-app-parity.md), *File references and proxies*) that
  **follows** the file: when the sender sends again, the reference reads it again (checked once a
  second by the file's size and time; each reload is one undo step).
- A reference's Properties has **Follow changes to the file**; *Follow Referenced File* in the
  command palette switches it for the selected references.

## The protocol (version 1)

- The folder is `craft-live-link` in the platform's local data folder (`%LOCALAPPDATA%` on Windows,
  `~/Library/Application Support` on macOS, `$XDG_DATA_HOME` or `~/.local/share` elsewhere).
- A sender writes `<name>.glb` (glTF 2.0 binary) and then `<name>.json`, each atomically (write a
  temporary file in the folder, then rename), the manifest last, so a reader that sees the manifest
  finds the model complete. `<name>` is letters, digits, `-` and `_`.
- The manifest:

  ```json
  { "version": 1, "name": "Oak chair", "from": "modelcraft", "sent": "2026-11-30T14:05:00+00:00", "model": "Oak_chair.glb" }
  ```

  `model` is a plain file name in the same folder; readers ignore a manifest whose `model` is
  anything else, whose `version` they do not know, or whose model file is missing.
- A receiver notices a new send by the model file's size and modification time.

`modelcraft_engine::live_link` implements both sides and is tested in `live_link.rs` and
`links_ui_tests.rs`.
