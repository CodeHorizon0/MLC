use crate::{
    Language,
    protocol::{self, Header},
};
use oxc::{
    allocator::Allocator,
    codegen::Codegen,
    parser::Parser,
    semantic::SemanticBuilder,
    span::SourceType,
    transformer::{TransformOptions, Transformer},
};
use rquickjs::{
    CatchResultExt, Context, Ctx, Error, Function, Module, Runtime,
    loader::{ImportAttributes, Loader, Resolver},
    module::Declared,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::Path,
    rc::Rc,
};

fn compile(name: &str, source: String) -> Result<String, String> {
    if Language::from_path(name) != Some(Language::Ts) {
        return Ok(source);
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, &source, SourceType::ts()).parse();
    if let Some(e) = parsed.diagnostics.first() {
        return Err(format!("{name}: {e}"));
    }
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new_compiler()
        .with_check_syntax_error(true)
        .build(&program);
    if let Some(e) = semantic.diagnostics.first() {
        return Err(format!("{name}: {e}"));
    }
    let result = Transformer::new(&arena, Path::new(name), &TransformOptions::default())
        .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    if let Some(e) = result.diagnostics.first() {
        return Err(format!("{name}: {e}"));
    }
    Ok(Codegen::new().build(&program).code)
}
#[derive(Clone)]
struct Modules {
    ts: bool,
    sources: Rc<RefCell<HashMap<String, String>>>,
}
impl Resolver for Modules {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let invalid = || Error::new_resolving(base, name);
        if !(name.starts_with("./") || name.starts_with("../"))
            || name.contains(['\\', ':', '?', '#', '\0'])
        {
            return Err(invalid());
        }
        let mut parts: Vec<_> = base.split('/').collect();
        parts.pop();
        for part in name.split('/') {
            match part {
                "" | "." => (),
                ".." => {
                    parts.pop().ok_or_else(invalid)?;
                }
                part => parts.push(part),
            }
        }
        let path = parts.join("/");
        let mut candidates = Vec::new();
        if let Some(kind) = Language::from_path(&path) {
            if kind != Language::Js && !(self.ts && kind == Language::Ts) {
                return Err(invalid());
            }
            candidates.push(path.clone());
            if self.ts && path.ends_with(".js") {
                candidates.push(format!("{}.ts", &path[..path.len() - 3]));
            }
        } else {
            for ext in if self.ts {
                &["ts", "mts", "js", "mjs"][..]
            } else {
                &["js", "mjs"][..]
            } {
                candidates.push(format!("{path}.{ext}"));
                candidates.push(format!("{path}/index.{ext}"));
            }
        }
        for candidate in candidates {
            if self.sources.borrow().contains_key(&candidate) {
                return Ok(candidate);
            }
            if let Some(code) = protocol::module(&candidate).map_err(|_| invalid())? {
                self.sources.borrow_mut().insert(candidate.clone(), code);
                return Ok(candidate);
            }
        }
        Err(invalid())
    }
}
impl Loader for Modules {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let source = self
            .sources
            .borrow_mut()
            .get_mut(name)
            .map(std::mem::take)
            .ok_or_else(|| Error::new_loading(name))?;
        let code = compile(name, source).map_err(|msg| Error::new_loading_message(name, msg))?;
        Module::declare(ctx.clone(), name, code)
    }
}
pub fn execute(header: Header, source: String) -> Result<(), String> {
    let code = compile(&header.entry, source)?;
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(header.memory / 2);
    rt.set_max_stack_size(512 << 10);
    let modules = Modules {
        ts: header.language == Language::Ts,
        sources: Rc::new(RefCell::new(HashMap::from([(
            header.entry.clone(),
            String::new(),
        )]))),
    };
    rt.set_loader(modules.clone(), modules);
    let unhandled = Rc::new(Cell::new(0usize));
    let pending = unhandled.clone();
    rt.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        let count = pending.get();
        pending.set(if handled {
            count.saturating_sub(1)
        } else {
            count.saturating_add(1)
        });
    })));
    let context = Context::full(&rt).map_err(|e| e.to_string())?;
    context.with(|ctx| {
        let run = || -> rquickjs::Result<()> {
            let print = Function::new(ctx.clone(), |msg: String| -> rquickjs::Result<()> {
                protocol::print(&msg)?;
                Ok(())
            })?;
            let error = Function::new(ctx.clone(), |msg: String| eprintln!("{msg}"))?;
            ctx.globals().set("__out", print)?;
            ctx.globals().set("__err", error)?;
            ctx.eval::<(), _>(include_str!("console.js"))?;
            Module::evaluate(ctx.clone(), header.entry, code)?.finish::<()>()
        };
        run().catch(&ctx).map_err(|e| e.to_string())?;
        ctx.drain_jobs().map_err(|e| e.to_string())?;
        if unhandled.get() > 0 {
            return Err("unhandled promise rejection".into());
        }
        Ok(())
    })
}
