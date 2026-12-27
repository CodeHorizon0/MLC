use crate::protocol::{self, Header};
use mlua::{Error, Lua, LuaOptions, StdLib, Value, chunk::ChunkMode};
pub fn execute(header: Header, source: String) -> Result<(), String> {
    run(header, source).map_err(|e| e.to_string())
}
fn run(header: Header, source: String) -> mlua::Result<()> {
    let lua = Lua::new_with(
        StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8 | StdLib::COROUTINE,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(header.memory / 2)?;
    let globals = lua.globals();
    for key in ["load", "loadfile", "dofile", "collectgarbage", "warn"] {
        globals.set(key, Value::Nil)?;
    }
    let string: mlua::Table = globals.get("string")?;
    string.set("dump", Value::Nil)?;
    globals.set(
        "_output",
        lua.create_function(|_, line: String| protocol::print(&line).map_err(Error::external))?,
    )?;
    globals.set(
        "_log",
        lua.create_function(|_, (level, msg): (String, String)| {
            eprintln!("[host:{level}] {msg}");
            Ok(())
        })?,
    )?;
    globals.set(
        "_resolve",
        lua.create_function(|l, name: String| {
            if name.split('.').any(|p| {
                p.is_empty()
                    || !p
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            }) {
                return Err(Error::runtime("invalid module name"));
            }
            let base = name.replace('.', "/");
            for path in [
                format!("{base}.lua"),
                format!("{base}/init.lua"),
                format!("{base}/__init__.lua"),
            ] {
                if let Some(code) = protocol::module(&path).map_err(Error::external)? {
                    return l
                        .load(code)
                        .set_mode(ChunkMode::Text)
                        .set_name(format!("@{path}"))
                        .into_function();
                }
            }
            Err(Error::runtime(format!("module not found: {name}")))
        })?,
    )?;
    lua.load(
        r#"
        local resolve, output, loaded, loading = _resolve, _output, {}, {}
        host = {cwd=function() return "." end, log=_log}
        _resolve, _output, _log = nil, nil, nil
        function print(...)
            local args = table.pack(...)
            for i=1,args.n do args[i]=tostring(args[i]) end
            output(table.concat(args,"\t",1,args.n).."\n")
        end
        local function init(name)
            return resolve(name)(name)
        end
        function require(name)
            if loaded[name] then return loaded[name] end
            if loading[name] then error("cyclic require: "..name) end
            loading[name]=true
            local ok, value = pcall(init,name)
            loading[name]=nil
            if not ok then error(value,2) end
            if value==nil then value=true end
            loaded[name]=value
            return value
        end
    "#,
    )
    .exec()?;
    lua.load(source)
        .set_name(format!("@{}", header.entry))
        .set_mode(ChunkMode::Text)
        .exec()
}
