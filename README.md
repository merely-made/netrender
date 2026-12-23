# netrender

Experimental `wgpu` and [Vello](https://github.com/linebender/vello) 2D
display-list renderer for [Genet](https://github.com/merely-made/genet) and
sibling Merely projects. Engines emit a `PaintList`, `paint_list_render` lowers
it into a `Scene`, and `netrender` rasterizes it onto a host or shared `wgpu`
device.

The repository began as a fork of Servo's WebRender; WebRender code has been
replaced by Vello, and pre-pivot branches survive only as `archive/*` annotated
tags ([`netrender-notes/archive/2026-08-10_branch_archive.md`](netrender-notes/archive/2026-08-10_branch_archive.md)).

## Workspace

| Crate | Role |
| --- | --- |
| `netrender` | `Scene` vocabulary, Vello Classic rasterizer, tile cache, hit testing, external-texture compositor seam, and optional sparse sessions |
| `netrender_device` | `wgpu` device boot, shared-device tenancy (`TenantNeeds`, `boot_shared`, `boot_on`), and image pipelines |
| `netrender_text` | Parley-to-`Scene` shaped glyph runs |
| `paint_list_api` | Engine-facing `PaintCmd` display-list vocabulary |
| `paint_list_render` | Translator from `PaintList` to `Scene` |

## Status

Active prototype on `wgpu` 30; active plans and status live in
[`netrender-notes/PROGRESS.md`](netrender-notes/PROGRESS.md).

- **Classic backend (default):** `netrender-vello` 0.10.1 with layers, clips,
  gradients, box-shadows, nine-patch borders, variable fonts, CSS filters,
  scene capture/replay (`serde` feature), hit testing, dynamic storage-buffer
  growth, and shared-device tenancy (used by Isocosm's Eponym and Isometer).
- **Experimental sparse backends:** opt-in `vello-cpu` (`CpuSession`),
  `vello-hybrid` (`HybridSession` on the host's device/encoder), and wasm-only
  `vello-webgl` (`WebGlSession` on WebGL2) render CPU-owned RGBA images,
  patterns, and caller-shaped outline text with typed admission errors for
  unsupported scene operations.

## Build and run

```sh
cargo build
cargo test                                         # GPU tests respect WGPU_BACKEND
cargo run -p netrender --example demo_card_grid    # writes netrender/examples/output/demo_card_grid.png
```

Enable commit hooks with `prek install` and run `prek run --all-files`.
`Cargo.lock` is untracked; inspect recorded resolutions via
`house resolved show <commit>`.

## License

MPL-2.0 ([`LICENSE`](LICENSE); provenance and retained WebRender-derived file
attributions are documented in [`LICENSES.md`](LICENSES.md) and
[`SOURCE-NOTICES.md`](SOURCE-NOTICES.md)).

---

*This readme is periodically refreshed with an automated workflow. I edit as needed but take it with a grain of salt!*
