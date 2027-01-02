//! Embed the documentation in one small codegen unit. Keep static references
//! so callers of the CLI and MCP share the same text without const expansion.
pub static SKILL: &str = include_str!("../.agents/skills/mandrel/SKILL.md");

pub static HELP: &str = "mandrel --version | -V\nmandrel studio <commands.json> | studio --help (preserve MGB, fit curves, redline_reverse, redline_compare, texture_review)\nmandrel landmarks <project.json> <part_id>\nmandrel fit <project.json> <annotations.json> -o <fitted.json>\nmandrel mcp\nmandrel texture <job.json>                linear PNG/EXR through hardware\nmandrel swatch <pattern.rhai> -o <image.png>\nmandrel publish <spec.json> <schedule.json>
mandrel skills                            print the embedded agent guide
mandrel capabilities | list_operations [cursor limit]
mandrel describe_operation <name> | describe_schema <name> | list_parameters <name> | list_examples <name>
mandrel query_limits | query_supported_formats | query_asset_capabilities <asset>
mandrel query_operation_support <asset> <operation> [target_format] [--strict] | <request.json>
Studio: scene_query, spatial_relation, selector_apply, preview_operation, estimate_effect, stack_add, solve_constraints, asset_edit, asset_fidelity, diagnose_mesh, propose_repair, heal_mesh, validate
Fillet (Studio): detect_fillet, analyze_fillet, analyze_curvature, repair_fillet, refit_fillet, rebuild_fillet, variable_fillet, blend_corner, replace_fillet, remove_fillet, repair_fillet_auto
mandrel integer texture <job.json>       covered RGB PNG texture statistics
mandrel integer outline <contract.json> exact projected outline of a saved asset
mandrel integer curves <contract.json>  exact two-sided continuous distance
mandrel integer <job.json>               integer geometry and D3D11 compute
mandrel inspect <spec.json>
mandrel check <spec.json> [--profile preset|requirements.json] [--geometry-only | --adapter hardware|warp|auto]
  basic engineering manufacturing game_lowpoly game_highpoly stylized realistic character architecture organic print production custom legacy
  Only legacy (default) runs the original grade and fresh GPU checks.
mandrel evaluate-pair <job.json>
mandrel check-alignment <contract.json> <asset.mgb|project.json> [report.json]
mandrel convert <input> -o <output> [--preset <name>] [--metadata <file.json>] [--dry-run] [--strict] [--allow-loss] [--no-overwrite] [--atomic-batch] [--resume] [--verify-after-write]
mandrel exchange <batch.json>
mandrel export <spec.json> -o <asset.mgb|asset.mobj|asset.glb|asset.gltf|asset.obj|asset.ply|asset.stl> [--without-maps] [--preset <name>]
mandrel export <spec.json> -o <asset.glb> --preset strataweave [--metadata <file.json>] [--dry-run] [--strict] [--allow-loss]
mandrel validate-target <asset.glb> --target strataweave [--strict] [--capabilities <manifest.json> | --sw-asset <sw-asset.exe>]
mandrel inspect-runtime-budget <asset> [--config <limits.json>]
mandrel optimize <asset.glb> --profile game [-o <out.glb>] [--dry-run]
mandrel generate-lod <asset> [-o <first.glb>] [--config <levels.json>] [--dry-run]
mandrel generate-collision <asset> [-o <out.json>] [--config <shapes.json>] [--dry-run]
mandrel export <spec.json> -o <asset.nm.json> --max-error-pm <uint> --without-maps
mandrel bake <spec.json> [--adapter hardware|warp|auto]
mandrel render-set <spec.json> <views.json>    array of render option lists, bind and idle supported
mandrel render <spec.json> -o <frame.png|frame.exr> [--sample unorm8|unorm16|float16|float32] [--rgb] [--maps-from asset.mgb] [options]
mandrel preview <spec.json> [options] [--once] [--fps 1..240]

  --set <key>=<value>                    number, pose=t_pose|stand|relaxed_stand or style=crop|parted
  --spot part,inner_deg,outer_deg,intensity   local -Y cone from an emissive part (no shadows)
  --motion <param:start:end:frames>       horizontal sequence (render)
  --morph <name=weight>                  render a blendshape at 0..1
  --pose bind|idle                       inspect or render a skinned subject
  --clip <nx,ny,nz,offset>                keep n dot worldPosition <= offset and cap cut solids
  --adapter hardware|warp|auto            default hardware
  --pass shaded|wireframe|normal|depth|part_id|uv_checker|tangent_normal|furnace|anisotropy|clearcoat|clearcoat_roughness
         base_color|roughness|metallic|ao|curvature|thickness|emissive|view_normal|fiber_alpha
  --view multiview|iso|front|right|top|back|left|bottom|orbit|macro
  --view macro --part <part_id> [--anchor <name>] [--from iso|front|right|top|back|left|bottom | --face <index>] [--span <meters>]
  --view macro --part <id> --anchor <name> --fov <vertical degrees> [--fixtures <emissive material>]
  --downlights <emissive material>   downward lights with shadow maps (up to 32)
  --view macro --camera x,y,z,yaw_deg,pitch_deg --fov <degrees> [--height <pixels>] world eye
  --view macro --camera x,y,z,yaw_deg,pitch_deg --span <meters> [--lens-mm 95] fixed world camera
  --eye-offset <dx,dy,dz>                 shift perspective eye in world metres
  --size 64..4096                         pixels per view (width for perspective)
  --height 64..4096                       perspective frame height, defaults to width
  --through-glass                         part_id of the first opaque surface
  --only <part_id,part_id,...>            isolate parts without changing the camera
Render defaults to multiview, preview to iso. Preview redraws on demand, capped at 60 FPS by default. Preview keys 1..5 select geometry passes, Space cycles all passes, Esc exits.";
