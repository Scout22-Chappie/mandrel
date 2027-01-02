//! Tool descriptions and schemas have a different edit cycle from sessions.
use serde_json::{Value, json};

pub(super) fn catalog() -> Value {
    let tools=[
        ("configure","Choose full, detail or compact feedback for this connection. Defaults to compact. Use structured for one payload.","mode transport"),
        ("details","Retrieve an in-memory result by reference and JSON Pointer. Pagination uses zero-based offset.","reference pointer fields part_id curve_id offset top_k"),
        ("skills","Read the embedded Mandrel agent workflow or look up one tool by operation","operation"),
        ("check","Check the current project. --profile accepts a preset or JSON file; legacy supports --geometry-only or --adapter hardware.","args"),
        ("integer_asset","Edit, inspect, save or compute a frame from a mandrel-nm-1 job","path"),
        ("exchange","Convert scenes, textures and PBR sets. Ordered jobs, see docs/EXCHANGE.md.","jobs"),
        ("texture","Transfer a linear PNG or EXR texture through hardware using a precision job","path"),
        ("integer_texture","Measure covered RGB, tangent normal and ORM PNG signals using integer intervals","path"),
        ("integer_outline","Rebuild projected boundaries of a saved integer asset and test all parts","path"),
        ("integer_curves","Decide both directions of a continuous segment distance contract on an integer pixel grid","path"),
        ("evaluate_pair","Compare native reference and candidate under the fixed views in a job file","path"),
        ("check_alignment","Optional read-only single-view check of a saved file against its frozen contract","contract path report"),
        ("studio",r#"Preserve existing MGB or start with reference_open, redline_draw and blockout. Use redline_reverse then redline_compare for independent model diagnostics, path_project and path_material for surface_stroke, texture_review for registered AOVs. Use detect_fillet, analyze_fillet and preview before repair_fillet or rebuild_fillet on a selected region; see capabilities.fillet_operations and describe_schema. Use save or native_save directly. Optional checks are documented in skills. Send {"commands":[{"op":"help"}]} for examples."#,"commands"),
        ("new","Start from project object and path","path project"),
        ("load","Open a hybrid JSON project","path"),
        ("checkpoint","Name current revision","name"),
        ("undo","Undo one operation or restore named checkpoint","name"),
        ("save","Write project including ops","path"),
        ("pick_pixel","Batch pixel centers with CLI camera args","pixels args"),
        ("query_surface","ray, closest, select or section","kind origin direction part_id a b select plane"),
        ("topo_edit","",""),
        ("sculpt_stroke","",""),
        ("material_graph","Get evaluated material, nodes and compile report","material"),
        ("material_edit","Set graph or replace one named node with value","material node value"),
        ("scene_edit","Modify a template member, part or individual placement","scope id template field value translate slot material"),
        ("inspect","Run CLI inspection","args"),
        ("render","Render with CLI args including -o","args"),
        ("export","Export directly with -o. Use --without-maps to exclude textures. No quality check is required.","args"),
        ("bake","Bake with CLI adapter args","args")
    ].map(|(name,description,keys)|{
        let mut props=json!({});
        if let Some(tool)=crate::edit::mcp_tool(name){return tool;}
        if name=="exchange"{
            return json!({"name":name,"description":description,"inputSchema":crate::studio::exchange::schema()});
        }
        if name=="studio"{
            return json!({"name":name,"description":description,"inputSchema":{"type":"object","required":["commands"],"properties":{
                "commands":{"type":"array","items":{"type":"object","required":["op"],"properties":{"op":{"enum":crate::studio::operations()}}}}
            }}});
        }
        for k in keys.split_whitespace(){
            if k=="value"{props[k]=json!({});continue}
            let ty=match k{"translate"|"fields"=>"array","offset"|"top_k" if name=="details"=>"integer","project"|"select"=>"object","args"|"pixels"|"origin"|"direction"|"plane"|"edges"|"normal"|"loops"|"delta"=>"array","path" if name=="sculpt_stroke"=>"array","refine"=>"boolean","levels"=>"integer","factor"|"distance"|"width"|"offset"|"weight"|"radius"|"strength"=>"number",_=>"string"};
            props[k]=json!({"type":ty})
        }
        let mut schema=json!({"type":"object","properties":props});
        let required:&[&str]=match name{
            "new"=>&["path","project"],"load"|"texture"|"evaluate_pair"|"integer_asset"|"integer_curves"|"integer_outline"|"integer_texture"=>&["path"],"checkpoint"=>&["name"],
            "pick_pixel"=>&["pixels"],"query_surface"=>&["kind"],
            "material_graph"=>&["material"],"material_edit"=>&["material","value"],
            "scene_edit"=>&["scope","id"],"topo_edit"=>&["operator","part_id"],
            "sculpt_stroke"=>&["part_id","brush","path","radius","strength"],
            "render"|"export"=>&["args"],_=>&[]
        };
        if !required.is_empty(){schema["required"]=json!(required);}
        if name=="scene_edit"{schema["properties"]["scope"]["enum"]=json!(["instance","part","template"]);}
        if keys.split_whitespace().any(|k|k=="args"){schema["properties"]["args"]["items"]=json!({"type":"string"});}
        if name=="configure" {
            schema["properties"]["mode"]["enum"]=json!(["compact","summary","detail","detailed","full"]);
            schema["properties"]["transport"]["enum"]=json!(["both","structured"]);
        }
        if name=="details" {schema["required"]=json!(["reference"]);schema["properties"]["fields"]["items"]=json!({"type":"string"});}
        if matches!(name,"skills"|"check"|"check_alignment"|"details"|"configure") {
            schema["additionalProperties"]=json!(false);
            if name=="check_alignment" {schema["required"]=json!(["contract","path"])}
            if name=="check" {schema["properties"]["args"]["items"]=json!({"type":"string"})}
        }
        json!({"name":name,"description":description,"inputSchema":schema})
    });
    let mut tools = Vec::from(tools);
    tools.extend(crate::studio::discovery::tools());
    tools.extend(crate::studio::exchange::game::tools());
    json!({"tools":tools})
}
