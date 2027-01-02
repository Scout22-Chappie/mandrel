---
name: mandrel
description: Execute Mandrel 3D asset work through its Windows CLI or MCP tools. Use for native parametric modeling, MGB-preserving edits, single-image alignment, Direct3D rendering, PBR baking, export, and requested asset checks.
---

# Execute Mandrel tasks

Deliver the requested files or measurements. Derive the output format, editable source, protected objects, texture requirements and acceptance criteria from the request and current project. Preserve unspecified geometry, instances, animation and material assignments. Ask before substituting a different deliverable.

Use the physical GPU for rendering and baking. The material pipeline requires the Windows SDK x64 DXC compiler and D3D12 with Shader Model 6. Set `MANDREL_DXC` to the full executable path for a custom installation. WARP maintenance is paused.

## Integer-only assets

For integer geometry, use the dedicated `mandrel-integer.exe job.json` or `mandrel integer job.json`. Use the standalone binary when the executable must exclude the legacy engine. The asset format is `mandrel-nm-1` with signed integer nanometres. Keep every JSON numeric token integral. Use `extrude`, exact affine `edits`, directed `separate`, `save` and an optional integer orthographic or perspective `render`. The separate `outline` command reads the delivered asset. The `curves` command checks supplied segments only. For color, part ID, face normal or depth select `base_color`, `part_id`, `world_normal` or `depth`. Keep depth bounds explicit. Use `texture` to inspect actual RGB maps with a supplied coverage PNG. The matching MCP tools are `integer_asset`, `integer_outline`, `integer_texture` and `integer_curves`, each accepting a single `path`. PBR and Studio use the main fixed-point pipeline and MGB. Use the standalone schema for nanometre jobs. The linked main executable and third-party libraries have separate audit scopes. See docs/INTEGER.md for the schema and limits.

## Discover before editing

Run `mandrel capabilities`, `mandrel list_operations 0 128`, and `mandrel describe_operation selector_apply`. CLI queries, direct MCP discovery tools and Studio operations share input schemas. Use `query_asset_capabilities` with `path` before replacing an imported attribute. Use `scene_query` with `limit`, `cursor`, `fields` and the returned `revision` for subsequent pages. `spatial_relation` reports surface distance, not a volume overlap percentage. `selector_frame` binds screen selection to an actual camera, size and source revision; refresh it after changing geometry.

Use `selector_query` before `selector_apply`. Keep saved expressions with `save_as` and re-evaluate using `selection_ref`. Use `estimate_effect` for sparse patches or `preview_operation` for an encoded diff. Compare checkpoints with `compare_revision`. For non-destructive edits use `stack_add` then `stack_edit`; use `solve_constraints` on native numeric fields. `diagnose_mesh` and `propose_repair` do not change geometry. Only run `heal_mesh` with explicit budgets. `asset_edit` defaults to strict row writes. Request `asset_fidelity` with `strict:true` before save to block unapproved losses. For an exchange batch consider `dry_run`, `strict`, `atomic_batch` and `verify_after_write`. Read docs/OPERATIONS.md, docs/ASSET_EDITING.md and docs/NONDESTRUCTIVE.md for the limits.

## Choose the operation from intent

- **Exchange** — Use mandrel convert input.glb -o output.mgb or mandrel exchange jobs.json. The MCP exchange tool accepts the same jobs array. For Studio open and save, see docs/EXCHANGE.md for GLB, glTF, OBJ, STL and PLY limits. Check losses and precision before delivery.
- **Export** — Run `mandrel export <project> -o <out.mgb|out.mobj>`. In Studio, end the batch with `save` for MGB or `native_save` for editable JSON. Neither quality nor alignment checks are prerequisites. Do not insert a check, change the grade, or require a reference image to export.
- **Edit a native project** — Use `inspect` to resolve IDs, units and parameter dependencies. For static JSON use `native_open`, then `native_edit` with existing JSON Pointers. Edit the instance for a local change and the template for a shared change. Preserve the operation log. Native dimensions are in metres.
- **Edit a GLB** — Use Studio `open` and `query` to resolve node, primitive and vertex indices. Select the smallest affected region. Preserve source indices, seams, weights, morphs and unselected instances. Use `apply_shared` only for an explicitly shared edit. Studio world coordinates are in millimetres.
- **Model from one image** — Use the authorized original image. Resolve the camera, trace or draw vector contours, and lock confirmed targets. Choose geometry from the silhouette and explicit depth or section assumptions. Treat unseen surfaces as inferred. Keep the camera, reference and required targets fixed during fitting. Measure in original pixels.
- **Deliver textured output** — Use current maps or bake the changed project. If maps are missing or stale, rebuild them when the requested output requires textures. Use `--without-maps` only when untextured output satisfies the request. Never silently change the requested adapter. Treat `textures=not_baked` as untextured.

