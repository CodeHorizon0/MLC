//! Only the supervisor can open files. The worker sees virtual names and UTF-8 bytes.
use crate::{
    KernelConfig, KernelError as E, KernelResult as Result, Language, RunRequest, ScriptInput,
};
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use std::{
    collections::BTreeMap,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
};

fn denied() -> E {
    E::Denied("invalid project path or file type".into())
}

fn relative(path: &Path, base: &Path) -> Result<PathBuf> {
    let s = path.to_str().ok_or_else(denied)?;
    #[cfg(windows)]
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    let normalized = s.replace('\\', "/");
    let p = Path::new(&normalized);
    #[cfg(windows)]
    let base = Path::new(
        base.to_str()
            .ok_or_else(denied)?
            .trim_start_matches(r"\\?\"),
    );
    let p = if p.is_absolute() {
        p.strip_prefix(base).map_err(|_| denied())?
    } else {
        p
    };
    let mut result = PathBuf::new();
    for component in p.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) => {
                check_name(name.to_str().ok_or_else(denied)?)?;
                result.push(name);
            }
            _ => return Err(denied()),
        }
    }
    Ok(result)
}
fn check_name(name: &str) -> Result<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if name.is_empty()
        || name.len() > 255
        || name.ends_with(['.', ' '])
        || name.contains([':', '/', '\\', '?', '*', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
        )
        || (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && stem.ends_with(char::is_numeric)
    {
        return Err(denied());
    }
    Ok(())
}
fn descend(root: &Dir, path: &Path) -> Result<Dir> {
    let mut dir = root.try_clone()?;
    for part in path.iter() {
        dir = dir.open_dir_nofollow(part)?;
    }
    Ok(dir)
}

pub(crate) struct Sources {
    dir: Dir,
    language: Language,
    pub entry: String,
    pub path: PathBuf,
    remaining: usize,
    max_modules: usize,
    requests: usize,
    allow_modules: bool,
    cache: BTreeMap<String, String>,
}

impl Sources {
    pub fn new(root: &Dir, config: &KernelConfig, request: RunRequest) -> Result<Self> {
        let language = request.language;
        let work = relative(
            request.working_dir.as_deref().unwrap_or(Path::new(".")),
            &config.base_dir,
        )?;
        let base = config.base_dir.join(&work);
        let (mut folder, entry, code) = match request.input {
            ScriptInput::Code(code) => (
                work,
                format!("__inline__.{}", language.extension()),
                Some(code),
            ),
            ScriptInput::Path(file) => {
                let path = relative(&file, &base)?;
                if Language::from_path(&path) != Some(language) {
                    return Err(E::InvalidInput("wrong script extension".into()));
                }
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or_else(denied)?;
                (
                    work.join(path.parent().ok_or_else(denied)?),
                    name.to_owned(),
                    None,
                )
            }
        };
        let dir = descend(root, &folder)?;
        folder.push(&entry);
        let path = if code.is_some() {
            PathBuf::from(&entry)
        } else {
            config.base_dir.join(folder)
        };
        let mut sources = Self {
            dir,
            language,
            entry: entry.clone(),
            path,
            remaining: config.max_source_bytes,
            max_modules: config.max_modules,
            requests: 0,
            allow_modules: code.is_none() || config.allow_inline_modules,
            cache: BTreeMap::new(),
        };
        if let Some(code) = code {
            sources.insert(&entry, code)?;
        } else if sources.get(&entry)?.is_none() {
            return Err(E::Io(std::io::Error::from(ErrorKind::NotFound)));
        }
        Ok(sources)
    }
    fn insert(&mut self, name: &str, code: String) -> Result<()> {
        if self.cache.len() >= self.max_modules {
            return Err(E::Limit("modules"));
        }
        if code.contains('\0') {
            return Err(E::InvalidInput("NUL in source".into()));
        }
        self.remaining = self
            .remaining
            .checked_sub(code.len())
            .ok_or(E::Limit("source bytes"))?;
        self.cache.insert(name.into(), code);
        Ok(())
    }
    pub fn entry_code(&self) -> &str {
        &self.cache[&self.entry]
    }
    pub fn names(&self) -> Vec<String> {
        self.cache.keys().cloned().collect()
    }
    pub fn get(&mut self, name: &str) -> Result<Option<&str>> {
        if !self.allow_modules {
            return Ok(None);
        }
        self.requests += 1;
        if self.requests > self.max_modules * 8 + 32 {
            return Err(E::Limit("module requests"));
        }
        if name.len() > 1024 || name.split('/').count() > 32 {
            return Err(denied());
        }
        for part in name.split('/') {
            check_name(part)?;
        }
        let kind = Language::from_path(name).ok_or_else(denied)?;
        if kind != self.language && !(self.language == Language::Ts && kind == Language::Js) {
            return Err(denied());
        }
        if !self.cache.contains_key(name) {
            match self.read(Path::new(name)) {
                Ok(code) => self.insert(name, code)?,
                Err(E::Io(e))
                    if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(self.cache.get(name).map(String::as_str))
    }
    fn read(&self, path: &Path) -> Result<String> {
        let dir = descend(&self.dir, path.parent().ok_or_else(denied)?)?;
        let name = path.file_name().ok_or_else(denied)?;
        if !dir.symlink_metadata(name)?.is_file() {
            return Err(denied());
        }
        let mut opts = OpenOptions::new();
        opts.read(true).follow(FollowSymlinks::No);
        #[cfg(target_os = "linux")]
        cap_fs_ext::OpenOptionsExt::custom_flags(&mut opts, libc::O_NONBLOCK | libc::O_NOCTTY);
        let file = dir.open_with(name, &opts)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(denied());
        }
        if meta.len() > self.remaining as u64 {
            return Err(E::Limit("source bytes"));
        }
        let mut code = String::new();
        file.take(self.remaining as u64 + 1)
            .read_to_string(&mut code)?;
        Ok(code)
    }
}