## Execute and recover

Use a single working directory for relative paths. Send a JSON command array to `mandrel studio <job.json>` or pass `{"commands":[...]}` to the MCP tool `studio`. Keep dependent MCP batches on the same connection. Resolve unfamiliar operations with `mandrel studio --help`. Use `preview` for uncertain edits, then submit the chosen command explicitly.

Check process exit codes or MCP `isError`. Use the failing operation, object ID and measured details to adjust the next attempt. After rollback, restore the matching checkpoint before replaying `details.recovery.commands` and compare the revision fingerprints. Stop retrying unchanged inputs. Complete independent requested outputs even if a separate check fails.

## Run checks only when requested

- Native quality — Use `mandrel check <project>` or MCP `check` on the loaded project. Omitted profile or `--profile legacy` preserves the strict historical gate. Use `--geometry-only` or `--adapter hardware` for legacy geometry or fresh GPU readback. Named presets such as `--profile basic` and custom JSON profiles are independent. Studio `validate` accepts a `profile` on the current native revision. Quality is not an aesthetic verdict.
- Alignment — For an existing candidate, run `mandrel check-alignment <contract.json> <candidate> [report.json]` or MCP `check_alignment` with `contract`, `path` and optional `report`. Use the original frozen contract. Do not reconstruct a missing target from the candidate. For a new task, bind the locked curves and freeze the full scene before measuring.
- Certified output — Use `save_verified` only for an explicitly requested model and verification report. If certification fails, keep any ordinary export separate and unverified. Never loosen tolerances or drop failed objects to obtain a pass.

## Finish on evidence

Confirm requested files exist, parse in their intended format, and contain the requested edits and dependencies. Report paths and material omissions. For requested checks, distinguish asset quality, model-to-redline alignment, image-edge evidence and independent review. Quote measured bounds and failing IDs from the current result. Never infer verification from export success, a cached flag or visual similarity.

## Short sessions and scoped feedback

For an MCP client that reads structuredContent, call configure once with `{"transport":"structured"}`. New configurations default to compact. Use `params._meta.mandrel` for per-call mode, sequence, since_rev and batch selection. Send a positive increasing sequence for writes, retaining it on retries. Read details with `{"reference":"<details>","pointer":"/results/0/curves","top_k":3}` before changing revision. Use full for standalone evidence. Never treat a detail reference as a certificate.

Studio can analyze_reference with an explicit camera or report unknown scale. Confirm and lock proposed lines before build_from_reference. Supply thickness_mm for a bound extrusion. Run preflight for scope, then freeze_contract only for requested fitting or verification. Use fit_auto with budget and optional target_rms_px, or refine_region with a named selection. Inspect rms_status separately from continuous geometry and model_to_image. On budget failure restore the exact starting state and use the recovery resume command. Use repair_auto only with permitted candidate edits. Review material_from_reference provenance and review_auto sheets before finish_asset. Request both contract and report only for certification. See docs/STUDIO.md for input types and limitations.

## Measuring execution

Keep one MCP connection for successive edits, views and bakes. Use the same adapter throughout a comparison. Set MANDREL_PERF=1 before starting the process to record timing and cache events on stderr. Remove the variable for normal execution. Fields ending in _ns are durations in nanoseconds. GPU dispatch timestamps cover the Direct3D 12 dispatch only. To measure a cold shader cache, point MANDREL_SHADER_CACHE at a fresh private directory. Reuse that directory for a separate process to measure disk hits. Keep the original files for comparison.
